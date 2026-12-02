//! 入库：让引擎按联系人导出聊天记录，写进加密库。
//!
//! 引擎导出来的文件是明文，所以这里的规矩是「读进内存就删」：每个联系人的消息文件一读完
//! 就删，语音文件一读完就删，收尾时再把整个导出目录删掉。硬盘上留下来的只有加密库。
//!
//! 每个联系人一次事务。中途出错（引擎被拦、断电）时已经写进去的都算数，
//! 下次导入从各自的续传点接着来。

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    db::{ChatLine, CustomerRow, Db, ImportStats, NewMessage, VoiceInfo},
    engine,
};

/// 一批最多让引擎导多少个联系人
const BATCH: usize = 200;
/// 测试桩的环境变量。调试构建和测试构建里设了它，就不跑引擎，直接用现成的导出目录
#[cfg(cheke_test_hooks)]
const EXPORT_FIXTURE_VAR: &str = "CHEKE_TEST_EXPORT_FIXTURE";

/// 进度回调。要分批调引擎，每次都得用它，所以放在 Arc 里
pub type OnEvent = Arc<dyn Fn(Value) + Send + Sync>;
/// 调一次引擎导出一批联系人：联系人 ID、续传点文件（没有就是 None）、每人只要最新几条、进度回调
type Exporter = Arc<
    dyn Fn(&[String], Option<&Path>, Option<u32>, OnEvent) -> Result<Value, engine::EngineError>
        + Send
        + Sync,
>;

#[derive(Debug, Clone, Serialize)]
pub struct FailedContact {
    pub contact_id: String,
    pub message: String,
}

#[derive(Debug, Default, Serialize)]
pub struct ImportSummary {
    pub job_id: i64,
    /// 这次处理了的联系人
    pub customers: usize,
    /// 其中之前导入过、这次只补新增消息的
    pub incremental: usize,
    pub messages_added: usize,
    pub messages_duplicates: usize,
    /// 存下来的语音条数（带音频的）
    pub voice_files: usize,
    /// 本机已经没有音频的语音条数
    pub voice_missing: usize,
    pub failed: Vec<FailedContact>,
    pub seconds: u64,
    /// 导出目录没删干净时，是它还在的位置。正常情况下是 None
    pub leftover_dir: Option<String>,
}

/// 一个联系人处理完的结果
struct ContactOutcome {
    stats: ImportStats,
    incremental: bool,
    voice_missing: usize,
}

/// 入库主流程。`ids` 是要导入的联系人，`scan_id` 是这次扫描的编号，只用来自记录。
///
/// 每一步都会报进度：`{ phase: "exporting" | "writing", percent, done, total }`。
pub fn run(
    db: &mut Db,
    out_dir: &Path,
    ids: &[String],
    scan_id: Option<&str>,
    on_event: OnEvent,
) -> Result<ImportSummary, engine::EngineError> {
    let root = out_dir.to_path_buf();
    let exporter: Exporter = Arc::new(move |ids, resume, _last, sink| export(&root, ids, resume, None, sink));
    run_with(db, out_dir, ids, scan_id, on_event, exporter)
}

/// 导入之前看一眼：让引擎导出这个联系人最近的消息，读完就把输出目录删掉。
///
/// 导出的是明文，所以规矩和扫描一样。引擎出错时也删，删不掉会在报错里说出来。
pub fn preview(out_dir: &Path, contact_id: &str) -> Result<ChatPreview, engine::EngineError> {
    let root = out_dir.to_path_buf();
    let exporter: Exporter = Arc::new(move |ids, resume, last, sink| export(&root, ids, resume, last, sink));
    preview_with(out_dir, contact_id, PREVIEW_LINES, exporter)
}

/// 预览时给每个人看最近多少条
pub const PREVIEW_LINES: u32 = 20;

/// 预览的结果：最近的几条消息，按时间正序
#[derive(Debug, Serialize)]
pub struct ChatPreview {
    pub contact_id: String,
    pub nickname: String,
    pub remark: String,
    pub is_group: bool,
    pub lines: Vec<ChatLine>,
    /// 导出目录没删干净时是它的位置。正常情况下是 None
    pub leftover_dir: Option<String>,
}

fn preview_with(
    out_dir: &Path,
    contact_id: &str,
    last: u32,
    exporter: Exporter,
) -> Result<ChatPreview, engine::EngineError> {
    // 上一次要是没删干净，不能接着用
    let _ = fs::remove_dir_all(out_dir);
    let outcome = exporter(std::slice::from_ref(&contact_id.to_string()), None, Some(last), Arc::new(|_| {}))
        .and_then(|result| build_preview(out_dir, contact_id, &result));
    let _ = fs::remove_dir_all(out_dir);
    let leftover_dir = out_dir.exists().then(|| out_dir.display().to_string());
    match outcome {
        Ok(mut preview) => {
            preview.leftover_dir = leftover_dir;
            Ok(preview)
        }
        Err(mut e) => {
            // 预览没成，更不能把明文留在硬盘上
            if let Some(dir) = leftover_dir {
                e.message.push_str(&format!("\n\n导出目录没能删掉，里面是明文的聊天记录，请手动删除：{dir}"));
            }
            Err(e)
        }
    }
}

/// 读引擎给的这个联系人的消息文件。删输出目录由调用方负责。
fn build_preview(
    out_dir: &Path,
    contact_id: &str,
    result: &Value,
) -> Result<ChatPreview, engine::EngineError> {
    let entry = result["per_contact"]
        .as_array()
        .and_then(|per| per.iter().find(|e| e["contact_id"].as_str() == Some(contact_id)))
        .ok_or_else(|| internal("引擎没有给出这个联系人的结果。".to_string()))?;
    if entry["status"].as_str() == Some("failed") {
        return Err(engine::EngineError {
            code: "E_PREVIEW_FAILED".into(),
            message: format!(
                "这个客户的聊天记录读不出来：{}",
                entry["error"].as_str().unwrap_or("引擎没有说明原因")
            ),
        });
    }
    let (doc, lines) = match entry["file"].as_str() {
        Some(rel) => {
            let bytes =
                fs::read(out_dir.join(rel)).map_err(|e| internal(format!("读不到引擎给的消息文件：{e}")))?;
            let doc: Value =
                serde_json::from_slice(&bytes).map_err(|e| internal(format!("消息文件不是合格的 JSON：{e}")))?;
            let lines =
                doc["messages"].as_array().map(|list| list.iter().map(chat_line).collect()).unwrap_or_default();
            (doc, lines)
        }
        // 这个联系人一条消息都没有
        None => (Value::Null, Vec::new()),
    };
    let text = |key: &str| doc[key].as_str().unwrap_or_default().to_string();
    Ok(ChatPreview {
        contact_id: contact_id.to_string(),
        nickname: text("nickname"),
        remark: text("remark"),
        is_group: doc["type"] == "group" || contact_id.ends_with("@chatroom"),
        lines,
        leftover_dir: None,
    })
}

fn chat_line(m: &Value) -> ChatLine {
    ChatLine {
        local_id: m["local_id"].as_i64().unwrap_or(0),
        sent_at: m["sent_at"].as_str().unwrap_or_default().to_string(),
        sender: m["sender"].as_str().unwrap_or("them").to_string(),
        sender_name: m["sender_name"].as_str().unwrap_or("").to_string(),
        msg_type: m["type"].as_str().unwrap_or("other").to_string(),
        content: m["content"].as_str().unwrap_or("").to_string(),
        media_type: m["media_type"].as_str().unwrap_or("none").to_string(),
        voice: m["voice"].as_object().map(|v| VoiceInfo {
            duration_sec: v["duration_sec"].as_f64().unwrap_or(0.0),
            transcript: v["transcript"].as_str().unwrap_or("").to_string(),
        }),
    }
}

fn run_with(
    db: &mut Db,
    out_dir: &Path,
    ids: &[String],
    scan_id: Option<&str>,
    on_event: OnEvent,
    exporter: Exporter,
) -> Result<ImportSummary, engine::EngineError> {
    let started = Instant::now();
    let job_id = db
        .start_import_job(scan_id, ids, &now())
        .map_err(|e| internal(format!("记不了导入任务：{e}")))?;
    let mut summary = ImportSummary { job_id, ..ImportSummary::default() };
    // 续传点文件要先于引擎写进这个目录，所以这里就得把它建出来
    fs::create_dir_all(out_dir).map_err(|e| internal(format!("建不了导出目录：{e}")))?;

    let outcome = import_all(db, out_dir, ids, &mut summary, &on_event, &exporter);

    // 导出目录里剩下的都是明文：引擎日志、续传点、没来得及处理的文件
    let _ = fs::remove_dir_all(out_dir);
    if out_dir.exists() {
        summary.leftover_dir = Some(out_dir.display().to_string());
    }
    summary.seconds = started.elapsed().as_secs();
    let status = match &outcome {
        Ok(()) if summary.failed.is_empty() => "ok",
        Ok(()) => "partial",
        Err(_) => "failed",
    };
    let result = serde_json::to_string(&summary).unwrap_or_default();
    let _ = db.finish_import_job(job_id, status, &result, &now());

    match outcome {
        Ok(()) => Ok(summary),
        Err(mut e) => {
            // 引擎中途出错时，前面几个联系人的成果要如实说出来
            if summary.customers > 0 {
                e.message.push_str(&format!(
                    "\n\n出错之前已经导入 {} 个联系人、{} 条消息，这些都存好了；重新导入会接着来。",
                    summary.customers, summary.messages_added
                ));
            }
            if let Some(dir) = &summary.leftover_dir {
                e.message.push_str(&format!("\n导出目录没能删掉，请手动删除：{dir}"));
            }
            Err(e)
        }
    }
}

fn import_all(
    db: &mut Db,
    out_dir: &Path,
    ids: &[String],
    summary: &mut ImportSummary,
    on_event: &OnEvent,
    exporter: &Exporter,
) -> Result<(), engine::EngineError> {
    let total = ids.len();
    for (index, batch) in ids.chunks(BATCH).enumerate() {
        let batch_start = index * BATCH;
        let batch_len = batch.len();

        // 之前导入过、留着续传点的，这次只要续传点之后的消息
        let resume: serde_json::Map<String, Value> = batch
            .iter()
            .filter_map(|id| {
                let token = db.find_customer(id).ok()??.resume_token?;
                Some((id.clone(), Value::String(token)))
            })
            .collect();
        let resume_file = out_dir.join("resume.json");
        let has_resume = !resume.is_empty();
        if has_resume {
            let text = serde_json::to_string(&resume).unwrap_or_default();
            fs::write(&resume_file, text).map_err(|e| internal(format!("写不了续传点文件：{e}")))?;
        }

        // 引擎报的百分比是这一批里的，换算成整体的
        let sink: OnEvent = {
            let on_event = Arc::clone(on_event);
            Arc::new(move |event: Value| {
                let percent = event["percent"].as_f64().unwrap_or(0.0);
                let walked = batch_len as f64 * percent / 100.0;
                on_event(serde_json::json!({
                    "phase": "exporting",
                    "percent": overall(batch_start as f64 + walked, total),
                    "done": batch_start,
                    "total": total,
                }));
            })
        };
        let result = exporter(batch, has_resume.then_some(resume_file.as_path()), None, sink)?;
        let per = result["per_contact"].as_array().cloned().unwrap_or_default();

        // 只收这一批里选中的。用户没勾的人，引擎就算给了结果也不写进库
        let wanted: Vec<Value> = per
            .iter()
            .filter(|e| e["contact_id"].as_str().is_some_and(|id| batch.iter().any(|b| b == id)))
            .cloned()
            .collect();
        for (done_in_batch, entry) in wanted.iter().enumerate() {
            let contact_id = entry["contact_id"].as_str().unwrap_or_default().to_string();
            match import_one(db, out_dir, entry) {
                Ok(o) => {
                    summary.customers += 1;
                    summary.incremental += o.incremental as usize;
                    summary.messages_added += o.stats.added;
                    summary.messages_duplicates += o.stats.duplicates;
                    summary.voice_files += o.stats.voice_files;
                    summary.voice_missing += o.voice_missing;
                }
                Err(message) => summary.failed.push(FailedContact { contact_id, message }),
            }
            on_event(serde_json::json!({
                "phase": "writing",
                "percent": overall(batch_start as f64 + (done_in_batch + 1) as f64, total),
                "done": batch_start + done_in_batch + 1,
                "total": total,
            }));
        }

        // 引擎的协议是每个联系人一项。少了就是它漏了，不能当作「没有新消息」
        for id in batch {
            if !wanted.iter().any(|e| e["contact_id"].as_str() == Some(id)) {
                summary.failed.push(FailedContact {
                    contact_id: id.clone(),
                    message: "引擎没有给出这个联系人的结果。".into(),
                });
            }
        }
    }
    Ok(())
}

/// 把一个联系人写进库。引擎这次没给文件，说明续传点之后没有新消息。
fn import_one(db: &mut Db, out_dir: &Path, entry: &Value) -> Result<ContactOutcome, String> {
    let contact_id = entry["contact_id"].as_str().ok_or("引擎的结果里没有联系人 ID")?;
    if entry["status"].as_str() == Some("failed") {
        return Err(entry["error"].as_str().unwrap_or("引擎没有说明原因").to_string());
    }
    let (doc, msgs, voice_missing) = match entry["file"].as_str() {
        Some(rel) => {
            let text = String::from_utf8(read_then_delete(&out_dir.join(rel))?)
                .map_err(|_| "消息文件不是 UTF-8 文本".to_string())?;
            let doc: Value =
                serde_json::from_str(&text).map_err(|e| format!("消息文件不是合格的 JSON：{e}"))?;
            let (msgs, voice_missing) = to_messages(contact_id, &doc, out_dir)?;
            (Some(doc), msgs, voice_missing)
        }
        None => (None, Vec::new(), 0),
    };
    let field = |key: &str| doc.as_ref().and_then(|d| d[key].as_str()).unwrap_or_default().to_string();
    let remark = field("remark");
    let nickname = field("nickname");
    let who = CustomerRow {
        name: if remark.is_empty() { nickname.clone() } else { remark.clone() },
        nickname,
        remark,
        is_group: doc.as_ref().is_some_and(|d| d["type"] == "group") || contact_id.ends_with("@chatroom"),
    };

    let incremental = db
        .find_customer(contact_id)
        .ok()
        .flatten()
        .is_some_and(|f| f.resume_token.is_some());
    let token = entry["resume_token"].as_str();
    let (_, stats) = db
        .import_contact(contact_id, &who, msgs, token, &now())
        .map_err(|e| format!("写进数据库失败：{e}"))?;
    Ok(ContactOutcome { stats, incremental, voice_missing })
}

/// 消息文件 → 要写进库的消息。顺带把语音文件读进内存、删掉。
fn to_messages(contact_id: &str, doc: &Value, out_dir: &Path) -> Result<(Vec<NewMessage>, usize), String> {
    let Some(list) = doc["messages"].as_array() else {
        return Err("消息文件里没有 messages".into());
    };
    let mut msgs = Vec::with_capacity(list.len());
    let mut voice_missing = 0;
    for m in list {
        let sent_at = m["sent_at"].as_str().unwrap_or_default().to_string();
        let sender = m["sender"].as_str().unwrap_or("them").to_string();
        let content = m["content"].as_str().unwrap_or("").to_string();
        let media_type = m["media_type"].as_str().unwrap_or("none").to_string();
        let voice = m["voice"].as_object().map(|v| {
            (v["duration_sec"].as_f64().unwrap_or(0.0), v["transcript"].as_str().unwrap_or("").to_string())
        });
        let media = match m["media_file"].as_str() {
            Some(rel) => {
                let bytes = read_then_delete(&out_dir.join(rel))?;
                // 微信存音频时在最前面多放了一个字节的标记，库里只留 SILK 本体
                Some(("voice", "silk_v3", bytes.get(1..).unwrap_or_default().to_vec()))
            }
            None => {
                if media_type == "voice" {
                    voice_missing += 1;
                }
                None
            }
        };
        msgs.push(NewMessage {
            local_id: m["local_id"].as_i64(),
            sender_name: m["sender_name"].as_str().unwrap_or("").to_string(),
            content_hash: content_hash(contact_id, &sent_at, &sender, &content),
            msg_type: m["type"].as_str().unwrap_or("other").to_string(),
            sent_at,
            sender,
            content,
            media_type,
            voice,
            media,
        });
    }
    Ok((msgs, voice_missing))
}

/// 规划 5.1 节的去重键：时间戳 + 发送方 + 内容。两个客户在同一秒说同一句话不算重复，
/// 所以把客户也放进哈希里。
fn content_hash(contact_id: &str, sent_at: &str, sender: &str, content: &str) -> String {
    let mut h = Sha256::new();
    for part in [contact_id, sent_at, sender] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    h.update(content.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 读完就删。删不掉不算失败：收尾时整个导出目录还会再删一次，删不掉会报出来。
fn read_then_delete(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path).map_err(|e| format!("读不到引擎给的文件 {}：{e}", path.display()))?;
    let _ = fs::remove_file(path);
    Ok(bytes)
}

/// 调引擎导出一批。调试构建里设了测试桩就走测试桩。
fn export(
    out_dir: &Path,
    ids: &[String],
    resume_file: Option<&Path>,
    last: Option<u32>,
    on_event: OnEvent,
) -> Result<Value, engine::EngineError> {
    #[cfg(cheke_test_hooks)]
    if let Some(fixture) = fixture_path() {
        on_event(serde_json::json!({ "percent": 20.0 }));
        std::thread::sleep(std::time::Duration::from_millis(250));
        on_event(serde_json::json!({ "percent": 100.0 }));
        return export_fixture(&fixture, out_dir, ids, resume_file, last);
    }
    engine::export_with(out_dir, ids, resume_file, last, &mut |event| on_event(event))
}

/// 测试桩的目录：调试构建和测试构建里设了环境变量才有
#[cfg(cheke_test_hooks)]
fn fixture_path() -> Option<PathBuf> {
    std::env::var_os(EXPORT_FIXTURE_VAR).map(PathBuf::from).filter(|p| p.exists())
}

/// 测试桩：把现成的导出目录复制到输出目录，像引擎刚导出完一样。
/// 给了续传点就只留续传点之后的消息，给了条数就只留最新的几条，都照引擎的规矩。
#[cfg(cheke_test_hooks)]
fn export_fixture(
    fixture: &Path,
    out_dir: &Path,
    ids: &[String],
    resume_file: Option<&Path>,
    last: Option<u32>,
) -> Result<Value, engine::EngineError> {
    let bad = |message: String| engine::EngineError { code: "BAD_FIXTURE".into(), message };
    copy_tree(fixture, out_dir).map_err(|e| bad(format!("复制测试素材失败：{e}")))?;
    let mut result: Value = serde_json::from_str(
        &fs::read_to_string(out_dir.join("export-result.json"))
            .map_err(|e| bad(format!("测试素材里没有 export-result.json：{e}")))?,
    )
    .map_err(|e| bad(format!("测试素材的 export-result.json 读不出来：{e}")))?;
    if let Some(list) = result["per_contact"].as_array_mut() {
        list.retain(|e| e["contact_id"].as_str().is_some_and(|id| ids.iter().any(|i| i == id)));
    }

    let resume: serde_json::Map<String, Value> = match resume_file {
        Some(file) => serde_json::from_str(&fs::read_to_string(file).unwrap_or_default()).unwrap_or_default(),
        None => Default::default(),
    };
    for entry in result["per_contact"].as_array_mut().into_iter().flatten() {
        let after = entry["contact_id"].as_str().and_then(|id| resume.get(id)).map(token_id_value);
        if after.is_none() && last.is_none() {
            continue;
        }
        let Some(rel) = entry["file"].as_str() else { continue };
        let path = out_dir.join(rel);
        let mut doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap_or_default())
            .map_err(|e| bad(format!("测试素材的消息文件读不出来：{e}")))?;
        let Some(list) = doc["messages"].as_array_mut() else { continue };
        // 照引擎的规矩：先只留续传点之后的，再留最新的几条
        if let Some(after) = after {
            list.retain(|m| m["local_id"].as_i64().unwrap_or(0) > after);
        }
        if let Some(n) = last {
            let drop = list.len().saturating_sub(n as usize);
            list.drain(..drop);
        }
        entry["messages_exported"] = Value::from(list.len() as u64);
        if list.is_empty() {
            entry["file"] = Value::Null;
        } else {
            fs::write(&path, serde_json::to_vec(&doc).unwrap_or_default())
                .map_err(|e| bad(format!("写测试桩的消息文件失败：{e}")))?;
        }
    }
    Ok(result)
}

/// 续传点「rowid:123」→ 123
#[cfg(cheke_test_hooks)]
fn token_id(token: &str) -> i64 {
    token.rsplit(':').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

#[cfg(cheke_test_hooks)]
fn token_id_value(token: &Value) -> i64 {
    token.as_str().map(token_id).unwrap_or(0)
}

#[cfg(cheke_test_hooks)]
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn overall(done: f64, total: usize) -> f64 {
    let percent = 100.0 * done / total.max(1) as f64;
    (percent * 10.0).round() / 10.0
}

/// 带时区的当前时间，和引擎的时间格式一致：2026-11-27T14:30:00+08:00
fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

fn internal(message: String) -> engine::EngineError {
    engine::EngineError { code: "INTERNAL".into(), message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = crate::testutil::temp(format!("cheke_import_test_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 一份最小的导出目录：两个联系人，其中一条带语音文件
    fn export_dir(root: &Path) -> PathBuf {
        let dir = root.join("fixture");
        fs::create_dir_all(dir.join("messages")).unwrap();
        fs::create_dir_all(dir.join("media")).unwrap();
        fs::write(dir.join("messages/wxid_a.json"), serde_json::to_vec(&json!({
            "contact_id": "wxid_a", "nickname": "甲", "remark": "", "type": "single", "message_count": 3,
            "messages": [
                { "local_id": 1, "sent_at": "2026-01-01T10:00:00+08:00", "sender": "them", "sender_name": "甲", "type": "text", "content": "你好", "media_type": "none", "media_file": null, "voice": null },
                { "local_id": 2, "sent_at": "2026-01-01T10:00:05+08:00", "sender": "me", "sender_name": "我", "type": "voice", "content": "[语音 1.5秒]", "media_type": "voice", "media_file": "media\\voice_9.silk", "voice": { "duration_sec": 1.5, "transcript": "" } },
                { "local_id": 3, "sent_at": "2026-01-01T10:00:09+08:00", "sender": "them", "sender_name": "甲", "type": "voice", "content": "[语音 2.0秒]", "media_type": "voice", "media_file": null, "voice": { "duration_sec": 2.0, "transcript": "" } }
            ]
        })).unwrap()).unwrap();
        fs::write(dir.join("messages/wxid_b.json"), serde_json::to_vec(&json!({
            "contact_id": "wxid_b", "nickname": "乙", "remark": "乙-迈腾", "type": "single", "message_count": 1,
            "messages": [
                { "local_id": 1, "sent_at": "2026-01-01T10:00:00+08:00", "sender": "them", "sender_name": "乙-迈腾", "type": "text", "content": "你好", "media_type": "none", "media_file": null, "voice": null }
            ]
        })).unwrap()).unwrap();
        fs::write(dir.join("media/voice_9.silk"), [2u8, 35, 33, 65, 66]).unwrap();
        fs::write(dir.join("export-result.json"), serde_json::to_vec(&json!({
            "per_contact": [
                { "contact_id": "wxid_a", "messages_exported": 3, "resume_token": "rowid:3", "status": "partial", "file": "messages\\wxid_a.json", "error": null },
                { "contact_id": "wxid_b", "messages_exported": 1, "resume_token": "rowid:1", "status": "ok", "file": "messages\\wxid_b.json", "error": null },
                { "contact_id": "wxid_x", "messages_exported": 0, "resume_token": null, "status": "failed", "file": null, "error": "当前数据里没有这个联系人" }
            ]
        })).unwrap()).unwrap();
        dir
    }

    /// 用测试桩代替引擎
    fn fixture_exporter(fixture: &Path, out_dir: &Path) -> Exporter {
        let (fixture, out_dir) = (fixture.to_path_buf(), out_dir.to_path_buf());
        Arc::new(move |ids, resume, last, sink: OnEvent| {
            // 和真的 export() 一样报两次进度，好核对阶段
            sink(serde_json::json!({ "percent": 20.0 }));
            sink(serde_json::json!({ "percent": 100.0 }));
            export_fixture(&fixture, &out_dir, ids, resume, last)
        })
    }

    fn open_db(dir: &Path) -> Db {
        Db::open(&dir.join("test.db"), &[7; 32]).expect("应该能打开测试库")
    }

    #[test]
    fn import_writes_everything_and_leaves_no_plaintext() {
        let root = temp_dir("full");
        let fixture = export_dir(&root);
        let out_dir = root.join("out");
        let mut db = open_db(&root);
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = std::sync::Arc::clone(&events);
        let on_event: OnEvent = Arc::new(move |e| log.lock().unwrap().push(e));

        let ids = vec!["wxid_a".to_string(), "wxid_b".to_string(), "wxid_x".to_string()];
        let summary = run_with(&mut db, &out_dir, &ids, Some("scan-1"), on_event, fixture_exporter(&fixture, &out_dir))
            .expect("入库应该成功");

        assert_eq!(summary.customers, 2);
        assert_eq!(summary.incremental, 0);
        assert_eq!(summary.messages_added, 4, "3 + 1 条消息");
        assert_eq!(summary.messages_duplicates, 0);
        assert_eq!(summary.voice_files, 1);
        assert_eq!(summary.voice_missing, 1, "本机没有音频的那条语音");
        assert_eq!(summary.failed.len(), 1, "引擎说失败的那个应该进 failed");
        assert_eq!(summary.failed[0].contact_id, "wxid_x");
        assert_eq!(summary.job_id, 1);
        assert!(summary.leftover_dir.is_none());
        assert!(!out_dir.exists(), "导出目录应该被删掉，里面全是明文");
        assert_eq!(db.counts().unwrap().messages, 4);

        let job: (String, String) = db
            .con
            .query_row("SELECT status, contact_ids_json FROM import_jobs", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(job.0, "partial", "有失败的联系人就是 partial");
        assert!(job.1.contains("wxid_a"));

        let events = events.lock().unwrap();
        let phases: Vec<&str> = events.iter().filter_map(|e| e["phase"].as_str()).collect();
        assert!(phases.contains(&"exporting") && phases.contains(&"writing"));
        let last = events.last().unwrap();
        assert_eq!((last["done"].as_u64(), last["total"].as_u64()), (Some(3), Some(3)));
        assert_eq!(last["percent"].as_f64(), Some(100.0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn second_import_only_takes_new_messages() {
        let root = temp_dir("incremental");
        let fixture = export_dir(&root);
        let mut db = open_db(&root);
        let ids = vec!["wxid_a".to_string(), "wxid_b".to_string()];

        let first = run_with(&mut db, &root.join("out"), &ids, None, Arc::new(|_| {}), fixture_exporter(&fixture, &root.join("out")))
            .unwrap();
        assert_eq!(first.messages_added, 4);

        // 素材没变（没有新消息）：续传点之后是空的，一条都不该重复写
        let second = run_with(&mut db, &root.join("out"), &ids, None, Arc::new(|_| {}), fixture_exporter(&fixture, &root.join("out")))
            .unwrap();
        assert_eq!(second.customers, 2);
        assert_eq!(second.incremental, 2, "两个人之前都导入过");
        assert_eq!((second.messages_added, second.messages_duplicates), (0, 0));
        assert_eq!(db.counts().unwrap().messages, 4, "库里不该多出消息");
        let a = db.find_customer("wxid_a").unwrap().unwrap();
        assert_eq!(a.resume_token.as_deref(), Some("rowid:3"), "续传点不该动");
        assert!(!root.join("out").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn voice_keeps_silk_without_the_leading_marker_byte() {
        let root = temp_dir("voice");
        let fixture = export_dir(&root);
        let mut db = open_db(&root);
        let ids = vec!["wxid_a".to_string()];
        run_with(&mut db, &root.join("out"), &ids, None, Arc::new(|_| {}), fixture_exporter(&fixture, &root.join("out")))
            .unwrap();
        let (kind, format, data, duration): (String, String, Vec<u8>, f64) = db
            .con
            .query_row(
                "SELECT g.kind, g.format, g.data, m.voice_duration_sec
                 FROM message_media g JOIN messages m ON m.id = g.message_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((kind.as_str(), format.as_str()), ("voice", "silk_v3"));
        assert_eq!(data, vec![35, 33, 65, 66], "开头的标记字节要去掉");
        assert_eq!(duration, 1.5);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn each_contact_clears_its_own_files_as_soon_as_it_is_written() {
        let root = temp_dir("asap");
        let fixture = export_dir(&root);
        let work = root.join("work");
        copy_tree(&fixture, &work).unwrap();
        let mut db = open_db(&root);
        let result: Value = serde_json::from_str(&fs::read_to_string(work.join("export-result.json")).unwrap()).unwrap();

        import_one(&mut db, &work, &result["per_contact"][0]).unwrap();

        assert!(!work.join("messages/wxid_a.json").exists(), "消息文件写进库就该删");
        assert!(!work.join("media/voice_9.silk").exists(), "语音文件读进库就该删");
        assert!(work.join("messages/wxid_b.json").exists(), "还没轮到的不动");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn same_words_from_two_customers_are_not_duplicates() {
        let root = temp_dir("hash");
        let mut db = open_db(&root);
        let ids = vec!["wxid_a".to_string(), "wxid_b".to_string()];
        // 两个联系人各有一条「同一秒、同一句、同一方」的消息。素材里一共 3 + 1 = 4 条，
        // 那两句「你好」要是因为撞车少了一条，就成了 3 条
        run_with(&mut db, &root.join("out"), &ids, None, Arc::new(|_| {}), fixture_exporter(&export_dir(&root), &root.join("out")))
            .unwrap();
        assert_eq!(db.counts().unwrap().messages, 4);
        assert_ne!(content_hash("wxid_a", "t", "them", "你好"), content_hash("wxid_b", "t", "them", "你好"));
        assert_ne!(content_hash("wxid_a", "t", "them", "你好"), content_hash("wxid_a", "t", "me", "你好"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn engine_failure_keeps_what_was_already_written() {
        let root = temp_dir("enginefail");
        let mut db = open_db(&root);
        let exporter: Exporter = Arc::new(|_, _, _, _| {
            Err(engine::EngineError { code: "KILLED".into(), message: "被安全软件拦了".into() })
        });
        let ids = vec!["wxid_a".to_string()];
        let e = run_with(&mut db, &root.join("out"), &ids, None, Arc::new(|_| {}), exporter).unwrap_err();
        assert_eq!(e.code, "KILLED");
        assert!(!e.message.contains("出错之前"), "一条都没导入时不该说已经导入了一部分");
        let status: String = db.con.query_row("SELECT status FROM import_jobs", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "failed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn contact_missing_from_the_result_is_reported() {
        let root = temp_dir("missing");
        let fixture = export_dir(&root);
        let mut db = open_db(&root);
        // 选了三个：一个结果里没有，一个引擎说失败。素材里还有一个没被选中的，不该被写进库
        let ids = vec!["wxid_a".to_string(), "wxid_nobody".to_string(), "wxid_x".to_string()];
        let summary = run_with(&mut db, &root.join("out"), &ids, None, Arc::new(|_| {}), fixture_exporter(&fixture, &root.join("out")))
            .unwrap();
        let failed: Vec<&str> = summary.failed.iter().map(|f| f.contact_id.as_str()).collect();
        assert_eq!(failed, vec!["wxid_x", "wxid_nobody"], "引擎说失败的和没给结果的都要报出来");
        assert_eq!(summary.customers, 1, "只入库选中的 wxid_a");
        assert!(db.find_customer("wxid_b").unwrap().is_none(), "没选中的 wxid_b 不该进库");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_keeps_only_the_latest_lines_and_deletes_plaintext() {
        let root = temp_dir("preview");
        let fixture = export_dir(&root);
        let out_dir = root.join("preview");
        let got = preview_with(&out_dir, "wxid_a", 2, fixture_exporter(&fixture, &out_dir)).expect("预览应该成功");
        assert_eq!(got.lines.iter().map(|l| l.local_id).collect::<Vec<_>>(), vec![2, 3], "只要最新的两条，按时间正序");
        assert_eq!(got.lines[0].msg_type, "voice");
        assert_eq!(got.lines[0].voice.as_ref().map(|v| v.duration_sec), Some(1.5));
        assert_eq!((got.nickname.as_str(), got.remark.as_str()), ("甲", ""), "备注和昵称要带回去");
        assert!(got.leftover_dir.is_none());
        assert!(!out_dir.exists(), "预览读完，明文目录要删掉");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_of_a_contact_with_few_messages_shows_them_all() {
        let root = temp_dir("previewone");
        let fixture = export_dir(&root);
        let out_dir = root.join("preview");
        let got = preview_with(&out_dir, "wxid_b", 20, fixture_exporter(&fixture, &out_dir)).unwrap();
        assert_eq!(got.lines.len(), 1, "不够 20 条就有多少给多少");
        assert_eq!(got.lines[0].content, "你好");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_reports_why_a_contact_cannot_be_read_and_still_deletes() {
        let root = temp_dir("previewfail");
        let fixture = export_dir(&root);
        let out_dir = root.join("preview");
        let e = preview_with(&out_dir, "wxid_x", 20, fixture_exporter(&fixture, &out_dir)).unwrap_err();
        assert_eq!(e.code, "E_PREVIEW_FAILED");
        assert!(e.message.contains("当前数据里没有这个联系人"), "要把引擎说的原因带给用户：{}", e.message);
        assert!(!out_dir.exists(), "读不出来也要把明文目录删掉");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_deletes_plaintext_even_when_the_engine_fails() {
        let root = temp_dir("previewengine");
        let out_dir = root.join("preview");
        fs::create_dir_all(&out_dir).unwrap();
        // 模拟引擎被拦下之前已经写出来的文件
        fs::write(out_dir.join("messages.json"), "一句明文的聊天内容").unwrap();
        let exporter: Exporter = Arc::new(|_, _, _, _| {
            Err(engine::EngineError { code: "KILLED".into(), message: "被安全软件拦了".into() })
        });
        let e = preview_with(&out_dir, "wxid_a", 20, exporter).unwrap_err();
        assert_eq!(e.code, "KILLED");
        assert!(!out_dir.exists(), "引擎出错也要把明文目录删掉");
        let _ = fs::remove_dir_all(&root);
    }
}
