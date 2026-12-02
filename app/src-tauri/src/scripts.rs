//! 话术。规划 2.5 节。
//!
//! 六个场景 × 三种语气，一次写三版（价格型 / 情感型 / 稀缺型），模型边写边往界面送。
//! 三条硬规矩：每一条都要用到客户自己的具体情况（不然就是群发消息）；结尾是一句没压力的话；
//! 不许写「包无事故」这类承诺。写完程序逐条检查，犯了的让它重写一遍，还犯就标出来提醒销售。
//! 效果回收（已发 / 已回 / 已到店）先只做标记，反推话术优劣是以后的事。

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::{
    ai::{self, CallError},
    db::{ChatLine, Db},
    matching,
    models::{Endpoint, UsageRecord},
    tags::{LibraryRow, Tag},
    vehicles::Vehicle,
};

/// 同一时间只写一组
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn try_start() -> bool {
    !RUNNING.swap(true, Ordering::SeqCst)
}

pub fn finish() {
    RUNNING.store(false, Ordering::SeqCst);
}

/// 场景、语气、角度里的一项
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    pub id: &'static str,
    pub label: &'static str,
    /// 给销售看的一句说明
    pub hint: &'static str,
}

/// 有的场景还要销售补一格
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extra {
    pub key: &'static str,
    pub label: &'static str,
    pub placeholder: &'static str,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    /// 这个场景得有一台车
    pub needs_vehicle: bool,
    pub extra: Option<Extra>,
}

pub const SCENES: [Scene; 6] = [
    Scene { id: "wake", label: "断联激活", hint: "有一阵没聊了，重新接上", needs_vehicle: false, extra: None },
    Scene { id: "arrival", label: "新车到店", hint: "新到一台正合他要的车，告诉他", needs_vehicle: true, extra: None },
    Scene {
        id: "bargain", label: "砍价应对", hint: "他嫌贵、在压价，接住", needs_vehicle: true,
        extra: Some(Extra {
            key: "bargain", label: "他怎么说的", placeholder: "比如：他说别家同款便宜八千。不填就按聊天记录里他的顾虑写", required: false,
        }),
    },
    Scene {
        id: "holiday", label: "节日关怀", hint: "过节问候，顺带提一句车", needs_vehicle: false,
        extra: Some(Extra { key: "holiday", label: "什么节", placeholder: "比如：中秋、国庆、春节", required: true }),
    },
    Scene {
        id: "price_drop", label: "降价通知", hint: "他看过的车降价了", needs_vehicle: true,
        extra: Some(Extra { key: "price", label: "现在的价格（万）", placeholder: "比如 7.2", required: true }),
    },
    Scene {
        id: "compare", label: "竞品对比", hint: "他在别处看了一台，帮着比一比", needs_vehicle: false,
        extra: Some(Extra { key: "rival", label: "他在看的那台", placeholder: "比如：别家的 2020 款帕萨特，9 万", required: true }),
    },
];

pub const TONES: [Pick; 3] = [
    Pick { id: "buddy", label: "老熟人", hint: "像老朋友随口一说，可以带点口头语" },
    Pick { id: "pro", label: "专业顾问", hint: "靠谱、有条理，说得出车况和数字" },
    Pick { id: "brief", label: "简洁", hint: "一两句说完，不啰嗦" },
];

pub const ANGLES: [Pick; 3] = [
    Pick { id: "price", label: "价格型", hint: "从钱划不划算切入" },
    Pick { id: "emotion", label: "情感型", hint: "从他为什么要换车、家里的事切入" },
    Pick { id: "scarcity", label: "稀缺型", hint: "从这台车现在有人抢切入，只说真有的情况" },
];

pub fn scene(id: &str) -> Option<&'static Scene> {
    SCENES.iter().find(|s| s.id == id)
}

pub fn tone(id: &str) -> Option<&'static Pick> {
    TONES.iter().find(|t| t.id == id)
}

pub fn angle(id: &str) -> Option<&'static Pick> {
    ANGLES.iter().find(|a| a.id == id)
}

/// 一次生成的请求
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRequest {
    pub customer_id: i64,
    pub scene: String,
    pub tone: String,
    pub vehicle_id: Option<i64>,
    /// 销售补的那一格：节日、现价、对比的那台、他怎么压价的
    pub extra: Option<String>,
    /// 销售的额外要求，比如「别提价格」
    pub note: Option<String>,
    /// 只要哪几版。不给就是三版都要
    pub angles: Option<Vec<String>>,
}

/// 库里的一条话术
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Script {
    pub id: i64,
    pub batch: String,
    pub customer_id: i64,
    pub customer_name: String,
    pub vehicle_id: Option<i64>,
    pub scene: String,
    pub tone: String,
    pub angle: String,
    /// 现在的文字。改过就是改过的
    pub content: String,
    /// 模型最初写的，改过以后留着对照
    pub original: Option<String>,
    /// 程序检查出来、重写以后还在的毛病
    pub warnings: Vec<String>,
    pub model: Option<String>,
    pub favorite: bool,
    /// 空：没发。sent 已发、replied 已回、visited 已到店
    pub outcome: String,
    /// 第一次标「已发」及以后的时刻
    pub sent_at: Option<String>,
    /// 那时候这个客户多少天没聊
    pub idle_at_send: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

/// 一次生成的结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Generation {
    pub batch: String,
    pub scripts: Vec<Script>,
    pub model: String,
    pub provider: String,
    pub latency_ms: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
}

/// 要写进库的一条
pub struct NewScript {
    pub scene: String,
    pub tone: String,
    pub angle: String,
    pub content: String,
    pub original: Option<String>,
    pub warnings: Vec<String>,
    pub model: Option<String>,
}

/// 效果标记只能是真的发出去过以后才有意义的那几种
pub const OUTCOMES: [&str; 4] = ["", "sent", "replied", "visited"];

// ---------------------------------------------------------------- 写给模型的 prompt

/// 写话术要知道的客户情况
struct Context {
    row: LibraryRow,
    tags: Vec<Tag>,
    /// 最近聊过的几句，旧的在上
    messages: Vec<ChatLine>,
    vehicle: Option<Vehicle>,
    /// 客户自己的具体事：每条话术至少得用上一条
    facts: Vec<String>,
}

fn load_context(db: &Db, row: LibraryRow, vehicle_id: Option<i64>) -> Result<Context, String> {
    let tags = db.tags_for(row.id).map_err(|e| e.to_string())?;
    let mut messages: Vec<ChatLine> = db
        .customer_messages(row.id)
        .map_err(|e| e.to_string())?
        .into_iter()
        // 图片、文件这类标记对写话术没帮助；语音有转写文字的才算
        .filter(|m| m.voice.as_ref().is_some_and(|v| !v.transcript.is_empty()) || !m.content.starts_with('['))
        .collect();
    let keep = messages.len().saturating_sub(6);
    messages.drain(..keep);
    let vehicle = match vehicle_id {
        Some(id) => Some(db.vehicle(id).map_err(|e| e.to_string())?.ok_or("这台车已经不在了")?),
        None => None,
    };
    let facts = collect_facts(&tags, vehicle.as_ref());
    Ok(Context { row, tags, messages, vehicle, facts })
}

/// 能拿来「引用」的具体事：标签的值、拆开的部分、数字的另一种写法、车的要点
fn collect_facts(tags: &[Tag], vehicle: Option<&Vehicle>) -> Vec<String> {
    let mut facts: Vec<String> = Vec::new();
    let keys = [
        "budget", "brand_pref", "body_pref", "usage", "new_or_used", "trade_in", "sensitive_point", "viewed_cars",
        "city", "buy_time", "decision_role", "occupation", "age_band",
    ];
    for tag in tags.iter().filter(|t| keys.contains(&t.key.as_str())) {
        let value = tag.value.trim();
        if value.chars().count() < 2 {
            continue;
        }
        facts.push(value.to_string());
        for part in value.split(['、', '，', ',', '/', '；', ';', ' ']).map(str::trim) {
            if part.chars().count() >= 2 && !facts.iter().any(|f| f == part) {
                facts.push(part.to_string());
            }
        }
        for variant in number_variants(value) {
            if !facts.iter().any(|f| f == &variant) {
                facts.push(variant);
            }
        }
    }
    if let Some(v) = vehicle {
        for fact in [&v.brand, &v.model, &v.color, &v.license_city] {
            if fact.chars().count() >= 2 {
                facts.push(fact.clone());
            }
        }
        if let Some(year) = v.year {
            facts.push(format!("{year}款"));
        }
        if let Some(price) = v.price {
            facts.push(format!("{}万", plain(price)));
        }
        if let Some(mileage) = v.mileage.filter(|m| *m >= 10_000 && m % 100 == 0) {
            facts.push(format!("{}万公里", plain(mileage as f64 / 10_000.0)));
        }
    }
    facts
}

/// 数字换成另一种写法：「十万公里」→「10万公里」，「8-10万」→「8万」「10万」
fn number_variants(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // 中文数字接「万」
    let numerals = "零一二两三四五六七八九十百千";
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !numerals.contains(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && numerals.contains(chars[i]) {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        if chars.get(i) == Some(&'万') {
            // 「十万公里」「十五六万」（带零头的取前一个数）
            let unit: String = chars[i + 1..].iter().take_while(|c| **c == '公' || **c == '里').collect();
            if let Some(n) = chinese_number(&word) {
                out.push(format!("{}万{unit}", plain(n)));
            }
        }
    }
    // 阿拉伯数字的区间「8-10万」「15~18万」
    let bytes = text.as_bytes();
    let mut j = 0;
    while j < bytes.len() {
        if !bytes[j].is_ascii_digit() {
            j += 1;
            continue;
        }
        let start = j;
        while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
            j += 1;
        }
        let number = &text[start..j];
        if number.parse::<f64>().is_ok() {
            let after = &text[j..];
            if after.starts_with(['-', '~', '～', '到', '至']) {
                let rest = after.trim_start_matches(['-', '~', '～', '到', '至', ' ']);
                let end = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').count();
                if end > 0 {
                    let upper: String = rest.chars().take(end).collect();
                    for part in [number.to_string(), upper] {
                        if let Ok(p) = part.parse::<f64>() {
                            let candidate = format!("{}万", plain(p));
                            if !out.contains(&candidate) {
                                out.push(candidate);
                            }
                        }
                    }
                }
            }
            if after.starts_with('万') {
                out.push(format!("{number}万"));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn plain(n: f64) -> String {
    let rounded = (n * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

/// 「十」「十五」「二十」「三万五」→ 数字
fn chinese_number(text: &str) -> Option<f64> {
    let digit = |c: char| match c {
        '零' => Some(0.0),
        '一' => Some(1.0),
        '二' | '两' => Some(2.0),
        '三' => Some(3.0),
        '四' => Some(4.0),
        '五' => Some(5.0),
        '六' => Some(6.0),
        '七' => Some(7.0),
        '八' => Some(8.0),
        '九' => Some(9.0),
        _ => None,
    };
    // 「十五六万」：最后一个字是凑数的，先去掉
    let chars: Vec<char> = text.chars().collect();
    let words: &[char] = if chars.len() >= 3 && digit(chars[chars.len() - 1]).is_some() && digit(chars[chars.len() - 2]).is_some() {
        &chars[..chars.len() - 1]
    } else {
        &chars[..]
    };
    let mut total = 0.0;
    let mut current = 0.0;
    let mut saw = false;
    for &c in words {
        if let Some(d) = digit(c) {
            current = current * 10.0 + d;
        } else {
            let unit = match c {
                '十' => 10.0,
                '百' => 100.0,
                '千' => 1000.0,
                '万' => 10_000.0,
                _ => return None,
            };
            total += if current == 0.0 { unit } else { current * unit };
            current = 0.0;
        }
        saw = true;
    }
    saw.then_some(total + current)
}

fn intent_text(level: &str) -> &'static str {
    match level {
        "A" => "A，一个月内要买",
        "B" => "B，需求清楚，还在比较",
        "C" => "C，问过，不急",
        "D" => "D，说过不买了",
        _ => "还不清楚",
    }
}

const SYSTEM_PROMPT: &str = "你是一名经验丰富的二手车销售助理，替销售给微信上的老客户写一条重新开聊的消息。写出来要像销售自己打的字，不像广告。\n\n硬性要求：\n1. 必须自然地用到「客户情况」里至少一条具体的事：他说过的要求、看过的车、在意的事、家里或工作的情况。让人一看就知道这条是发给他的，不是群发。\n2. 结尾是一句没有压力的话，比如「有空看一眼」「想了解随时问我」。不催、不逼单。\n3. 不做承诺、不说满话：不写「包无事故」「保证」「绝对」「百分百」「最低价」这类。车况只说资料里写了的。\n4. 不编造：客户情况里没有的不写。「只剩一台」「今天截止」这类，资料里写明了才说。\n5. 像微信聊天：不用「尊敬的客户」这种称呼，表情最多一个，不排比、不口号。一条 40 到 90 个字，最多不超过 120 个字，不分段、不用列表。";

/// 给模型看的话：客户是谁、这次写什么、怎么写。`fit` 是匹配中心算出来的「这台车和他对得上的地方」
fn build_prompt(
    ctx: &Context,
    scene: &Scene,
    tone: &Pick,
    angles: &[&Pick],
    extra: Option<&str>,
    note: Option<&str>,
    fit: Option<&str>,
) -> String {
    let row = &ctx.row;
    let mut user = String::from("【客户情况】\n");
    user.push_str(&format!("微信里叫：{}\n", row.name));
    if let Some(level) = row.intent_level.as_deref() {
        user.push_str(&format!("意向：{}\n", intent_text(level)));
    }
    if let Some(summary) = row.profile_summary.as_deref().filter(|s| !s.trim().is_empty()) {
        user.push_str(&format!("画像：{summary}\n"));
    }
    let tag_lines: Vec<String> = ctx
        .tags
        .iter()
        .filter(|t| t.key != "intent_level" && t.key != "inactive_days" && !t.value.trim().is_empty())
        .map(|t| {
            let quote = t
                .evidence_text
                .as_deref()
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(|q| format!("，他说过：「{q}」"))
                .unwrap_or_default();
            format!("- {}：{}{}", key_label(&t.key), t.value, quote)
        })
        .collect();
    if !tag_lines.is_empty() {
        user.push_str("标签：\n");
        user.extend(tag_lines);
        user.push('\n');
    }
    if let Some(days) = row.inactive_days {
        user.push_str(&format!("多久没聊：{days} 天\n"));
    }
    if !ctx.messages.is_empty() {
        user.push_str("最近聊过的几句（旧的在上）：\n");
        for m in &ctx.messages {
            let who = if m.sender == "me" { "销售" } else { "客户" };
            let content: String = m.content.chars().take(120).collect();
            user.push_str(&format!("{who}：{content}\n"));
        }
    }

    user.push_str("\n【这次要写的事】\n");
    user.push_str(&format!("场景：{}——{}\n", scene.label, scene.hint));
    match &ctx.vehicle {
        Some(v) => {
            user.push_str(&format!("要推的车：{}", v.title));
            let mut facts = Vec::new();
            if let Some(price) = v.price {
                facts.push(format!("{} 万", plain(price)));
            }
            if let Some(mileage) = v.mileage {
                facts.push(format!("{mileage} 公里"));
            }
            if !v.highlights.trim().is_empty() {
                facts.push(format!("卖点：{}", v.highlights));
            }
            if !facts.is_empty() {
                user.push_str(&format!("，{}", facts.join("，")));
            }
            user.push('\n');
            if !v.description.trim().is_empty() {
                let description: String = v.description.chars().take(200).collect();
                user.push_str(&format!("车的介绍：{description}\n"));
            }
            if let Some(fit) = fit {
                user.push_str(&format!("{fit}\n"));
            }
        }
        None => user.push_str("这次不推具体的车。\n"),
    }
    if let Some(extra) = extra.map(str::trim).filter(|e| !e.is_empty()) {
        let label = scene.extra.map(|e| e.label).unwrap_or("补充");
        user.push_str(&format!("{label}：{extra}\n"));
    }
    if let Some(note) = note.map(str::trim).filter(|n| !n.is_empty()) {
        user.push_str(&format!("销售的特别要求：{note}\n"));
    }

    user.push_str("\n【怎么写】\n");
    user.push_str(&format!("语气：{}——{}\n", tone.label, tone.hint));
    let list = angles.iter().map(|a| format!("【{}】：{}", a.label, a.hint)).collect::<Vec<_>>().join("\n");
    user.push_str(&format!("写 {} 版，每版切入的角度不一样。严格照这个格式：先一行标题，标题下面直接写这一条的正文，别的字都不要：\n{list}\n", angles.len()));
    user
}

/// 标签的 key → 给模型看的名字，和前端 `labels.ts` 里的对得上
fn key_label(key: &str) -> &str {
    match key {
        "buy_time" => "打算什么时候买",
        "decision_role" => "谁拍板",
        "budget" => "预算",
        "brand_pref" => "关注的车",
        "body_pref" => "车型类别",
        "usage" => "用途",
        "new_or_used" => "对车的要求",
        "trade_in" => "置换",
        "finance" => "贷款",
        "sensitive_point" => "最在意",
        "resistance" => "顾虑",
        "viewed_cars" => "看过的车",
        "city" => "城市",
        "gender" => "性别",
        "age_band" => "年龄段",
        "occupation" => "职业",
        other => other,
    }
}

// ---------------------------------------------------------------- 检查

#[derive(Debug, Clone, PartialEq)]
struct Issue {
    /// promise 承诺、generic 群发腔、placeholder 没填的占位、no_fact 没用到客户的事、pushy 逼单、long 太长
    kind: &'static str,
    message: String,
}

const PROMISES: &[&str] = &[
    "包无事故", "无事故包", "保证无事故", "绝对无事故", "保证", "绝对", "百分百", "100%", "零风险", "全网最低", "全城最低",
    "全国最低", "最便宜", "包过户", "包上牌", "稳赚不赔", "放心买",
];
const GENERIC: &[&str] = &["尊敬的客户", "尊敬的用户", "亲爱的用户", "亲爱的客户", "特此", "恭候", "诚挚"];
const PLACEHOLDERS: &[&str] = &["XX", "xx", "【", "{{", "（客户", "(客户", "[客户", "某某"];
const PUSHY: &[&str] = &["仅限今天", "仅限今日", "最后一天", "机不可失", "马上回复", "立即回复", "速来", "手慢无", "错过今天", "别错过"];

/// `text` 里出现的第一个词
fn find_word<'a>(text: &'a str, words: &[&'a str]) -> Option<&'a str> {
    words.iter().find(|w| text.contains(*w)).copied()
}

/// 一条话术犯了哪几条。要重写的排在前面
fn check(text: &str, facts: &[String]) -> Vec<Issue> {
    let mut issues = Vec::new();
    if let Some(word) = find_word(text, PROMISES) {
        issues.push(Issue { kind: "promise", message: format!("写了「{word}」，这种话说满了") });
    }
    if let Some(word) = find_word(text, GENERIC) {
        issues.push(Issue { kind: "generic", message: format!("「{word}」是群发腔") });
    }
    if let Some(word) = find_word(text, PLACEHOLDERS) {
        issues.push(Issue { kind: "placeholder", message: format!("「{word}」像是没填的占位") });
    }
    if let Some(word) = find_word(text, PUSHY) {
        issues.push(Issue { kind: "pushy", message: format!("「{word}」在逼单，压力太大") });
    }
    let lower = text.to_lowercase();
    let cited = facts.iter().filter(|f| f.chars().count() >= 2).any(|f| lower.contains(&f.to_lowercase()));
    if !cited {
        issues.push(Issue { kind: "no_fact", message: "没用到客户自己的具体情况，像群发的".into() });
    }
    let length = text.chars().count();
    if length > 150 {
        issues.push(Issue { kind: "long", message: format!("写了 {length} 个字，太长了") });
    }
    issues
}

/// 检查出来、重写以后还在的，留成给销售看的提醒
fn warnings_for(issues: &[Issue]) -> Vec<String> {
    issues.iter().map(|i| i.message.clone()).collect()
}

// ---------------------------------------------------------------- 边收边切成几版

/// 流出来的字怎么分到各版上
#[derive(Debug, PartialEq)]
enum Piece {
    /// 某一版开始了
    Start(usize),
    /// 某一版新出来的字
    Text(usize, String),
}

/// 「【价格型】」「**情感型**」「3. 稀缺型」这样的标题行 → 第几版
fn angle_marker(line: &str, angles: &[&Pick]) -> Option<usize> {
    let core: String = line
        .trim()
        .trim_matches(|c: char| "【】[]（）()*#「」\"'“”".contains(c))
        .trim()
        .trim_end_matches([':', '：'])
        .trim()
        .to_string();
    // 去掉前面的序号：「1.」「2、」「三、」
    let core = core.trim_start_matches(|c: char| c.is_ascii_digit() || "一二三四五六.、．)）".contains(c));
    if core.is_empty() || core.chars().count() > 12 {
        return None;
    }
    angles
        .iter()
        .enumerate()
        .find(|(_, a)| core == a.label || core == a.id || core.contains(a.label) || core.contains(a.id))
        .map(|(i, _)| i)
}

/// 模型边写边把字送进来，这里看着标题行把它分成几版
struct Splitter<'a> {
    angles: &'a [&'a Pick],
    /// 见到第一个标题之前不往外送：模型可能先写一句客套话
    seen_marker: bool,
    current: usize,
    /// 标题可能被拆在两次之间，先攥着
    held: String,
}

impl<'a> Splitter<'a> {
    fn new(angles: &'a [&'a Pick]) -> Self {
        Splitter { angles, seen_marker: false, current: 0, held: String::new() }
    }

    fn push(&mut self, delta: &str, out: &mut impl FnMut(Piece)) {
        self.held.push_str(delta);
        while let Some(nl) = self.held.find('\n') {
            let line: String = self.held[..nl].to_string();
            self.held.drain(..=nl);
            self.line(&line, out);
        }
        // 还没换行的尾巴：可能是写到一半的标题（「【价」）。标题不长，攥到换行，或者超过 16 个字再说
        let maybe_marker = self.held.contains(['【', '[']) || self.held.contains("**");
        if self.seen_marker && (!maybe_marker || self.held.chars().count() > 16) {
            let text = std::mem::take(&mut self.held);
            out(Piece::Text(self.current, text));
        }
    }

    /// 只看这一行，不碰 `held`（后面还有没处理完的字）
    fn line(&mut self, line: &str, out: &mut impl FnMut(Piece)) {
        if let Some(index) = angle_marker(line, self.angles) {
            self.seen_marker = true;
            self.current = index;
            out(Piece::Start(index));
            return;
        }
        if !self.seen_marker {
            return;
        }
        out(Piece::Text(self.current, format!("{line}\n")));
    }
}

/// 一版正文收尾：去掉首尾空白、空行、标题、括号里的说明
fn tidy_version(text: &str, angles: &[&Pick]) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || angle_marker(trimmed, angles).is_some() {
            continue;
        }
        lines.push(trimmed);
    }
    lines.join("\n").trim().to_string()
}

/// 模型没按标题写时的退路：按空行或序号切
fn split_plain(content: &str, count: usize) -> Vec<String> {
    let parts: Vec<&str> = content.split(|c: char| c == '\n').collect();
    let mut groups: Vec<String> = Vec::new();
    let mut current = String::new();
    for part in parts {
        if part.trim().is_empty() {
            if !current.trim().is_empty() {
                groups.push(std::mem::take(&mut current));
            }
        } else {
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(part);
        }
    }
    if !current.trim().is_empty() {
        groups.push(current);
    }
    if groups.len() < count {
        // 试试按「1.」「2.」切
        let numbered: Vec<String> = content
            .split(|c: char| c == '\n')
            .fold(Vec::new(), |mut acc: Vec<String>, line| {
                let t = line.trim();
                if t.starts_with(|c: char| c.is_ascii_digit()) && (t.contains('.') || t.contains('、') || t.contains('：')) && acc.len() < count {
                    acc.push(t.to_string());
                } else if let Some(last) = acc.last_mut() {
                    last.push('\n');
                    last.push_str(t);
                } else if !t.is_empty() {
                    acc.push(t.to_string());
                }
                acc
            });
        if numbered.len() >= count {
            return numbered.into_iter().take(count).collect();
        }
    }
    groups
}

// ---------------------------------------------------------------- 生成

pub type OnEvent<'c> = &'c dyn Fn(Value);

/// 给一个客户写一组话术。进度和一版一版的字通过 `on_event` 报出去（`script-progress` 事件）
pub fn generate(
    db: &mut Db,
    endpoint: &Endpoint,
    request: &ScriptRequest,
    on_event: OnEvent,
) -> Result<Generation, CallError> {
    let fail = |message: String| CallError::Fatal(message);
    let scene = scene(&request.scene).ok_or_else(|| fail("没有这个场景".into()))?;
    let tone = tone(&request.tone).ok_or_else(|| fail("没有这种语气".into()))?;
    let wanted: Vec<&Pick> = match &request.angles {
        None => ANGLES.iter().collect(),
        Some(ids) if ids.is_empty() => ANGLES.iter().collect(),
        Some(ids) => ids
            .iter()
            .map(|id| angle(id).ok_or_else(|| fail(format!("没有「{id}」这一版"))))
            .collect::<Result<_, _>>()?,
    };
    let extra = request.extra.as_deref().map(str::trim).filter(|e| !e.is_empty());
    if scene.extra.is_some_and(|e| e.required) && extra.is_none() {
        return Err(fail(format!("这个场景要先填「{}」", scene.extra.map(|e| e.label).unwrap_or(""))));
    }
    let now = chrono::Local::now();
    let row = db
        .library(now)
        .map_err(|e| fail(e.to_string()))?
        .into_iter()
        .find(|r| r.id == request.customer_id)
        .ok_or_else(|| fail("这个客户不在客户库里".into()))?;
    if row.profile_extracted_at.is_none() {
        return Err(fail("这个客户还没分析标签，写话术没有东西可引。先到客户库里分析一下。".into()));
    }
    let ctx = load_context(db, row, request.vehicle_id).map_err(fail)?;
    // 推的是具体的一台车时，把匹配中心算出来的「对得上」也告诉模型，它引起来更准
    let fit = match request.vehicle_id {
        Some(vehicle_id) => matching::for_customer(db, request.customer_id, now)
            .ok()
            .and_then(|m| m.items.into_iter().find(|i| i.vehicle.id == vehicle_id))
            .map(|i| reasons_line(&i.reasons))
            .filter(|s| !s.is_empty()),
        None => None,
    };
    let user = build_prompt(&ctx, scene, tone, &wanted, extra, request.note.as_deref(), fit.as_deref());
    let batch = format!("{}-{}", now.format("%Y%m%d-%H%M%S"), now.timestamp_subsec_millis());
    on_event(json!({ "phase": "start", "batch": batch, "angles": wanted.iter().map(|a| a.id).collect::<Vec<_>>(), "scene": scene.id, "tone": tone.id }));

    // 边收边切
    let mut splitter = Splitter::new(&wanted);
    let mut texts: Vec<String> = vec![String::new(); wanted.len()];
    let mut whole = String::new();
    let started_at = std::time::Instant::now();
    let outcome = ai::chat_stream(
        endpoint,
        SYSTEM_PROMPT,
        &user,
        &mut |what, wait| on_event(json!({ "phase": "retry", "message": what, "waitSec": wait })),
        &mut |delta| {
            whole.push_str(delta);
            splitter.push(delta, &mut |piece| match piece {
                Piece::Start(i) => on_event(json!({ "phase": "angle", "angle": wanted[i].id })),
                Piece::Text(i, text) => {
                    texts[i].push_str(&text);
                    on_event(json!({ "phase": "delta", "angle": wanted[i].id, "delta": text }));
                }
            });
        },
    )?;
    // 没见到标题的，整段按空行切
    if !splitter.seen_marker {
        let parts = split_plain(&whole, wanted.len());
        for (i, part) in parts.into_iter().enumerate().take(wanted.len()) {
            if let Some(t) = texts.get_mut(i) {
                *t = part;
                on_event(json!({ "phase": "replace", "angle": wanted[i].id, "text": tidy_version(t, &wanted), "why": "" }));
            }
        }
    }
    let mut latency_ms = started_at.elapsed().as_millis() as i64;
    let mut prompt_tokens = outcome.prompt_tokens;
    let mut completion_tokens = outcome.completion_tokens;
    let truncated = outcome.finish_reason == "length";

    let mut items: Vec<NewScript> = Vec::with_capacity(wanted.len());
    for (pick, text) in wanted.iter().zip(texts.iter()) {
        let mut text = tidy_version(text, &wanted);
        let issues = check(&text, &ctx.facts);
        let hard: Vec<&Issue> = issues.iter().filter(|i| i.kind != "long").collect();
        let warnings;
        let original = text.clone();
        if !hard.is_empty() || text.is_empty() {
            // 犯了硬规矩：说清楚哪里不对，重写一遍
            let why = if text.is_empty() {
                "上一版什么都没写".to_string()
            } else {
                format!("上一版{}", hard.iter().map(|i| i.message.as_str()).collect::<Vec<_>>().join("，"))
            };
            on_event(json!({ "phase": "rewrite", "angle": pick.id, "why": why }));
            let rewritten = rewrite(endpoint, &user, pick, &ctx.facts, &why, &mut |what, wait| {
                on_event(json!({ "phase": "retry", "message": what, "waitSec": wait }))
            });
            match rewritten {
                Ok((re, usage)) => {
                    text = re;
                    latency_ms += usage.latency_ms;
                    prompt_tokens += usage.prompt_tokens;
                    completion_tokens += usage.completion_tokens;
                    let again = check(&text, &ctx.facts);
                    warnings = warnings_for(&again);
                    on_event(json!({ "phase": "replace", "angle": pick.id, "text": text, "why": why, "warnings": warnings }));
                }
                Err(e) => {
                    warnings = warnings_for(&issues);
                    on_event(json!({ "phase": "replace", "angle": pick.id, "text": text, "why": format!("{why}。想重写，模型那边没成：{}", e.message()), "warnings": warnings }));
                }
            }
        } else {
            warnings = warnings_for(&issues);
            on_event(json!({ "phase": "checked", "angle": pick.id, "warnings": warnings }));
        }
        items.push(NewScript {
            scene: scene.id.to_string(),
            tone: tone.id.to_string(),
            angle: pick.id.to_string(),
            content: text.clone(),
            original: (text != original).then_some(original),
            warnings,
            model: Some(endpoint.routing.model_name.clone()),
        });
    }
    let now = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let scripts = db.save_scripts(&batch, request.customer_id, request.vehicle_id, &items, &now).map_err(|e| fail(e.to_string()))?;
    let _ = db.log_usage(
        &UsageRecord {
            task: "copy".into(),
            provider_id: endpoint.provider_id,
            model_name: endpoint.routing.model_name.clone(),
            prompt_tokens,
            completion_tokens,
            latency_ms,
            ok: true,
        },
        endpoint,
        &now,
    );
    let generation = Generation {
        batch: batch.clone(),
        scripts,
        model: endpoint.routing.model_name.clone(),
        provider: endpoint.provider_name.clone(),
        latency_ms,
        prompt_tokens,
        completion_tokens,
    };
    on_event(json!({ "phase": "finished", "truncated": truncated, "generation": generation }));
    Ok(generation)
}

/// 犯了硬规矩的那一版，说清楚哪里不对，让它重写一次。不流式，一条很短
fn rewrite(
    endpoint: &Endpoint,
    prompt: &str,
    pick: &Pick,
    facts: &[String],
    why: &str,
    on_retry: &mut dyn FnMut(&str, u64),
) -> Result<(String, ai::ChatOutcome), CallError> {
    let examples = facts.iter().filter(|f| f.chars().count() >= 2).take(12).cloned().collect::<Vec<_>>().join("、");
    let system = format!(
        "{SYSTEM_PROMPT}\n\n现在只重写一版（{}：{}）。上一版的问题是：{}。重写时必须用到下面这些客户情况里至少一条：{examples}。\n只输出一个 JSON 对象：{{\"text\": \"这一条消息\"}}",
        pick.label, pick.hint, why
    );
    let outcome = ai::chat_json(endpoint, &system, prompt, on_retry)?;
    let json = ai::extract_json_object(&outcome.content).ok_or_else(|| CallError::Fatal("模型重写的那版看不懂".into()))?;
    let value: Value = serde_json::from_str(json).map_err(|e| CallError::Fatal(format!("模型重写的那版看不懂：{e}")))?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CallError::Fatal("模型重写的那版是空的".into()))?;
    Ok((text.to_string(), outcome))
}

// ---------------------------------------------------------------- 存取

const SCRIPT_COLUMNS: &str = "s.id, s.batch, s.customer_id, c.name, s.vehicle_id, s.scene, s.tone, s.angle, s.content, s.original, s.warnings, s.model, s.favorite, s.outcome, s.created_at, s.updated_at, s.sent_at, s.idle_at_send";

fn script_from_row(r: &rusqlite::Row) -> rusqlite::Result<Script> {
    let warnings: String = r.get(10)?;
    Ok(Script {
        id: r.get(0)?,
        batch: r.get(1)?,
        customer_id: r.get(2)?,
        customer_name: r.get(3)?,
        vehicle_id: r.get(4)?,
        scene: r.get(5)?,
        tone: r.get(6)?,
        angle: r.get(7)?,
        content: r.get(8)?,
        original: r.get(9)?,
        warnings: serde_json::from_str(&warnings).unwrap_or_default(),
        model: r.get(11)?,
        favorite: r.get::<_, i64>(12)? != 0,
        outcome: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
        sent_at: r.get(16)?,
        idle_at_send: r.get(17)?,
    })
}

impl Db {
    /// 一次生成的几版一起存
    pub fn save_scripts(
        &mut self,
        batch: &str,
        customer_id: i64,
        vehicle_id: Option<i64>,
        items: &[NewScript],
        now: &str,
    ) -> rusqlite::Result<Vec<Script>> {
        let tx = self.con.transaction()?;
        let mut ids = Vec::with_capacity(items.len());
        for item in items {
            tx.execute(
                "INSERT INTO scripts (batch, customer_id, vehicle_id, scene, tone, angle, content, original, warnings, model, favorite, outcome, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, '', ?11, ?11)",
                rusqlite::params![
                    batch,
                    customer_id,
                    vehicle_id,
                    item.scene,
                    item.tone,
                    item.angle,
                    item.content,
                    item.original,
                    serde_json::to_string(&item.warnings).unwrap_or_else(|_| "[]".into()),
                    item.model,
                    now,
                ],
            )?;
            ids.push(tx.last_insert_rowid());
        }
        tx.commit()?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(script) = self.script(id)? {
                out.push(script);
            }
        }
        Ok(out)
    }

    pub fn script(&self, id: i64) -> rusqlite::Result<Option<Script>> {
        self.con
            .query_row(
                &format!("SELECT {SCRIPT_COLUMNS} FROM scripts s JOIN customers c ON c.id = s.customer_id WHERE s.id = ?1"),
                [id],
                script_from_row,
            )
            .optional()
    }

    /// 话术记录，新的在前。给了 `customer_id` 只看这个客户的；`favorites_only` 只看收藏的
    pub fn scripts(&self, customer_id: Option<i64>, favorites_only: bool, limit: usize) -> rusqlite::Result<Vec<Script>> {
        let sql = format!(
            "SELECT {SCRIPT_COLUMNS} FROM scripts s JOIN customers c ON c.id = s.customer_id
              WHERE (?1 IS NULL OR s.customer_id = ?1) AND (?2 = 0 OR s.favorite = 1)
              ORDER BY s.created_at DESC, s.batch DESC, s.id LIMIT ?3"
        );
        let mut stmt = self.con.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![customer_id, favorites_only as i64, limit as i64], script_from_row)?;
        rows.collect()
    }

    /// 改字、收藏、标效果。哪项给 None 哪项不动。失败时报出来的是能直接给用户看的话
    pub fn update_script(
        &mut self,
        id: i64,
        content: Option<&str>,
        favorite: Option<bool>,
        outcome: Option<&str>,
        now: &str,
    ) -> Result<Option<Script>, String> {
        let db_err = |e: rusqlite::Error| e.to_string();
        if let Some(text) = content {
            let text = text.trim();
            if text.is_empty() {
                return Err("话术不能是空的。".into());
            }
            self.con.execute(
                "UPDATE scripts SET content = ?2, updated_at = ?3 WHERE id = ?1",
                rusqlite::params![id, text, now],
            ).map_err(db_err)?;
        }
        if let Some(favorite) = favorite {
            self.con.execute(
                "UPDATE scripts SET favorite = ?2, updated_at = ?3 WHERE id = ?1",
                rusqlite::params![id, favorite as i64, now],
            ).map_err(db_err)?;
        }
        if let Some(outcome) = outcome {
            if !OUTCOMES.contains(&outcome) {
                return Err("没有这种效果标记。".into());
            }
            // 第一次标「已发」及以后的：记下这一刻，和那时候这个客户多少天没聊。月度统计按它算
            if !outcome.is_empty() {
                let (customer_id, already): (i64, Option<String>) = self
                    .con
                    .query_row("SELECT customer_id, sent_at FROM scripts WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(db_err)?;
                if already.is_none() {
                    let last: Option<String> = self
                        .con
                        .query_row("SELECT MAX(sent_at) FROM messages WHERE customer_id = ?1", [customer_id], |r| r.get(0))
                        .map_err(db_err)?;
                    let idle = match (last, chrono::DateTime::parse_from_rfc3339(now).ok()) {
                        (Some(last), Some(now)) => chrono::DateTime::parse_from_rfc3339(&last)
                            .ok()
                            .map(|t| (now - t).num_days().max(0)),
                        _ => None,
                    };
                    self.con.execute(
                        "UPDATE scripts SET sent_at = ?2, idle_at_send = ?3 WHERE id = ?1",
                        rusqlite::params![id, now, idle],
                    ).map_err(db_err)?;
                }
            }
            self.con.execute(
                "UPDATE scripts SET outcome = ?2, updated_at = ?3 WHERE id = ?1",
                rusqlite::params![id, outcome, now],
            ).map_err(db_err)?;
        }
        self.script(id).map_err(db_err)
    }

    pub fn delete_script(&mut self, id: i64) -> rusqlite::Result<()> {
        self.con.execute("DELETE FROM scripts WHERE id = ?1", [id])?;
        Ok(())
    }
}

/// 让 `matching` 的理由也能进 prompt：匹配中心的「生成话术」带着理由过来时用
pub fn reasons_line(reasons: &[matching::Reason]) -> String {
    let lines: Vec<String> = reasons
        .iter()
        .filter(|r| r.points > 0)
        .take(4)
        .map(|r| {
            let quote = r.quote.as_deref().map(|q| format!("（他说过「{q}」）")).unwrap_or_default();
            format!("{}{}", r.text, quote)
        })
        .collect();
    if lines.is_empty() {
        String::new()
    } else {
        format!("这台车和他的情况对得上的地方：{}。", lines.join("；"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{CustomerRow, NewMessage},
        tags::NewTag,
    };

    /// 库里放一个分析过的客户（张师傅，预算 8–10 万，在意白色）
    fn customer_db(name: &str) -> (Db, i64) {
        let path = crate::testutil::temp(format!("cheke_scripts_test_{name}.db"));
        let _ = std::fs::remove_file(&path);
        let mut db = Db::open(&path, &[5; 32]).unwrap();
        let now = "2026-01-02T00:00:00+08:00";
        let (id, _) = db
            .import_contact(
                "wxid_a",
                &CustomerRow { name: "张师傅".into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(1), sender: "them".into(), sender_name: String::new(),
                    sent_at: "2026-01-01T10:00:00+08:00".into(), msg_type: "text".into(), content: "白色那台还有吗".into(),
                    content_hash: "h".into(), media_type: "none".into(), voice: None, media: None,
                }],
                Some("rowid:1"),
                now,
            )
            .unwrap();
        db.save_profile(
            id,
            &crate::tags::ProfileUpdate {
                tags: vec![NewTag {
                    key: "budget".into(), value: "8-10万".into(), confidence: Some(0.9), evidence_message_id: Some(1),
                    evidence_text: Some("预算十万以内".into()), evidence_time: None, source: "model",
                }],
                summary: "想换台白色的代步车".into(),
                budget: Some((8.0, 10.0)),
                note: String::new(),
                model: "test".into(),
            },
            now,
        )
        .unwrap();
        (db, id)
    }

    fn item(angle: &str, content: &str) -> NewScript {
        NewScript {
            scene: "arrival".into(), tone: "buddy".into(), angle: angle.into(), content: content.into(),
            original: None, warnings: vec![], model: Some("test".into()),
        }
    }

    #[test]
    fn scripts_are_stored_listed_edited_and_marked() {
        let (mut db, id) = customer_db("store");
        let now = "2026-01-02T00:00:00+08:00";
        let saved = db
            .save_scripts("b1", id, None, &[item("price", "白色那台到了，8万出头。"), item("emotion", "家里两个孩子，换台大的。")], now)
            .unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].customer_name, "张师傅");
        assert_eq!(saved[0].angle, "price");
        assert!(!saved[0].favorite);

        // 改字、收藏、标效果；没传的不动
        let first = saved[0].id;
        let edited = db.update_script(first, Some("改过了。"), Some(true), None, now).unwrap().unwrap();
        assert_eq!((edited.content.as_str(), edited.favorite, edited.outcome.as_str()), ("改过了。", true, ""));
        assert!(db.update_script(first, Some("   "), None, None, now).is_err(), "不能改成空的");
        assert!(db.update_script(first, None, None, Some("bogus"), now).is_err(), "没有这种标记");
        let marked = db.update_script(first, None, None, Some("replied"), now).unwrap().unwrap();
        assert_eq!(marked.outcome, "replied");

        let all = db.scripts(Some(id), false, 10).unwrap();
        assert_eq!(all.len(), 2);
        let favorites = db.scripts(Some(id), true, 10).unwrap();
        assert_eq!(favorites.len(), 1);
        assert!(db.scripts(None, true, 10).unwrap().iter().all(|s| s.favorite));
        assert_eq!(db.scripts(None, false, 1).unwrap().len(), 1, "limit 管用");

        db.delete_script(saved[1].id).unwrap();
        assert!(db.script(saved[1].id).unwrap().is_none());
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_scripts_test_store.db"));
    }

    fn facts() -> Vec<String> {
        collect_facts(
            &[
                Tag {
                    id: 1, category: "需求层".into(), key: "budget".into(), value: "8-10万".into(), confidence: Some(0.9),
                    evidence_message_id: None, evidence_text: None, evidence_time: None, corrected_by_user: false, source: "model".into(),
                },
                Tag {
                    id: 2, category: "需求层".into(), key: "brand_pref".into(), value: "凯美瑞、雅阁".into(), confidence: Some(0.9),
                    evidence_message_id: None, evidence_text: None, evidence_time: None, corrected_by_user: false, source: "model".into(),
                },
                Tag {
                    id: 3, category: "需求层".into(), key: "new_or_used".into(), value: "里程别超过十万公里".into(), confidence: Some(0.9),
                    evidence_message_id: None, evidence_text: None, evidence_time: None, corrected_by_user: false, source: "model".into(),
                },
            ],
            None,
        )
    }

    #[test]
    fn numbers_get_their_other_spelling() {
        assert_eq!(chinese_number("十"), Some(10.0));
        assert_eq!(chinese_number("十五"), Some(15.0));
        assert_eq!(chinese_number("二十"), Some(20.0));
        assert_eq!(chinese_number("十五六"), Some(15.0), "带零头的取前一个");
        assert_eq!(chinese_number("两"), Some(2.0));
        assert_eq!(chinese_number("三万"), Some(30_000.0));
        let variants = number_variants("里程别超过十万公里");
        assert!(variants.contains(&"10万公里".to_string()), "{variants:?}");
        let variants = number_variants("8-10万");
        assert!(variants.contains(&"8万".to_string()) && variants.contains(&"10万".to_string()), "{variants:?}");
        let variants = number_variants("15~18万");
        assert!(variants.contains(&"15万".to_string()) && variants.contains(&"18万".to_string()), "{variants:?}");
    }

    #[test]
    fn messages_breaking_the_rules_are_caught() {
        let facts = facts();
        let good = "张师傅，上回您说想要凯美瑞，白色那台到店了，8万出头，有空过来看一眼？";
        assert_eq!(check(good, &facts), Vec::<Issue>::new(), "{:?}", check(good, &facts));

        let promise = check("张师傅，这台凯美瑞包无事故，保证没问题，过来看看？", &facts);
        assert!(promise.iter().any(|i| i.kind == "promise"), "{promise:?}");
        let generic = check("尊敬的客户，您曾关注凯美瑞，欢迎到店品鉴。", &facts);
        assert!(generic.iter().any(|i| i.kind == "generic"), "{generic:?}");
        let no_fact = check("哥，最近店里到了一批好车，价格特别合适，有空来看看？", &facts);
        assert!(no_fact.iter().any(|i| i.kind == "no_fact"), "{no_fact:?}");
        let pushy = check("凯美瑞到店了，仅限今天有优惠，速来！", &facts);
        assert!(pushy.iter().any(|i| i.kind == "pushy"), "{pushy:?}");
        // 「十万公里」写成「10万公里」也算引到了
        assert!(!check("您说里程别超过10万公里，这台正好符合。", &facts).iter().any(|i| i.kind == "no_fact"));
        let long = check(&format!("凯美瑞{}", "很划算".repeat(60)), &facts);
        assert!(long.iter().any(|i| i.kind == "long"));
    }

    #[test]
    fn streamed_text_is_split_into_versions_by_marker_lines() {
        let angles: Vec<&Pick> = ANGLES.iter().collect();
        let mut splitter = Splitter::new(&angles);
        let mut got: Vec<Piece> = Vec::new();
        // 标题被拆在两次之间
        splitter.push("好的，下面是三版：\n【价", &mut |p| got.push(p));
        splitter.push("格型】\n张师傅，白色凯美瑞8万", &mut |p| got.push(p));
        splitter.push("出头，\n\n【情感型】\n家里两个孩子，换台大点的\n【稀缺型】\n白色那台只剩这一辆了", &mut |p| got.push(p));
        let texts = |index: usize| -> String {
            got.iter()
                .filter_map(|p| match p {
                    Piece::Text(i, t) if *i == index => Some(t.as_str()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(got.iter().filter(|p| matches!(p, Piece::Start(_))).count(), 3, "三版各有开头");
        assert!(got.iter().any(|p| *p == Piece::Start(0)));
        assert!(texts(0).contains("张师傅，白色凯美瑞8万出头"), "{}", texts(0));
        assert!(!texts(0).contains("好的，下面"), "标题前的客套话不要");
        assert_eq!(tidy_version(&texts(0), &angles), "张师傅，白色凯美瑞8万出头，");
        assert!(texts(1).contains("家里两个孩子"), "{}", texts(1));
        assert!(texts(2).contains("只剩这一辆"), "{}", texts(2));
    }

    #[test]
    fn plain_output_without_markers_is_split_by_blank_lines() {
        let parts = split_plain("张师傅，白色凯美瑞到了，8万出头，有空来看看？\n\n家里两个孩子，换台凯美瑞空间大，有空来试试？\n\n白色那台就这一辆，这周还在。\n", 3);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "张师傅，白色凯美瑞到了，8万出头，有空来看看？");
        let numbered = split_plain("1. 白色凯美瑞到了，8万出头。\n2. 家里两个孩子，空间大。\n3. 白色就这一辆。\n", 3);
        assert_eq!(numbered.len(), 3);
        assert_eq!(numbered[1], "2. 家里两个孩子，空间大。");
        assert_eq!(split_plain("就一句话", 3), vec!["就一句话"]);
    }

    #[test]
    fn marker_lines_are_recognised_in_the_common_spellings() {
        let angles: Vec<&Pick> = ANGLES.iter().collect();
        for line in ["【价格型】", "[情感型]", "**稀缺型**", "2. 情感型", "三、稀缺型", "价格型：", "price"] {
            assert!(angle_marker(line, &angles).is_some(), "{line}");
        }
        assert_eq!(angle_marker("【情感型】", &angles), Some(1));
        assert_eq!(angle_marker("张师傅，上回您说", &angles), None);
    }

    #[test]
    fn the_prompt_carries_the_facts_and_the_rules() {
        let row = LibraryRow {
            id: 1, name: "张师傅".into(), nickname: String::new(), is_group: false, msg_count: 12, last_msg_at: None,
            inactive_days: Some(12), intent_level: Some("A".into()), budget_min: Some(8.0), budget_max: Some(10.0),
            brand_pref: Some("凯美瑞".into()), profile_extracted_at: Some("t".into()),
            profile_summary: Some("自己开店，要拉点货".into()), tag_count: 3, stale: false, voice_pending: 0,
        };
        let ctx = Context {
            row,
            tags: vec![Tag {
                id: 1, category: "需求层".into(), key: "budget".into(), value: "8-10万".into(), confidence: Some(0.9),
                evidence_message_id: None, evidence_text: Some("预算十万以内".into()), evidence_time: None,
                corrected_by_user: false, source: "model".into(),
            }],
            messages: vec![ChatLine {
                local_id: 1, sent_at: "t".into(), sender: "them".into(), sender_name: String::new(), msg_type: "text".into(),
                content: "白色那台还有吗".into(), media_type: "none".into(), voice: None,
            }],
            vehicle: None,
            facts: facts(),
        };
        let user = build_prompt(&ctx, &SCENES[0], &TONES[0], &ANGLES.iter().collect::<Vec<_>>(), None, Some("别提价格"), None);
        for expected in ["张师傅", "A，一个月内要买", "自己开店，要拉点货", "预算：8-10万，他说过：「预算十万以内」", "12 天", "客户：白色那台还有吗", "断联激活", "老熟人", "别提价格", "【价格型】"] {
            assert!(user.contains(expected), "少了「{expected}」：\n{user}");
        }
        assert!(SYSTEM_PROMPT.contains("包无事故") && SYSTEM_PROMPT.contains("没有压力"));
    }
}
