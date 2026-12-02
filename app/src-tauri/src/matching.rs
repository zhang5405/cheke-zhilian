//! 匹配中心：给一个客户找车（人找车），给一台车找人（车找人）。
//!
//! 打分照规划 2.4 的权重：品牌偏好 25、用途 20、贷款 10、动力 10、里程接受度 10、颜色 5；
//! 车找人另算意向等级和断联时间（30 天内 15、90 天内 5、更久的总分打七五折）。
//! 预算、车身类型是硬条件，不符的不往上排。
//! 每一条加减分都带理由，能引的客户原话都引上——理由永远要有证据。
//! 配了向量模型、算过向量的，再按「意思上像不像」加最多 10 分（最像的那台 10 分）。

use std::collections::HashMap;

use chrono::Datelike;
use serde::Serialize;

use crate::{
    db::Db,
    tags::{parse_yes_no, LibraryRow, Tag},
    vehicle_parse as vp,
    vehicles::Vehicle,
    vectors::{cosine, Owner},
};

/// 一条加减分。给销售看的，要能对着客户原话
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    /// 加了几分、减了几分。0 分的只是提一句
    pub points: i32,
    pub text: String,
    /// 客户说过的原话
    pub quote: Option<String>,
    /// 原话是哪条消息，界面上点一下能跳回去
    pub evidence_message_id: Option<i64>,
}

impl Reason {
    fn note(points: i32, text: impl Into<String>, tag: Option<&Tag>) -> Reason {
        Reason {
            points,
            text: text.into(),
            quote: tag
                .and_then(|t| t.evidence_text.as_deref())
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(str::to_string),
            evidence_message_id: tag.and_then(|t| t.evidence_message_id),
        }
    }
}

/// 一台车和一个客户配得怎么样
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleMatch {
    #[serde(flatten)]
    pub vehicle: Vehicle,
    pub score: i32,
    /// 分数大的排前面
    pub reasons: Vec<Reason>,
    /// 配了向量模型才有：客户的需求和这台车的介绍有多像，0 到 1
    pub similarity: Option<f32>,
}

/// 一个客户和一台车配得怎么样
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerMatch {
    #[serde(flatten)]
    pub customer: LibraryRow,
    pub score: i32,
    pub reasons: Vec<Reason>,
    pub similarity: Option<f32>,
}

/// 硬条件不符、没往上排的车
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Excluded {
    pub id: i64,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleMatches {
    pub items: Vec<VehicleMatch>,
    /// 预算、车身类型对不上的。让销售知道还有这些车，只是没往上排
    pub excluded: Vec<Excluded>,
    /// 这一次用上向量的意思相近了没有
    pub semantic: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerMatches {
    pub items: Vec<CustomerMatch>,
    /// 预算、车型对不上的，没列
    pub unfit: usize,
    /// 明确说了不买的，没列
    pub not_buying: usize,
    /// 还没分析的，没法比
    pub unanalyzed: usize,
    pub semantic: bool,
}

/// 客户这边和买车有关的要求，都从标签和画像栏目里来
struct Demand<'a> {
    tags: &'a [Tag],
    /// 预算区间，万元
    budget: Option<(f64, f64)>,
}

impl Demand<'_> {
    /// 同一种标签里最靠得住的一条：人工修正过的优先，其次把握大的
    fn best(&self, key: &str) -> Option<&Tag> {
        self.tags
            .iter()
            .filter(|t| t.key == key && !t.value.trim().is_empty())
            .max_by_key(|t| (t.corrected_by_user, (t.confidence.unwrap_or(0.0) * 1000.0) as i64))
    }

    fn all<'b>(&'b self, key: &'b str) -> impl Iterator<Item = &'b Tag> + 'b {
        self.tags.iter().filter(move |t| t.key == key && !t.value.trim().is_empty())
    }

    /// 这几种标签里，内容提到了这些词的第一条
    fn mentions(&self, keys: &[&str], words: &[&str]) -> Option<&Tag> {
        self.tags
            .iter()
            .find(|t| keys.contains(&t.key.as_str()) && words.iter().any(|w| t.value.contains(w)))
    }

    fn joined(&self, key: &str) -> String {
        self.all(key).map(|t| t.value.trim()).collect::<Vec<_>>().join("、")
    }

    fn intent(&self) -> Option<String> {
        self.best("intent_level").map(|t| t.value.trim().to_uppercase())
    }
}

/// 一台车对一个客户比下来怎么样
struct Judged {
    reasons: Vec<Reason>,
    /// 硬条件不符的原因。有的话这台车不往上排
    excluded: Option<String>,
}

fn judge(demand: &Demand, v: &Vehicle, now_year: i64) -> Judged {
    let mut reasons = Vec::new();
    let excluded = budget(demand, v, &mut reasons).or_else(|| body_type(demand, v));
    if excluded.is_some() {
        return Judged { reasons: Vec::new(), excluded };
    }
    let intro = format!("{}{}{}", v.title, v.highlights, v.description);
    brand(demand, v, &mut reasons);
    usage(demand, v, &intro, &mut reasons);
    finance(demand, &intro, &mut reasons);
    power(demand, v, &intro, &mut reasons);
    age_and_mileage(demand, v, now_year, &mut reasons);
    color(demand, v, &mut reasons);
    sensitive(demand, &intro, &mut reasons);
    city(demand, v, &mut reasons);
    finish(&mut reasons);
    Judged { reasons, excluded: None }
}

/// 把理由按分量排好，总分就是各条加起来
fn finish(reasons: &mut Vec<Reason>) -> i32 {
    reasons.sort_by(|a, b| b.points.abs().cmp(&a.points.abs()));
    reasons.iter().map(|r| r.points).sum()
}

/// 预算：硬条件。高出上限四分之一、低于下限四分之一的不排。在线里的加 10 分，贴着边的提一句
fn budget(demand: &Demand, v: &Vehicle, reasons: &mut Vec<Reason>) -> Option<String> {
    let (min, max) = demand.budget?;
    let tag = demand.best("budget");
    let Some(price) = v.price else {
        reasons.push(Reason::note(0, "价格还没填，没法和客户的预算比", None));
        return None;
    };
    let range = format!("{}到{}万", num(min), num(max));
    if price > max * 1.25 {
        return Some(format!("要{}万，超出客户的预算（{range}）", num(price)));
    }
    if price < min * 0.75 {
        return Some(format!("要{}万，比客户的预算（{range}）低不少", num(price)));
    }
    let (points, text) = if price >= min && price <= max {
        (10, format!("{}万，在客户的预算里", num(price)))
    } else if price > max {
        (0, format!("比预算上限高{}万，可以谈", num(price - max)))
    } else {
        (0, format!("比预算下限还低{}万", num(min - price)))
    };
    reasons.push(Reason::note(points, text, tag));
    None
}

/// 车身类型：硬条件。客户说了要 SUV，就不拿轿车往上排。车的类型没填的不管
fn body_type(demand: &Demand, v: &Vehicle) -> Option<String> {
    let wanted = demand.joined("body_pref");
    let kinds: Vec<&str> = split_list(&wanted).filter_map(vp::body_in).collect();
    if kinds.is_empty() {
        return None;
    }
    let body = v.body_type.trim();
    // 车的类型是「紧凑型」这种说不准的，不拿它卡人
    let known = vp::body_in(body) == Some(body);
    if !known || kinds.contains(&body) {
        return None;
    }
    Some(format!("是{body}，客户想要{wanted}"))
}

/// 品牌偏好：客户点名过这台车 25 分，点过这个品牌 20 分
fn brand(demand: &Demand, v: &Vehicle, reasons: &mut Vec<Reason>) {
    let own_brand = v.brand.trim();
    let own_model = v.model.trim();
    let vb = if own_brand.is_empty() { vp::find_brand(&v.title).unwrap_or("") } else { own_brand };
    let vm = match vp::find_model(&v.title) {
        // 库里的车型是大写的「Model 3」，认出来的是表里的写法，以库里的为准
        Some((m, _)) if own_model.is_empty() => m,
        _ => own_model,
    };
    if vb.is_empty() && vm.is_empty() {
        return;
    }
    let mut best: Option<(i32, String, &Tag)> = None;
    for tag in demand.all("brand_pref") {
        for name in split_list(&tag.value) {
            let named = vp::find_model(name);
            let same_model =
                !vm.is_empty() && (name == vm || vm.contains(name) || named.is_some_and(|(m, _)| m == vm));
            let same_brand = !vb.is_empty()
                && (name.contains(vb) || vb.contains(name) || named.is_some_and(|(_, b)| b == vb)
                    || vp::find_brand(name) == Some(vb));
            let found = if same_model {
                Some((25, format!("客户点名过「{name}」，就是这台")))
            } else if same_brand {
                Some((20, format!("客户看过{vb}的车")))
            } else {
                None
            };
            if let Some((points, text)) = found {
                if best.as_ref().is_none_or(|(p, _, _)| points > *p) {
                    best = Some((points, text, tag));
                }
            }
        }
    }
    if let Some((points, text, tag)) = best {
        reasons.push(Reason::note(points, text, Some(tag)));
    }
}

/// 用途：最多 20 分
fn usage(demand: &Demand, v: &Vehicle, intro: &str, reasons: &mut Vec<Reason>) {
    let Some(tag) = demand.best("usage") else { return };
    let want = tag.value.trim();
    let body = v.body_type.trim();
    let wants = |words: &[&str]| words.iter().any(|w| want.contains(w));
    let seven_seater = ["七座", "7座", "7 座", "六座"].iter().any(|w| intro.contains(w));
    let roomy = seven_seater || ["能装", "空间大", "后备箱大", "后排放平", "能放平"].iter().any(|w| intro.contains(w));
    let found = if wants(&["拉货", "载货", "货运", "送货", "进货"]) {
        match body {
            "面包车" | "皮卡" => Some((20, "客户要拉货，这台是这类车里最能装的")),
            "SUV" if roomy => Some((20, "客户要拉货，这台 SUV 的介绍里写了能装")),
            "SUV" => Some((8, "客户要拉货，SUV 的后备箱也还够用")),
            _ if roomy => Some((16, "客户要拉货，这台车的介绍里写了能装")),
            _ => None,
        }
    } else if wants(&["网约车", "滴滴", "出租", "营运"]) {
        match body {
            "轿车" => Some((20, "客户跑网约车，轿车合适")),
            "MPV" => Some((12, "客户跑网约车，MPV 也行")),
            "SUV" => Some((6, "客户跑网约车，SUV 稍微费点油")),
            _ => None,
        }
    } else if wants(&["七座", "多人", "二胎", "人口多", "家人多", "一大家"]) {
        if seven_seater {
            Some((20, "客户要坐的人多，这台是七座的"))
        } else if roomy {
            Some((12, "客户要坐的人多，这台的介绍里写了空间大"))
        } else {
            match body {
                "MPV" => Some((14, "客户要坐的人多，MPV 座位多")),
                "SUV" => Some((10, "客户要坐的人多，SUV 可以看看七座的")),
                _ => None,
            }
        }
    } else if wants(&["长途", "自驾", "越野", "山路", "钓鱼"]) {
        match body {
            "SUV" | "皮卡" => Some((20, "客户常跑远路，这台合适")),
            "MPV" => Some((10, "客户常跑远路，MPV 跑长途也舒服")),
            _ => None,
        }
    } else if wants(&["家用", "代步", "通勤", "上下班", "买菜", "接送", "新手"]) {
        match body {
            "轿车" => Some((14, "客户日常代步，轿车好开省油")),
            "SUV" => Some((12, "客户日常代步，SUV 也合适")),
            "MPV" => Some((8, "客户日常代步，MPV 稍大一些")),
            _ => None,
        }
    } else {
        None
    };
    if let Some((points, text)) = found {
        reasons.push(Reason::note(points, text, Some(tag)));
    }
}

/// 贷款：客户要贷款，车的介绍里写了可以分期，加 10 分
fn finance(demand: &Demand, intro: &str, reasons: &mut Vec<Reason>) {
    let Some(tag) = demand.best("finance").filter(|t| parse_yes_no(&t.value) == Some(true)) else { return };
    if ["分期", "贷款", "按揭", "首付", "金融"].iter().any(|w| intro.contains(w)) {
        reasons.push(Reason::note(10, "客户要贷款，这台车写着可以分期", Some(tag)));
    }
}

/// 动力：客户在意油耗，排量小或是新能源的加 10 分；要动力，排量大的加 10 分
fn power(demand: &Demand, v: &Vehicle, intro: &str, reasons: &mut Vec<Reason>) {
    let Some(tag) = demand.mentions(
        &["new_or_used", "sensitive_point"],
        &["油耗", "省油", "油钱", "动力", "加速", "推背", "新能源", "纯电", "电动", "混动", "电车"],
    ) else {
        return;
    };
    let want = tag.value.trim();
    let electric = ["纯电", "电动", "新能源", "混动", "增程"].iter().any(|w| intro.contains(w));
    let cares_fuel = ["油耗", "省油", "油钱", "新能源", "纯电", "电动", "混动", "电车"].iter().any(|w| want.contains(w));
    let cares_power = ["动力", "加速", "推背"].iter().any(|w| want.contains(w));
    let found = if cares_fuel && (electric || v.displacement.is_some_and(|d| d <= 1.5)) {
        Some((
            10,
            if electric {
                "客户在意油耗，这台是新能源".to_string()
            } else {
                format!("客户在意油耗，这台排量只有{}", num(v.displacement.unwrap_or(0.0)))
            },
        ))
    } else if cares_power && (electric || v.displacement.is_some_and(|d| d >= 2.0)) {
        Some((
            10,
            if electric {
                "客户要动力，新能源起步快".to_string()
            } else {
                format!("客户要动力，这台排量{}", num(v.displacement.unwrap_or(0.0)))
            },
        ))
    } else {
        None
    };
    if let Some((points, text)) = found {
        reasons.push(Reason::note(points, text, Some(tag)));
    }
}

/// 对车龄、里程的要求：里程在线里加 10 分，超了减 20 分；车龄在线里加 5 分，超了减 10 分
fn age_and_mileage(demand: &Demand, v: &Vehicle, now_year: i64, reasons: &mut Vec<Reason>) {
    let Some(tag) = demand.best("new_or_used") else { return };
    let want = tag.value.trim();
    if let Some(limit) = mileage_limit(want) {
        let (points, text) = match v.mileage {
            Some(m) if m <= limit => (10, format!("里程{}，没超过客户说的「{want}」", km(m))),
            Some(m) => (-20, format!("里程{}，超过了客户说的「{want}」", km(m))),
            None => (0, "里程没填，不知道合不合客户对里程的要求".to_string()),
        };
        reasons.push(Reason::note(points, text, Some(tag)));
    }
    if let (Some(years), Some(y)) = (age_limit(want), v.year) {
        let (points, text) = if y >= now_year - years {
            (5, format!("{y}款，车龄没超过客户说的{years}年"))
        } else {
            (-10, format!("{y}款，车龄超过了客户说的{years}年"))
        };
        reasons.push(Reason::note(points, text, Some(tag)));
    }
}

/// 颜色：客户说过想要什么颜色，正好是的话加 5 分，不是的话提一句
fn color(demand: &Demand, v: &Vehicle, reasons: &mut Vec<Reason>) {
    let found = demand
        .tags
        .iter()
        .filter(|t| ["new_or_used", "sensitive_point", "brand_pref"].contains(&t.key.as_str()))
        .find_map(|t| vp::find_color_in(&t.value).map(|c| (t, c)));
    let Some((tag, want)) = found else { return };
    let have = v.color.trim();
    if have.is_empty() {
        return;
    }
    let (points, text) = if have == want {
        (5, format!("客户想要{want}色，这台正是{want}的"))
    } else {
        (0, format!("客户想要{want}色，这台是{have}的"))
    };
    reasons.push(Reason::note(points, text, Some(tag)));
}

/// 最在意的点：车的介绍里也提到了，每样加 8 分，最多算两样。「价格」归预算管，不重复算
fn sensitive(demand: &Demand, intro: &str, reasons: &mut Vec<Reason>) {
    let mut given = 0;
    for tag in demand.all("sensitive_point") {
        let point = tag.value.trim();
        if point.chars().count() < 2 || point.contains("价格") || !intro.contains(point) {
            continue;
        }
        reasons.push(Reason::note(8, format!("客户在意「{point}」，这台车的介绍里提到了"), Some(tag)));
        given += 1;
        if given == 2 {
            break;
        }
    }
}

/// 上牌地：软条件。同城加 5 分，外地牌减 10 分
fn city(demand: &Demand, v: &Vehicle, reasons: &mut Vec<Reason>) {
    let Some(tag) = demand.best("city") else { return };
    let want = tag.value.trim();
    let plate = v.license_city.trim();
    if plate.is_empty() {
        return;
    }
    let (points, text) = if want.contains(plate) || plate.contains(want) {
        (5, format!("客户在{want}，这台车也是{plate}牌"))
    } else {
        (-10, format!("客户在{want}，这台车是{plate}牌，过户要麻烦一些"))
    };
    reasons.push(Reason::note(points, text, Some(tag)));
}

/// 「轿车、SUV」「丰田 本田」→ 一项一项
fn split_list(text: &str) -> impl Iterator<Item = &str> {
    text.split(['、', '，', ',', '/', '|', ' ', '\u{3000}']).map(str::trim).filter(|s| !s.is_empty())
}

/// 价格这类数：整数就不带小数点
fn num(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

/// 里程：整万写「6万公里」，其余照实写
fn km(meters: i64) -> String {
    if meters % 1000 == 0 {
        format!("{}万公里", num(meters as f64 / 10_000.0))
    } else {
        format!("{meters}公里")
    }
}

/// 「里程别超过十万公里」「5万公里以内」→ 公里数上限
fn mileage_limit(text: &str) -> Option<i64> {
    let head = text
        .find("公里")
        .map(|at| &text[..at + "公里".len()])
        .or_else(|| text.find('万').map(|at| &text[..at + '万'.len_utf8()]))?;
    vp::parse_mileage(head, false)
}

/// 「三年内」「5年以内」「车龄别超过6年」→ 车龄上限（年）
fn age_limit(text: &str) -> Option<i64> {
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c != '年' {
            continue;
        }
        let mut j = i;
        while j > 0 && chars[j - 1].is_ascii_digit() {
            j -= 1;
        }
        let digits: String = chars[j..i].iter().collect();
        let years = if digits.is_empty() {
            (i > 0).then(|| small_number(chars[i - 1]))
        } else {
            digits.parse().ok()
        };
        let Some(years) = years.filter(|n| *n > 0) else { continue };
        let head: String = chars[..if digits.is_empty() { i - 1 } else { j }].iter().collect();
        let tail: String = chars[i + 1..].iter().take(2).collect();
        let bounded = ["内", "以", "以下", "左右"].iter().any(|w| tail.starts_with(w))
            || ["超过", "最多", "不超"].iter().any(|w| head.ends_with(w));
        if bounded {
            return Some(years);
        }
    }
    None
}

fn small_number(c: char) -> i64 {
    match c {
        '一' => 1,
        '二' | '两' => 2,
        '三' => 3,
        '四' => 4,
        '五' => 5,
        '六' => 6,
        '七' => 7,
        '八' => 8,
        '九' => 9,
        '十' => 10,
        _ => 0,
    }
}

/// 意思上的相近 → 0 到 10 分：最像的 10 分，最不像的 0 分。都差不多就都不加
fn semantic_points(similarity: f32, low: f32, high: f32) -> i32 {
    if high <= low {
        return 0;
    }
    ((((similarity - low) / (high - low)) * 10.0).round() as i32).clamp(0, 10)
}

const SEMANTIC_NOTE: &str = "意思上也对得上：这台车的介绍和客户聊到的需求很像";

/// 配好的向量模型叫什么。没配就是 None，匹配只按标签来
fn vector_model(db: &Db) -> Option<String> {
    db.endpoint_for("embed").ok().map(|endpoint| endpoint.routing.model_name)
}

/// 人找车：给一个客户排在售的车
pub fn for_customer(
    db: &Db,
    customer_id: i64,
    now: chrono::DateTime<chrono::Local>,
) -> Result<VehicleMatches, String> {
    let tags = db.tags_for(customer_id).map_err(|e| e.to_string())?;
    let (budget_min, budget_max): (Option<f64>, Option<f64>) = db
        .con
        .query_row(
            "SELECT budget_min, budget_max FROM customers WHERE id = ?1",
            [customer_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    let demand = Demand { tags: &tags, budget: budget_min.zip(budget_max) };
    let vehicles = db.vehicles(Some("active")).map_err(|e| e.to_string())?;

    let similarities = match vector_model(db) {
        Some(model) => db
            .embedding_of(Owner::Customer, customer_id)
            .filter(|(name, _, _)| *name == model)
            .map(|(_, mine, _)| {
                db.embeddings_for(Owner::Vehicle, &model)
                    .into_iter()
                    .map(|(id, vector)| (id, cosine(&mine, &vector)))
                    .collect()
            })
            .unwrap_or_default(),
        None => HashMap::new(),
    };
    let semantic = !similarities.is_empty();
    let low = similarities.values().copied().fold(f32::INFINITY, f32::min);
    let high = similarities.values().copied().fold(f32::NEG_INFINITY, f32::max);

    let mut items = Vec::new();
    let mut excluded = Vec::new();
    for vehicle in vehicles {
        let judged = judge(&demand, &vehicle, now.year() as i64);
        if let Some(reason) = judged.excluded {
            excluded.push(Excluded { id: vehicle.id, title: vehicle.title.clone(), reason });
            continue;
        }
        let mut reasons = judged.reasons;
        let similarity = similarities.get(&vehicle.id).copied();
        if let Some(similarity) = similarity {
            let points = semantic_points(similarity, low, high);
            if points >= 6 {
                reasons.push(Reason { points, text: SEMANTIC_NOTE.into(), quote: None, evidence_message_id: None });
            }
        }
        let score = finish(&mut reasons);
        items.push(VehicleMatch { score, reasons, similarity, vehicle });
    }
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(b.similarity.unwrap_or(0.0).total_cmp(&a.similarity.unwrap_or(0.0)))
            .then(b.vehicle.updated_at.cmp(&a.vehicle.updated_at))
    });
    Ok(VehicleMatches { items, excluded, semantic })
}

/// 车找人：给一台车排分析过的客户。意向和断联是客户自己的事，和哪台车无关，这里再加
pub fn for_vehicle(
    db: &Db,
    vehicle_id: i64,
    now: chrono::DateTime<chrono::Local>,
) -> Result<CustomerMatches, String> {
    let vehicle = db.vehicle(vehicle_id).map_err(|e| e.to_string())?.ok_or("这台车已经不在了")?;
    let customers = db.library(now).map_err(|e| e.to_string())?;

    let similarities = match vector_model(db) {
        Some(model) => db
            .embedding_of(Owner::Vehicle, vehicle_id)
            .filter(|(name, _, _)| *name == model)
            .map(|(_, mine, _)| {
                db.embeddings_for(Owner::Customer, &model)
                    .into_iter()
                    .map(|(id, vector)| (id, cosine(&mine, &vector)))
                    .collect()
            })
            .unwrap_or_default(),
        None => HashMap::new(),
    };
    let semantic = !similarities.is_empty();
    let low = similarities.values().copied().fold(f32::INFINITY, f32::min);
    let high = similarities.values().copied().fold(f32::NEG_INFINITY, f32::max);

    let mut items = Vec::new();
    let (mut unfit, mut not_buying, mut unanalyzed) = (0, 0, 0);
    for customer in customers {
        if customer.profile_extracted_at.is_none() {
            unanalyzed += 1;
            continue;
        }
        let tags = db.tags_for(customer.id).map_err(|e| e.to_string())?;
        let demand = Demand { tags: &tags, budget: customer.budget_min.zip(customer.budget_max) };
        if demand.intent().as_deref() == Some("D") {
            not_buying += 1;
            continue;
        }
        let judged = judge(&demand, &vehicle, now.year() as i64);
        if judged.excluded.is_some() {
            unfit += 1;
            continue;
        }
        let mut reasons = judged.reasons;

        if let Some(tag) = demand.best("intent_level") {
            let found = match tag.value.trim().to_uppercase().as_str() {
                "A" => Some((15, "意向 A，一个月内要买")),
                "B" => Some((8, "意向 B，需求清楚还在比较")),
                _ => None,
            };
            if let Some((points, text)) = found {
                reasons.push(Reason::note(points, text, Some(tag)));
            }
        }
        let days = customer.inactive_days;
        match days {
            Some(0) => reasons.push(Reason::note(15, "今天还聊过，趁热打铁", None)),
            Some(d) if d < 30 => reasons.push(Reason::note(15, format!("{d}天前还聊过，趁热打铁"), None)),
            Some(d) if d <= 90 => reasons.push(Reason::note(5, format!("{d}天没聊了，还来得及"), None)),
            _ => {}
        }
        let similarity = similarities.get(&customer.id).copied();
        if let Some(similarity) = similarity {
            let points = semantic_points(similarity, low, high);
            if points >= 6 {
                reasons.push(Reason { points, text: SEMANTIC_NOTE.into(), quote: None, evidence_message_id: None });
            }
        }
        if let Some(d) = days.filter(|d| *d > 90) {
            let score = reasons.iter().map(|r| r.points).sum::<i32>();
            if score > 0 {
                let cut = (score as f64 * 0.25).round() as i32;
                reasons.push(Reason {
                    points: -cut,
                    text: format!("{d}天没联系了，可能得先重新聊起来"),
                    quote: None,
                    evidence_message_id: None,
                });
            }
        }

        let score = finish(&mut reasons);
        items.push(CustomerMatch { score, reasons, similarity, customer });
    }
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(b.similarity.unwrap_or(0.0).total_cmp(&a.similarity.unwrap_or(0.0)))
            .then(b.customer.last_msg_at.cmp(&a.customer.last_msg_at))
    });
    Ok(CustomerMatches { items, unfit, not_buying, unanalyzed, semantic })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::{CustomerRow, NewMessage},
        tags::NewTag,
        vehicle_parse::VehicleInput,
    };
    use chrono::{DateTime, Local};

    fn tag(key: &str, value: &str, quote: Option<&str>) -> Tag {
        Tag {
            id: 0,
            category: String::new(),
            key: key.into(),
            value: value.into(),
            confidence: Some(0.9),
            evidence_message_id: quote.map(|_| 1),
            evidence_text: quote.map(str::to_string),
            evidence_time: None,
            corrected_by_user: false,
            source: "model".into(),
        }
    }

    fn car(title: &str, price: Option<f64>, mileage: Option<i64>) -> Vehicle {
        let mut input = VehicleInput { title: title.into(), price, mileage, ..VehicleInput::default() };
        input.tidy();
        let mut db = open("row");
        db.save_vehicle(None, &input, "2026-01-01T00:00:00+08:00").unwrap();
        let mut vehicle = db.vehicles(None).unwrap().remove(0);
        vehicle.id = 0;
        vehicle
    }


    fn open(name: &str) -> Db {
        let path = crate::testutil::temp(format!("cheke_matching_test_{name}.db"));
        let _ = std::fs::remove_file(&path);
        Db::open(&path, &[9; 32]).unwrap()
    }

    /// 往库里放一个分析过的客户。`last` 是最后一条消息的时间
    fn customer(db: &mut Db, name: &str, tags: Vec<NewTag>, budget: Option<(f64, f64)>, last: &str, analyze: bool) -> i64 {
        let (id, _) = db
            .import_contact(
                &format!("wxid_{name}"),
                &CustomerRow { name: name.into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(1),
                    sender: "them".into(),
                    sender_name: String::new(),
                    sent_at: last.into(),
                    msg_type: "text".into(),
                    content: "你好".into(),
                    content_hash: format!("h_{name}"),
                    media_type: "none".into(),
                    voice: None,
                    media: None,
                }],
                Some(&format!("rowid:{name}")),
                "2026-10-01T00:00:00+08:00",
            )
            .unwrap();
        if analyze {
            db.save_profile(
                id,
                &crate::tags::ProfileUpdate {
                    tags,
                    summary: String::new(),
                    budget,
                    note: String::new(),
                    model: "test".into(),
                },
                "2026-10-02T00:00:00+08:00",
            )
            .unwrap();
        }
        id
    }

    fn new_tag(key: &str, value: &str, quote: Option<&str>) -> NewTag {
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

    #[test]
    fn a_corolla_owner_who_named_a_corolla_sees_it_first() {
        let tags = vec![
            tag("budget", "8-10万", Some("预算八到十万")),
            tag("brand_pref", "丰田卡罗拉", Some("想看看卡罗拉")),
            tag("body_pref", "轿车", Some("要台轿车")),
            tag("usage", "家用代步", Some("上下班代步")),
            tag("new_or_used", "里程别超过十万公里", Some("里程十万公里以内")),
            tag("intent_level", "B", Some("最近在看")),
        ];
        let demand = Demand { tags: &tags, budget: Some((8.0, 10.0)) };

        let corolla = car("2019款 丰田 卡罗拉 轿车 1.2T 白 6万公里 9.5万", Some(9.5), Some(60_000));
        let fit = car("2016款 本田 飞度 轿车 12万公里 6万", Some(6.0), Some(120_000));
        let judged = judge(&demand, &corolla, 2026);
        assert!(judged.excluded.is_none(), "{:?}", judged.excluded);
        // 预算 10 + 点名车型 25 + 代步轿车 14 + 里程 10
        let points: Vec<i32> = judged.reasons.iter().map(|r| r.points).collect();
        assert_eq!(points, vec![25, 14, 10, 10], "{:?}", judged.reasons);
        let named = judged.reasons.iter().find(|r| r.points == 25).unwrap();
        assert_eq!(named.text, "客户点名过「丰田卡罗拉」，就是这台");
        assert_eq!(named.quote.as_deref(), Some("想看看卡罗拉"), "理由要引客户原话");
        assert_eq!(named.evidence_message_id, Some(1));

        // 飞度：贴着预算下限（6 = 8 × 0.75），不排除；代步轿车 14，里程超了减 20
        let judged = judge(&demand, &fit, 2026);
        assert!(judged.excluded.is_none(), "{:?}", judged.excluded);
        let total: i32 = judged.reasons.iter().map(|r| r.points).sum();
        assert_eq!(total, -6, "{:?}", judged.reasons);

        // 标题里没说车身类型的，不拿「客户要轿车」卡它
        let mut unsaid = corolla.clone();
        unsaid.body_type = String::new();
        assert!(judge(&demand, &unsaid, 2026).excluded.is_none());
        unsaid.body_type = "紧凑型".into();
        assert!(judge(&demand, &unsaid, 2026).excluded.is_none(), "说不准的类型不卡人");
    }

    #[test]
    fn budget_and_body_type_are_hard_conditions() {
        let tags = vec![tag("budget", "8-10万", None), tag("body_pref", "SUV", None)];
        let demand = Demand { tags: &tags, budget: Some((8.0, 10.0)) };

        let suv = car("2020款 哈弗 H6 SUV 8.5万", Some(8.5), None);
        assert!(judge(&demand, &suv, 2026).excluded.is_none());

        let bmw = car("2021款 宝马 X5 30万", Some(30.0), None);
        let reason = judge(&demand, &bmw, 2026).excluded.expect("超预算又不是 SUV");
        assert!(reason.contains("预算"), "{reason}");

        // 预算边缘：高出上限四分之一以内留下，只提一句
        let edge = car("哈弗 H6 12万", Some(12.0), None);
        let judged = judge(&demand, &edge, 2026);
        assert!(judged.excluded.is_none(), "{:?}", judged.excluded);
        assert!(judged.reasons.iter().any(|r| r.points == 0 && r.text.contains("可以谈")), "{:?}", judged.reasons);

        // 客户要 SUV，轿车不排；车的类型没填的照排
        let sedan = car("大众 朗逸 轿车 9万", Some(9.0), None);
        let reason = judge(&demand, &sedan, 2026).excluded.expect("客户要 SUV");
        assert!(reason.contains("SUV"), "{reason}");
        let mut unknown = sedan.clone();
        unknown.body_type = String::new();
        assert!(judge(&demand, &unknown, 2026).excluded.is_none());
    }

    #[test]
    fn wants_about_age_fuel_and_color_are_read_from_plain_words() {
        let tags = vec![
            tag("new_or_used", "三年内，里程5万公里以内，要白色的", Some("三年内的白色车")),
            tag("sensitive_point", "油耗", None),
        ];
        let demand = Demand { tags: &tags, budget: None };
        let mut good = car("日产 轩逸 1.6L 白", None, Some(30_000));
        good.year = Some(2024);
        let judged = judge(&demand, &good, 2026);
        let texts: Vec<&str> = judged.reasons.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.contains("车龄没超过")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("没超过客户说的")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("白色")), "{texts:?}");

        let mut bad = car("日产 轩逸 2.0L 黑", None, Some(150_000));
        bad.year = Some(2015);
        let judged = judge(&demand, &bad, 2026);
        assert!(judged.reasons.iter().any(|r| r.points == -20), "{:?}", judged.reasons);
        assert!(judged.reasons.iter().any(|r| r.points == -10), "{:?}", judged.reasons);
        // 排量 2.0 不算省油，客户在意油耗的加分没有
        assert!(!judged.reasons.iter().any(|r| r.text.contains("油耗")), "{:?}", judged.reasons);
    }

    #[test]
    fn requirements_are_read_from_plain_words() {
        assert_eq!(mileage_limit("里程别超过十万公里"), Some(100_000));
        assert_eq!(mileage_limit("5万公里以内"), Some(50_000));
        assert_eq!(mileage_limit("三年内，5万公里"), Some(50_000));
        assert_eq!(mileage_limit("3年以内"), None, "光有年数不是里程");
        assert_eq!(age_limit("三年内"), Some(3));
        assert_eq!(age_limit("5年以内"), Some(5));
        assert_eq!(age_limit("车龄别超过6年"), Some(6));
        assert_eq!(age_limit("2019年上牌"), None);
        assert_eq!(age_limit("两年左右"), Some(2));
        assert_eq!(semantic_points(0.9, 0.5, 0.9), 10);
        assert_eq!(semantic_points(0.5, 0.5, 0.9), 0);
        assert_eq!(semantic_points(0.7, 0.7, 0.7), 0, "都一样就都不加");
    }

    #[test]
    fn finding_people_ranks_the_interested_and_recent_first() {
        let mut db = open("people");
        let now: DateTime<Local> = DateTime::parse_from_rfc3339("2026-11-01T12:00:00+08:00").unwrap().with_timezone(&Local);
        let wanted = vec![
            new_tag("brand_pref", "卡罗拉", Some("想看卡罗拉")),
            new_tag("body_pref", "轿车", None),
        ];
        // 12 天前聊过、意向 A
        let hot = customer(
            &mut db,
            "hot",
            vec![wanted[0].clone(), wanted[1].clone(), new_tag("intent_level", "A", Some("这个月就买"))],
            None,
            "2026-10-20T10:00:00+08:00",
            true,
        );
        // 73 天没聊、意向 C
        let warm = customer(
            &mut db,
            "warm",
            vec![wanted[0].clone(), wanted[1].clone(), new_tag("intent_level", "C", None)],
            None,
            "2026-08-20T10:00:00+08:00",
            true,
        );
        // 184 天没聊、意向 B
        let cold = customer(
            &mut db,
            "cold",
            vec![wanted[0].clone(), wanted[1].clone(), new_tag("intent_level", "B", None)],
            None,
            "2026-05-01T10:00:00+08:00",
            true,
        );
        // 说了不买了
        customer(
            &mut db,
            "done",
            vec![wanted[0].clone(), new_tag("intent_level", "D", Some("在别处买好了"))],
            None,
            "2026-10-30T10:00:00+08:00",
            true,
        );
        // 还没分析
        customer(&mut db, "new", vec![], None, "2026-10-31T10:00:00+08:00", false);
        // 预算只有 3 万，买不起这台车
        customer(
            &mut db,
            "cheap",
            vec![wanted[0].clone(), new_tag("budget", "3万", Some("预算三万"))],
            Some((3.0, 3.0)),
            "2026-10-30T10:00:00+08:00",
            true,
        );
        let mut input = VehicleInput { title: "2019款 丰田 卡罗拉 9.5万".into(), price: Some(9.5), ..VehicleInput::default() };
        input.tidy();
        let car_id = db.save_vehicle(None, &input, "2026-10-01T00:00:00+08:00").unwrap();

        let found = for_vehicle(&db, car_id, now).unwrap();
        assert_eq!(found.items.iter().map(|m| m.customer.id).collect::<Vec<_>>(), vec![hot, warm, cold]);
        assert_eq!((found.not_buying, found.unanalyzed, found.unfit, found.semantic), (1, 1, 1, false));

        let first = &found.items[0];
        // 点名车型 25 + 意向 A 15 + 12 天前聊过 15
        assert_eq!(first.score, 55, "{:?}", first.reasons);
        let cold = &found.items[2];
        // 25 + 意向 B 8 = 33，超过 90 天没联系打七五折
        assert_eq!(cold.score, 25, "{:?}", cold.reasons);
        assert!(cold.reasons.iter().any(|r| r.text.contains("184天没联系")), "{:?}", cold.reasons);
        let warm = &found.items[1];
        assert!(warm.reasons.iter().any(|r| r.points == 5 && r.text.contains("73天")), "{:?}", warm.reasons);
        let _ = std::fs::remove_file(crate::testutil::temp("cheke_matching_test_people.db"));
    }

    #[test]
    fn a_customer_sees_cars_in_order_with_the_rest_listed_as_excluded() {
        let mut db = open("cars");
        let now: DateTime<Local> = DateTime::parse_from_rfc3339("2026-11-01T12:00:00+08:00").unwrap().with_timezone(&Local);
        let id = customer(
            &mut db,
            "buyer",
            vec![
                new_tag("budget", "8-10万", Some("预算八到十万")),
                new_tag("brand_pref", "凯美瑞", Some("看过凯美瑞")),
                new_tag("usage", "跑网约车", Some("跑滴滴")),
                new_tag("finance", "是", Some("要贷款")),
            ],
            Some((8.0, 10.0)),
            "2026-10-30T10:00:00+08:00",
            true,
        );
        let mut save = |title: &str, price: f64| {
            let mut input = VehicleInput { title: title.into(), price: Some(price), ..VehicleInput::default() };
            input.tidy();
            db.save_vehicle(None, &input, "2026-10-01T00:00:00+08:00").unwrap()
        };
        let camry = save("2020款 丰田 凯美瑞 轿车 2.0L 9万 可分期", 9.0);
        save("2021款 五菱 宏光 面包车 5万", 5.0);
        save("2020款 丰田 凯美瑞 12.5万", 12.5);
        save("2018款 宝马 5系 25万", 25.0);
        // 卖掉的、没填价格的都不该排前面
        let sold = save("2019款 丰田 凯美瑞 8万", 8.0);
        db.set_vehicle_status(sold, "sold", "2026-10-05T00:00:00+08:00").unwrap();
        let no_price = db.save_vehicle(None, &VehicleInput { title: "丰田 凯美瑞".into(), ..VehicleInput::default() }, "2026-10-01T00:00:00+08:00").unwrap();
        let found = for_customer(&db, id, now).unwrap();
        assert!(!found.semantic, "没配向量模型");
        assert_eq!(found.excluded.len(), 2, "{:?}", found.excluded);
        assert!(found.excluded.iter().any(|e| e.reason.contains("预算")), "{:?}", found.excluded);
        let ids: Vec<i64> = found.items.iter().map(|m| m.vehicle.id).collect();
        assert_eq!(ids.len(), 3, "在售的、硬条件过得去的");
        assert_eq!(ids[0], camry, "点名车型 25 + 预算 10 + 网约车轿车 20 + 贷款 10");
        assert_eq!(found.items[0].score, 65, "{:?}", found.items[0].reasons);
        assert!(ids.contains(&no_price), "没填价格的车照样列出来");
        assert!(!ids.contains(&sold), "卖掉的不列");
        // 没填价格的提一句
        let no_price = found.items.iter().find(|m| m.vehicle.id == no_price).unwrap();
        assert!(no_price.reasons.iter().any(|r| r.points == 0 && r.text.contains("价格还没填")), "{:?}", no_price.reasons);
        for name in ["people", "cars", "row"] {
            let _ = std::fs::remove_file(crate::testutil::temp(format!("cheke_matching_test_{name}.db")));
        }
    }
}
