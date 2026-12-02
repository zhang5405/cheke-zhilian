//! 标签和客户画像的存取。规划 2.2 节的五层标签，5.1 节的 tags 表。
//!
//! 一条标签 = 值 + 置信度 + 原文证据。证据指向库里的一条消息，界面上点一下能跳回原话。

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::db::{ChatLine, Db};

/// 标签的 key → 属于哪一层。规划 2.2 节的五层；模型自己起的 key 归到「其他」
pub fn category_of(key: &str) -> &'static str {
    match key {
        "intent_level" | "buy_time" | "decision_role" => "意向层",
        "budget" | "brand_pref" | "body_pref" | "usage" | "new_or_used" | "trade_in" | "finance" => "需求层",
        "sensitive_point" | "resistance" => "心理层",
        "viewed_cars" | "active_hours" | "inactive_days" => "行为层",
        "gender" | "age_band" | "occupation" | "city" => "基础层",
        _ => "其他",
    }
}

/// 一条标签，给界面看的
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: i64,
    pub category: String,
    pub key: String,
    pub value: String,
    pub confidence: Option<f64>,
    /// 证据指向的消息。点一下跳到聊天原文
    pub evidence_message_id: Option<i64>,
    /// 模型引用的原话。只有和那条消息对得上才留
    pub evidence_text: Option<String>,
    pub evidence_time: Option<String>,
    pub corrected_by_user: bool,
    /// model 是模型给的，rule 是程序按规则算的
    pub source: String,
}

/// 要写进库的一条标签
#[derive(Debug, Clone)]
pub struct NewTag {
    pub key: String,
    pub value: String,
    pub confidence: Option<f64>,
    pub evidence_message_id: Option<i64>,
    pub evidence_text: Option<String>,
    pub evidence_time: Option<String>,
    pub source: &'static str,
}

/// 一次抽取的结果：标签和画像摘要。画像里那几个结构化的栏目不在这里给，
/// 存的时候从标签里现取，这样人工修正过的标签能盖过模型给的
pub struct ProfileUpdate {
    pub tags: Vec<NewTag>,
    pub summary: String,
    /// 预算区间（万元）。模型直接给的数字
    pub budget: Option<(f64, f64)>,
    /// 抽取时的说明，比如「只分析了最近 800 条」
    pub note: String,
    pub model: String,
}

/// 客户库里的一行
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRow {
    pub id: i64,
    pub name: String,
    pub nickname: String,
    pub is_group: bool,
    pub msg_count: usize,
    /// 库里最后一条消息的时间
    pub last_msg_at: Option<String>,
    /// 到现在多少天没聊了
    pub inactive_days: Option<i64>,
    pub intent_level: Option<String>,
    pub budget_min: Option<f64>,
    pub budget_max: Option<f64>,
    pub brand_pref: Option<String>,
    pub profile_extracted_at: Option<String>,
    pub profile_summary: Option<String>,
    pub tag_count: usize,
    /// 分析之后又导入了新消息，画像可能过时了
    pub stale: bool,
    /// 还没转写的语音条数（本机有音频的）
    pub voice_pending: usize,
}

/// 布尔类的标签值 → 是 / 否 / 说不准。否定词优先：「没有车要置换」里也有个「有」字
pub fn parse_yes_no(value: &str) -> Option<bool> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let has = |words: &[&str]| words.iter().any(|w| v.contains(w));
    if has(&["不确定", "不清楚", "未知", "没提", "未提", "不详", "没说", "没聊"]) {
        return None;
    }
    if has(&["没有", "不需要", "不要", "不用", "不考虑", "没", "无", "否", "不"]) {
        return Some(false);
    }
    if has(&["有", "是", "需要", "要", "考虑", "可以", "会"]) {
        return Some(true);
    }
    None
}

impl Db {
    /// 把一次抽取的结果写进库：换掉这个客户原来由模型给的标签（人工修正过的留着），
    /// 再从标签里取出画像栏目。一次事务。
    pub fn save_profile(&mut self, customer_id: i64, update: &ProfileUpdate, now: &str) -> rusqlite::Result<()> {
        let tx = self.con.transaction()?;
        tx.execute(
            "DELETE FROM tags WHERE customer_id = ?1 AND source = 'model' AND corrected_by_user = 0",
            [customer_id],
        )?;
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO tags
                   (customer_id, category, tag_key, value, confidence, evidence_message_id,
                    evidence_text, evidence_time, source, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for tag in &update.tags {
                let key = tag.key.trim();
                let value = tag.value.trim();
                if key.is_empty() || value.is_empty() {
                    continue;
                }
                insert.execute(params![
                    customer_id,
                    category_of(key),
                    key,
                    value.chars().take(200).collect::<String>(),
                    tag.confidence.map(|c| c.clamp(0.0, 1.0)),
                    tag.evidence_message_id,
                    tag.evidence_text,
                    tag.evidence_time,
                    tag.source,
                    now,
                ])?;
            }
        }

        // 画像栏目从标签里取：人工修正的优先，其次程序算的，再看把握大小
        let best = |key: &str| -> rusqlite::Result<Option<String>> {
            Ok(tx
                .query_row(
                    "SELECT value FROM tags WHERE customer_id = ?1 AND tag_key = ?2
                     ORDER BY corrected_by_user DESC, source = 'rule' DESC, confidence DESC, id DESC
                     LIMIT 1",
                    params![customer_id, key],
                    |r| r.get(0),
                )
                .optional()?)
        };
        let text = |key: &str| best(key);
        let flag = |key: &str| best(key).map(|v| v.and_then(|v| parse_yes_no(&v)));
        let level = text("intent_level")?.filter(|v| matches!(v.as_str(), "A" | "B" | "C" | "D" | "a" | "b" | "c" | "d"))
            .map(|v| v.to_uppercase());
        let (budget_min, budget_max) = match update.budget {
            Some((a, b)) => (Some(a.min(b)), Some(a.max(b))),
            None => (None, None),
        };
        tx.execute(
            "UPDATE customers SET
                profile_summary = ?2,
                profile_extracted_at = ?3,
                profile_model = ?4,
                profile_note = ?5,
                intent_level = ?6,
                budget_min = ?7, budget_max = ?8,
                brand_pref = ?9, body_pref = ?10, usage = ?11,
                want_tradein = ?12, want_finance = ?13,
                gender = ?14, age_band = ?15, occupation = ?16, city = ?17,
                contact_days = ?18
             WHERE id = ?1",
            params![
                customer_id,
                update.summary,
                now,
                update.model,
                update.note,
                level,
                budget_min,
                budget_max,
                text("brand_pref")?,
                text("body_pref")?,
                text("usage")?,
                flag("trade_in")?,
                flag("finance")?,
                text("gender")?,
                text("age_band")?,
                text("occupation")?,
                text("city")?,
                text("inactive_days")?.and_then(|v| v.parse::<i64>().ok()),
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn tags_for(&self, customer_id: i64) -> rusqlite::Result<Vec<Tag>> {
        let mut stmt = self.con.prepare(
            "SELECT id, category, tag_key, value, confidence, evidence_message_id, evidence_text,
                    evidence_time, corrected_by_user, source
               FROM tags WHERE customer_id = ?1
              ORDER BY corrected_by_user DESC, source = 'rule' DESC, confidence DESC, id",
        )?;
        let rows = stmt.query_map([customer_id], |r| {
            Ok(Tag {
                id: r.get(0)?,
                category: r.get(1)?,
                key: r.get(2)?,
                value: r.get(3)?,
                confidence: r.get(4)?,
                evidence_message_id: r.get(5)?,
                evidence_text: r.get(6)?,
                evidence_time: r.get(7)?,
                corrected_by_user: r.get::<_, i64>(8)? != 0,
                source: r.get(9)?,
            })
        })?;
        rows.collect()
    }

    /// 导入过的客户，带着画像和统计。`now` 是现在的时间，用来算断联天数
    pub fn library(&self, now: chrono::DateTime<chrono::Local>) -> rusqlite::Result<Vec<LibraryRow>> {
        let mut stmt = self.con.prepare(
            "SELECT c.id, c.name, c.nickname, c.is_group, c.intent_level, c.budget_min, c.budget_max,
                    c.brand_pref, c.profile_extracted_at, c.profile_summary, c.last_imported_at,
                    (SELECT COUNT(*) FROM messages m WHERE m.customer_id = c.id),
                    (SELECT MAX(m.sent_at) FROM messages m WHERE m.customer_id = c.id),
                    (SELECT COUNT(*) FROM tags t WHERE t.customer_id = c.id),
                    (SELECT COUNT(*) FROM messages m JOIN message_media g ON g.message_id = m.id AND g.kind = 'voice'
                      WHERE m.customer_id = c.id AND m.media_type = 'voice' AND m.is_voice_transcript = 0)
               FROM customers c
              WHERE c.last_imported_at IS NOT NULL
              ORDER BY c.name",
        )?;
        let rows = stmt.query_map([], |r| {
            let last_msg_at: Option<String> = r.get(12)?;
            let inactive_days = last_msg_at.as_deref().and_then(|iso| chrono::DateTime::parse_from_rfc3339(iso).ok()).map(|t| {
                let days = (now - t.with_timezone(&chrono::Local)).num_days();
                days.max(0)
            });
            let extracted_at: Option<String> = r.get(8)?;
            let imported_at: Option<String> = r.get(10)?;
            Ok(LibraryRow {
                id: r.get(0)?,
                name: r.get(1)?,
                nickname: r.get(2)?,
                is_group: r.get::<_, i64>(3)? != 0,
                intent_level: r.get(4)?,
                budget_min: r.get(5)?,
                budget_max: r.get(6)?,
                brand_pref: r.get(7)?,
                stale: match (&extracted_at, &imported_at) {
                    (Some(a), Some(b)) => a < b,
                    _ => false,
                },
                profile_extracted_at: extracted_at,
                profile_summary: r.get(9)?,
                msg_count: r.get::<_, i64>(11)?.max(0) as usize,
                last_msg_at,
                inactive_days,
                tag_count: r.get::<_, i64>(13)?.max(0) as usize,
                voice_pending: r.get::<_, i64>(14)?.max(0) as usize,
            })
        })?;
        rows.collect()
    }

    pub fn customer_messages(&self, customer_id: i64) -> rusqlite::Result<Vec<ChatLine>> {
        let mut stmt = self.con.prepare(
            "SELECT id, sent_at, sender, sender_name, msg_type, content, media_type,
                    voice_duration_sec, is_voice_transcript
               FROM messages WHERE customer_id = ?1
              ORDER BY sent_at, id",
        )?;
        let rows = stmt.query_map([customer_id], |r| {
            let content: String = r.get(5)?;
            let transcript = if r.get::<_, i64>(8)? != 0 { content.clone() } else { String::new() };
            let voice = r.get::<_, Option<f64>>(7)?.map(|duration_sec| crate::db::VoiceInfo { duration_sec, transcript });
            Ok(ChatLine {
                local_id: r.get(0)?,
                sent_at: r.get(1)?,
                sender: r.get(2)?,
                sender_name: r.get(3)?,
                msg_type: r.get(4)?,
                content,
                media_type: r.get(6)?,
                voice,
            })
        })?;
        rows.collect()
    }

    pub fn customer_name(&self, customer_id: i64) -> rusqlite::Result<Option<String>> {
        self.con
            .query_row("SELECT name FROM customers WHERE id = ?1", [customer_id], |r| r.get(0))
            .optional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{CustomerRow, NewMessage};

    fn msg(id: i64, sent_at: &str, sender: &str, content: &str) -> NewMessage {
        NewMessage {
            local_id: Some(id),
            sender: sender.into(),
            sender_name: String::new(),
            sent_at: sent_at.into(),
            msg_type: "text".into(),
            content: content.into(),
            content_hash: format!("{id}|{sent_at}|{sender}|{content}"),
            media_type: "none".into(),
            voice: None,
            media: None,
        }
    }

    fn tag(key: &str, value: &str, confidence: f64, evidence: Option<i64>) -> NewTag {
        NewTag {
            key: key.into(),
            value: value.into(),
            confidence: Some(confidence),
            evidence_message_id: evidence,
            evidence_text: None,
            evidence_time: evidence.map(|_| "2026-01-01T10:00:00+08:00".into()),
            source: "model",
        }
    }

    #[test]
    fn tags_fill_the_profile_and_a_correction_wins_over_the_model() {
        let path = crate::testutil::temp(format!("cheke_tags_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut db = Db::open(&path, &[7; 32]).unwrap();
        let now = "2026-01-02T00:00:00+08:00";
        let (id, _) = db
            .import_contact(
                "wxid_a",
                &CustomerRow { name: "张三".into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![
                    msg(1, "2026-01-01T10:00:00+08:00", "them", "预算八万左右"),
                    msg(2, "2026-01-01T10:01:00+08:00", "them", "有台旧车想置换"),
                    msg(3, "2026-01-01T10:02:00+08:00", "me", "在的"),
                ],
                Some("rowid:3"),
                now,
            )
            .unwrap();

        db.save_profile(
            id,
            &ProfileUpdate {
                tags: vec![
                    tag("intent_level", "b", 0.9, Some(1)),
                    tag("trade_in", "有", 0.95, Some(2)),
                    tag("finance", "没提", 0.3, None),
                    tag("sensitive_point", "价格", 0.7, Some(1)),
                    tag("", "空的 key 不存", 0.9, None),
                ],
                summary: "想换车的张先生".into(),
                budget: Some((7.0, 8.5)),
                note: String::new(),
                model: "test-model".into(),
            },
            now,
        )
        .unwrap();

        let tags = db.tags_for(id).unwrap();
        assert_eq!(tags.len(), 4, "意向等级、置换、贷款、在意价格；空 key 的那条不该存");
        let row_budget: (Option<f64>, Option<f64>) = db.con.query_row("SELECT budget_min, budget_max FROM customers WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(row_budget, (Some(7.0), Some(8.5)), "预算取模型给的数字区间");
        let level = tags.iter().find(|t| t.key == "intent_level").unwrap();
        assert_eq!(level.category, "意向层", "意向等级归意向层");
        assert_eq!(tags[0].key, "trade_in", "把握最大的排在最前");
        assert!(tags.iter().any(|t| t.category == "心理层" && t.key == "sensitive_point"));

        // 人工把意向等级改成 A：之后再抽取，这一条要留着，并且盖过模型给的
        db.con
            .execute("UPDATE tags SET value = 'A', corrected_by_user = 1 WHERE customer_id = ?1 AND tag_key = 'intent_level'", [id])
            .unwrap();
        db.save_profile(
            id,
            &ProfileUpdate {
                tags: vec![tag("intent_level", "C", 0.6, Some(3))],
                budget: None,
                summary: "第二次抽取".into(),
                note: "只分析了最近 3 条".into(),
                model: "test-model".into(),
            },
            now,
        )
        .unwrap();

        let row: (String, Option<String>, Option<f64>, Option<f64>, Option<i64>, Option<i64>, String, Option<f64>) = db
            .con
            .query_row(
                "SELECT profile_summary, intent_level, budget_min, budget_max, want_tradein, want_finance, profile_note, contact_days
                   FROM customers WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .unwrap();
        assert_eq!(row.0, "第二次抽取");
        assert_eq!(row.1.as_deref(), Some("A"), "人工修正过的要留着，并且写进画像");
        assert_eq!((row.2, row.3), (None, None), "第二次没给出预算，画像里的预算要跟着清掉");
        assert_eq!(row.4, None, "第二次抽取没有置换这条标签，画像栏目要跟着清掉");
        assert_eq!(row.5, None, "「没提」算不成是或否");
        assert_eq!(row.6, "只分析了最近 3 条");

        let tags = db.tags_for(id).unwrap();
        assert_eq!(tags.iter().filter(|t| t.corrected_by_user).count(), 1, "人工修正的那条只有一条");
        assert_eq!(tags.iter().filter(|t| t.key == "intent_level").count(), 2, "模型重新给的 C 和人工改的 A 并存");
        assert_eq!(tags.iter().filter(|t| t.key == "budget_min").count(), 0, "第一次抽取的预算标签被换掉了");
        assert!(tags[0].corrected_by_user, "人工修正的排在最前");

        let now = chrono::Local::now();
        let library = db.library(now).unwrap();
        assert_eq!(library.len(), 1);
        assert_eq!(library[0].intent_level.as_deref(), Some("A"));
        assert_eq!(library[0].tag_count, 2, "人工改的 A 和模型重新给的 C；第一次抽取的其余标签都被换掉了");
        assert!(library[0].inactive_days.unwrap() >= 0);

        let lines = db.customer_messages(id).unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2].sender, "me");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn yes_no_values_are_read_carefully() {
        assert_eq!(parse_yes_no("有"), Some(true));
        assert_eq!(parse_yes_no("需要分期"), Some(true));
        assert_eq!(parse_yes_no("没有车要置换"), Some(false), "否定词优先");
        assert_eq!(parse_yes_no("不考虑贷款"), Some(false));
        assert_eq!(parse_yes_no("没提"), None);
        assert_eq!(parse_yes_no("不确定"), None);
        assert_eq!(parse_yes_no(""), None);
    }

    #[test]
    fn every_planned_tag_key_has_a_layer() {
        for (key, layer) in [
            ("intent_level", "意向层"), ("budget", "需求层"), ("resistance", "心理层"),
            ("viewed_cars", "行为层"), ("gender", "基础层"),
        ] {
            assert_eq!(category_of(key), layer);
        }
        assert_eq!(category_of("whatever_the_model_invents"), "其他");
    }
}
