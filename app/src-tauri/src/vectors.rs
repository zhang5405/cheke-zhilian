//! 向量层。规划 2.3 节：一个客户一个向量、一台车一个向量，不分块。
//!
//! 向量负责「捞得全」：客户和车都变成一串数字，意思相近的靠得近。
//! 「家里两个孩子想要大空间」和「七座大空间 SUV」光靠标签对不上，靠向量能对上。
//! 没配向量模型也不报错，匹配退回只按标签打分，这是规划写的降级路径。
//!
//! 和规划不一样的地方：向量直接存在我们自己的表里（规划 5.1 节的 embeddings 表，
//! vector 是 BLOB），相似度在 Rust 里现算，没用 sqlite-vec 插件。
//! 几百上千个客户和车现算只要几毫秒，到了几万个再换插件。

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    ai::{self, CallError},
    db::Db,
    models::Endpoint,
    tags::Tag,
    vehicles::{self, Vehicle, COLUMNS},
};

/// 一次送几段文字去算向量
const BATCH: usize = 16;

/// 向量是谁的
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Customer,
    Vehicle,
}

impl Owner {
    fn as_str(self) -> &'static str {
        match self {
            Owner::Customer => "customer",
            Owner::Vehicle => "vehicle",
        }
    }
}

/// 一次「更新向量」的结果
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedSummary {
    pub customers_done: usize,
    pub vehicles_done: usize,
    pub seconds: u64,
    /// 用的哪个向量模型。没配是 None
    pub model: Option<String>,
    /// 向量几维
    pub dim: Option<usize>,
}

/// 向量层现在的样子，给设置页看
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedStatus {
    /// 向量模型配好了没有
    pub configured: bool,
    /// 用的是哪套配置的哪个模型
    pub provider: String,
    pub model: String,
    /// 已经有向量的客户数、分析过的客户总数
    pub customers_done: usize,
    pub customers_total: usize,
    /// 已经有向量的在售车源数、在售车源总数
    pub vehicles_done: usize,
    pub vehicles_total: usize,
}

/// 同一时间只跑一个向量更新
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn try_start() -> bool {
    !RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst)
}

pub fn finish() {
    RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// 标签 → 一句给向量模型看的话
fn phrase(tag: &Tag) -> Option<String> {
    let value = tag.value.trim();
    if value.is_empty() {
        return None;
    }
    Some(
        match tag.key.as_str() {
            "intent_level" => format!("意向等级{value}"),
            "buy_time" => format!("打算{value}买车"),
            "budget" => format!("预算{value}"),
            "brand_pref" => format!("关注的车：{value}"),
            "body_pref" => format!("想要{value}"),
            "usage" => format!("用途：{value}"),
            "new_or_used" => format!("对车的要求：{value}"),
            "trade_in" => format!("置换：{value}"),
            "finance" => format!("贷款：{value}"),
            "sensitive_point" => format!("在意{value}"),
            "resistance" => format!("顾虑：{value}"),
            "viewed_cars" => format!("看过的车：{value}"),
            "decision_role" => format!("谁拍板：{value}"),
            "gender" | "age_band" | "occupation" | "city" => value.to_string(),
            _ => return None,
        },
    )
}

/// 哪些标签的原话要放进向量的素材里（规划 2.3 节的「原话关键句」）
fn quote_wanted(key: &str) -> bool {
    matches!(key, "brand_pref" | "body_pref" | "usage" | "new_or_used" | "sensitive_point" | "viewed_cars" | "buy_time")
}

/// 客户的向量素材：画像摘要 + 标签 + 原话关键句
pub fn customer_text(summary: Option<&str>, tags: &[Tag]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(summary) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(summary.to_string());
    }
    for tag in tags {
        if let Some(phrase) = phrase(tag) {
            parts.push(phrase);
        }
        if quote_wanted(&tag.key) {
            if let Some(quote) = tag.evidence_text.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
                parts.push(format!("客户说过：「{quote}」"));
            }
        }
    }
    parts.join("。")
}

/// 车源的向量素材：车型 + 年款 + 卖点 + 价格（规划 2.3 节）
pub fn vehicle_text(v: &Vehicle) -> String {
    let mut facts: Vec<String> = Vec::new();
    if let Some(year) = v.year {
        facts.push(format!("{year}款"));
    }
    for part in [&v.brand, &v.model] {
        if !part.trim().is_empty() {
            facts.push(part.trim().to_string());
        }
    }
    if !v.body_type.is_empty() {
        facts.push(v.body_type.clone());
    }
    if !v.transmission.is_empty() {
        facts.push(format!("{}挡", v.transmission));
    }
    if let Some(d) = v.displacement {
        facts.push(format!("排量{d}"));
    }
    if !v.color.is_empty() {
        facts.push(v.color.clone());
    }
    if let Some(km) = v.mileage {
        facts.push(format!("里程{}万公里", km as f64 / 10_000.0));
    }
    if let Some(price) = v.price {
        facts.push(format!("售价{price}万"));
    }
    let mut parts = vec![facts.join(" ")];
    if !v.highlights.trim().is_empty() {
        parts.push(format!("卖点：{}", v.highlights.trim()));
    }
    if !v.description.trim().is_empty() {
        parts.push(v.description.trim().to_string());
    }
    parts.join("。")
}

/// 两个向量有多像：1 是一模一样，0 是没关系
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (dot, na, nb) = a.iter().zip(b).fold((0.0f64, 0.0f64, 0.0f64), |(dot, na, nb), (x, y)| {
        (dot + (*x as f64) * (*y as f64), na + (*x as f64).powi(2), nb + (*y as f64).powi(2))
    });
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    (dot / (na * nb).sqrt()) as f32
}

fn to_blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn from_blob(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

impl Db {
    /// 某个人（某台车）现在存的向量：用的哪个模型、向量本身、什么时候算的
    pub fn embedding_of(&self, owner: Owner, id: i64) -> Option<(String, Vec<f32>, String)> {
        self.con
            .query_row(
                "SELECT model_name, vector, updated_at FROM embeddings WHERE owner_type = ?1 AND owner_id = ?2",
                rusqlite::params![owner.as_str(), id],
                |r| Ok((r.get(0)?, from_blob(&r.get::<_, Vec<u8>>(1)?), r.get(2)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    /// 某一类里用同一个模型算过的全部向量
    pub fn embeddings_for(&self, owner: Owner, model: &str) -> Vec<(i64, Vec<f32>)> {
        let Ok(mut stmt) = self.con.prepare("SELECT owner_id, vector FROM embeddings WHERE owner_type = ?1 AND model_name = ?2") else {
            return Vec::new();
        };
        stmt.query_map(rusqlite::params![owner.as_str(), model], |r| Ok((r.get(0)?, from_blob(&r.get::<_, Vec<u8>>(1)?))))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn put_embedding(&mut self, owner: Owner, id: i64, model: &str, vector: &[f32]) {
        let _ = self.con.execute(
            "INSERT INTO embeddings (owner_type, owner_id, model_name, dim, vector, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(owner_type, owner_id) DO UPDATE SET
               model_name = excluded.model_name, dim = excluded.dim, vector = excluded.vector, updated_at = excluded.updated_at",
            rusqlite::params![owner.as_str(), id, model, vector.len() as i64, to_blob(vector), now_iso()],
        );
    }

    /// 清掉没了主人的向量：删掉的客户和车、还没分析过的客户、已经卖掉的车
    pub fn prune_embeddings(&mut self) {
        let _ = self.con.execute(
            "DELETE FROM embeddings WHERE
               (owner_type = 'customer' AND NOT EXISTS (
                   SELECT 1 FROM customers c WHERE c.id = owner_id AND c.profile_extracted_at IS NOT NULL))
            OR (owner_type = 'vehicle' AND NOT EXISTS (
                   SELECT 1 FROM vehicles v WHERE v.id = owner_id AND v.status = 'active'))",
            [],
        );
    }
}

/// 要算向量的客户：分析过的、还没有新向量的。回来的是 id 和它的素材
fn stale_customers(db: &Db, model: &str) -> Vec<(i64, String)> {
    let Ok(mut stmt) = db.con.prepare(
        "SELECT c.id, c.updated_at, e.model_name, e.updated_at
           FROM customers c LEFT JOIN embeddings e ON e.owner_type = 'customer' AND e.owner_id = c.id
          WHERE c.profile_extracted_at IS NOT NULL",
    ) else {
        return Vec::new();
    };
    let rows: Vec<(i64, String, Option<String>, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    rows.into_iter()
        .filter(|(_, updated, model_name, embedded)| model_name.as_deref() != Some(model) || embedded.as_deref() <= Some(updated.as_str()))
        .filter_map(|(id, _, _, _)| {
            let summary: Option<String> = db.con.query_row("SELECT profile_summary FROM customers WHERE id = ?1", [id], |r| r.get(0)).ok();
            let tags = db.tags_for(id).ok()?;
            Some((id, customer_text(summary.as_deref(), &tags)))
        })
        .collect()
}

/// 要算向量的车：在售的、还没有新向量的
fn stale_vehicles(db: &Db, model: &str) -> Vec<(i64, String)> {
    // 两张表里都有 updated_at，列名前要带表名
    let columns = COLUMNS.split(", ").map(|c| format!("v.{c}")).collect::<Vec<_>>().join(", ");
    let Ok(mut stmt) = db.con.prepare(&format!(
        "SELECT {columns}, e.model_name, e.updated_at
           FROM vehicles v LEFT JOIN embeddings e ON e.owner_type = 'vehicle' AND e.owner_id = v.id
          WHERE v.status = 'active'"
    )) else {
        return Vec::new();
    };
    let mapped = stmt.query_map([], |r| {
        let vehicle = vehicles::vehicle_from_row(r)?;
        let model_name: Option<String> = r.get(17)?;
        let embedded: Option<String> = r.get(18)?;
        Ok((vehicle, model_name, embedded))
    });
    let Ok(rows) = mapped else {
        return Vec::new();
    };
    rows.filter_map(Result::ok)
        .filter(|(v, model_name, embedded)| model_name.as_deref() != Some(model) || embedded.as_deref() <= Some(v.updated_at.as_str()))
        .map(|(v, _, _)| (v.id, vehicle_text(&v)))
        .collect()
}

pub type Embedder<'a> = &'a mut dyn FnMut(&[String]) -> Result<Vec<Vec<f32>>, CallError>;

/// 把缺的、过时的向量补上。每算完一批报一次进度（`embed-progress` 事件）。
/// `embedder` 是「几段文字 → 几串数字」，真用的是 `ai::embed`，测试里换成假的
pub fn rebuild_with(
    db: &mut Db,
    model: &str,
    embedder: Embedder,
    on_event: &dyn Fn(Value),
) -> Result<EmbedSummary, CallError> {
    let started = std::time::Instant::now();
    db.prune_embeddings();
    let customers = stale_customers(db, model);
    let vehicles = stale_vehicles(db, model);
    let total = customers.len() + vehicles.len();
    let mut summary = EmbedSummary { model: Some(model.to_string()), ..EmbedSummary::default() };
    let mut done = 0;
    let mut run = |items: &[(i64, String)], owner: Owner| -> Result<usize, CallError> {
        let mut count = 0;
        for chunk in items.chunks(BATCH) {
            let texts: Vec<String> = chunk.iter().map(|(_, text)| text.clone()).collect();
            let vectors = embedder(&texts)?;
            if vectors.len() != chunk.len() {
                return Err(CallError::Fatal(format!("向量模型回了 {} 条，送去的是 {} 条", vectors.len(), chunk.len())));
            }
            for ((id, _), vector) in chunk.iter().zip(&vectors) {
                db.put_embedding(owner, *id, model, vector);
                if summary.dim.is_none() {
                    summary.dim = Some(vector.len());
                }
            }
            count += chunk.len();
            done += chunk.len();
            on_event(json!({ "phase": "working", "done": done, "total": total }));
        }
        Ok(count)
    };
    summary.customers_done = run(&customers, Owner::Customer)?;
    summary.vehicles_done = run(&vehicles, Owner::Vehicle)?;
    summary.seconds = started.elapsed().as_secs();
    on_event(json!({ "phase": "finished", "done": done, "total": total }));
    Ok(summary)
}

/// 真的去调向量模型。限流重试时也报一声
pub fn rebuild(
    db: &mut Db,
    endpoint: &Endpoint,
    on_event: &dyn Fn(Value),
) -> Result<EmbedSummary, CallError> {
    let mut embedder = |texts: &[String]| {
        ai::embed(endpoint, texts, &mut |what, wait| {
            on_event(json!({ "phase": "retry", "message": what, "waitSec": wait }));
        })
    };
    rebuild_with(db, &endpoint.routing.model_name, &mut embedder, on_event)
}

/// 向量层现在的样子。没配向量模型时 `configured` 是 false，别的不动
pub fn status(db: &Db) -> EmbedStatus {
    let mut status = EmbedStatus::default();
    let Ok(endpoint) = db.endpoint_for("embed") else {
        return status;
    };
    status.configured = true;
    status.provider = endpoint.provider_name.clone();
    let model = endpoint.routing.model_name.clone();
    status.model = model.clone();
    let analyzed: i64 = db
        .con
        .query_row("SELECT COUNT(*) FROM customers WHERE profile_extracted_at IS NOT NULL", [], |r| r.get(0))
        .unwrap_or(0);
    let active: i64 = db
        .con
        .query_row("SELECT COUNT(*) FROM vehicles WHERE status = 'active'", [], |r| r.get(0))
        .unwrap_or(0);
    let stale_customers = stale_customers(db, &model).len();
    let stale_vehicles = stale_vehicles(db, &model).len();
    status.customers_total = analyzed.max(0) as usize;
    status.customers_done = status.customers_total.saturating_sub(stale_customers);
    status.vehicles_total = active.max(0) as usize;
    status.vehicles_done = status.vehicles_total.saturating_sub(stale_vehicles);
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{CustomerRow, NewMessage},
        tags::{NewTag, ProfileUpdate},
        vehicle_parse::VehicleInput,
    };

    fn open(name: &str) -> Db {
        let path = crate::testutil::temp(format!("cheke_vectors_test_{}.db", name));
        let _ = std::fs::remove_file(&path);
        Db::open(&path, &[7; 32]).unwrap()
    }

    fn tag(key: &str, value: &str, quote: Option<&str>) -> NewTag {
        NewTag {
            key: key.into(),
            value: value.into(),
            confidence: Some(0.9),
            evidence_message_id: quote.map(|_| 1),
            evidence_text: quote.map(str::to_string),
            evidence_time: None,
            source: "model",
        }
    }

    /// 假的向量模型：文字里有「空间」的向量朝上，别的朝右。不用联网
    fn fake_embedder() -> impl FnMut(&[String]) -> Result<Vec<Vec<f32>>, CallError> {
        |texts: &[String]| {
            Ok(texts
                .iter()
                .map(|t| if t.contains("空间") { vec![0.0, 1.0] } else { vec![1.0, 0.0] })
                .collect())
        }
    }

    #[test]
    fn customer_and_vehicle_text_carry_the_facts() {
        let tags = vec![
            crate::tags::Tag {
                id: 1, category: "需求层".into(), key: "brand_pref".into(), value: "凯美瑞、雅阁".into(),
                confidence: Some(0.9), evidence_message_id: Some(3), evidence_text: Some("白色那台凯美瑞还有吗".into()),
                evidence_time: None, corrected_by_user: false, source: "model".into(),
            },
            crate::tags::Tag {
                id: 2, category: "心理层".into(), key: "sensitive_point".into(), value: "空间".into(),
                confidence: Some(0.9), evidence_message_id: None, evidence_text: None,
                evidence_time: None, corrected_by_user: false, source: "model".into(),
            },
            crate::tags::Tag {
                id: 3, category: "行为层".into(), key: "inactive_days".into(), value: "12 天".into(),
                confidence: Some(1.0), evidence_message_id: None, evidence_text: None,
                evidence_time: None, corrected_by_user: false, source: "rule".into(),
            },
        ];
        let text = customer_text(Some("张师傅想换一台大空间的车。"), &tags);
        assert!(text.starts_with("张师傅想换一台大空间的车。"));
        assert!(text.contains("关注的车：凯美瑞、雅阁"));
        assert!(text.contains("客户说过：「白色那台凯美瑞还有吗」"), "原话关键句要带上");
        assert!(text.contains("在意空间"));
        assert!(!text.contains("12 天"), "断联天数不该进向量");

        let car = Vehicle { id: 1, title: "2019款 凯美瑞".into(), brand: "丰田".into(), model: "凯美瑞".into(), year: Some(2019), mileage: Some(60000), price: Some(12.8), body_type: "轿车".into(), transmission: "自动".into(), displacement: Some(2.0), color: "白".into(), license_city: String::new(), highlights: "一手车、原版漆".into(), description: "车况很好".into(), status: "active".into(), created_at: String::new(), updated_at: String::new() };
        let text = vehicle_text(&car);
        assert_eq!(text, "2019款 丰田 凯美瑞 轿车 自动挡 排量2 白 里程6万公里 售价12.8万。卖点：一手车、原版漆。车况很好");
    }

    #[test]
    fn cosine_says_how_alike_two_vectors_are() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0, "长短不一不算");
        assert_eq!(cosine(&[], &[]), 0.0);
    }

    #[test]
    fn vectors_are_stored_and_only_recomputed_when_stale() {
        let mut db = open("store");
        let now = "2026-01-02T00:00:00+08:00";
        let (id, _) = db
            .import_contact(
                "wxid_a",
                &CustomerRow { name: "张师傅".into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage { local_id: Some(1), sender: "them".into(), sender_name: String::new(), sent_at: "2026-01-01T10:00:00+08:00".into(), msg_type: "text".into(), content: "家里孩子多，要空间大的".into(), content_hash: "h".into(), media_type: "none".into(), voice: None, media: None }],
                Some("rowid:1"),
                now,
            )
            .unwrap();
        db.save_profile(
            id,
            &ProfileUpdate {
                tags: vec![tag("sensitive_point", "空间", Some("要空间大的"))],
                summary: "想要一台空间大的车".into(),
                budget: None,
                note: String::new(),
                model: "test".into(),
            },
            now,
        )
        .unwrap();
        let mut car = VehicleInput { title: "七座大空间 SUV".into(), ..VehicleInput::default() };
        car.tidy();
        db.save_vehicle(None, &car, now).unwrap();

        let events = std::cell::RefCell::new(Vec::new());
        let summary =
            rebuild_with(&mut db, "fake", &mut fake_embedder(), &|e| events.borrow_mut().push(e.clone())).unwrap();
        assert_eq!((summary.customers_done, summary.vehicles_done), (1, 1), "第一次全都要算");
        assert_eq!(summary.dim, Some(2));
        assert_eq!(summary.model.as_deref(), Some("fake"));

        let (_, vector, _) = db.embedding_of(Owner::Customer, id).unwrap();
        assert_eq!(vector, vec![0.0, 1.0], "客户的话里有「空间」");
        let all = db.embeddings_for(Owner::Customer, "fake");
        assert_eq!(all, vec![(id, vec![0.0, 1.0])]);
        assert!(db.embeddings_for(Owner::Customer, "别的模型").is_empty(), "模型名不一样的不算现成的");
        assert!(cosine(&vector, &[0.0, 1.0]) > 0.99);

        // 再跑一次：都是新的，不用重算
        let again = rebuild_with(&mut db, "fake", &mut fake_embedder(), &|_| {}).unwrap();
        assert_eq!((again.customers_done, again.vehicles_done), (0, 0));

        // 换了模型：全部重算
        let swapped = rebuild_with(&mut db, "fake-2", &mut fake_embedder(), &|_| {}).unwrap();
        assert_eq!((swapped.customers_done, swapped.vehicles_done), (1, 1));
        assert_eq!(db.embedding_of(Owner::Customer, id).unwrap().0, "fake-2");

        // 车卖掉了、客户删了：向量跟着清掉
        let car_id = db.vehicles(None).unwrap()[0].id;
        db.set_vehicle_status(car_id, "sold", now).unwrap();
        db.con.execute("DELETE FROM customers WHERE id = ?1", [id]).unwrap();
        db.prune_embeddings();
        assert!(db.embedding_of(Owner::Vehicle, car_id).is_none());
        assert!(db.embedding_of(Owner::Customer, id).is_none());

        // 进度事件：干活的时候报 working，最后报 finished
        let events = events.into_inner();
        assert!(events.iter().any(|e| e["phase"] == "working"));
        assert_eq!(events.last().unwrap()["phase"], "finished");
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_vectors_test_store.db"));
    }

    /// 往库里放一个分析过的客户
    fn analyzed_customer(db: &mut Db, wx: &str, hash: &str, now: &str) -> i64 {
        let (id, _) = db
            .import_contact(
                wx,
                &CustomerRow { name: wx.into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(1), sender: "them".into(), sender_name: String::new(),
                    sent_at: "2026-01-01T10:00:00+08:00".into(), msg_type: "text".into(), content: "你好".into(),
                    content_hash: hash.into(), media_type: "none".into(), voice: None, media: None,
                }],
                Some("rowid:1"),
                now,
            )
            .unwrap();
        db.save_profile(
            id,
            &ProfileUpdate { tags: vec![], summary: "画像".into(), budget: None, note: String::new(), model: "test".into() },
            now,
        )
        .unwrap();
        id
    }

    #[test]
    fn a_failing_vector_model_stops_the_update_with_its_reason() {
        let mut db = open("fail");
        let now = "2026-01-02T00:00:00+08:00";
        analyzed_customer(&mut db, "wxid_a", "h1", now);
        let mut broken = |_texts: &[String]| Err(CallError::Fatal("这个账号用不了向量模型".into()));
        let err = rebuild_with(&mut db, "m", &mut broken, &|_| {}).err().expect("应该报错");
        assert!(err.message().contains("用不了向量模型"));
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_vectors_test_fail.db"));
    }

    #[test]
    fn a_vector_model_that_returns_the_wrong_number_of_vectors_is_caught() {
        let mut db = open("count");
        let now = "2026-01-02T00:00:00+08:00";
        for i in 0..3 {
            let mut car = VehicleInput { title: format!("第{i}台车").into(), ..VehicleInput::default() };
            car.tidy();
            db.save_vehicle(None, &car, now).unwrap();
        }
        // 三台车一批送出去，模型只回了一条
        let mut wrong = |_texts: &[String]| Ok(vec![vec![1.0]]);
        let err = rebuild_with(&mut db, "m", &mut wrong, &|_| {}).err().expect("应该报错");
        assert!(err.message().contains("1 条"), "{}", err.message());
        assert!(err.message().contains("3 条"), "{}", err.message());
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_vectors_test_count.db"));
    }

    #[test]
    fn status_says_whether_a_vector_model_is_configured() {
        let db = open("status");
        let status = status(&db);
        assert!(!status.configured, "没配向量模型时不报错，只是说没配");
        assert_eq!((status.customers_total, status.vehicles_total), (0, 0));
    }
}
