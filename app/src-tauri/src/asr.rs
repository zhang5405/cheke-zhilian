//! 语音转写：把库里的微信语音解成 WAV，送去转写成字，写回那条消息。
//!
//! 微信存的是 SILK（`silk.rs` 解码），转写走「语音转写」那一路由（`ai::transcribe`）。
//! 转写模型一次能听多长各家不一样（智谱 GLM-ASR 是 30 秒），长的语音切成几段分别转，再拼起来。
//! 转好的文字写进消息正文（`is_voice_transcript = 1`），聊天记录里显示出来，标签抽取时当客户说过的话用。

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    ai::{self, CallError},
    db::Db,
    models::{Endpoint, UsageRecord},
    silk,
};

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn try_start() -> bool {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return false;
    }
    CANCEL.store(false, Ordering::SeqCst);
    true
}

pub fn finish() {
    RUNNING.store(false, Ordering::SeqCst);
}

pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

/// 一段最多送多少秒。智谱的 GLM-ASR 限 30 秒，留点余量
const MAX_CHUNK_SEC: f64 = 25.0;

/// 一条等着转写的语音
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingVoice {
    pub message_id: i64,
    pub customer_id: i64,
    pub customer_name: String,
    /// 多少秒
    pub duration_sec: Option<f64>,
    /// 谁说的：me、them
    pub sender: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrFailed {
    pub message_id: i64,
    pub customer_name: String,
    pub message: String,
}

/// 一次转写的结果
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrSummary {
    pub done: usize,
    pub failed: Vec<AsrFailed>,
    pub seconds: u64,
    pub model: String,
    pub provider: String,
    pub cancelled: bool,
    /// 配置出了问题，后面的没再转
    pub stopped_early: Option<String>,
    /// 转过语音的客户里，之前分析过标签的那些：语音里说的话标签还没看到，建议重新分析
    pub analyzed_customers: Vec<i64>,
}

pub type OnEvent<'c> = &'c dyn Fn(Value);

/// 转写的活儿：一段 SILK 音频 → （文字，用时毫秒）。真是 `transcribe_one`，测试里换成假的
pub type Transcriber<'a> = &'a mut dyn FnMut(&[u8], &mut dyn FnMut(&str, u64)) -> Result<(String, i64), CallError>;

/// 等着转写的语音。给了 `customer_id` 只看这个客户的
pub fn pending(db: &Db, customer_id: Option<i64>) -> Result<Vec<PendingVoice>, String> {
    let mut stmt = db
        .con
        .prepare(
            "SELECT m.id, m.customer_id, c.name, m.voice_duration_sec, m.sender
               FROM messages m
               JOIN customers c ON c.id = m.customer_id
               JOIN message_media g ON g.message_id = m.id AND g.kind = 'voice'
              WHERE m.media_type = 'voice' AND m.is_voice_transcript = 0
                AND (?1 IS NULL OR m.customer_id = ?1)
              ORDER BY m.sent_at, m.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([customer_id], |r| {
            Ok(PendingVoice {
                message_id: r.get(0)?,
                customer_id: r.get(1)?,
                customer_name: r.get(2)?,
                duration_sec: r.get(3)?,
                sender: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}

/// 把一段 PCM 按最多 `MAX_CHUNK_SEC` 切成几段 WAV
fn chunks(pcm: &silk::Pcm) -> Vec<Vec<u8>> {
    let per_chunk = (MAX_CHUNK_SEC * pcm.sample_rate as f64) as usize;
    pcm.samples
        .chunks(per_chunk)
        .map(|part| silk::wav(&silk::Pcm { sample_rate: pcm.sample_rate, samples: part.to_vec() }))
        .collect()
}

/// 一条语音 → 文字：解码、切段、逐段转写、拼起来
fn transcribe_one(endpoint: &Endpoint, audio: &[u8], on_retry: &mut dyn FnMut(&str, u64)) -> Result<(String, i64), CallError> {
    // 音频坏了是这一条的事，别连累别的：报成 Transient，`run_with` 就会跳过它接着转
    let pcm = silk::decode(audio, silk::ASR_SAMPLE_RATE).map_err(CallError::Transient)?;
    if pcm.samples.is_empty() {
        return Err(CallError::Transient("这条语音解出来是空的，多半音频坏了".into()));
    }
    let mut text = String::new();
    let mut latency = 0;
    for (index, wav) in chunks(&pcm).into_iter().enumerate() {
        let outcome = ai::transcribe(endpoint, &wav, on_retry)?;
        latency += outcome.latency_ms;
        if index > 0 && !text.is_empty() && !outcome.text.starts_with(['，', '。', '！', '？', '、', ',', '.', '!', '?']) {
            text.push('，');
        }
        text.push_str(&outcome.text);
    }
    Ok((text.trim().to_string(), latency))
}

/// 没听出话来的语音，正文里写这句，好知道是转过的
pub const UNHEARD: &str = "（这段语音没听出话来，可能是静音或者太轻）";

/// 本机转写那条路在汇总和用量里叫什么
pub fn local_endpoint() -> Endpoint {
    Endpoint {
        provider_name: "本机".into(),
        provider_id: None,
        base_url: String::new(),
        api_key: None,
        extra_json: Default::default(),
        price_in: None,
        price_out: None,
        routing: crate::models::Routing {
            task: "asr".into(),
            provider_id: None,
            model_name: crate::local_asr::MODEL_LABEL.to_string(),
            temperature: 0.0,
            max_tokens: 0,
            timeout_sec: 0,
            retries: 0,
            engine: "local".into(),
        },
    }
}

/// 一条语音 → 文字，在本机跑模型，不出这台电脑
fn transcribe_one_local(audio: &[u8], _on_retry: &mut dyn FnMut(&str, u64)) -> Result<(String, i64), CallError> {
    match crate::local_asr::transcribe(audio) {
        Ok((text, ms)) => Ok((if text.is_empty() { UNHEARD.into() } else { text }, ms)),
        Err(crate::local_asr::LocalError::Setup(message)) => Err(CallError::Fatal(message)),
        Err(crate::local_asr::LocalError::Clip(message)) => Err(CallError::Transient(message)),
    }
}

/// 转写一批语音。`endpoint` 是「语音转写」那一路由：走接口就真去调模型；
/// 路由设的是本机（engine 是 local）就不调接口，在本机跑模型。
/// `ids` 是消息的 id；进度通过 `on_event` 报出去（`asr-progress` 事件）
pub fn run(db: &mut Db, endpoint: &Endpoint, ids: &[i64], on_event: OnEvent) -> Result<AsrSummary, CallError> {
    if endpoint.routing.engine == "local" {
        let local = local_endpoint();
        let mut real = |audio: &[u8], on_retry: &mut dyn FnMut(&str, u64)| transcribe_one_local(audio, on_retry);
        return run_with(db, &local, ids, &mut real, on_event);
    }
    let mut real = |audio: &[u8], on_retry: &mut dyn FnMut(&str, u64)| transcribe_one(endpoint, audio, on_retry);
    run_with(db, endpoint, ids, &mut real, on_event)
}

/// `run` 的里子，转写那一拿出来当参数，好测
pub fn run_with(
    db: &mut Db,
    endpoint: &Endpoint,
    ids: &[i64],
    transcribe: Transcriber,
    on_event: OnEvent,
) -> Result<AsrSummary, CallError> {
    let started = Instant::now();
    let mut summary = AsrSummary {
        model: endpoint.routing.model_name.clone(),
        provider: endpoint.provider_name.clone(),
        ..Default::default()
    };
    let total = ids.len();
    let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let mut touched: Vec<i64> = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        if CANCEL.load(Ordering::SeqCst) {
            summary.cancelled = true;
            break;
        }
        let row: Option<(Vec<u8>, i64, String)> = db
            .con
            .query_row(
                "SELECT g.data, m.customer_id, c.name
                   FROM messages m
                   JOIN message_media g ON g.message_id = m.id AND g.kind = 'voice'
                   JOIN customers c ON c.id = m.customer_id
                  WHERE m.id = ?1 AND m.is_voice_transcript = 0",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| CallError::Fatal(e.to_string()))?;
        // 已经转过了，或者本机没有音频：跳过
        let Some((audio, customer_id, name)) = row else { continue };
        on_event(json!({ "phase": "working", "done": index, "total": total, "name": name, "id": id }));
        let outcome = transcribe(&audio, &mut |what, wait| {
            on_event(json!({ "phase": "retry", "message": what, "waitSec": wait, "done": index, "total": total }));
        });
        match outcome {
            Ok((text, latency_ms)) => {
                db.con
                    .execute(
                        "UPDATE messages SET content = ?2, is_voice_transcript = 1 WHERE id = ?1",
                        rusqlite::params![id, text],
                    )
                    .map_err(|e| CallError::Fatal(format!("写进数据库出错：{e}")))?;
                let _ = db.log_usage(
                    &UsageRecord {
                        task: "asr".into(),
                        provider_id: endpoint.provider_id,
                        model_name: endpoint.routing.model_name.clone(),
                        prompt_tokens: 0,
                        completion_tokens: text.chars().count() as i64,
                        latency_ms,
                        ok: true,
                    },
                    endpoint,
                    &now,
                );
                if !touched.contains(&customer_id) {
                    touched.push(customer_id);
                }
                summary.done += 1;
            }
            // Transient 是重试过了还不行，或者这条音频本身坏了：记下来，接着转下一条
            Err(CallError::Transient(message)) => {
                summary.failed.push(AsrFailed { message_id: *id, customer_name: name, message });
            }
            Err(CallError::Fatal(message)) => {
                // 配置不对之类的：后面的一样会失败，停下
                summary.stopped_early = Some(message.clone());
                summary.failed.push(AsrFailed { message_id: *id, customer_name: name, message });
                break;
            }
        }
    }
    if !touched.is_empty() {
        let placeholders = vec!["?"; touched.len()].join(",");
        let sql = format!("SELECT id FROM customers WHERE profile_extracted_at IS NOT NULL AND id IN ({placeholders}) ORDER BY id");
        if let Ok(mut stmt) = db.con.prepare(&sql) {
            if let Ok(ids) = stmt.query_map(rusqlite::params_from_iter(touched.iter()), |r| r.get::<_, i64>(0)) {
                summary.analyzed_customers = ids.flatten().collect();
            }
        }
    }
    summary.seconds = started.elapsed().as_secs();
    on_event(json!({ "phase": "finished", "done": summary.done, "total": total, "customers": touched }));
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{CustomerRow, NewMessage};

    fn open(name: &str) -> Db {
        let path = crate::testutil::temp(format!("cheke_asr_test_{name}.db"));
        let _ = std::fs::remove_file(&path);
        Db::open(&path, &[13; 32]).unwrap()
    }

    /// 一条 `seconds` 秒的语音（自己编的），放进库里，回（客户 id，消息 id）
    fn voice_message(db: &mut Db, name: &str, seconds: f64) -> (i64, i64) {
        let now = "2026-11-30T10:00:00+08:00";
        let samples: Vec<i16> = (0..(seconds * 24_000.0) as usize)
            .map(|i| if i % 109 < 54 { 6_000 } else { 0 })
            .collect();
        let audio = silk::encode(&samples, 24_000);
        let (customer, _) = db
            .import_contact(
                &format!("wxid_{name}"),
                &CustomerRow { name: name.into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(1), sender: "them".into(), sender_name: String::new(), sent_at: now.into(),
                    msg_type: "voice".into(), content: format!("[语音 {seconds:.1}秒]"), content_hash: format!("h_{name}"),
                    media_type: "voice".into(), voice: Some((seconds, String::new())),
                    media: Some(("voice", "silk_v3", audio[1..].to_vec())),
                }],
                Some(&format!("rowid:{name}")),
                now,
            )
            .unwrap();
        let message: i64 =
            db.con.query_row("SELECT id FROM messages WHERE customer_id = ?1", [customer], |r| r.get(0)).unwrap();
        (customer, message)
    }

    fn endpoint() -> Endpoint {
        Endpoint {
            provider_name: "假".into(),
            provider_id: None,
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key: None,
            extra_json: Default::default(),
            price_in: None,
            price_out: None,
            routing: crate::models::Routing {
                task: "asr".into(), provider_id: None, model_name: "fake-asr".into(), temperature: 0.0,
                max_tokens: 0, timeout_sec: 10, retries: 0, engine: String::new(),
            },
        }
    }

    #[test]
    fn a_local_endpoint_means_no_api_call() {
        let mut db = open("local");
        let (_zhang, m1) = voice_message(&mut db, "张师傅", 0.3);
        let local = local_endpoint();
        assert_eq!(local.routing.engine, "local");
        // 模型没下载：第一条就停，报的是「还没下载」
        let events = std::cell::RefCell::new(Vec::new());
        let summary = run(&mut db, &local, &[m1], &|e: Value| events.borrow_mut().push(e.clone())).unwrap();
        assert_eq!(summary.done, 0, "这台机器的测试里没放模型");
        let stopped = summary.stopped_early.clone().expect("该停下");
        assert!(stopped.contains("还没下载") || stopped.contains("加载"), "{stopped}");
        assert_eq!(summary.provider, "本机");
        assert_eq!(summary.model, crate::local_asr::MODEL_LABEL);
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_asr_test_local.db"));
    }

    #[test]
    fn long_voice_is_split_into_chunks() {
        let pcm = silk::Pcm { sample_rate: 24_000, samples: vec![100i16; 24_000 * 40] };
        let parts = chunks(&pcm);
        assert_eq!(parts.len(), 2, "40 秒切成两段");
        assert!((silk::wav_seconds(&parts[0]).unwrap() - 25.0).abs() < 1e-9);
        assert!((silk::wav_seconds(&parts[1]).unwrap() - 15.0).abs() < 1e-9);
        assert!(parts.iter().all(|part| &part[..4] == b"RIFF"));
    }

    #[test]
    fn voice_is_decoded_sent_as_wav_and_written_back_to_the_message() {
        let mut db = open("run");
        let (zhang, m1) = voice_message(&mut db, "张师傅", 0.5);
        let (li, m2) = voice_message(&mut db, "李哥", 1.0);
        // 张师傅分析过了，转写完要提醒重新分析
        db.save_profile(
            zhang,
            &crate::tags::ProfileUpdate { tags: vec![], summary: String::new(), budget: None, note: String::new(), model: "t".into() },
            "2026-11-30T10:01:00+08:00",
        )
        .unwrap();
        let waiting = pending(&db, None).unwrap();
        assert_eq!(waiting.len(), 2);
        assert_eq!(waiting[0].customer_name, "张师傅");
        assert_eq!(pending(&db, Some(zhang)).unwrap().len(), 1);

        // 假的转写：收到的必须是合格的 WAV，记下时长；回一句和时长成正比的字
        let seen: std::cell::RefCell<Vec<f64>> = std::cell::RefCell::new(Vec::new());
        let events: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
        let mut fake = |audio: &[u8], _on_retry: &mut dyn FnMut(&str, u64)| {
            let pcm = silk::decode(audio, silk::ASR_SAMPLE_RATE).map_err(CallError::Fatal)?;
            let mut text = String::new();
            for wav in chunks(&pcm) {
                let seconds = silk::wav_seconds(&wav).expect("送去的该是 WAV");
                seen.borrow_mut().push(seconds);
                text.push_str(&format!("这是{}秒的字", seconds.round()));
            }
            Ok((text, 5))
        };
        let endpoint = endpoint();
        let summary = run_with(&mut db, &endpoint, &[m1, m2], &mut fake, &|e: Value| {
            events.borrow_mut().push(e["phase"].as_str().unwrap().to_string())
        })
        .unwrap();

        assert_eq!((summary.done, summary.failed.len()), (2, 0));
        assert_eq!(summary.analyzed_customers, vec![zhang], "只有张师傅分析过");
        let seen = seen.into_inner();
        assert_eq!(seen.len(), 2, "两条都不长，各送了一整段");
        assert!((seen[0] - 0.5).abs() < 0.06 && (seen[1] - 1.0).abs() < 0.06, "送去的时长要对得上：{seen:?}");
        assert_eq!(events.into_inner().last().unwrap(), "finished");

        let line = &db.customer_messages(zhang).unwrap()[0];
        assert_eq!(line.voice.as_ref().unwrap().transcript, "这是1秒的字");
        assert!(line.content.starts_with("这是"), "正文换成了转写");
        assert!(pending(&db, None).unwrap().is_empty(), "转过的不再等");
        let usage: i64 = db
            .con
            .query_row("SELECT COUNT(*) FROM usage_logs WHERE task = 'asr'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(usage, 2);
        let _ = li;
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_asr_test_run.db"));
    }

    #[test]
    fn a_broken_recording_fails_that_one_and_a_bad_config_stops_the_rest() {
        let mut db = open("fail");
        let (_zhang, m1) = voice_message(&mut db, "张师傅", 0.3);
        let (li, m2) = voice_message(&mut db, "李哥", 0.3);
        // 把李哥那条的音频弄坏
        db.con.execute("UPDATE message_media SET data = x'00010203' WHERE message_id = ?1", [m2]).unwrap();
        let endpoint = endpoint();
        let summary = run_with(
            &mut db,
            &endpoint,
            &[m1, m2],
            &mut |audio: &[u8], _: &mut dyn FnMut(&str, u64)| {
                silk::decode(audio, silk::ASR_SAMPLE_RATE).map_err(CallError::Transient)?;
                Ok(("好".into(), 1))
            },
            &|_| {},
        )
        .unwrap();
        assert_eq!(summary.done, 1);
        assert_eq!(summary.failed.len(), 1);
        assert!(summary.failed[0].message.contains("微信"), "{}", summary.failed[0].message);
        assert!(summary.stopped_early.is_none(), "一条坏了不该停掉别的");
        assert_eq!(pending(&db, Some(li)).unwrap().len(), 1, "没转成的还等着");

        // 配置不对：第一条就停
        let mut db2 = open("stop");
        let (_a, m1) = voice_message(&mut db2, "甲", 0.3);
        let (_b, m2) = voice_message(&mut db2, "乙", 0.3);
        let summary = run_with(
            &mut db2,
            &endpoint,
            &[m1, m2],
            &mut |_: &[u8], _: &mut dyn FnMut(&str, u64)| Err(CallError::Fatal("API key 不对".into())),
            &|_| {},
        )
        .unwrap();
        assert_eq!(summary.done, 0);
        assert_eq!(summary.failed.len(), 1, "停了就不再试第二条");
        assert_eq!(summary.stopped_early.as_deref(), Some("API key 不对"));
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_asr_test_fail.db"));
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_asr_test_stop.db"));
    }
}
