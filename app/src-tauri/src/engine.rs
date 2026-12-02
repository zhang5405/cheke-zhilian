//! 微信导入引擎的调用封装。
//!
//! 引擎只靠输出目录里的文件和退出码通信，协议见项目根目录的《交接文档.md》第四节。
//! 这里守着其中三条：以结果文件为准而不是只看退出码；带超时，超时就结束整棵进程树；
//! 明文输出读完就删。
//!
//! 引擎有两种跑法，协议完全一样：
//! - 打包好的「微信记录导出.exe」。发布时改名叫 `cheke-engine.exe`，装在主程序旁边。
//! - 用系统 Python 直接跑 `engine_cli.py`。只在开发时用：设了环境变量 `CHEKE_PYTHON`
//!   （指向 python.exe）就走这条路。开发机上的安全软件会扣住打包后的 exe，这条路不受
//!   影响，启动也快得多。

use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

const EXE_NAME: &str = "微信记录导出.exe";
/// 打包时引擎改叫这个名字，装在主程序旁边（`tauri.conf.json` 的 `externalBin`）。
/// 用英文名：装进安装包的文件名、路径都躲开中文，少一处出怪事的地方
const BUNDLED_NAME: &str = "cheke-engine.exe";
/// 本机密钥可复用时几秒就完；留 15 分钟是给首次取密钥和很大的库
const ENGINE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// stderr 只留这么多，够看出错原因就行
const STDERR_KEEP: usize = 8 * 1024;

/// 同一时间只允许一个引擎在跑：它和图形界面共用同一份快照
static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize)]
pub struct EngineError {
    /// 引擎给的 `E_` 开头的码，或者这里自己定的（ENGINE_NOT_FOUND、TIMEOUT 等）
    pub code: String,
    /// 给使用者看的说明，带排查办法
    pub message: String,
}

fn err(code: &str, message: impl Into<String>) -> EngineError {
    EngineError { code: code.to_string(), message: message.into() }
}

pub fn try_acquire() -> bool {
    !BUSY.swap(true, Ordering::SeqCst)
}

pub fn is_busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

pub fn release() {
    BUSY.store(false, Ordering::SeqCst);
}

#[derive(Clone, Debug)]
pub enum Engine {
    /// 打包好的引擎
    Exe(PathBuf),
    /// 开发时：系统 Python + 引擎脚本
    Script { python: PathBuf, script: PathBuf },
}

impl Engine {
    /// 开发用的 Python 优先，然后才是打包好的 exe。
    pub fn locate() -> Option<Engine> {
        if let Some(python) = std::env::var_os("CHEKE_PYTHON") {
            let script = dev_tree().join("engine_cli.py");
            let python = PathBuf::from(python);
            if python.is_file() && script.is_file() {
                return Some(Engine::Script { python, script });
            }
        }
        exe_path().map(Engine::Exe)
    }

    /// 用的哪个引擎，一句话，给设置页和报错看
    pub fn describe(&self) -> String {
        match self {
            Engine::Exe(p) => p.to_string_lossy().into_owned(),
            Engine::Script { python, script } => {
                format!("开发模式：{} 直接跑 {}", python.display(), script.display())
            }
        }
    }

    fn command(&self) -> Command {
        match self {
            Engine::Exe(exe) => Command::new(exe),
            // -u：进度要及时出现在 stdout 上，不能攒在缓冲区里
            Engine::Script { python, script } => {
                let mut cmd = Command::new(python);
                cmd.arg("-u").arg(script);
                cmd
            }
        }
    }
}

/// 开发时引擎的源码目录：`微信记录导出工具\`，和本程序在同一个项目根下
fn dev_tree() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../微信记录导出工具")
}

/// 打包好的引擎在哪：先看环境变量，再看程序旁边的（打包后放的位置），最后看开发时的位置。
/// 开发时程序旁边也有一份：编译的时候 Tauri 把 `src-tauri\binaries\` 里的随行程序拷到了输出目录
pub fn exe_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("CHEKE_ENGINE") {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(BUNDLED_NAME));
        }
    }
    candidates.push(dev_tree().join("dist").join(EXE_NAME));
    candidates.into_iter().find(|p| p.is_file())
}

/// 没找到引擎时给人看的位置：打包后应该在程序旁边的那个。
/// 开发时（程序在输出目录里，旁边没有随行程序）指到引擎工具自己的 `dist\` 去
pub fn expected_path() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join(BUNDLED_NAME)));
    match beside {
        // 调试构建的程序在 `<输出>\debug\` 里：开发时引擎在源码树里，不在程序旁边
        Some(p) if !p.to_string_lossy().replace('\\', "/").contains("/debug/") => p,
        _ => dev_tree().join("dist").join(EXE_NAME),
    }
}

/// 测试桩：调试构建和测试构建里设了这些环境变量，就不跑引擎，直接用现成的文件。
/// 只在 `npm run tauri dev`、测试和验证包里有用，给用户打的安装包里没有这段（见 build.rs 的 `test_hooks_cfg`）。
#[cfg(cheke_test_hooks)]
fn fixture(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.exists())
}

/// 扫描：取密钥、解密、建索引，回来的是联系人清单。
///
/// 每条进度事件都会交给 `on_event`。不管成败，输出目录最后都会删掉，因为里面的
/// 联系人清单是明文。
pub fn scan(app: &AppHandle, out_dir: &Path) -> Result<serde_json::Value, EngineError> {
    let emitter = app.clone();
    scan_with(out_dir, &mut |event| {
        let _ = emitter.emit("engine-progress", event);
    })
}

pub fn scan_with(
    out_dir: &Path,
    on_event: &mut dyn FnMut(serde_json::Value),
) -> Result<serde_json::Value, EngineError> {
    clear_dir(out_dir)?;

    #[cfg(cheke_test_hooks)]
    if let Some(path) = fixture("CHEKE_TEST_SCAN_FIXTURE") {
        // 装出几个进度事件，好看到进度卡的样子
        for (stage, percent) in [("starting", 0), ("decrypt", 10), ("decrypt", 60), ("indexing", 90)] {
            on_event(serde_json::json!({ "event": "progress", "stage": stage, "percent": percent, "current": "", "eta_sec": null }));
            std::thread::sleep(Duration::from_millis(150));
        }
        let result =
            read_json(&path).ok_or_else(|| err("BAD_FIXTURE", "测试素材读不出来，看 CHEKE_TEST_SCAN_FIXTURE 指的文件。"));
        let _ = fs::remove_dir_all(out_dir);
        return result;
    }

    let engine = locate_engine()?;
    let outcome = run_engine(|| scan_command(&engine, out_dir), on_event)?;
    let result = read_scan_result(out_dir, &outcome);
    // 联系人清单、日志都是明文，读完就删
    let _ = fs::remove_dir_all(out_dir);
    result
}

/// 按联系人导出聊天记录，回来的是引擎的 `export-result.json`。
///
/// 导出的文件留在 `out_dir` 里，由调用方（入库流程）一边写库一边删。
/// `resume_file` 是 `{联系人ID: 续传点}` 的 JSON，命中的联系人也只导续传点之后的消息。
/// 每条进度事件都会交给 `on_event`，里面的百分比是这一批联系人里的。
/// `last` 是每个人只要最新几条，预览用。
pub fn export_with(
    out_dir: &Path,
    ids: &[String],
    resume_file: Option<&Path>,
    last: Option<u32>,
    on_event: &mut dyn FnMut(serde_json::Value),
) -> Result<serde_json::Value, EngineError> {
    fs::create_dir_all(out_dir).map_err(|e| err("OUT_DIR", format!("建不了输出目录：{e}")))?;
    let engine = locate_engine()?;
    let outcome =
        run_engine(|| export_command(&engine, out_dir, ids, resume_file, last), on_event)?;
    read_export_result(out_dir, &outcome)
}

fn locate_engine() -> Result<Engine, EngineError> {
    Engine::locate()
        .ok_or_else(|| err("ENGINE_NOT_FOUND", format!("找不到导入引擎 {EXE_NAME}。它应该和本程序放在一起。")))
}

fn clear_dir(out_dir: &Path) -> Result<(), EngineError> {
    let _ = fs::remove_dir_all(out_dir);
    fs::create_dir_all(out_dir).map_err(|e| err("OUT_DIR", format!("建不了输出目录：{e}")))
}

fn scan_command(engine: &Engine, out_dir: &Path) -> Command {
    let mut cmd = engine.command();
    cmd.arg("--scan").arg("--out").arg(out_dir);
    cmd
}

fn export_command(
    engine: &Engine,
    out_dir: &Path,
    ids: &[String],
    resume_file: Option<&Path>,
    last: Option<u32>,
) -> Command {
    let mut cmd = engine.command();
    cmd.arg("--export").arg("--out").arg(out_dir).arg("--contact-ids").arg(ids.join(","));
    if let Some(file) = resume_file {
        cmd.arg("--resume-file").arg(file);
    }
    if let Some(n) = last {
        cmd.arg("--last").arg(n.to_string());
    }
    cmd
}

/// 引擎跑完一次后的状态。这时输出目录还在，由调用方读结果。
struct Outcome {
    status: Option<ExitStatus>,
    stderr: String,
}

/// 跑一次引擎，等它结束。不负责建目录、读结果、删目录。
fn run_engine(
    make_command: impl FnOnce() -> Command,
    on_event: &mut dyn FnMut(serde_json::Value),
) -> Result<Outcome, EngineError> {
    let mut cmd = make_command();
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| err("ENGINE_START_FAILED", format!("引擎启动失败：{e}")))?;
    let pid = child.id();

    // 进度是 stdout 上的 JSON 行。读行的线程只管把行收进队列，
    // 回调在下面轮询的循环里调，这样回调不用非得是 'static 的
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let lines: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let queue = std::sync::Arc::clone(&lines);
    let reader = std::thread::spawn(move || {
        if let Some(stream) = stdout {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                queue.lock().unwrap_or_else(|e| e.into_inner()).push(line);
            }
        }
    });
    let errors = std::thread::spawn(move || read_stderr(stderr));

    let deliver = |on_event: &mut dyn FnMut(serde_json::Value)| {
        let got = std::mem::take(&mut *lines.lock().unwrap_or_else(|e| e.into_inner()));
        for line in got {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                if v.get("event").and_then(|e| e.as_str()) == Some("progress") {
                    on_event(v);
                }
            }
        }
    };

    let deadline = Instant::now() + ENGINE_TIMEOUT;
    let status = loop {
        deliver(on_event);
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_tree(pid);
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(e) => {
                kill_tree(pid);
                return Err(err("ENGINE_WAIT_FAILED", format!("等待引擎出错：{e}")));
            }
        }
    };
    // 引擎退出了，把它最后吐出来的几行进度也交出去
    let _ = reader.join();
    deliver(on_event);
    Ok(Outcome { status, stderr: errors.join().unwrap_or_default() })
}

/// 以结果文件为准：退出码是 0 不代表成功，被外部程序强行结束时退出码也会是 0。
fn read_scan_result(out_dir: &Path, outcome: &Outcome) -> Result<serde_json::Value, EngineError> {
    let stage = read_json(&out_dir.join("progress.json"))
        .and_then(|p| p.get("stage")?.as_str().map(str::to_string))
        .unwrap_or_default();
    if outcome.status.as_ref().is_some_and(|s| s.success()) && stage == "done" {
        let value = read_json(&out_dir.join("contacts.json"));
        if let Some(v) = value.filter(|v| v.get("contacts").is_some()) {
            return Ok(v);
        }
    }
    Err(failure(out_dir, outcome, if stage == "done" { "BAD_RESULT" } else { "" }))
}

fn read_export_result(out_dir: &Path, outcome: &Outcome) -> Result<serde_json::Value, EngineError> {
    // 退出码 3 是「有人没导出来」，结果文件里写得清清楚楚，照常交给调用方
    let acceptable = matches!(outcome.status.as_ref().and_then(|s| s.code()), Some(0 | 3));
    if acceptable {
        let value = read_json(&out_dir.join("export-result.json"));
        if let Some(v) = value.filter(|v| v.get("per_contact").is_some()) {
            return Ok(v);
        }
    }
    Err(failure(out_dir, outcome, "BAD_RESULT"))
}

/// 没拿到结果：把引擎留下的线索拼成一条能照着排查的说明
fn failure(out_dir: &Path, outcome: &Outcome, fallback_code: &str) -> EngineError {
    let progress = read_json(&out_dir.join("progress.json"));
    let code = progress
        .as_ref()
        .and_then(|p| p.get("error_code"))
        .and_then(|c| c.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| match outcome.status.as_ref().and_then(|s| s.code()) {
            Some(2) => "E_USAGE".to_string(),
            Some(0) if fallback_code.is_empty() => "KILLED".to_string(),
            Some(0) => fallback_code.to_string(),
            Some(c) => format!("EXIT_{c}"),
            None => "TIMEOUT".to_string(),
        });
    let raw = progress
        .as_ref()
        .and_then(|p| p.get("message"))
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let message = match code.as_str() {
        "TIMEOUT" => "引擎跑了 15 分钟还没结束，已经把它停了。请重新扫描。".to_string(),
        "KILLED" => {
            "导入引擎被别的程序强行结束了，多数是安全软件拦截。请把本程序和 \
             微信记录导出.exe 加进安全软件的信任列表，再重新扫描。"
                .to_string()
        }
        "E_USAGE" => "导入引擎不认识传给它的参数，多半是程序版本不配套。请更新程序。".to_string(),
        "BAD_RESULT" => "引擎说成功了，但结果文件读不出来。请重新扫描。".to_string(),
        _ => {
            let hint = hint(&code);
            match (raw.is_empty(), hint.is_empty()) {
                (true, true) => "引擎没有说明失败原因。".to_string(),
                (true, false) => hint.to_string(),
                (false, true) => raw.clone(),
                (false, false) => format!("{raw}。{hint}"),
            }
        }
    };

    // 排查用的线索放在后面：引擎日志的末尾、stderr 的开头
    let mut clues = String::new();
    let log_tail = tail_of(&out_dir.join("engine.log"), 6);
    if !log_tail.is_empty() {
        clues.push_str(&format!("\n\n引擎日志末尾：\n{log_tail}"));
    }
    let stderr = outcome.stderr.trim();
    if !stderr.is_empty() {
        clues.push_str(&format!("\n\n引擎的错误输出：\n{}", &stderr[..stderr.len().min(600)]));
    }
    EngineError { code, message: format!("{message}{clues}") }
}

/// 引擎错误码 → 给销售看的排查办法（规划 3.2 节的错误码表）
fn hint(code: &str) -> &'static str {
    match code {
        "E_KEY_NOT_FOUND" => {
            "没取到密钥。按顺序排查：微信已经登录并且在运行 → 右键「以管理员身份运行」本程序 → \
             安全软件没有拦截 → 微信是 4.x 版本"
        }
        "E_WECHAT_NOT_RUNNING" => "微信没在运行。请登录微信后重试。",
        "E_VERSION_UNSUPPORTED" => "需要微信 4.x（Windows 10/11），请先升级微信。",
        "E_NO_ACCOUNT_DIR" => {
            "没检测到微信数据目录（xwechat_files）。请确认这台电脑上的微信登录过至少一次。"
        }
        "E_NO_SNAPSHOT" => "还没扫描过。请先扫描，再导入。",
        _ => "",
    }
}

fn read_stderr(mut stream: Option<impl Read>) -> String {
    let mut text = String::new();
    let Some(stream) = stream.as_mut() else { return text };
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) if text.len() < STDERR_KEEP => text.push_str(&String::from_utf8_lossy(&buf[..n])),
            Ok(_) => break,
        }
    }
    text
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok())
}

fn tail_of(path: &Path, lines: usize) -> String {
    let Ok(text) = fs::read_to_string(path) else { return String::new() };
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// 引擎是窗口程序，别让它弹出黑色控制台
#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

/// 打包后的引擎是「引导进程 + 干活的子进程」，只杀前者会留下后者
#[cfg(windows)]
fn kill_tree(pid: u32) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
    no_window(&mut cmd);
    let _ = cmd.status();
}

#[cfg(not(windows))]
fn kill_tree(pid: u32) {
    let _ = pid;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn finds_packed_engine_in_dev_layout() {
        assert!(exe_path().is_some(), "开发时引擎应该在 微信记录导出工具\\dist 下");
    }

    #[test]
    fn hints_cover_the_documented_codes() {
        for code in ["E_KEY_NOT_FOUND", "E_WECHAT_NOT_RUNNING", "E_VERSION_UNSUPPORTED", "E_NO_ACCOUNT_DIR"] {
            assert!(!hint(code).is_empty(), "{code} 应该有排查办法");
        }
    }

    #[test]
    fn scan_fixture_short_circuits_the_engine() {
        let fixture = crate::testutil::temp(format!("cheke_scan_fixture_{}.json", std::process::id()));
        fs::write(&fixture, r#"{"contacts": [{"contact_id": "x"}], "total_contacts": 1}"#).unwrap();
        let out = crate::testutil::temp(format!("cheke_scan_fixture_out_{}", std::process::id()));
        let old = std::env::var_os("CHEKE_TEST_SCAN_FIXTURE");
        // 测试进程里没有别的线程读这个变量
        unsafe { std::env::set_var("CHEKE_TEST_SCAN_FIXTURE", &fixture) };
        let mut events = 0;
        let result = scan_with(&out, &mut |_| events += 1);
        match old {
            Some(v) => unsafe { std::env::set_var("CHEKE_TEST_SCAN_FIXTURE", v) },
            None => unsafe { std::env::remove_var("CHEKE_TEST_SCAN_FIXTURE") },
        }
        let _ = fs::remove_file(&fixture);
        let value = result.expect("用了测试素材应该成功");
        assert_eq!(value["total_contacts"], 1);
        assert!(events >= 4, "应该收到几个进度事件");
        assert!(!out.exists(), "输出目录应该被删掉");
    }

    #[test]
    fn missing_result_reports_killed_with_zero_exit_code() {
        // 退出码 0 但没有结果文件：这就是被安全软件扣住时的样子
        let dir = crate::testutil::temp(format!("cheke_scan_killed_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let status = Command::new("cmd").args(["/C", "exit", "0"]).status().unwrap();
        let outcome = Outcome { status: Some(status), stderr: String::new() };
        let e = read_scan_result(&dir, &outcome).unwrap_err();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(e.code, "KILLED");
        assert!(e.message.contains("安全软件"), "应该提示去查安全软件");
    }

    /// 对着真实微信数据扫一遍。会刷新本机快照，所以默认不跑；
    /// 要跑用 `cargo test --lib scan_real -- --ignored`。
    #[test]
    #[ignore]
    fn scan_real_engine() {
        let dir = crate::testutil::temp(format!("cheke_engine_test_{}", std::process::id()));
        let events = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&events);
        let result = scan_with(&dir, &mut move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let value = result.expect("扫描应该成功");
        let contacts = value["contacts"].as_array().expect("应该有 contacts");
        assert!(!contacts.is_empty(), "联系人清单不该是空的");
        assert_eq!(value["total_contacts"].as_u64(), Some(contacts.len() as u64));
        assert!(events.load(Ordering::SeqCst) > 0, "应该收到进度事件");
        assert!(!dir.exists(), "明文输出读完应该删掉");
    }
}
