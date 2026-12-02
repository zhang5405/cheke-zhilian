//! 标签抽取：把一个客户的聊天记录交给模型，拿回五层标签和画像摘要。规划 2.2 节。
//!
//! 每条标签都要带原文证据。模型给的行号要和那一行的内容对得上才信它的引文；
//! 对不上就拿引文去聊天记录里找。存进库的证据永远指向库里真实存在的那条消息。

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use serde::Serialize;
use serde_json::Value;

use crate::{
    ai::{self, CallError, ChatOutcome},
    db::{ChatLine, Db},
    models::{Endpoint, UsageRecord},
    tags::{category_of, NewTag, ProfileUpdate},
};

/// 一次最多让模型读多少字的聊天记录。超了就只给最新的那些
const MAX_TRANSCRIPT_CHARS: usize = 80_000;
/// 单条消息最多给模型看多少字。转发过来的长文没有分析的必要
const MAX_MESSAGE_CHARS: usize = 500;
/// 一个客户最多留多少条标签
const MAX_TAGS: usize = 40;
/// 输出不是合格的 JSON 时，最多再让模型重写几次
const JSON_REWRITES: u32 = 2;

/// 同一时间只跑一个抽取任务
static RUNNING: AtomicBool = AtomicBool::new(false);
/// 用户点了「停止」。当前这个客户做完就停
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

pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

pub type OnEvent = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedItem {
    pub id: i64,
    pub name: String,
    pub message: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractSummary {
    /// 分析成功了的客户数
    pub done: usize,
    pub failed: Vec<FailedItem>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    /// 其中花在模型「思考」上的
    pub reasoning_tokens: i64,
    pub seconds: u64,
    /// 等模型回应一共花了多久
    pub model_ms: i64,
    pub cancelled: bool,
    /// 配置出了问题（key 不对、余额不足……），后面的人没再分析。这里是原因
    pub stopped_early: Option<String>,
    pub model: String,
    /// 用的是哪套模型配置
    pub provider: String,
}

const SYSTEM_PROMPT: &str = r#"你是一名经验丰富的二手车销售助理。下面给你一段微信聊天记录，一方是卖车的销售（记作「我」），另一方是客户（记作「对方」）。请你整理出这位客户的画像和标签，销售要靠它决定接下来怎么跟进。

判断时守住这几条：
1. 只用聊天记录里的事实。看不出来的就不要输出那条标签，不要编。
2. 「我」是销售，「对方」是客户。客户自己说的话才算数；销售的介绍、报价、追问，不能当成客户的态度。
3. 每条标签都要带证据：evidence_ids 填原话所在那一行开头方括号里的编号，evidence_text 照抄那句原话，不要改写。
4. confidence 是你对这条标签的把握，0 到 1。客户原话明确说过的给 0.85 以上；要从几处线索合起来才看得出的给 0.5 到 0.8；低于 0.5 的不要输出。
5. 时间要打折：客户几个月前说要买、之后再没提过，不能算近期要买。

tags 里每一项的 key 只能用下面这些，用得上的才输出；value 用简短的中文：
- intent_level：意向等级，只能填 A、B、C、D。A＝一个月内明确要买，在谈具体的车或价格；B＝需求清楚，还在看、在比较；C＝问过聊过，但不急或者态度含糊；D＝明确不买了、已在别处买好，或者只是闲聊。
- buy_time：打算什么时候买，如「一个月内」「年底前」。
- decision_role：谁拍板，如「本人」「要和爱人商量」「替孩子看」。
- budget：预算，尽量写成「8-10万」「12万左右」「10万以内」这种带数字的。
- brand_pref：点名过、问过、看过的车型或品牌，多个用顿号分开。
- body_pref：车型类别，如「轿车」「SUV」「MPV」「面包车」。
- usage：主要用途，如「家用代步」「跑网约车」「拉货」。
- new_or_used：对车龄、里程、新旧的要求，如「里程别超过十万公里」。
- trade_in：有没有旧车要置换。
- finance：需不需要贷款或分期。
- sensitive_point：最在意的点，如「油耗」「空间」「价格」「车况」。在意几样就输出几项。
- resistance：顾虑、犹豫的原因，或者上次没谈成的原因。有几条输出几项。
- viewed_cars：聊到过的具体的车（销售发过的、客户看过的）。
- active_hours：客户回消息多的时段，如「晚上」「工作日白天」。
- gender、age_band、occupation、city：记录里明确透露了才填。age_band 写成「30岁上下」「50岁以上」。

另外还要输出：
- summary：三四句话，写给销售看的画像——客户是谁、想要什么、最在意什么、聊到了哪一步、接下来可以怎么跟。直接用「他」或「她」称呼客户。
- budget_wan：预算换算成以万元为单位的数字区间，如 {"min": 8, "max": 10}。客户没说过预算，或者换不成数字时，填 null。

只输出一个 JSON 对象，前后不要加任何解释，也不要用代码块包起来。格式是这样：
{"summary": "……", "budget_wan": {"min": 8, "max": 10}, "tags": [{"key": "intent_level", "value": "B", "confidence": 0.9, "evidence_ids": [12, 40], "evidence_text": "想找台八万以内的SUV"}]}"#;

/// 一个客户没分析成的原因。`Customer` 是这个人自己的问题，接着分析下一个；
/// `Global` 是配置或网络的问题，后面的人一样会失败，干脆停下
enum Failure {
    Customer(String),
    Global(CallError),
}

struct Usage {
    prompt_tokens: i64,
    completion_tokens: i64,
    reasoning_tokens: i64,
    latency_ms: i64,
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// 逐个客户分析。一个客户一次事务，中途停下时已经分析完的都算数。
/// 单个客户因为限流失败以后，再等几分钟试它一次。这几档都用完了还不行，才停
const LONG_WAIT_MINUTES: [u64; 2] = [2, 5];

/// 开始之前估一估：按以前分析过的客户平均每个用多久
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    /// 每个客户大概多少毫秒
    pub per_customer_ms: f64,
    /// 按几条记录算的
    pub based_on: usize,
    /// false：没有逐个客户的记录，是按调用记录粗估的
    pub exact: bool,
}

pub fn estimate(db: &Db) -> Option<Estimate> {
    let row: Option<(Option<f64>, i64)> = db
        .con
        .query_row(
            "SELECT AVG(profile_ms), COUNT(*) FROM customers WHERE profile_ms IS NOT NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    if let Some((Some(avg), count)) = row.filter(|(_, count)| *count > 0) {
        return Some(Estimate { per_customer_ms: avg.max(1_000.0), based_on: count as usize, exact: true });
    }
    // 老记录：按调用记录粗估。一个客户一般调一次模型，偶尔重写一次，所以乘 1.2
    let row: Option<(Option<f64>, i64)> = db
        .con
        .query_row(
            "SELECT AVG(latency_ms), COUNT(*) FROM usage_logs
              WHERE task = 'extract' AND ok = 1 AND latency_ms > 0
                AND created_at > strftime('%Y-%m-%dT%H:%M:%S', 'now', '-30 days')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    row.filter(|(_, count)| *count > 0).and_then(|(avg, count)| {
        avg.map(|avg| Estimate { per_customer_ms: (avg * 1.2).max(1_000.0), based_on: count as usize, exact: false })
    })
}

/// 按最近一条消息的时间排，最近的在前。一批中途停了，先分析完的正是最该看的
fn by_recency(db: &Db, ids: &[i64]) -> Vec<i64> {
    let mut order: Vec<(String, i64)> = ids
        .iter()
        .map(|id| {
            let last: Option<String> = db
                .con
                .query_row("SELECT MAX(sent_at) FROM messages WHERE customer_id = ?1", [id], |r| r.get(0))
                .unwrap_or(None);
            (last.unwrap_or_default(), *id)
        })
        .collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    order.into_iter().map(|(_, id)| id).collect()
}

/// 长等待要等多少秒。调试构建和测试构建里设了 `CHEKE_TEST_SHORT_WAITS` 就只等几秒，端到端测试用
fn long_wait_seconds(minutes: u64) -> u64 {
    #[cfg(cheke_test_hooks)]
    if std::env::var_os("CHEKE_TEST_SHORT_WAITS").is_some() {
        return minutes;
    }
    minutes * 60
}

/// 一秒一醒地等，等人点停。等完了回 true
fn wait_or_cancel(seconds: u64) -> bool {
    for _ in 0..seconds {
        if CANCEL.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    true
}

/// 分析一个客户：回用量。测试里换成假的
type Analyze<'a> = &'a mut dyn FnMut(i64, usize) -> Result<(Usage, usize), Failure>;
/// 等多少秒。等人点停会提前回 false。测试里不真等
type Wait<'a> = &'a mut dyn FnMut(u64) -> bool;

/// 这一批怎么跑：先分析谁、每个人叫什么
struct Plan {
    order: Vec<i64>,
    names: std::collections::HashMap<i64, String>,
}

fn plan(db: &Db, ids: &[i64]) -> Plan {
    Plan {
        names: ids
            .iter()
            .filter_map(|id| db.customer_name(*id).ok().flatten().map(|name| (*id, name)))
            .collect(),
        order: by_recency(db, ids),
    }
}

pub fn run(db: &mut Db, ids: &[i64], endpoint: &Endpoint, on_event: OnEvent) -> Result<ExtractSummary, String> {
    let plan = plan(db, ids);
    let total = plan.order.len();
    let emitter = on_event.clone();
    let mut analyze = |customer_id: i64, index: usize| {
        extract_one(db, customer_id, endpoint, &emitter, index, total)
    };
    run_with(&plan, endpoint, &mut analyze, &mut wait_or_cancel, on_event)
}

fn run_with(
    plan: &Plan,
    endpoint: &Endpoint,
    analyze: Analyze,
    wait: Wait,
    on_event: OnEvent,
) -> Result<ExtractSummary, String> {
    let started = Instant::now();
    let order = &plan.order;
    let total = order.len();
    let mut summary = ExtractSummary {
        model: endpoint.routing.model_name.clone(),
        provider: endpoint.provider_name.clone(),
        ..ExtractSummary::default()
    };
    let mut index = 0;
    // 连着几个客户都是因为限流、超时这类「等得起」的原因失败的
    let mut transient_in_a_row = 0;
    while index < total {
        let id = order[index];
        if CANCEL.load(Ordering::SeqCst) {
            summary.cancelled = true;
            break;
        }
        let name = plan.names.get(&id).cloned().unwrap_or_default();
        on_event(serde_json::json!({ "phase": "working", "done": index, "total": total, "id": id, "name": name }));
        match analyze(id, index) {
            Ok((usage, _)) => {
                summary.done += 1;
                summary.prompt_tokens += usage.prompt_tokens;
                summary.completion_tokens += usage.completion_tokens;
                summary.reasoning_tokens += usage.reasoning_tokens;
                summary.model_ms += usage.latency_ms;
                transient_in_a_row = 0;
                index += 1;
            }
            Err(Failure::Customer(message)) => {
                summary.failed.push(FailedItem { id, name, message });
                index += 1;
            }
            Err(Failure::Global(e))
                if matches!(e, CallError::Transient(_)) && (transient_in_a_row as usize) < LONG_WAIT_MINUTES.len() =>
            {
                // 限流、超时：不是这个客户的问题，是模型那边忙。多等一阵，再试他一次
                let minutes = LONG_WAIT_MINUTES[transient_in_a_row as usize];
                transient_in_a_row += 1;
                let seconds = long_wait_seconds(minutes);
                on_event(serde_json::json!({
                    "phase": "retry", "id": id, "done": index, "total": total,
                    "message": format!("模型那边一直在限流，这次多等 {minutes} 分钟。"),
                    "waitSec": seconds,
                }));
                if !wait(seconds) {
                    summary.cancelled = true;
                    break;
                }
            }
            Err(Failure::Global(e)) => {
                let rate_limited = matches!(e, CallError::Transient(_));
                let message = if rate_limited {
                    format!(
                        "连着 {} 个客户都卡在模型那边限流，先停了。过一会儿点「继续分析剩下的」接着来。",
                        transient_in_a_row + 1
                    )
                } else {
                    e.message()
                };
                summary.failed.push(FailedItem { id, name, message: message.clone() });
                summary.stopped_early = Some(message);
                break;
            }
        }
    }
    summary.seconds = started.elapsed().as_secs();
    on_event(serde_json::json!({ "phase": "finished", "done": summary.done, "total": total }));
    Ok(summary)
}

#[allow(clippy::too_many_arguments)]
fn extract_one(
    db: &mut Db,
    customer_id: i64,
    endpoint: &Endpoint,
    on_event: &OnEvent,
    done: usize,
    total: usize,
) -> Result<(Usage, usize), Failure> {
    let started = Instant::now();
    let db_err = |e: rusqlite::Error| Failure::Global(CallError::Fatal(format!("读写数据库出错：{e}")));
    let lines = db.customer_messages(customer_id).map_err(db_err)?;
    if lines.is_empty() {
        return Err(Failure::Customer("这个客户还没有聊天记录，先导入再说".into()));
    }
    let (text, skipped) = transcript(&lines);
    let shown = &lines[skipped..];
    let user = user_prompt(shown, &text, skipped);

    let mut usage = Usage { prompt_tokens: 0, completion_tokens: 0, reasoning_tokens: 0, latency_ms: 0 };
    let mut fix_me = String::new();
    for _ in 0..=JSON_REWRITES {
        let attempt = ai::chat_json(endpoint, SYSTEM_PROMPT, &format!("{user}{fix_me}"), &mut |what, wait| {
            // 限流了：说一声在等，免得用户以为卡死了
            on_event(serde_json::json!({
                "phase": "retry", "id": customer_id, "message": what, "waitSec": wait,
                "done": done, "total": total,
            }));
        });
        let outcome = match attempt {
            Ok(outcome) => outcome,
            Err(e) => {
                log(db, endpoint, None, false);
                return Err(Failure::Global(e));
            }
        };
        log(db, endpoint, Some(&outcome), true);
        usage.prompt_tokens += outcome.prompt_tokens;
        usage.completion_tokens += outcome.completion_tokens;
        usage.reasoning_tokens += outcome.reasoning_tokens;
        usage.latency_ms += outcome.latency_ms;
        match parse_extraction(&outcome.content) {
            Ok(extraction) => {
                let (mut profile, count) = build_profile(extraction, shown, &lines, skipped);
                profile.model = endpoint.routing.model_name.clone();
                db.save_profile(customer_id, &profile, &now_iso()).map_err(db_err)?;
                // 记下这一个用了多久，下次开始前好估时间。记不上也不碍事
                let _ = db.con.execute(
                    "UPDATE customers SET profile_ms = ?2 WHERE id = ?1",
                    rusqlite::params![customer_id, started.elapsed().as_millis() as i64],
                );
                return Ok((usage, count));
            }
            Err(message) => {
                fix_me = format!(
                    "\n\n注意：你上一次的输出没法用（{message}）。请重新输出，只输出一个符合约定格式的 JSON 对象。"
                );
            }
        }
    }
    Err(Failure::Customer(format!("模型连着 {} 次都没给出能用的结果", JSON_REWRITES + 1)))
}

fn log(db: &Db, endpoint: &Endpoint, outcome: Option<&ChatOutcome>, ok: bool) {
    let _ = db.log_usage(
        &UsageRecord {
            task: endpoint.routing.task.clone(),
            provider_id: endpoint.provider_id,
            model_name: endpoint.routing.model_name.clone(),
            prompt_tokens: outcome.map_or(0, |o| o.prompt_tokens),
            completion_tokens: outcome.map_or(0, |o| o.completion_tokens),
            latency_ms: outcome.map_or(0, |o| o.latency_ms),
            ok,
        },
        endpoint,
        &now_iso(),
    );
}

/// ISO 时间 →「2026-03-02 14:21」。格式不对就原样给
fn short_time(iso: &str) -> String {
    match iso.get(..16) {
        Some(head) if head.as_bytes().get(10) == Some(&b'T') => head.replace('T', " "),
        _ => iso.to_string(),
    }
}

/// 一行的「谁说的」。转写出来的语音要标明可能有错
fn who(line: &ChatLine) -> &'static str {
    if line.sender == "me" {
        "我"
    } else if line.voice.as_ref().is_some_and(|v| !v.transcript.is_empty()) {
        "对方（语音转写，可能有错）"
    } else {
        "对方"
    }
}

/// 把聊天记录拼成给模型看的文本。每一行带着这条消息在库里的编号，模型靠它指认证据。
/// 太长时丢掉最早的，返回丢了多少条
fn transcript(lines: &[ChatLine]) -> (String, usize) {
    let mut parts: Vec<String> = Vec::with_capacity(lines.len());
    let mut total = 0;
    let mut dropped = 0;
    for line in lines {
        let mut content = line.content.replace(['\n', '\r'], " ");
        if content.chars().count() > MAX_MESSAGE_CHARS {
            content = content.chars().take(MAX_MESSAGE_CHARS).collect::<String>() + "…";
        }
        let text = format!("[{}] {} {}: {}", line.local_id, short_time(&line.sent_at), who(line), content);
        total += text.len() + 1;
        parts.push(text);
        while total > MAX_TRANSCRIPT_CHARS && parts.len() > 1 {
            total -= parts.remove(0).len() + 1;
            dropped += 1;
        }
    }
    (parts.join("\n"), dropped)
}

fn user_prompt(lines: &[ChatLine], text: &str, skipped: usize) -> String {
    let first = lines.first().map(|l| short_time(&l.sent_at)).unwrap_or_default();
    let last = lines.last().map(|l| short_time(&l.sent_at)).unwrap_or_default();
    let when = if first == last { format!("都在 {first}") } else { format!("从 {first} 到 {last}") };
    format!(
        "{}聊天记录（共 {} 条，{}；每行开头方括号里的数字是这一行的编号）：\n{text}\n\n请输出这位客户的画像和标签。",
        if skipped > 0 { format!("这位客户还有更早的 {skipped} 条消息没有放进来，下面是最新的部分。\n") } else { String::new() },
        lines.len(),
        when,
    )
}

#[derive(Debug)]
struct RawTag {
    key: String,
    value: String,
    confidence: Option<f64>,
    ids: Vec<i64>,
    quote: String,
}

#[derive(Debug)]
struct Extraction {
    summary: String,
    /// 预算区间（万元）
    budget: Option<(f64, f64)>,
    tags: Vec<RawTag>,
}

fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "是" } else { "否" }.to_string()),
        _ => None,
    }
}

/// 模型的输出 → 结构。只看形状对不对，证据是否可信是后面的事
fn parse_extraction(text: &str) -> Result<Extraction, String> {
    let json = ai::extract_json_object(text).ok_or("输出里找不到 JSON")?;
    let v: Value = serde_json::from_str(json).map_err(|e| format!("JSON 解析不了：{e}"))?;
    let summary = v.pointer("/summary").and_then(as_text).ok_or("缺 summary（画像摘要）")?;
    let budget = v
        .pointer("/budget_wan/min")
        .and_then(Value::as_f64)
        .zip(v.pointer("/budget_wan/max").and_then(Value::as_f64))
        .filter(|(min, max)| *min >= 0.0 && *max > 0.0 && *max <= 1000.0);
    let tags = match v.get("tags") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|t| {
                Some(RawTag {
                    key: t.get("key")?.as_str()?.trim().to_ascii_lowercase(),
                    value: as_text(t.get("value")?)?,
                    // 有的模型把把握写成 90 这种百分数
                    confidence: t.get("confidence").and_then(Value::as_f64).map(|c| if c > 1.0 { c / 100.0 } else { c }),
                    ids: t
                        .get("evidence_ids")
                        .and_then(Value::as_array)
                        .map(|ids| ids.iter().filter_map(|i| i.as_i64().or_else(|| i.as_str().and_then(|s| s.parse().ok()))).collect())
                        .unwrap_or_default(),
                    quote: t.get("evidence_text").and_then(Value::as_str).unwrap_or("").trim().to_string(),
                })
            })
            .collect(),
        _ => return Err("缺 tags（标签列表）".into()),
    };
    Ok(Extraction { summary, budget, tags })
}

/// 只留下文字和数字，不分大小写。用来比对引文和原话
fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

struct Evidence {
    message_id: i64,
    time: String,
    /// 模型引的原话。和那条消息对不上时是 None，界面上就直接看原话
    quote: Option<String>,
}

/// 找到这条标签的证据在库里的哪一条消息上
fn locate_evidence(ids: &[i64], quote: &str, lines: &[ChatLine]) -> Option<Evidence> {
    let by_id: HashMap<i64, &ChatLine> = lines.iter().map(|l| (l.local_id, l)).collect();
    let wanted = normalize(quote);
    let matches = |line: &ChatLine| {
        let content = normalize(&line.content);
        // 引文是原话的一部分，或者原话本来就比引文短
        content.contains(&wanted) || (content.chars().count() >= 4 && wanted.contains(&content))
    };
    // ① 行号在，那一行又和引文对得上：最好
    for id in ids {
        if let Some(line) = by_id.get(id) {
            if !wanted.is_empty() && matches(line) {
                return Some(Evidence { message_id: *id, time: line.sent_at.clone(), quote: Some(quote.to_string()) });
            }
        }
    }
    // ② 行号对不上，但引文确实在某一行里
    if wanted.chars().count() >= 4 {
        if let Some(line) = lines.iter().find(|l| matches(l)) {
            return Some(Evidence { message_id: line.local_id, time: line.sent_at.clone(), quote: Some(quote.to_string()) });
        }
    }
    // ③ 只信行号：引文对不上就不存引文，免得界面上展示一句原话里没有的话
    ids.iter().find(|id| by_id.contains_key(id)).map(|id| Evidence {
        message_id: *id,
        time: by_id[id].sent_at.clone(),
        quote: None,
    })
}

/// 模型的输出 → 要写进库的标签和画像。返回（画像，标签条数）
fn build_profile(extraction: Extraction, shown: &[ChatLine], all: &[ChatLine], skipped: usize) -> (ProfileUpdate, usize) {
    let mut tags: Vec<NewTag> = Vec::new();
    let mut sorted = extraction.tags;
    sorted.sort_by(|a, b| b.confidence.unwrap_or(0.0).total_cmp(&a.confidence.unwrap_or(0.0)));
    for raw in sorted {
        if tags.len() >= MAX_TAGS {
            break;
        }
        let known = category_of(&raw.key) != "其他";
        let evidence = locate_evidence(&raw.ids, &raw.quote, shown);
        // 模型自己起的 key 必须有证据，不然等于让它随便编
        if !known && evidence.is_none() {
            continue;
        }
        let value = if raw.key == "intent_level" {
            match raw.value.trim().to_ascii_uppercase().as_str() {
                "A" | "B" | "C" | "D" => raw.value.trim().to_ascii_uppercase(),
                _ => continue,
            }
        } else {
            raw.value
        };
        tags.push(NewTag {
            key: raw.key,
            value,
            confidence: raw.confidence,
            evidence_message_id: evidence.as_ref().map(|e| e.message_id),
            evidence_time: evidence.as_ref().map(|e| e.time.clone()),
            evidence_text: evidence.and_then(|e| e.quote),
            source: "model",
        });
    }

    // 断联天数不用模型算，程序自己算更准
    let last = all.last().and_then(|l| chrono::DateTime::parse_from_rfc3339(&l.sent_at).ok());
    if let Some(last) = last {
        let days = (chrono::Local::now() - last.with_timezone(&chrono::Local)).num_days().max(0);
        tags.push(NewTag {
            key: "inactive_days".into(),
            value: format!("{days} 天"),
            confidence: Some(1.0),
            evidence_message_id: None,
            evidence_text: None,
            evidence_time: None,
            source: "rule",
        });
    }

    let profile = ProfileUpdate {
        summary: extraction.summary,
        budget: extraction.budget,
        note: if skipped > 0 { format!("只分析了最近 {} 条（一共 {} 条）", shown.len(), all.len()) } else { String::new() },
        model: String::new(),
        tags,
    };
    let count = profile.tags.len();
    (profile, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::VoiceInfo;

    fn line(id: i64, sent_at: &str, sender: &str, content: &str) -> ChatLine {
        ChatLine {
            local_id: id,
            sent_at: sent_at.into(),
            sender: sender.into(),
            sender_name: String::new(),
            msg_type: "text".into(),
            content: content.into(),
            media_type: "none".into(),
            voice: None,
        }
    }

    const LINES: [(&str, &str, &str); 4] = [
        ("2026-03-02T14:20:00+08:00", "them", "你好，在吗"),
        ("2026-03-02T14:21:00+08:00", "them", "想找台八万以内的SUV，家里两个娃，空间要大"),
        ("2026-03-02T14:22:00+08:00", "me", "在的，有一台哈弗H6"),
        ("2026-03-02T14:23:00+08:00", "them", "主要怕油耗高，我跑网约车的"),
    ];

    fn lines() -> Vec<ChatLine> {
        LINES.iter().enumerate().map(|(i, (at, who, text))| line(100 + i as i64, at, who, text)).collect()
    }

    #[test]
    fn every_line_carries_its_database_id_and_a_short_time() {
        let (text, dropped) = transcript(&lines());
        assert_eq!(dropped, 0);
        let rows: Vec<&str> = text.lines().collect();
        assert_eq!(rows.len(), 4);
        assert!(rows[1].starts_with("[101] 2026-03-02 14:21 对方: 想找台八万以内"), "{}", rows[1]);
        assert!(rows[2].contains(" 我: 在的"), "{}", rows[2]);
    }

    #[test]
    fn the_oldest_messages_are_dropped_when_the_chat_is_too_long() {
        let many: Vec<ChatLine> = (0..3000)
            .map(|i| line(i, "2026-01-01T10:00:00+08:00", "them", "这是一句不长不短的测试消息，用来把记录撑长"))
            .collect();
        let (text, dropped) = transcript(&many);
        assert!(dropped > 0, "3000 条应该超过了上限");
        assert!(text.chars().count() <= MAX_TRANSCRIPT_CHARS + 200);
        assert!(text.starts_with(&format!("[{dropped}] ")), "丢掉的应该是最早的那些");
        assert!(text.trim_end().ends_with("撑长"));
    }

    /// 三个客户，最后一条消息一个比一个早；回各自的 id
    fn customers_by_recency(db: &mut Db) -> Vec<i64> {
        use crate::db::{CustomerRow, NewMessage};
        let mut ids = Vec::new();
        for (name, days_ago) in [("最久", 30), ("居中", 5), ("最近", 1)] {
            let now = chrono::Local::now();
            let at = (now - chrono::TimeDelta::try_days(days_ago).unwrap()).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let (id, _) = db
                .import_contact(
                    &format!("wxid_{name}"),
                    &CustomerRow { name: name.into(), nickname: String::new(), remark: String::new(), is_group: false },
                    vec![NewMessage {
                        local_id: Some(1), sender: "them".into(), sender_name: String::new(), sent_at: at.clone(),
                        msg_type: "text".into(), content: "你好".into(), content_hash: format!("h_{name}"),
                        media_type: "none".into(), voice: None, media: None,
                    }],
                    Some(&format!("rowid:{name}")),
                    &at,
                )
                .unwrap();
            ids.push(id);
        }
        ids
    }

    fn ok_usage() -> Result<(Usage, usize), Failure> {
        Ok((Usage { prompt_tokens: 10, completion_tokens: 5, reasoning_tokens: 0, latency_ms: 100 }, 0))
    }

    fn test_endpoint() -> Endpoint {
        Endpoint {
            provider_name: "假".into(),
            provider_id: None,
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key: None,
            extra_json: Default::default(),
            price_in: None,
            price_out: None,
            routing: crate::models::Routing {
                task: "extract".into(), provider_id: None, model_name: "fake".into(), temperature: 0.0,
                max_tokens: 0, timeout_sec: 10, retries: 0, engine: String::new(),
            },
        }
    }

    fn temp_db(name: &str) -> Db {
        let path = crate::testutil::temp(format!("cheke_extract_test_{name}.db"));
        let _ = std::fs::remove_file(&path);
        Db::open(&path, &[17; 32]).unwrap()
    }

    #[test]
    fn the_most_recently_active_customer_is_analyzed_first() {
        let mut db = temp_db("order");
        let ids = customers_by_recency(&mut db);
        let mut seen = Vec::new();
        let endpoint = test_endpoint();
        let summary = run_with(
            &plan(&db, &ids), &endpoint,
            &mut |id, _| {
                seen.push(id);
                ok_usage()
            },
            &mut |_| true,
            std::sync::Arc::new(|_| {}),
        )
        .unwrap();
        assert_eq!(seen, vec![ids[2], ids[1], ids[0]], "最近聊过的排前面");
        assert_eq!(summary.done, 3);
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_extract_test_order.db"));
    }

    #[test]
    fn rate_limiting_waits_longer_before_giving_up_and_then_stops() {
        let mut db = temp_db("ratelimit");
        let ids = customers_by_recency(&mut db);
        let endpoint = test_endpoint();
        let events: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> = Default::default();
        let sink = {
            let events = events.clone();
            std::sync::Arc::new(move |e: serde_json::Value| {
                if let Ok(mut list) = events.lock() {
                    list.push(e);
                }
            })
        };

        // 每个客户第一次都因为限流失败，第二次成功：该多等一阵再试，最后全分析完
        let attempts = std::cell::RefCell::new(Vec::new());
        let waits = std::cell::RefCell::new(Vec::new());
        let summary = run_with(
            &plan(&db, &ids), &endpoint,
            &mut |id, _| {
                attempts.borrow_mut().push(id);
                let first = attempts.borrow().iter().filter(|x| **x == id).count() == 1;
                if first {
                    Err(Failure::Global(CallError::Transient("模型那边限流了".into())))
                } else {
                    ok_usage()
                }
            },
            &mut |seconds| {
                waits.borrow_mut().push(seconds);
                true
            },
            sink.clone(),
        )
        .unwrap();
        assert_eq!(summary.done, 3, "限流一次不该丢下这个客户");
        assert_eq!(summary.failed.len(), 0);
        assert_eq!(*waits.borrow(), vec![120, 120, 120], "每个人都是先多等 2 分钟再试一次");
        assert!(
            events.lock().unwrap().iter().any(|e| e["phase"] == "retry" && e["waitSec"] == 120),
            "界面上要说在等"
        );

        // 一直限流：等 2 分钟、5 分钟各试一次，第三个客户还这样就停
        attempts.borrow_mut().clear();
        waits.borrow_mut().clear();
        let summary = run_with(
            &plan(&db, &ids), &endpoint,
            &mut |id, _| {
                attempts.borrow_mut().push(id);
                Err(Failure::Global(CallError::Transient("模型那边限流了".into())))
            },
            &mut |seconds| {
                waits.borrow_mut().push(seconds);
                true
            },
            std::sync::Arc::new(|_| {}),
        )
        .unwrap();
        assert_eq!(summary.done, 0);
        assert_eq!(*waits.borrow(), vec![120, 300], "先等 2 分钟再等 5 分钟，第三个就不等了");
        let stopped = summary.stopped_early.unwrap();
        assert!(stopped.contains("连着 3 个客户") && stopped.contains("继续分析剩下的"), "{stopped}");

        // 配置不对这种错：不等，第一条就停
        let mut waits2 = Vec::new();
        let summary = run_with(
            &plan(&db, &ids), &endpoint,
            &mut |_, _| Err(Failure::Global(CallError::Fatal("API key 不对".into()))),
            &mut |seconds| {
                waits2.push(seconds);
                true
            },
            std::sync::Arc::new(|_| {}),
        )
        .unwrap();
        assert_eq!((summary.done, summary.stopped_early.as_deref()), (0, Some("API key 不对")));
        assert!(waits2.is_empty(), "配置不对不该傻等");

        // 等的时候有人点停
        let summary = run_with(
            &plan(&db, &ids), &endpoint,
            &mut |_, _| Err(Failure::Global(CallError::Transient("限流".into()))),
            &mut |_| false,
            std::sync::Arc::new(|_| {}),
        )
        .unwrap();
        assert!(summary.cancelled);
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_extract_test_ratelimit.db"));
    }

    #[test]
    fn the_estimate_uses_per_customer_records_first() {
        let mut db = temp_db("estimate");
        assert!(estimate(&db).is_none(), "什么都没有就估不了");
        let ids = customers_by_recency(&mut db);
        let endpoint = test_endpoint();
        // 假的分析各花 2 秒、4 秒、6 秒——run_with 里不经过 extract_one，所以这里手动写上用时
        for (i, id) in ids.iter().enumerate() {
            db.con.execute("UPDATE customers SET profile_ms = ?2 WHERE id = ?1", rusqlite::params![id, 2000 * (i as i64 + 1)]).unwrap();
        }
        let got = estimate(&db).unwrap();
        assert!(got.exact);
        assert_eq!(got.based_on, 3);
        assert!((got.per_customer_ms - 4000.0).abs() < 1.0, "{}", got.per_customer_ms);
        let _ = endpoint;
        // 老库：没有逐个的记录，按调用记录粗估
        let old = temp_db("estimate_old");
        let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        old.log_usage(
            &crate::models::UsageRecord {
                task: "extract".into(), provider_id: None, model_name: "m".into(), prompt_tokens: 100,
                completion_tokens: 10, latency_ms: 10_000, ok: true,
            },
            &test_endpoint(),
            &now,
        )
        .unwrap();
        let got = estimate(&old).unwrap();
        assert!(!got.exact);
        assert!((got.per_customer_ms - 12_000.0).abs() < 1.0, "调用记录 × 1.2：{}", got.per_customer_ms);
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_extract_test_estimate.db"));
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_extract_test_estimate_old.db"));
    }

    #[test]
    fn voice_transcripts_are_flagged_and_line_breaks_are_flattened() {
        let mut voice = line(7, "2026-03-02T14:20:00+08:00", "them", "明天下午过来");
        voice.voice = Some(VoiceInfo { duration_sec: 3.2, transcript: "明天下午过来".into() });
        let multi = line(8, "2026-03-02T14:21:00+08:00", "me", "第一行\n第二行");
        let (text, _) = transcript(&[voice, multi]);
        assert!(text.contains("[7] 2026-03-02 14:20 对方（语音转写，可能有错）: 明天下午过来"));
        assert!(text.contains("[8] 2026-03-02 14:21 我: 第一行 第二行"));
    }

    #[test]
    fn model_output_is_parsed_even_when_wrapped_in_a_code_fence() {
        let text = "好的，结果如下：\n```json\n{\"summary\": \"想买八万以内SUV的网约车司机\", \"budget_wan\": {\"min\": 6, \"max\": 8}, \"tags\": [{\"key\": \"intent_level\", \"value\": \"b\", \"confidence\": 90, \"evidence_ids\": [\"101\"], \"evidence_text\": \"想找台八万以内的SUV\"}]}\n```";
        let extraction = parse_extraction(text).expect("应该能解析");
        assert_eq!(extraction.summary, "想买八万以内SUV的网约车司机");
        assert_eq!(extraction.budget, Some((6.0, 8.0)));
        assert_eq!(extraction.tags.len(), 1);
        assert_eq!(extraction.tags[0].key, "intent_level");
        assert_eq!(extraction.tags[0].confidence, Some(0.9), "写成 90 的要换成 0.9");
        assert_eq!(extraction.tags[0].ids, vec![101], "编号写成文字也要认");
    }

    #[test]
    fn output_without_a_summary_or_tags_is_rejected() {
        assert!(parse_extraction("没有 json").is_err());
        assert!(parse_extraction(r#"{"tags": []}"#).unwrap_err().contains("summary"));
        assert!(parse_extraction(r#"{"summary": "只有摘要"}"#).unwrap_err().contains("tags"));
    }

    #[test]
    fn evidence_must_point_at_a_real_line_and_quotes_must_match_it() {
        let lines = lines();
        // 行号和引文都对：留引文
        let good = locate_evidence(&[101], "想找台八万以内的SUV", &lines).unwrap();
        assert_eq!((good.message_id, good.quote.as_deref()), (101, Some("想找台八万以内的SUV")));
        assert!(good.time.starts_with("2026-03-02T14:21"));

        // 行号给错了，但引文是真的：按引文找回来
        let fixed = locate_evidence(&[103], "我跑网约车的", &lines).unwrap();
        assert_eq!(fixed.message_id, 103);
        assert_eq!(fixed.quote.as_deref(), Some("我跑网约车的"));

        // 行号是真的，引文却是编的：只留行号，不留引文
        let misquoted = locate_evidence(&[102], "这句原话里根本没有", &lines).unwrap();
        assert_eq!(misquoted.message_id, 102);
        assert_eq!(misquoted.quote, None);

        // 行号不存在，引文也找不到：没有证据
        assert!(locate_evidence(&[999], "无中生有的一句话", &lines).is_none());
    }

    #[test]
    fn invented_keys_need_evidence_and_a_bad_intent_level_is_dropped() {
        let shown = lines();
        let extraction = Extraction {
            summary: "画像".into(),
            budget: None,
            tags: vec![
                RawTag { key: "has_kids".into(), value: "两个孩子".into(), confidence: Some(0.9), ids: vec![101], quote: "家里两个娃".into() },
                RawTag { key: "lucky_number".into(), value: "8".into(), confidence: Some(0.9), ids: vec![], quote: String::new() },
                RawTag { key: "intent_level".into(), value: "E".into(), confidence: Some(0.9), ids: vec![100], quote: "你好".into() },
                RawTag { key: "intent_level".into(), value: "b".into(), confidence: Some(0.7), ids: vec![101], quote: "想找台八万以内的SUV".into() },
            ],
        };
        let (profile, count) = build_profile(extraction, &shown, &shown, 0);
        let keys: Vec<&str> = profile.tags.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, vec!["has_kids", "intent_level", "inactive_days"], "没证据的自创 key 和不合格的意向等级都要丢掉");
        assert_eq!(count, 3);
        let level = profile.tags.iter().find(|t| t.key == "intent_level").unwrap();
        assert_eq!(level.value, "B");
        assert_eq!(profile.tags[0].evidence_message_id, Some(101));
        assert!(profile.note.is_empty(), "没有截断就不写说明");
    }

    #[test]
    fn a_truncated_chat_is_noted_and_the_stalest_day_is_a_rule_tag() {
        let all = lines();
        let extraction = Extraction { summary: "画像".into(), budget: Some((8.0, 10.0)), tags: vec![] };
        let (profile, _) = build_profile(extraction, &all[1..], &all, 1);
        assert_eq!(profile.note, "只分析了最近 3 条（一共 4 条）");
        assert_eq!(profile.budget, Some((8.0, 10.0)));
        let rule = profile.tags.iter().find(|t| t.source == "rule").unwrap();
        assert_eq!(rule.key, "inactive_days");
        assert!(rule.value.ends_with(" 天"));
    }

    /// 对着真实的模型跑一遍，只发上面那四句虚构的聊天。会花钱（很少），所以默认不跑。
    /// 要跑先设好 key，再执行：cargo test --lib real_model -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_model_extracts_tags_from_a_fictional_chat() {
        let Ok(key) = std::env::var("CHEKE_TEST_API_KEY") else {
            panic!("没设 CHEKE_TEST_API_KEY，这个测试不跑");
        };
        let endpoint = crate::models::Endpoint {
            provider_name: "测试".into(),
            provider_id: None,
            base_url: "https://open.bigmodel.cn/api/paas/v4".into(),
            api_key: Some(key),
            extra_json: serde_json::from_str(r#"{"thinking": {"type": "disabled"}}"#).unwrap(),
            price_in: None,
            price_out: None,
            routing: crate::models::Routing {
                task: "extract".into(),
                provider_id: None,
                model_name: "GLM-4.7-Flash".into(),
                temperature: 0.1,
                max_tokens: 4096,
                timeout_sec: 120,
                retries: 4,
                engine: String::new(),
            },
        };
        let lines = lines();
        let (text, _) = transcript(&lines);
        let user = user_prompt(&lines, &text, 0);
        let outcome =
            ai::chat_json(&endpoint, SYSTEM_PROMPT, &user, &mut |what, wait| println!("（{what} 等 {wait} 秒重试）"))
                .unwrap_or_else(|e| panic!("调用失败：{}", e.message()));
        println!(
            "用时 {} 毫秒，试了 {} 次，输入 {} token，输出 {} token",
            outcome.latency_ms, outcome.attempts, outcome.prompt_tokens, outcome.completion_tokens
        );
        println!("模型原话：{}", outcome.content);
        let extraction = parse_extraction(&outcome.content).expect("模型的输出应该能解析");
        let (profile, count) = build_profile(extraction, &lines, &lines, 0);
        println!("摘要：{}", profile.summary);
        for tag in &profile.tags {
            println!("  {} {} = {}（把握 {:?}，证据消息 {:?}，引文 {:?}）", category_of(&tag.key), tag.key, tag.value, tag.confidence, tag.evidence_message_id, tag.evidence_text);
        }
        assert!(count >= 4, "四句话至少该抽出三条标签，外加一条断联天数");
        let budget = profile.tags.iter().find(|t| t.key == "budget").expect("客户说了预算，应该有 budget 这条");
        assert_eq!(budget.evidence_message_id, Some(101), "预算的证据应该指向第二句");
        assert!(budget.value.contains('8') || budget.value.contains("八"), "预算是八万：{}", budget.value);
        assert!(profile.budget.is_some_and(|(min, max)| min <= 8.0 && max >= 8.0), "budget_wan 应该换算成数字：{:?}", profile.budget);
    }
}
