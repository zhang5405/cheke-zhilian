//! 本机的语音识别：SenseVoice Small（中、英、日、韩、粤），规划 4.3 节说的那个模型。
//!
//! 引擎是 sherpa-onnx，预编译好的库链进程序，不用装别的东西。
//! 模型 239 MB，用户在设置里选「本机」时才下载，放在数据目录的 `models\\sense-voice` 里。
//! 走这条路，语音不出这台电脑。模型从国内的镜像下，断了能接着下，下完核对校验值。

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use sherpa_onnx::{OfflineModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig};

use crate::silk;

/// 模型的名字，也是下载地址里的一段
pub const MODEL_ID: &str = "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17";

/// 国内镜像在前，官方地址在后。一个下不动换下一个，接着下
const MIRRORS: [&str; 2] = ["https://hf-mirror.com", "https://huggingface.co"];

/// 要下的文件：名字、多少字节、SHA-256。下载地址是 `<镜像>/<MODEL_ID>/resolve/main/<名字>`，MODEL_ID 带上仓库主人
/// 前两项是模型的本体和词表。测试里换成一串小文件
#[cfg(not(test))]
const FILES: [(&str, u64, &str); 2] = [
    ("model.int8.onnx", 239_233_841, "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51"),
    ("tokens.txt", 315_894, "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc"),
];

/// 整个模型一共多少字节
#[cfg(not(test))]
pub const MODEL_BYTES: u64 = 239_233_841 + 315_894;

#[cfg(test)]
mod test_files {
    pub const FILES: [(&str, u64, &str); 2] = [
        ("model.bin", 24, "1d64add2a6388367c9bc2d1f1b384b069a6ef382cdaaa89771dd103e28613a25"),
        ("tokens.txt", 3, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
    ];
    pub const MODEL_BYTES: u64 = 27;
}
#[cfg(test)]
use test_files::{FILES, MODEL_BYTES};

/// 给人看的名字
pub const MODEL_LABEL: &str = "SenseVoice Small（中英日韩粤）";

static MODEL_DIR: OnceLock<PathBuf> = OnceLock::new();
static DOWNLOADING: AtomicBool = AtomicBool::new(false);
static CANCEL_DOWNLOAD: AtomicBool = AtomicBool::new(false);

/// 模型放哪。程序启动的时候设一次
pub fn set_model_dir(dir: PathBuf) {
    let _ = MODEL_DIR.set(dir);
}

pub fn model_dir() -> &'static Path {
    MODEL_DIR.get().map(PathBuf::as_path).unwrap_or_else(|| Path::new(""))
}

/// 模型现在的样子，给设置页看
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelStatus {
    pub dir: String,
    pub installed: bool,
    /// 已经下好的字节（下到一半的也算）
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// 引擎的版本
    pub engine: String,
}

/// 一个文件已经下好的字节：下完的算整个，下到一半的算半个
fn bytes_on_disk(dir: &Path, name: &str) -> u64 {
    let whole = dir.join(name).metadata().map(|m| m.len()).unwrap_or(0);
    if whole > 0 {
        return whole;
    }
    dir.join(format!("{name}.part")).metadata().map(|m| m.len()).unwrap_or(0)
}

fn file_ready(dir: &Path, name: &str, size: u64) -> bool {
    dir.join(name).metadata().is_ok_and(|m| m.len() == size)
}

pub fn status() -> LocalModelStatus {
    status_in(model_dir())
}

/// 某个目录里的模型现在的样子
pub fn status_in(dir: &Path) -> LocalModelStatus {
    let bytes_done = FILES.iter().map(|(name, _, _)| bytes_on_disk(dir, name)).sum();
    LocalModelStatus {
        dir: dir.display().to_string(),
        installed: installed_in(dir),
        bytes_done,
        bytes_total: MODEL_BYTES,
        engine: sherpa_onnx::version().to_string(),
    }
}

pub fn installed() -> bool {
    installed_in(model_dir())
}

pub fn installed_in(dir: &Path) -> bool {
    FILES.iter().all(|(name, size, _)| file_ready(dir, name, *size))
}

/// 用户点了「停」：下到一半的留着，下次接着下
pub fn cancel_download() {
    CANCEL_DOWNLOAD.store(true, Ordering::SeqCst);
}

fn download_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(20)))
        // 不设总时长：239 MB 可能要下好几分钟。只管「多久没动算断」
        .timeout_per_read(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("读不了 {}：{e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

const STOPPED: &str = "你点了停。下好的部分留着，下次接着下。";

/// 下一个文件。下到一半的接着下；镜像一个不行换下一个。下完核对校验值，不对就删掉
fn fetch(
    dir: &Path,
    mirrors: &[&str],
    name: &str,
    size: u64,
    sha: &str,
    on_event: &dyn Fn(serde_json::Value),
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("建不出放模型的目录 {}：{e}", dir.display()))?;
    let final_path = dir.join(name);
    if file_ready(dir, name, size) {
        return Ok(());
    }
    let part = dir.join(format!("{name}.part"));
    let mut mirror_errors = Vec::new();
    for mirror in mirrors {
        if CANCEL_DOWNLOAD.load(Ordering::SeqCst) {
            return Err(STOPPED.into());
        }
        let url = format!("{mirror}/{MODEL_ID}/resolve/main/{name}");
        let have = part.metadata().map(|m| m.len()).unwrap_or(0).min(size);
        let mut request = download_agent().get(&url);
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let mut response = match request.call() {
            Ok(response) => response,
            Err(e) => {
                mirror_errors.push(format!("{mirror}：{e}"));
                continue;
            }
        };
        let status = response.status().as_u16();
        let (append, mut done) = match status {
            // 接着下
            206 => (true, have),
            // 服务器不理「接着下」，从头给
            200 => (false, 0),
            _ => {
                mirror_errors.push(format!("{mirror}：回了 {status}"));
                continue;
            }
        };
        let file = fs::File::options()
            .write(true)
            .create(true)
            .append(append)
            .truncate(!append)
            .open(&part)
            .map_err(|e| format!("写不了 {}：{e}", part.display()))?;
        let mut file = std::io::BufWriter::with_capacity(1 << 20, file);
        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0u8; 1 << 18];
        let mut since_report = 0u64;
        let mut failed = None;
        loop {
            if CANCEL_DOWNLOAD.load(Ordering::SeqCst) {
                return Err(STOPPED.into());
            }
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = file.write_all(&buffer[..n]) {
                        failed = Some(format!("写不了 {}：{e}", part.display()));
                        break;
                    }
                    done += n as u64;
                    since_report += n as u64;
                    if since_report >= 1 << 19 {
                        since_report = 0;
                        on_event(serde_json::json!({ "phase": "downloading", "done": done.min(size), "total": size, "file": name }));
                    }
                }
                Err(e) => {
                    failed = Some(format!("下载断了：{e}"));
                    break;
                }
            }
        }
        if let Err(e) = file.flush() {
            failed = Some(format!("写不进硬盘：{e}"));
        }
        if done >= size {
            break;
        }
        if let Some(message) = failed {
            mirror_errors.push(format!("{mirror}：{message}"));
        }
    }
    let have = part.metadata().map(|m| m.len()).unwrap_or(0);
    if have != size {
        let _ = fs::remove_file(&part);
        let why = if mirror_errors.is_empty() { "不知道为什么没下完".to_string() } else { mirror_errors.join("；") };
        return Err(format!("模型没下下来（{why}）。看看网络，稍后再点一次，会接着下。"));
    }
    on_event(serde_json::json!({ "phase": "verifying", "file": name }));
    let got = sha256_of(&part)?;
    if got != sha {
        let _ = fs::remove_file(&part);
        return Err(format!("{name} 下下来的内容和预期的不一样（校验值不对），已经删掉。请重新下载。"));
    }
    fs::rename(&part, &final_path).map_err(|e| format!("放不好 {}：{e}", final_path.display()))?;
    Ok(())
}

/// 下载模型。进度通过 `on_event` 报出去（`asr-model-progress` 事件）。同一时间只跑一个
pub fn download(on_event: &dyn Fn(serde_json::Value)) -> Result<LocalModelStatus, String> {
    download_from(model_dir(), &MIRRORS, on_event)
}

/// `download` 的里子：放到哪、从哪几个镜像下都当参数，测试里指向临时目录和本机的小服务器
pub fn download_from(
    dir: &Path,
    mirrors: &[&str],
    on_event: &dyn Fn(serde_json::Value),
) -> Result<LocalModelStatus, String> {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err("模型已经在下载了".into());
    }
    CANCEL_DOWNLOAD.store(false, Ordering::SeqCst);
    let outcome = (|| {
        for (name, size, sha) in FILES {
            fetch(dir, mirrors, name, size, sha, on_event)?;
        }
        on_event(serde_json::json!({ "phase": "finished" }));
        Ok(status_in(dir))
    })();
    DOWNLOADING.store(false, Ordering::SeqCst);
    outcome
}

// ---------------------------------------------------------------- 识别

/// 识别器加载一次，一直留着。加载要一两秒、占几百兆内存，不每次都来
static ENGINE: Mutex<Option<Arc<OfflineRecognizer>>> = Mutex::new(None);

fn load_engine() -> Result<Arc<OfflineRecognizer>, String> {
    if !installed() {
        return Err("本机转写的模型还没下载。到「设置」里「语音转写」那一行点「下载模型」。".into());
    }
    let mut slot = ENGINE.lock().map_err(|_| "识别器的状态锁住了，请重启程序".to_string())?;
    if let Some(engine) = slot.as_ref() {
        return Ok(Arc::clone(engine));
    }
    let dir = model_dir();
    let threads = std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(2).min(4).max(1);
    let config = OfflineRecognizerConfig {
        model_config: OfflineModelConfig {
            sense_voice: OfflineSenseVoiceModelConfig {
                model: Some(dir.join("model.int8.onnx").display().to_string()),
                // 不指定语言，模型自己认是中文还是英文
                language: None,
                // 加标点、把口语里的数字写成阿拉伯数字
                use_itn: true,
            },
            tokens: Some(dir.join("tokens.txt").display().to_string()),
            num_threads: threads,
            debug: false,
            provider: Some("cpu".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let Some(engine) = OfflineRecognizer::create(&config) else {
        return Err("模型加载失败。文件可能坏了：到设置里重新下载一次。".into());
    };
    let engine = Arc::new(engine);
    *slot = Some(Arc::clone(&engine));
    Ok(engine)
}

/// 模型有时候会带出来特殊记号，比如 <|zh|><|NEUTRAL|><|Speech|>，去掉
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for c in text.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// 本机转写出错。`Setup` 是没下载模型、加载不起来这种，后面的语音一样转不了；
/// `Clip` 是这一条音频自己的问题，别连累别的
#[derive(Debug, Clone, PartialEq)]
pub enum LocalError {
    Setup(String),
    Clip(String),
}

/// 一条微信语音 → 文字。回（文字，用时毫秒）。文字是空的说明没听出话来
pub fn transcribe(audio: &[u8]) -> Result<(String, i64), LocalError> {
    let engine = load_engine().map_err(LocalError::Setup)?;
    let pcm = silk::decode(audio, silk::ASR_SAMPLE_RATE).map_err(|e| LocalError::Clip(format!("这条语音解不开：{e}")))?;
    if pcm.samples.is_empty() {
        return Err(LocalError::Clip("这条语音解出来是空的，多半音频坏了".into()));
    }
    let started = Instant::now();
    let samples: Vec<f32> = pcm.samples.iter().map(|s| *s as f32 / 32768.0).collect();
    let stream = engine.create_stream();
    stream.accept_waveform(pcm.sample_rate, &samples);
    engine.decode(&stream);
    let result = stream.get_result().ok_or(LocalError::Setup("识别器没有给出结果".into()))?;
    Ok((clean(&result.text), started.elapsed().as_millis() as i64))
}

/// 试一下本机转写能不能跑：加载模型，报用了多久。模型没下载的话报错
pub fn probe() -> Result<String, String> {
    let started = Instant::now();
    load_engine()?;
    Ok(format!("模型加载好了，用了 {} 毫秒", started.elapsed().as_millis()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_tokens_are_stripped() {
        assert_eq!(clean("<|zh|><|NEUTRAL|><|Speech|><|woitn|>想要一台白色的卡罗拉"), "想要一台白色的卡罗拉");
        assert_eq!(clean("  你好，世界。 "), "你好，世界。");
        assert_eq!(clean(""), "");
    }

    #[test]
    fn status_counts_whole_and_partial_files() {
        let dir = crate::testutil::temp(format!("cheke_local_asr_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let empty = status_in(&dir);
        assert!(!empty.installed);
        assert_eq!((empty.bytes_done, empty.bytes_total), (0, MODEL_BYTES));

        fs::write(dir.join("tokens.txt.part"), vec![0u8; 1000]).unwrap();
        let partial = status_in(&dir);
        assert_eq!(partial.bytes_done, 1000, "下到一半的算进来");
        assert!(!partial.installed);

        fs::write(dir.join("tokens.txt"), vec![0u8; FILES[1].1 as usize]).unwrap();
        assert_eq!(bytes_on_disk(&dir, "tokens.txt"), FILES[1].1, "下完的按整个算，不再看 .part");
        assert!(!installed_in(&dir), "模型本体还没有");
        let _ = fs::remove_dir_all(&dir);
    }

    /// 编译缓存的根目录：测试程序在 `<根>\<debug 或 release>\deps\` 里，往上找到 debug / release 那一层
    fn target_root() -> Option<PathBuf> {
        let mut dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        loop {
            if matches!(dir.file_name().and_then(|n| n.to_str()), Some("debug" | "release")) {
                return dir.parent().map(Path::to_path_buf);
            }
            if !dir.pop() {
                return None;
            }
        }
    }

    /// sherpa-onnx 的构建脚本解出来的那几个 DLL 在哪。它的缓存可能在编译缓存的根上，
    /// 也可能在它自己的输出目录里（`<debug 或 release>\build\sherpa-onnx-sys\<一串编号>\out\`）
    fn pristine_lib_dirs(root: &Path) -> Vec<PathBuf> {
        let mut bases = vec![root.join("sherpa-onnx-prebuilt")];
        for profile in ["debug", "release"] {
            let Ok(builds) = fs::read_dir(root.join(profile).join("build")) else { continue };
            for entry in builds.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("sherpa-onnx-sys") {
                    continue;
                }
                if let Ok(runs) = fs::read_dir(entry.path()) {
                    for run in runs.flatten() {
                        bases.push(run.path().join("out").join("sherpa-onnx-prebuilt"));
                    }
                }
            }
        }
        bases
            .iter()
            .flat_map(|base| fs::read_dir(base).into_iter().flatten().flatten())
            .map(|stem| stem.path().join("lib"))
            .filter(|lib| lib.join("sherpa-onnx-c-api.dll").is_file())
            .collect()
    }

    /// 打包要带的 4 个 DLL 存在 `src-tauri\vendor\sherpa-onnx`（`tauri.conf.json` 的 resources），
    /// 必须和链接时用的（构建脚本解出来的那几个）是同一份。升了 Cargo.toml 里的 sherpa-onnx 版本、
    /// 忘了换 vendor 里的，装出去的程序会拿旧 DLL 配新的调用代码，这里就拦下来
    #[test]
    fn the_bundled_dlls_are_the_ones_linked() {
        let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor").join("sherpa-onnx");
        let mut bundled: Vec<String> =
            fs::read_dir(&vendor).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        bundled.retain(|n| n.ends_with(".dll"));
        bundled.sort();
        assert_eq!(
            bundled,
            ["onnxruntime.dll", "onnxruntime_providers_shared.dll", "sherpa-onnx-c-api.dll", "sherpa-onnx-cxx-api.dll"]
        );

        let mut sources = target_root().map(|root| pristine_lib_dirs(&root)).unwrap_or_default();
        sources.dedup();
        assert!(
            !sources.is_empty(),
            "没找到 sherpa-onnx 构建脚本解出来的 DLL，没法核对（程序 {:?}，编译缓存根 {:?}）",
            std::env::current_exe(),
            target_root()
        );
        for lib in &sources {
            for name in &bundled {
                assert_eq!(
                    sha256_of(&vendor.join(name)).unwrap(),
                    sha256_of(&lib.join(name)).unwrap(),
                    "{}：vendor 里的和 {} 里的不是同一份",
                    name,
                    lib.display()
                );
            }
        }
    }

    /// 一个只会说 HTTP 的最小服务器：按路径给文件，认识 Range，别的都不管。
    /// 回（地址，收到的请求行）
    fn tiny_server(files: &'static [(&'static str, &'static [u8])]) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(false).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buffer = [0u8; 4096];
                let n = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..n]).to_string();
                let mut lines = request.lines();
                let first = lines.next().unwrap_or("").to_string();
                let range = lines
                    .find(|l| l.to_ascii_lowercase().starts_with("range: bytes="))
                    .map(|l| l.split('=').nth(1).unwrap_or("").trim().trim_end_matches('-').parse::<usize>().unwrap_or(0));
                let path = first.split_whitespace().nth(1).unwrap_or("/");
                // 测试收尾时来一个 /stop，服务器才能退出，不然 join 一直等
                if path == "/stop" {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    break;
                }
                seen.push(format!("{first} | range={range:?}"));
                let body = files.iter().find(|(name, _)| path.ends_with(name)).map(|(_, bytes)| &bytes[range.unwrap_or(0)..]);
                let head = match body {
                    Some(body) => format!(
                        "HTTP/1.1 {}
Content-Length: {}
Connection: close

",
                        if range.is_some() { "206 Partial Content" } else { "200 OK" },
                        body.len()
                    ),
                    None => "HTTP/1.1 404 Not Found
Content-Length: 0
Connection: close

".to_string(),
                };
                let _ = stream.write_all(head.as_bytes());
                if let Some(body) = body {
                    let _ = stream.write_all(body);
                }
            }
            seen
        });
        (url, handle)
    }

    /// 让小服务器退出
    fn stop(url: &str) {
        use std::io::Write;
        let addr = url.trim_start_matches("http://");
        if let Ok(mut stream) = std::net::TcpStream::connect(addr) {
            let _ = stream.write_all(b"GET /stop HTTP/1.1\r\n\r\n");
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        format!("{:x}", hasher.finalize())
    }

    /// 测试里让小服务器一直拿着这段内容
    fn leak(bytes: Vec<u8>) -> &'static [u8] {
        Box::leak(bytes.into_boxed_slice())
    }

    #[test]
    fn a_half_downloaded_file_is_resumed_then_verified_and_a_bad_one_is_thrown_away() {
        let dir = crate::testutil::temp(format!("cheke_local_asr_dl_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 服务器上放的是「模型」和「词表」。词表的 SHA 用真的内容算，模型故意写错，看它认不认
        let model: Vec<u8> = (0..24u8).collect();
        let tokens: Vec<u8> = b"abc".to_vec();
        let files: &'static [(&'static str, &'static [u8])] =
            Box::leak(Box::new([("model.bin", leak(model.clone())), ("tokens.txt", leak(tokens.clone()))]));
        let (url, handle) = tiny_server(files);
        assert_eq!(FILES[0].0, "model.bin");
        assert_eq!(sha256(&model), FILES[0].2, "测试文件表里的校验值就是这段内容的");
        assert_eq!(sha256(&tokens), FILES[1].2);

        // 模型已经下到一半：接着下，不是从头
        fs::write(dir.join("model.bin.part"), &model[..10]).unwrap();
        let events = std::cell::RefCell::new(Vec::new());
        let status = download_from(&dir, &[&url], &|e| events.borrow_mut().push(e.clone())).unwrap();
        assert!(status.installed);
        assert_eq!(fs::read(dir.join("model.bin")).unwrap(), model, "下完的拼上原先的半个");
        assert!(!dir.join("model.bin.part").exists(), "下完的改成正名");
        assert_eq!(fs::read(dir.join("tokens.txt")).unwrap(), tokens);
        assert!(events.borrow().iter().any(|e| e["phase"] == "verifying"), "下完要核对");
        // 已经下好的不再下
        assert!(download_from(&dir, &[&url], &|_| {}).unwrap().installed);
        stop(&url);
        let requests = handle.join().unwrap();
        assert!(requests[0].contains("range=Some(10)"), "第一个请求该是「从第 10 个字节起」：{}", requests[0]);
        assert_eq!(requests.len(), 2, "都下好了就不再请求：{requests:?}");

        // 校验值不对的半个文件：下完了发现内容不对，删掉、报错
        let files_bad: &'static [(&'static str, &'static [u8])] =
            Box::leak(Box::new([("model.bin", leak(model.clone())), ("tokens.txt", leak(vec![9u8, 9, 9]))]));
        let (url_bad, handle_bad) = tiny_server(files_bad);
        fs::remove_file(dir.join("tokens.txt")).unwrap();
        fs::write(dir.join("tokens.txt.part"), vec![9, 9, 9]).unwrap();
        let err = fetch(&dir, &[&url_bad], "tokens.txt", 3, FILES[1].2, &|_| {}).unwrap_err();
        assert!(err.contains("校验值"), "{err}");
        assert!(!dir.join("tokens.txt.part").exists(), "错的要删掉，不能留着下次接着下");

        stop(&url_bad);
        let _ = handle_bad.join();

        // 第一个镜像连不上，换第二个
        assert!(!dir.join("tokens.txt").exists());
        let (url_again, handle_again) = tiny_server(files);
        fetch(&dir, &["http://127.0.0.1:9", &url_again], "tokens.txt", 3, FILES[1].2, &|_| {}).unwrap();
        assert!(file_ready(&dir, "tokens.txt", 3));

        // 用户点了停：马上回，不删下好的
        CANCEL_DOWNLOAD.store(true, Ordering::SeqCst);
        fs::remove_file(dir.join("tokens.txt")).unwrap();
        let err = fetch(&dir, &[&url_again], "tokens.txt", 3, FILES[1].2, &|_| {}).unwrap_err();
        assert!(err.contains("停"), "{err}");
        CANCEL_DOWNLOAD.store(false, Ordering::SeqCst);
        assert!(!dir.join("tokens.txt").exists(), "点了停就没下");
        stop(&url_again);
        let _ = handle_again.join();
        let _ = fs::remove_dir_all(&dir);
    }

    /// 真的下过模型才跑：`CHEKE_LOCAL_ASR_MODEL_DIR` 指着放了模型的目录，
    /// `CHEKE_LOCAL_ASR_WAV` 指着一段 16 位 PCM 的 WAV
    #[test]
    #[ignore]
    fn a_clip_on_disk_is_transcribed() {
        let (Ok(dir), Ok(wav)) = (std::env::var("CHEKE_LOCAL_ASR_MODEL_DIR"), std::env::var("CHEKE_LOCAL_ASR_WAV")) else {
            return;
        };
        let _ = MODEL_DIR.set(PathBuf::from(dir));
        assert!(installed(), "模型还没下到 {}", model_dir().display());
        let bytes = fs::read(&wav).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").expect("不是 WAV") + 8;
        let samples: Vec<i16> = bytes[data..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as i32;
        let engine = load_engine().unwrap();
        let stream = engine.create_stream();
        let floats: Vec<f32> = samples.iter().map(|s| *s as f32 / 32768.0).collect();
        stream.accept_waveform(rate, &floats);
        engine.decode(&stream);
        let text = stream.get_result().map(|r| r.text).unwrap_or_default();
        eprintln!("认出来的：{text}");
        assert!(text.chars().filter(|c| c.is_ascii_digit() || !c.is_ascii()).count() > 5, "{text}");
    }
}

