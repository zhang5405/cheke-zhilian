//! 工作台。规划 2.6 节：今日行动清单 Top 20（按意向 × 断联排）+ 月度统计（激活数 / 回复率 / 到店数）。
//!
//! 「该联系的程度」= 意向分 × 断联系数。意向 A 100、B 60、C 25，说了不买的（D）不列。
//! 断联系数看多少天没聊：刚聊过的不急，八到三十天正该跟，凉久了的唤醒看运气。
//! 分析之后又聊了的加一点（该先重新分析），今天已经联系过的往后放。
//! 月度统计靠话术上的效果标记：发出几条、回了几条、到店几个、唤醒了几个沉睡的（发的时候已经 30 天以上没聊）。

use std::collections::HashSet;

use chrono::{DateTime, Datelike, Local};
use serde::Serialize;

use crate::{matching, tags::LibraryRow};

/// 一天最多列几个人
pub const DAILY_LIMIT: usize = 20;

/// 工作台顶上那一行数
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// 导入过的客户
    pub customers: usize,
    pub analyzed: usize,
    pub intent_a: usize,
    pub intent_b: usize,
    /// 意向 A、B，八到三十天没聊：再不跟就凉了
    pub cooling: usize,
    /// 分析过的客户里，三十天以上没聊的
    pub sleeping: usize,
    /// 分析之后又聊了的
    pub stale: usize,
    /// 在售的车
    pub vehicles: usize,
    /// 今天标了「已发」及以后的话术
    pub sent_today: usize,
    /// 今天标了「已回」「已到店」的
    pub replied_today: usize,
}

/// 最该推给这个人的那台车
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActionVehicle {
    pub id: i64,
    pub title: String,
    pub price: Option<f64>,
    pub score: i32,
    /// 对得上的第一条理由
    pub reason: String,
}

/// 清单上的一个人
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    #[serde(flatten)]
    pub row: LibraryRow,
    /// 该联系的程度，越大越该先联系
    pub priority: i32,
    /// 一句话说为什么是他
    pub why: String,
    pub vehicle: Option<ActionVehicle>,
    /// 今天已经发过话术、或者标了已回已到店
    pub contacted_today: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionList {
    pub items: Vec<Action>,
    /// 列得出来的客户一共有多少（不含说了不买的、没分析的）
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MonthStat {
    /// 2026-11
    pub month: String,
    /// 发出去的话术
    pub sent: i64,
    /// 回了的（含到店的）
    pub replied: i64,
    pub visited: i64,
    /// 发的时候已经 30 天以上没聊、后来回了的
    pub reactivated: i64,
}

/// 一个人今天该不该联系：分数和一句为什么。0 分的不列
pub fn priority(level: Option<&str>, idle_days: Option<i64>, stale: bool, contacted_today: bool) -> (i32, String) {
    let Some(level) = level else { return (0, "还没分析".into()) };
    let weight = match level {
        "A" => 100,
        "B" => 60,
        "C" => 25,
        _ => return (0, "说了不买".into()),
    };
    let days = idle_days.unwrap_or(0);
    let (factor, phase) = match days {
        0..=2 => (0.2, "刚聊过，不急"),
        3..=7 => (0.6, "几天没聊了"),
        8..=30 => (1.0, "正该跟"),
        31..=90 => (0.8, "有点凉了"),
        _ => (0.5, "凉了有一阵了"),
    };
    let mut score = (weight as f64 * factor).round() as i32;
    let mut why = format!("{level} 级意向，{days} 天没聊，{phase}");
    if stale {
        score += 20;
        why.push_str("；分析之后又聊了，先重新分析");
    }
    if contacted_today {
        score = ((score as f64) * 0.3).round() as i32;
        why.push_str("；今天已经联系过");
    }
    (score, why)
}

fn count(n: i64) -> usize {
    n.max(0) as usize
}

fn day_of(now: DateTime<Local>) -> String {
    now.format("%Y-%m-%d").to_string()
}

/// 这个月往前数 `months` 个月，新的在前
fn recent_months(now: DateTime<Local>, months: usize) -> Vec<String> {
    let mut list = Vec::with_capacity(months);
    let mut year = now.year();
    let mut month = now.month() as i32;
    for _ in 0..months {
        list.push(format!("{year:04}-{month:02}"));
        month -= 1;
        if month == 0 {
            month = 12;
            year -= 1;
        }
    }
    list
}

/// 今天已经联系过的客户
fn contacted_today(db: &crate::db::Db, today: &str) -> Result<HashSet<i64>, String> {
    let mut stmt = db
        .con
        .prepare("SELECT customer_id FROM scripts WHERE outcome != '' AND substr(updated_at, 1, 10) = ?1 GROUP BY customer_id")
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([today], |r| r.get(0)).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}

pub fn overview(db: &crate::db::Db, now: DateTime<Local>) -> Result<Overview, String> {
    let db_err = |e: rusqlite::Error| e.to_string();
    let rows = db.library(now).map_err(db_err)?;
    let today = day_of(now);
    let overview = Overview {
        customers: rows.len(),
        analyzed: rows.iter().filter(|r| r.profile_extracted_at.is_some()).count(),
        intent_a: rows.iter().filter(|r| r.intent_level.as_deref() == Some("A")).count(),
        intent_b: rows.iter().filter(|r| r.intent_level.as_deref() == Some("B")).count(),
        cooling: rows
            .iter()
            .filter(|r| matches!(r.intent_level.as_deref(), Some("A" | "B")) && r.inactive_days.is_some_and(|d| (8..=30).contains(&d)))
            .count(),
        sleeping: rows.iter().filter(|r| r.profile_extracted_at.is_some() && r.inactive_days.is_some_and(|d| d > 30)).count(),
        stale: rows.iter().filter(|r| r.stale).count(),
        vehicles: count(
            db.con.query_row("SELECT COUNT(*) FROM vehicles WHERE status = 'active'", [], |r| r.get(0)).map_err(db_err)?,
        ),
        sent_today: count(
            db.con
                .query_row(
                    "SELECT COUNT(*) FROM scripts WHERE outcome != '' AND substr(sent_at, 1, 10) = ?1",
                    [&today],
                    |r| r.get(0),
                )
                .map_err(db_err)?,
        ),
        replied_today: count(
            db.con
                .query_row(
                    "SELECT COUNT(*) FROM scripts WHERE outcome IN ('replied', 'visited') AND substr(updated_at, 1, 10) = ?1",
                    [&today],
                    |r| r.get(0),
                )
                .map_err(db_err)?,
        ),
    };
    Ok(overview)
}

/// 今日行动清单：该联系的排好序，前面的带上最该推的车
pub fn actions(db: &crate::db::Db, now: DateTime<Local>, limit: usize) -> Result<ActionList, String> {
    let rows = db.library(now).map_err(|e| e.to_string())?;
    let contacted = contacted_today(db, &day_of(now))?;
    let mut items: Vec<Action> = Vec::new();
    let mut total = 0;
    for row in rows {
        if row.profile_extracted_at.is_none() {
            continue;
        }
        let done = contacted.contains(&row.id);
        let (priority, why) = priority(row.intent_level.as_deref(), row.inactive_days, row.stale, done);
        if priority == 0 {
            continue;
        }
        total += 1;
        items.push(Action { row, priority, why, vehicle: None, contacted_today: done });
    }
    items.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then(b.row.inactive_days.cmp(&a.row.inactive_days))
            .then_with(|| a.row.name.cmp(&b.row.name))
    });
    items.truncate(limit.max(1));
    // 匹配要一个个算，只给排上清单的人算
    for action in &mut items {
        let Ok(matches) = matching::for_customer(db, action.row.id, now) else { continue };
        if let Some(best) = matches.items.first().filter(|m| m.score > 0) {
            action.vehicle = Some(ActionVehicle {
                id: best.vehicle.id,
                title: best.vehicle.title.clone(),
                price: best.vehicle.price,
                score: best.score,
                reason: best.reasons.iter().find(|r| r.points > 0).map(|r| r.text.clone()).unwrap_or_default(),
            });
        }
    }
    Ok(ActionList { items, total })
}

/// 近几个月的效果。没有记录的月份也列出来，都是 0
pub fn monthly(db: &crate::db::Db, now: DateTime<Local>, months: usize) -> Result<Vec<MonthStat>, String> {
    let db_err = |e: rusqlite::Error| e.to_string();
    let mut stmt = db
        .con
        .prepare(
            "SELECT substr(sent_at, 1, 7) AS month, COUNT(*),
                    SUM(outcome IN ('replied', 'visited')), SUM(outcome = 'visited'),
                    SUM(idle_at_send >= 30 AND outcome IN ('replied', 'visited'))
               FROM scripts
              WHERE sent_at IS NOT NULL AND outcome != ''
              GROUP BY month
              ORDER BY month DESC
              LIMIT ?1",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map([months as i64], |r| {
            Ok(MonthStat {
                month: r.get(0)?,
                sent: r.get(1)?,
                replied: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                visited: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                reactivated: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
            })
        })
        .map_err(db_err)?;
    let found: Vec<MonthStat> = rows.collect::<rusqlite::Result<_>>().map_err(db_err)?;
    Ok(recent_months(now, months)
        .into_iter()
        .map(|month| {
            found
                .iter()
                .find(|m| m.month == month)
                .cloned()
                .unwrap_or(MonthStat { month, sent: 0, replied: 0, visited: 0, reactivated: 0 })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{CustomerRow, NewMessage},
        scripts::NewScript,
        tags::{NewTag, ProfileUpdate},
    };

    fn open(name: &str) -> crate::db::Db {
        let path = crate::testutil::temp(format!("cheke_workbench_test_{name}.db"));
        let _ = std::fs::remove_file(&path);
        crate::db::Db::open(&path, &[11; 32]).unwrap()
    }

    fn now() -> DateTime<Local> {
        DateTime::parse_from_rfc3339("2026-11-30T12:00:00+08:00").unwrap().with_timezone(&Local)
    }

    /// 一个客户，最后一条消息是 `idle` 天前；`level` 给了就分析过
    fn customer(db: &mut crate::db::Db, name: &str, idle: i64, level: Option<&str>) -> i64 {
        let now = now();
        let last = (now - chrono::TimeDelta::try_days(idle).unwrap()).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        let stamp = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        let (id, _) = db
            .import_contact(
                &format!("wxid_{name}"),
                &CustomerRow { name: name.into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(1), sender: "them".into(), sender_name: String::new(), sent_at: last,
                    msg_type: "text".into(), content: "你好".into(), content_hash: format!("h_{name}"),
                    media_type: "none".into(), voice: None, media: None,
                }],
                Some(&format!("seed:{name}")),
                &stamp,
            )
            .unwrap();
        if let Some(level) = level {
            db.save_profile(
                id,
                &ProfileUpdate {
                    tags: vec![NewTag {
                        key: "intent_level".into(), value: level.into(), confidence: Some(0.9), evidence_message_id: None,
                        evidence_text: None, evidence_time: None, source: "model",
                    }],
                    summary: String::new(), budget: None, note: String::new(), model: "seed".into(),
                },
                &stamp,
            )
            .unwrap();
        }
        id
    }

    #[test]
    fn urgency_is_intent_times_how_long_since_last_contact() {
        // 刚聊过的 A 级，不如十二天没聊的 B 级急
        assert_eq!(priority(Some("A"), Some(1), false, false), (20, "A 级意向，1 天没聊，刚聊过，不急".into()));
        assert_eq!(priority(Some("A"), Some(12), false, false).0, 100);
        assert_eq!(priority(Some("B"), Some(12), false, false).0, 60);
        assert_eq!(priority(Some("C"), Some(12), false, false).0, 25);
        assert_eq!(priority(Some("A"), Some(120), false, false).0, 50, "凉久了的打对折");
        // 有新消息没分析的加 20；今天联系过的只剩三成
        let (score, why) = priority(Some("B"), Some(12), true, false);
        assert_eq!(score, 80);
        assert!(why.contains("先重新分析"), "{why}");
        let (score, why) = priority(Some("A"), Some(12), false, true);
        assert_eq!(score, 30);
        assert!(why.contains("今天已经联系过"), "{why}");
        // 说了不买的、没分析的，不列
        assert_eq!(priority(Some("D"), Some(12), false, false).0, 0);
        assert_eq!(priority(None, Some(12), false, false).0, 0);
    }

    #[test]
    fn the_action_list_is_sorted_and_bring_the_best_car() {
        use crate::vehicle_parse::VehicleInput;
        let mut db = open("list");
        let now = now();
        customer(&mut db, "刚聊过", 1, Some("A"));
        customer(&mut db, "正该跟", 12, Some("B"));
        customer(&mut db, "凉透了", 200, Some("A"));
        customer(&mut db, "说了不买", 12, Some("D"));
        customer(&mut db, "没分析", 12, None);
        let mut car = VehicleInput { title: "哈弗H6 2021款 1.5T 七座 7.8万".into(), ..VehicleInput::default() };
        car.tidy();
        let car_id = db.save_vehicle(None, &car, "2026-11-01T00:00:00+08:00").unwrap();

        let list = actions(&db, now, 20).unwrap();
        let names: Vec<&str> = list.items.iter().map(|a| a.row.name.as_str()).collect();
        assert_eq!(names, vec!["正该跟", "凉透了", "刚聊过"], "B 级十二天没聊的排第一，刚聊过的 A 级最后");
        assert_eq!(list.items[0].priority, 60);
        assert_eq!(list.total, 3, "说了不买的、没分析的不算");
        assert!(list.items.iter().all(|a| a.vehicle.is_none()), "没有能对得上的车（没标签），不带车");

        // 给「正该跟」一个对得上的标签，再排一次
        let id = list.items[0].row.id;
        let tag = |key: &str, value: &str| NewTag {
            key: key.into(), value: value.into(), confidence: Some(0.9), evidence_message_id: None,
            evidence_text: None, evidence_time: None, source: "model",
        };
        db.save_profile(
            id,
            &ProfileUpdate {
                tags: vec![tag("intent_level", "B"), tag("brand_pref", "哈弗H6")],
                summary: String::new(), budget: None, note: String::new(), model: "seed".into(),
            },
            "2026-11-30T12:00:00+08:00",
        )
        .unwrap();
        let list = actions(&db, now, 20).unwrap();
        assert_eq!(list.items[0].row.name, "正该跟");
        let best = list.items[0].vehicle.as_ref().expect("该带上哈弗");
        assert_eq!((best.id, best.score), (car_id, 25));
        assert!(best.reason.contains("哈弗"), "{}", best.reason);
        assert!(list.items[1].vehicle.is_none(), "别人的不带");
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_workbench_test_list.db"));
    }

    #[test]
    fn monthly_numbers_come_from_the_marks_and_reactivated_means_a_sleeping_customer_replied() {
        let mut db = open("month");
        let now = now();
        let sleeper = customer(&mut db, "沉睡的", 45, Some("B"));
        let warm = customer(&mut db, "常聊的", 3, Some("A"));
        let stamp = "2026-11-30T12:00:00+08:00";
        let item = |content: &str| NewScript {
            scene: "wake".into(), tone: "buddy".into(), angle: "price".into(), content: content.into(),
            original: None, warnings: vec![], model: None,
        };
        let saved = db.save_scripts("b1", sleeper, None, &[item("一")], stamp).unwrap();
        let warm_scripts = db.save_scripts("b2", warm, None, &[item("二"), item("三")], stamp).unwrap();
        // 标「已发」的那一刻记下当时多少天没聊
        let marked = db.update_script(saved[0].id, None, None, Some("sent"), stamp).unwrap().unwrap();
        assert_eq!((marked.sent_at.as_deref(), marked.idle_at_send), (Some(stamp), Some(45)));
        db.update_script(saved[0].id, None, None, Some("replied"), stamp).unwrap();
        db.update_script(warm_scripts[0].id, None, None, Some("sent"), stamp).unwrap();
        db.update_script(warm_scripts[1].id, None, None, Some("visited"), stamp).unwrap();
        // 没标过的不算发出去
        db.save_scripts("b3", warm, None, &[item("没发")], stamp).unwrap();

        let months = monthly(&db, now, 6).unwrap();
        assert_eq!(months.len(), 6);
        assert_eq!(months[0].month, "2026-11");
        assert_eq!((months[0].sent, months[0].replied, months[0].visited, months[0].reactivated), (3, 2, 1, 1), "三条发出去，一条回了、一条到店；到店那条发的时候只有 3 天没聊，不算唤醒");
        assert_eq!(months[0].replied as f64 / months[0].sent as f64, 2.0 / 3.0);
        assert_eq!(months[1].month, "2026-10");
        assert_eq!(months[1].sent, 0);
        assert_eq!(months[1].sent, 0, "上个月没发过就是 0，回复率在界面上画成 —");

        let overview = overview(&db, now).unwrap();
        assert_eq!((overview.customers, overview.analyzed, overview.sent_today, overview.replied_today), (2, 2, 3, 2));
        assert_eq!((overview.cooling, overview.sleeping), (0, 1));

        // 今天联系过的往后放
        let list = actions(&db, now, 20).unwrap();
        let names: Vec<&str> = list.items.iter().map(|a| a.row.name.as_str()).collect();
        // 都联系过以后只剩三成：A 级 3 天 60×0.3=18，B 级 45 天 48×0.3=14，所以常聊的在前
        assert_eq!(names, vec!["常聊的", "沉睡的"]);
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_workbench_test_month.db"));
    }
}
