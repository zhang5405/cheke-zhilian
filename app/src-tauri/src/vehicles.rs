//! 车源：增删改查、从表格导入、从一段文字里认出车。
//! 规划第九部分：车源 = 卡片 + 录入 + Excel 批量导入。
//!
//! 车单没有固定的格式，所以导入时让用户指「哪一列对哪一项」，指一次记成模板，
//! 下次表头一样的表自动对上；连列都没有的一段话，交给模型去认。
//! 不管从哪条路进来，最后都过一遍 `vehicle_parse` 里的认法，存进库的才是整齐的。

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

use calamine::{open_workbook_auto, Data, Reader};
use encoding_rs::GB18030;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ai::{self, CallError},
    db::Db,
    models::Endpoint,
    vehicle_parse::{self as parse, VehicleInput},
};

/// 导入时能指的字段名和给销售看的叫法。字段名和前端、`VehicleInput` 的一致
pub const FIELDS: [(&str, &str); 13] = [
    ("title", "标题"),
    ("brand", "品牌"),
    ("model", "车型"),
    ("year", "年款"),
    ("mileage", "里程"),
    ("price", "价格"),
    ("bodyType", "车身类型"),
    ("transmission", "变速箱"),
    ("displacement", "排量"),
    ("color", "颜色"),
    ("licenseCity", "上牌地"),
    ("highlights", "卖点"),
    ("description", "描述"),
];

/// 表头里出现哪些字，这一列就是哪一项。排在前面的先认，一列只认一项
const HEADER_RULES: &[(&str, &[&str])] = &[
    ("mileage", &["里程", "公里"]),
    ("price", &["价格", "售价", "车价", "报价", "成交价", "指导价", "现价"]),
    ("year", &["年款", "年份", "上牌时间", "上牌日期", "登记日期", "初次登记", "购车时间", "上牌年"]),
    ("displacement", &["排量", "尾气", "排气"]),
    ("color", &["颜色", "漆面"]),
    ("title", &["标题", "车名", "名称", "车源"]),
    ("brand", &["品牌", "厂家"]),
    ("model", &["车型", "车系", "车辆"]),
    ("transmission", &["变速", "挡位", "档位", "波箱"]),
    ("bodyType", &["车身", "类别", "类型", "车种"]),
    ("licenseCity", &["上牌", "牌照", "牌地", "城市", "所在地", "车牌"]),
    ("highlights", &["卖点", "亮点", "配置", "特色"]),
    ("description", &["描述", "备注", "介绍", "详情", "说明", "车况"]),
];

/// 库里的一台车
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Vehicle {
    pub id: i64,
    pub title: String,
    pub brand: String,
    pub model: String,
    pub year: Option<i64>,
    pub mileage: Option<i64>,
    pub price: Option<f64>,
    pub body_type: String,
    pub transmission: String,
    pub displacement: Option<f64>,
    pub color: String,
    pub license_city: String,
    pub highlights: String,
    pub description: String,
    /// active 在售、sold 已售
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

/// 一个表格读出来的样子，给导入向导看
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetPreview {
    pub file_name: String,
    pub sheets: Vec<String>,
    pub sheet: String,
    pub headers: Vec<String>,
    /// 表头下面的行，每格都是文字。最多给前 200 行
    pub rows: Vec<Vec<String>>,
    /// 连表头带数据一共多少行
    pub total_rows: usize,
    /// 按表头的字猜的「哪一列对哪一项」，给用户打个底
    pub guess: HashMap<String, usize>,
    /// 上次导入过表头一样的表的话，那是它的记法
    pub remembered: Option<HashMap<String, usize>>,
}

/// 导入的计划：哪个文件、哪张表、第几行是表头（从 0 数）、哪一列对哪一项
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlan {
    pub file_path: String,
    pub sheet: Option<String>,
    pub header_row: usize,
    pub mapping: HashMap<String, usize>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub added: usize,
    pub duplicates: usize,
    pub skipped: Vec<SkippedRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedRow {
    /// 表格里的第几行（从 1 数，给用户看的）
    pub row: usize,
    pub reason: String,
    pub preview: String,
}

/// 导入模板：见过的一张表的记法
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: i64,
    pub name: String,
    pub file_pattern: String,
    pub mapping: HashMap<String, usize>,
    pub updated_at: String,
}

pub const COLUMNS: &str = "id, title, brand, model, year, mileage, price, body_type, transmission, displacement, color, \
                       license_city, highlights, description, status, created_at, updated_at";

pub fn vehicle_from_row(r: &rusqlite::Row) -> rusqlite::Result<Vehicle> {
    Ok(Vehicle {
        id: r.get(0)?,
        title: r.get(1)?,
        brand: r.get(2)?,
        model: r.get(3)?,
        year: r.get(4)?,
        mileage: r.get(5)?,
        price: r.get(6)?,
        body_type: r.get(7)?,
        transmission: r.get(8)?,
        displacement: r.get(9)?,
        color: r.get(10)?,
        license_city: r.get(11)?,
        highlights: r.get(12)?,
        description: r.get(13)?,
        status: r.get(14)?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
    })
}

fn as_input(v: &Vehicle) -> VehicleInput {
    VehicleInput {
        title: v.title.clone(),
        brand: v.brand.clone(),
        model: v.model.clone(),
        year: v.year,
        mileage: v.mileage,
        price: v.price,
        body_type: v.body_type.clone(),
        transmission: v.transmission.clone(),
        displacement: v.displacement,
        color: v.color.clone(),
        license_city: v.license_city.clone(),
        highlights: v.highlights.clone(),
        description: v.description.clone(),
        status: v.status.clone(),
    }
}

/// 一台车的各项，按固定的顺序排好，给 SQL 当参数
fn values(input: &VehicleInput, now: &str) -> Vec<Box<dyn rusqlite::ToSql>> {
    vec![
        Box::new(input.title.clone()),
        Box::new(input.brand.clone()),
        Box::new(input.model.clone()),
        Box::new(input.year),
        Box::new(input.mileage),
        Box::new(input.price),
        Box::new(input.body_type.clone()),
        Box::new(input.transmission.clone()),
        Box::new(input.displacement),
        Box::new(input.color.clone()),
        Box::new(input.license_city.clone()),
        Box::new(input.highlights.clone()),
        Box::new(input.description.clone()),
        // 状态只有两种：卖掉了，或者在售。别的写法都算在售
        Box::new(if input.status == "sold" { "sold" } else { "active" }),
        Box::new(now.to_string()),
    ]
}

impl Db {
    /// 车源清单，在售的排前面。给了 `status` 就只列那一种
    pub fn vehicles(&self, status: Option<&str>) -> rusqlite::Result<Vec<Vehicle>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM vehicles {} ORDER BY status = 'sold', updated_at DESC, id DESC",
            if status.is_some() { "WHERE status = ?1" } else { "" }
        );
        let mut stmt = self.con.prepare(&sql)?;
        let rows: Vec<Vehicle> = match status {
            Some(status) => stmt.query_map([status], vehicle_from_row)?.collect::<rusqlite::Result<_>>()?,
            None => stmt.query_map([], vehicle_from_row)?.collect::<rusqlite::Result<_>>()?,
        };
        Ok(rows)
    }

    pub fn vehicle(&self, id: i64) -> rusqlite::Result<Option<Vehicle>> {
        self.con
            .query_row(&format!("SELECT {COLUMNS} FROM vehicles WHERE id = ?1"), [id], |r| vehicle_from_row(r))
            .optional()
    }

    /// 新建或改一台车，返回它的 id。`id` 是 None 就是新建
    pub fn save_vehicle(&mut self, id: Option<i64>, input: &VehicleInput, now: &str) -> rusqlite::Result<i64> {
        let vals = values(input, now);
        match id {
            Some(id) => {
                let mut vals = vals;
                vals.push(Box::new(id));
                let changed = self.con.execute(
                    "UPDATE vehicles SET
                        title = ?1, brand = ?2, model = ?3, year = ?4, mileage = ?5, price = ?6,
                        body_type = ?7, transmission = ?8, displacement = ?9, color = ?10,
                        license_city = ?11, highlights = ?12, description = ?13, status = ?14, updated_at = ?15
                      WHERE id = ?16",
                    rusqlite::params_from_iter(vals.iter()),
                )?;
                if changed == 0 {
                    return Err(rusqlite::Error::QueryReturnedNoRows);
                }
                Ok(id)
            }
            None => {
                self.con.execute(
                    "INSERT INTO vehicles
                       (title, brand, model, year, mileage, price, body_type, transmission, displacement,
                        color, license_city, highlights, description, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)",
                    rusqlite::params_from_iter(vals.iter()),
                )?;
                Ok(self.con.last_insert_rowid())
            }
        }
    }

    /// 一次放进一批车（表格导入），一次事务
    pub fn add_vehicles(&mut self, inputs: &[VehicleInput], now: &str) -> rusqlite::Result<Vec<i64>> {
        let tx = self.con.transaction()?;
        let mut ids = Vec::with_capacity(inputs.len());
        for input in inputs {
            let vals = values(input, now);
            tx.execute(
                "INSERT INTO vehicles
                   (title, brand, model, year, mileage, price, body_type, transmission, displacement,
                    color, license_city, highlights, description, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)",
                rusqlite::params_from_iter(vals.iter()),
            )?;
            ids.push(tx.last_insert_rowid());
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn delete_vehicle(&mut self, id: i64) -> rusqlite::Result<()> {
        let tx = self.con.transaction()?;
        tx.execute("DELETE FROM vehicles WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM embeddings WHERE owner_type = 'vehicle' AND owner_id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// 标成在售或已售
    pub fn set_vehicle_status(&mut self, id: i64, status: &str, now: &str) -> rusqlite::Result<()> {
        self.con.execute("UPDATE vehicles SET status = ?2, updated_at = ?3 WHERE id = ?1", params![id, status, now])?;
        Ok(())
    }

    pub fn vehicle_templates(&self) -> rusqlite::Result<Vec<Template>> {
        let mut stmt = self.con.prepare(
            "SELECT id, name, file_pattern, field_mapping_json, updated_at
               FROM import_templates WHERE source_type = 'vehicle' ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let mapping_json: String = r.get(3)?;
            Ok(Template {
                id: r.get(0)?,
                name: r.get(1)?,
                file_pattern: r.get(2)?,
                mapping: serde_json::from_str(&mapping_json).unwrap_or_default(),
                updated_at: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// 记下一张表的记法。表头一样的表只留最新的一份
    pub fn save_vehicle_template(
        &mut self,
        name: &str,
        pattern: &str,
        mapping: &HashMap<String, usize>,
        now: &str,
    ) -> rusqlite::Result<i64> {
        let json = serde_json::to_string(mapping).unwrap_or_else(|_| "{}".into());
        let updated = self.con.execute(
            "UPDATE import_templates SET name = ?2, field_mapping_json = ?3, updated_at = ?4
              WHERE source_type = 'vehicle' AND file_pattern = ?1",
            params![pattern, name, json, now],
        )?;
        if updated > 0 {
            let id: i64 = self.con.query_row(
                "SELECT id FROM import_templates WHERE source_type = 'vehicle' AND file_pattern = ?1",
                [pattern],
                |r| r.get(0),
            )?;
            return Ok(id);
        }
        self.con.execute(
            "INSERT INTO import_templates (name, source_type, file_pattern, field_mapping_json, created_at, updated_at)
             VALUES (?1, 'vehicle', ?2, ?3, ?4, ?4)",
            params![name, pattern, json, now],
        )?;
        Ok(self.con.last_insert_rowid())
    }

    pub fn delete_vehicle_template(&mut self, id: i64) -> rusqlite::Result<()> {
        self.con.execute("DELETE FROM import_templates WHERE id = ?1", [id])?;
        Ok(())
    }
}

// ---------------------------------------------------------------- 读表

/// Excel 里日期是个天数，从 1899-12-30 数起。转不成日期就当普通数字
fn excel_date(serial: f64) -> Option<String> {
    let date = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?
        .checked_add_signed(chrono::Duration::days(serial.floor() as i64))?;
    Some(date.format("%Y-%m-%d").to_string())
}

fn number_text(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.4}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty | Data::Error(_) => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => number_text(*f),
        Data::Bool(b) => if *b { "是" } else { "否" }.into(),
        Data::DateTime(d) => excel_date(d.as_f64()).unwrap_or_else(|| number_text(d.as_f64())),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
    }
}

/// 文字是什么编码：UTF-8 就原样，不是就按国标码（GBK/GB18030）认
fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
        Err(_) => GB18030.decode(bytes).0.into_owned(),
    }
}

/// CSV 的分隔符：看第一行里逗号、制表符、分号哪个多
fn sniff_delimiter(text: &str) -> char {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    [',', '\t', ';'].into_iter().max_by_key(|d| first.matches(*d).count()).unwrap_or(',')
}

/// 拆一行 CSV，引号里的逗号不算
fn split_csv_line(line: &str, delimiter: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delimiter && !quoted => cells.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    cells.push(cell);
    cells
}

fn read_csv(path: &Path) -> Result<Vec<Vec<String>>, String> {
    let text = decode(&fs::read(path).map_err(|e| format!("读不了这个文件：{e}"))?);
    let delimiter = sniff_delimiter(&text);
    Ok(text.lines().map(|line| split_csv_line(line, delimiter)).collect())
}

fn read_excel(path: &Path, sheet: Option<&str>) -> Result<(Vec<String>, String, Vec<Vec<String>>), String> {
    let mut book = open_workbook_auto(path).map_err(|e| format!("打不开这个表格，它可能是坏的，或者不是 Excel 文件：{e}"))?;
    let names = book.sheet_names();
    let Some(first) = names.first() else {
        return Err("这个表格里没有工作表".into());
    };
    let name = sheet.unwrap_or(first).to_string();
    let range = book.worksheet_range(&name).map_err(|e| format!("读不了工作表「{name}」：{e}"))?;
    let grid = range.rows().map(|row| row.iter().map(cell_text).collect()).collect();
    Ok((names, name, grid))
}

/// 读一个表格（Excel 或 CSV）的所有格子，每格都是文字
fn read_grid(path: &Path, sheet: Option<&str>) -> Result<(Vec<String>, String, Vec<Vec<String>>), String> {
    let is_csv = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("csv") || e.eq_ignore_ascii_case("txt"));
    if is_csv { Ok((Vec::new(), String::new(), read_csv(path)?)) } else { read_excel(path, sheet) }
}

/// 表头里每个字都空着的列，给个名字叫「第几列」
fn column_letter(mut index: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (index % 26) as u8) as char);
        if index < 26 {
            return name;
        }
        index = index / 26 - 1;
    }
}

/// 表头认成「哪一列对哪一项」。一列只认一项，一项只认一列
pub fn guess_mapping(headers: &[String]) -> HashMap<String, usize> {
    let mut used: HashSet<usize> = HashSet::new();
    let mut mapping = HashMap::new();
    for (field, keywords) in HEADER_RULES {
        for (index, header) in headers.iter().enumerate() {
            if used.contains(&index) {
                continue;
            }
            let header = header.to_lowercase();
            if keywords.iter().any(|k| header.contains(k)) {
                mapping.insert((*field).to_string(), index);
                used.insert(index);
                break;
            }
        }
    }
    mapping
}

/// 表头的「长相」：各列表头拼起来。两张表长相一样，就按同一份记法来
fn pattern_of(headers: &[String]) -> String {
    headers.iter().map(|h| h.trim().to_lowercase()).collect::<Vec<_>>().join("|")
}

/// 看一眼表格：有哪些工作表、表头是什么、长什么样。给导入向导第一步用
pub fn preview_sheet(
    path: &Path,
    sheet: Option<&str>,
    header_row: usize,
    remembered: &dyn Fn(&str) -> Option<HashMap<String, usize>>,
) -> Result<SheetPreview, String> {
    let (sheets, used, grid) = read_grid(path, sheet)?;
    if grid.len() <= header_row {
        return Err(format!("这个表格里没有第 {} 行", header_row + 1));
    }
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    let padded = |cells: &Vec<String>| -> Vec<String> {
        let mut row = cells.clone();
        row.resize(width, String::new());
        row
    };
    let mut headers: Vec<String> = padded(&grid[header_row]).iter().map(|h| h.trim().to_string()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    for (index, header) in headers.iter_mut().enumerate() {
        if header.is_empty() {
            *header = format!("第{}列", column_letter(index));
        }
        // 表头重复的加个序号，界面上才分得开
        let mut unique = header.clone();
        let mut n = 2;
        while !seen.insert(unique.clone()) {
            unique = format!("{header}（{n}）");
            n += 1;
        }
        *header = unique;
    }
    let rows: Vec<Vec<String>> = grid[header_row + 1..]
        .iter()
        .filter(|row| row.iter().any(|c| !c.trim().is_empty()))
        .map(|row| padded(row))
        .collect();
    let total_rows = header_row + 1 + rows.len();
    let pattern = pattern_of(&headers);
    Ok(SheetPreview {
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        guess: guess_mapping(&headers),
        remembered: remembered(&pattern),
        sheets,
        sheet: used,
        headers,
        rows: rows.into_iter().take(200).collect(),
        total_rows,
    })
}

/// 把几台车（模型认出来的、手填的）放进车源。每台先认一遍写法；看不出是什么车的不放，
/// 和库里重复的、这批里自己重复的也不放。回来的是（放进去几台，重复几台）
pub fn add_unique(db: &mut Db, inputs: &mut [VehicleInput], now: &str) -> rusqlite::Result<(usize, usize)> {
    let mut seen: HashSet<String> = db.vehicles(None)?.iter().map(|v| as_input(v).fingerprint()).collect();
    let mut fresh = Vec::new();
    let mut duplicates = 0;
    for input in inputs {
        input.tidy();
        if input.title == parse::UNNAMED {
            continue;
        }
        if !seen.insert(input.fingerprint()) {
            duplicates += 1;
            continue;
        }
        fresh.push(input.clone());
    }
    let added = db.add_vehicles(&fresh, now)?.len();
    Ok((added, duplicates))
}

fn input_from_row(cells: &[String], mapping: &HashMap<String, usize>, headers: &[String]) -> VehicleInput {
    let text = |field: &str| {
        mapping.get(field).and_then(|i| cells.get(*i)).map(|s| s.trim().to_string()).unwrap_or_default()
    };
    // 表头里写明了单位是「万」的，光秃秃的数字就按万算
    let wan = |field: &str| {
        mapping.get(field).is_some_and(|i| headers.get(*i).is_some_and(|h| parse::header_says_wan(h)))
    };
    VehicleInput {
        title: text("title"),
        brand: text("brand"),
        model: text("model"),
        year: parse::parse_year(&text("year")),
        mileage: parse::parse_mileage(&text("mileage"), wan("mileage")),
        price: parse::parse_price(&text("price"), wan("price")),
        body_type: text("bodyType"),
        transmission: text("transmission"),
        displacement: parse::parse_displacement(&text("displacement")),
        color: text("color"),
        license_city: text("licenseCity"),
        highlights: text("highlights"),
        description: text("description"),
        status: String::new(),
    }
}

/// 导入之前试读的最大行数
pub const PREVIEW_ROWS: usize = 20;

/// 按用户指的记法试读前几行，导入之前看看认得对不对。不存
pub fn preview_rows(plan: &ImportPlan) -> Result<Vec<VehicleInput>, String> {
    let (_, _, grid) = read_grid(Path::new(&plan.file_path), plan.sheet.as_deref())?;
    if grid.len() <= plan.header_row {
        return Err(format!("这个表格里没有第 {} 行", plan.header_row + 1));
    }
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    let headers: Vec<String> = grid[plan.header_row].iter().map(|h| h.trim().to_string()).collect();
    Ok(grid[plan.header_row + 1..]
        .iter()
        .filter(|row| row.iter().any(|c| !c.trim().is_empty()))
        .take(PREVIEW_ROWS)
        .map(|cells| {
            let mut padded = cells.clone();
            padded.resize(width, String::new());
            let mut input = input_from_row(&padded, &plan.mapping, &headers);
            input.tidy();
            input
        })
        .collect())
}

/// 按用户指的记法把表格导进来。和库里已有的、和这张表里前面出现过的同一台车，不重复放。
/// 导完把记法存成模板
pub fn import_vehicles(db: &mut Db, plan: &ImportPlan, now: &str) -> Result<ImportResult, String> {
    let path = Path::new(&plan.file_path);
    let (_, _, grid) = read_grid(path, plan.sheet.as_deref())?;
    if grid.len() <= plan.header_row {
        return Err(format!("这个表格里没有第 {} 行", plan.header_row + 1));
    }
    let width = grid.iter().map(Vec::len).max().unwrap_or(0);
    let pad = |cells: &Vec<String>| {
        let mut row = cells.clone();
        row.resize(width, String::new());
        row
    };
    let headers: Vec<String> = grid[plan.header_row].iter().map(|h| h.trim().to_string()).collect();

    let mut existing: HashSet<String> = db
        .vehicles(None)
        .map_err(|e| e.to_string())?
        .iter()
        .map(|v| as_input(v).fingerprint())
        .collect();
    let mut result = ImportResult::default();
    let mut batch: Vec<VehicleInput> = Vec::new();
    for (index, cells) in grid[plan.header_row + 1..].iter().enumerate() {
        let row_no = plan.header_row + 2 + index;
        let cells = pad(cells);
        let mut input = input_from_row(&cells, &plan.mapping, &headers);
        let preview: String = cells.iter().filter(|c| !c.trim().is_empty()).cloned().collect::<Vec<_>>().join(" / ").chars().take(60).collect();
        if input.is_blank() {
            // 整行都空的悄悄跳过；有字但一样都没对上的，报出来让人看一眼
            if !preview.is_empty() {
                result.skipped.push(SkippedRow { row: row_no, reason: "这一行有内容，但对不上指的那几列".into(), preview });
            }
            continue;
        }
        input.tidy();
        if input.title == parse::UNNAMED {
            result.skipped.push(SkippedRow { row: row_no, reason: "看不出是什么车".into(), preview });
            continue;
        }
        if !existing.insert(input.fingerprint()) {
            result.duplicates += 1;
            continue;
        }
        batch.push(input);
    }
    result.added = db.add_vehicles(&batch, now).map_err(|e| format!("写进数据库出错：{e}"))?.len();
    if !plan.mapping.is_empty() {
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "表格".into());
        db.save_vehicle_template(&name, &pattern_of(&headers), &plan.mapping, now)
            .map_err(|e| format!("记不下这张表的记法：{e}"))?;
    }
    Ok(result)
}

// ---------------------------------------------------------------- 让模型从文字里认车

/// 一次最多让模型读多少字
const MAX_TEXT_CHARS: usize = 12_000;

const VEHICLE_PROMPT: &str = r#"你是一家二手车行的录入员。下面是几台二手车的介绍，可能一行一台，也可能一段一台，格式不固定。请把每一台认成结构化的信息。

规则：
1. 只写介绍里有的信息。介绍里没有的项留空（""），不要猜，不要编。
2. price：价格，万元为单位的数字。「128000」「12.8万」「12万8」都算 12.8。
3. mileage：公里数。「6万公里」「6w」「60000」都算 60000。
4. year：年款的四位数字。「19年」「19款」算 2019。
5. displacement：排量，升，只写数字。「1.5T」「1.5L」都算 1.5。
6. body_type 只能是：轿车、SUV、MPV、面包车、皮卡、跑车。看不出来留空。
7. transmission 只能是：自动、手动。看不出来留空。
8. color：一个词，如 白、黑、银灰、珍珠白。
9. license_city：上牌的城市。没提留空。
10. highlights：卖点，顿号分隔，如「一手车、原版漆、低里程」。介绍里没有卖点就留空。
11. description：这台车的介绍原文，照抄，不要改写。
12. title：给这辆车起一句话标题，格式「年款 品牌 车型 排量 颜色」，缺的不写。

介绍里不是车的句子（打招呼、广告语、电话号码）不要输出。同一台车只输出一次。

只输出一个 JSON 对象，前后不要加任何解释，也不要用代码块包起来。格式是这样：
{"vehicles": [{"title": "2019款 丰田 凯美瑞 2.0 白", "brand": "丰田", "model": "凯美瑞", "year": 2019, "mileage": 60000, "price": 12.8, "body_type": "轿车", "transmission": "自动", "displacement": 2.0, "color": "白", "license_city": "", "highlights": "一手车、原版漆", "description": "……"}]}"#;

/// 一段文字（比如车商发来的车单）→ 几台车。先让模型认，再过一遍认法收尾
pub fn parse_vehicle_text(
    text: &str,
    endpoint: &Endpoint,
    on_retry: &mut dyn FnMut(&str, u64),
) -> Result<Vec<VehicleInput>, CallError> {
    let text: String = text.trim().chars().take(MAX_TEXT_CHARS).collect();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let outcome = ai::chat_json(
        endpoint,
        VEHICLE_PROMPT,
        &format!("车的介绍：\n{text}\n\n请按约定的 JSON 格式输出认出来的车。"),
        on_retry,
    )?;
    parse_model_vehicles(&outcome.content)
}

fn text_field(item: &Value, key: &str) -> String {
    match item.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// 模型的输出 → 几台车。数字可能是数字，也可能写成了文字，两种都认
fn parse_model_vehicles(content: &str) -> Result<Vec<VehicleInput>, CallError> {
    let bad = |message: String| CallError::Fatal(format!("模型的输出没法用：{message}"));
    let json = ai::extract_json_object(content).ok_or_else(|| bad("里面没有 JSON".into()))?;
    let value: Value = serde_json::from_str(json).map_err(|e| bad(format!("JSON 解析不了：{e}")))?;
    let list = value.get("vehicles").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut vehicles = Vec::new();
    for item in &list {
        let mut input = VehicleInput {
            title: text_field(item, "title"),
            brand: text_field(item, "brand"),
            model: text_field(item, "model"),
            year: parse::parse_year(&text_field(item, "year")),
            mileage: parse::parse_mileage(&text_field(item, "mileage"), false),
            price: parse::parse_price(&text_field(item, "price"), false),
            body_type: text_field(item, "body_type"),
            transmission: text_field(item, "transmission"),
            displacement: parse::parse_displacement(&text_field(item, "displacement")),
            color: text_field(item, "color"),
            license_city: text_field(item, "license_city"),
            highlights: text_field(item, "highlights"),
            description: text_field(item, "description"),
            status: String::new(),
        };
        if input.is_blank() {
            continue;
        }
        input.tidy();
        if input.title == parse::UNNAMED {
            continue;
        }
        vehicles.push(input);
    }
    Ok(vehicles)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = crate::testutil::temp(format!("cheke_vehicles_test_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open(name: &str) -> Db {
        let path = crate::testutil::temp(format!("cheke_vehicles_test_{}.db", name));
        let _ = fs::remove_file(&path);
        Db::open(&path, &[7; 32]).unwrap()
    }

    fn car(title: &str, price: f64) -> VehicleInput {
        VehicleInput { title: title.into(), price: Some(price), ..VehicleInput::default() }
    }

    #[test]
    fn cars_are_saved_listed_changed_and_deleted() {
        let mut db = open("crud");
        let now = "2026-01-01T00:00:00+08:00";
        assert!(db.vehicles(None).unwrap().is_empty());

        let mut a = car("2019款 凯美瑞 白", 12.8);
        a.tidy();
        let id = db.save_vehicle(None, &a, now).unwrap();
        let sold = db.save_vehicle(None, &car("已售的车", 3.0), now).unwrap();
        db.set_vehicle_status(sold, "sold", now).unwrap();

        let all = db.vehicles(None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, id, "在售的排在已售的前面");
        assert_eq!(all[0].brand, "丰田", "品牌是认出来的");
        assert_eq!(all[0].price, Some(12.8));
        assert_eq!(db.vehicles(Some("sold")).unwrap().len(), 1);

        let mut changed = car("改成别的车", 9.0);
        changed.tidy();
        db.save_vehicle(Some(id), &changed, now).unwrap();
        let after = db.vehicle(id).unwrap().unwrap();
        assert_eq!(after.title, "改成别的车");
        assert_eq!(after.price, Some(9.0));
        assert_eq!(after.created_at, now, "创建时间不变");
        assert!(db.save_vehicle(Some(999), &changed, now).is_err(), "改一台不存在的车要报错");

        db.delete_vehicle(id).unwrap();
        assert!(db.vehicle(id).unwrap().is_none());
    }

    #[test]
    fn a_csv_is_read_with_the_right_encoding_and_delimiter() {
        let dir = temp_dir("csv");
        // 制表符分隔
        let tsv = dir.join("list.tsv");
        fs::write(&tsv, "品牌\t车型\t价格\n丰田\t凯美瑞\t12万8\n".replace('\n', "\r\n")).unwrap();
        let rows = read_csv(&tsv).unwrap();
        assert_eq!(rows, vec![vec!["品牌", "车型", "价格"], vec!["丰田", "凯美瑞", "12万8"]]);
        // GBK 编码的 CSV（Excel 在中文系统上另存的默认编码）
        let (gbk, _, _) = GB18030.encode("车名,价格,里程\n奥迪A4L,128000,6万公里\n");
        let csv = dir.join("gbk.csv");
        fs::write(&csv, gbk.as_ref()).unwrap();
        let rows = read_csv(&csv).unwrap();
        assert_eq!(rows[1], vec!["奥迪A4L", "128000", "6万公里"]);
        // 引号里有逗号
        let quoted = dir.join("q.csv");
        fs::write(&quoted, "车名,卖点\n\"凯美瑞, 2019款\",\"一手车, 原版漆\"\n".replace("\n", "\r\n")).unwrap();
        assert_eq!(read_csv(&quoted).unwrap()[1], vec!["凯美瑞, 2019款", "一手车, 原版漆"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn headers_are_guessed_by_their_words() {
        let headers: Vec<String> = ["车源标题", "上牌时间", "表显里程", "新车指导价", "排量", "车身颜色", "变速箱", "上牌地", "备注"]
            .iter().map(|s| s.to_string()).collect();
        let guess = guess_mapping(&headers);
        assert_eq!(guess.get("title"), Some(&0), "「车源标题」是标题，品牌车型从标题里再认");
        assert_eq!(guess.get("year"), Some(&1), "「上牌时间」是年款，不会被「上牌地」抢走");
        assert_eq!(guess.get("mileage"), Some(&2));
        assert_eq!(guess.get("price"), Some(&3));
        assert_eq!(guess.get("displacement"), Some(&4));
        assert_eq!(guess.get("color"), Some(&5));
        assert_eq!(guess.get("transmission"), Some(&6));
        assert_eq!(guess.get("licenseCity"), Some(&7));
        assert_eq!(guess.get("description"), Some(&8));
        assert_eq!(guess_mapping(&["品牌".to_string(), "颜色".to_string()]).get("brand"), Some(&0));
        // 一列只认一项
        let both: Vec<String> = ["价格(万)".to_string(), "里程(万公里)".to_string()].to_vec();
        assert_eq!(guess_mapping(&both).get("price"), Some(&0));
        assert_eq!(guess_mapping(&both).get("mileage"), Some(&1));
    }

    #[test]
    fn a_sheet_is_previewed_with_headers_and_remembered_mapping() {
        let dir = temp_dir("preview");
        let csv = dir.join("车单.csv");
        fs::write(&csv, "\u{feff}车名,价格,里程\n凯美瑞,12.8,60000\n\n奥迪A4L,19.8,50000\n".replace('\n', "\r\n")).unwrap();
        let mut db = open("preview");
        let preview = preview_sheet(&csv, None, 0, &|_| None).unwrap();
        assert_eq!(preview.headers, vec!["车名", "价格", "里程"]);
        assert_eq!(preview.rows.len(), 2, "空行不算");
        assert_eq!(preview.total_rows, 3);
        assert_eq!(preview.guess.get("price"), Some(&1));

        // 导过一次以后，同样的表头能想起记法
        let mapping: HashMap<String, usize> = [("model".to_string(), 0), ("price".to_string(), 1), ("mileage".to_string(), 2)].into_iter().collect();
        db.save_vehicle_template("车单", &pattern_of(&preview.headers), &mapping, "2026-01-01T00:00:00+08:00").unwrap();
        let templates = db.vehicle_templates().unwrap();
        assert_eq!(templates[0].name, "车单");
        assert_eq!(templates[0].mapping, mapping);
        let again = preview_sheet(&csv, None, 0, &|pattern| {
            templates.iter().find(|t| t.file_pattern == pattern).map(|t| t.mapping.clone())
        })
        .unwrap();
        assert_eq!(again.remembered, Some(mapping));
        assert!(preview_sheet(&csv, None, 5, &|_| None).is_err(), "没有第 6 行要报错");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_table_is_imported_with_the_mapping_and_duplicates_are_skipped() {
        let dir = temp_dir("import");
        let csv = dir.join("list.csv");
        fs::write(&csv, "车名,价格,里程,年款,备注\n凯美瑞,12万8,60000,19,一手车\n凯美瑞,12.8,60000,2019,同一台车\n,面议,,,\n奥迪A4L,19.8,5万公里,2020,\n".replace('\n', "\r\n")).unwrap();
        let mut db = open("import");
        let mapping: HashMap<String, usize> = [
            ("model".to_string(), 0), ("price".to_string(), 1), ("mileage".to_string(), 2),
            ("year".to_string(), 3), ("description".to_string(), 4),
        ].into_iter().collect();
        let plan = ImportPlan { file_path: csv.to_string_lossy().into_owned(), sheet: None, header_row: 0, mapping };
        // 导入之前先试读：认出来的和真导进去的一样，但不存
        let preview = preview_rows(&plan).unwrap();
        assert_eq!(preview.len(), 4, "有内容的行都读出来，空行不读");
        assert_eq!((preview[0].price, preview[0].mileage, preview[0].year), (Some(12.8), Some(60000), Some(2019)));
        assert!(db.vehicles(None).unwrap().is_empty(), "试读不存");
        let result = import_vehicles(&mut db, &plan, "2026-01-01T00:00:00+08:00").unwrap();

        assert_eq!(result.added, 2, "两台不一样的车");
        assert_eq!(result.duplicates, 1, "「12万8」和「12.8」是同一台车");
        assert_eq!(result.skipped.len(), 1, "「面议」那行有内容但对不上列");
        assert_eq!(result.skipped[0].row, 4, "表头是第 1 行，「面议」在第 4 行");
        assert!(result.skipped[0].preview.contains("面议"));
        let cars = db.vehicles(None).unwrap();
        let camry = cars.iter().find(|c| c.brand == "丰田").unwrap();
        assert_eq!((camry.price, camry.mileage, camry.year), (Some(12.8), Some(60000), Some(2019)));
        assert_eq!(camry.description, "一手车");
        let audi = cars.iter().find(|c| c.brand == "奥迪").unwrap();
        assert_eq!((audi.model.as_str(), audi.price, audi.mileage, audi.year), ("A4L", Some(19.8), Some(50000), Some(2020)));
        assert_eq!(audi.status, "active");

        // 再导一次：全部和已有的重复
        let again = import_vehicles(&mut db, &plan, "2026-01-01T00:00:00+08:00").unwrap();
        assert_eq!((again.added, again.duplicates), (0, 3), "三台能认出来的车都和已有的重复");
        // 记法存下来了
        let templates = db.vehicle_templates().unwrap();
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].mapping.get("price"), Some(&1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cars_recognized_from_text_are_added_once_each() {
        let mut db = open("unique");
        let mut batch = vec![
            VehicleInput { title: "凯美瑞 12.8万 6万公里 19年".into(), ..VehicleInput::default() },
            // 同一台车换了个写法
            VehicleInput { title: "凯美瑞 2019款 6万公里 12.8万".into(), ..VehicleInput::default() },
            VehicleInput::default(),
            VehicleInput { title: "奥迪A4L 2020款 5万公里 19.8万".into(), ..VehicleInput::default() },
        ];
        let (added, duplicates) = add_unique(&mut db, &mut batch, "2026-01-01T00:00:00+08:00").unwrap();
        assert_eq!((added, duplicates), (2, 1), "两台车，一台重复；什么都没有的那条不算重复");
        let cars = db.vehicles(None).unwrap();
        assert_eq!(cars.len(), 2);
        assert_eq!(cars.iter().find(|c| c.brand == "丰田").unwrap().price, Some(12.8));
        let _ = fs::remove_file(crate::testutil::temp("cheke_vehicles_test_unique.db"));
    }

    #[test]
    fn the_units_written_in_headers_are_respected() {
        let dir = temp_dir("units");
        let csv = dir.join("units.csv");
        fs::write(&csv, "车名,价格(万),里程(万公里)\n凯美瑞,9.8,6.5\n".replace('\n', "\r\n")).unwrap();
        let mut db = open("units");
        let guess = guess_mapping(&["车名".to_string(), "价格(万)".to_string(), "里程(万公里)".to_string()]);
        let plan = ImportPlan { file_path: csv.to_string_lossy().into_owned(), sheet: None, header_row: 0, mapping: guess };
        import_vehicles(&mut db, &plan, "2026-01-01T00:00:00+08:00").unwrap();
        let car = &db.vehicles(None).unwrap()[0];
        assert_eq!((car.price, car.mileage), (Some(9.8), Some(65000)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_output_becomes_cars_whatever_way_the_numbers_are_written() {
        let content = r#"{"vehicles": [
            {"title": "2019款 丰田 凯美瑞 2.0 白", "brand": "丰田", "model": "凯美瑞", "year": 2019, "mileage": "6万公里", "price": "12万8", "body_type": "轿车", "transmission": "自动", "displacement": 2.0, "color": "白", "highlights": "一手车、原版漆", "description": "19年凯美瑞 白色 一手车"},
            {"title": "", "brand": "", "model": "", "year": null, "mileage": null, "price": null, "body_type": "", "transmission": "", "displacement": null, "color": "", "highlights": "", "description": ""},
            {"brand": "奥迪", "model": "A4L", "year": "2020", "mileage": 50000, "price": 19.8, "body_type": "轿车", "displacement": "2.0T", "color": "灰色", "description": "奥迪A4L 2020款 2.0T 灰色 5万公里"}
        ]}"#;
        let cars = parse_model_vehicles(content).unwrap();
        assert_eq!(cars.len(), 2, "全是空的那项不算");
        assert_eq!((cars[0].mileage, cars[0].price, cars[0].year), (Some(60000), Some(12.8), Some(2019)));
        assert_eq!(cars[0].body_type, "轿车");
        assert_eq!(cars[1].title, "2020款 奥迪 A4L 2.0 灰", "没有标题的用认出来的东西拼");

        assert!(parse_model_vehicles("没有 json").is_err());
        assert!(parse_model_vehicles(r#"{"vehicles": "不是数组"}"#).unwrap().is_empty());
        assert!(parse_model_vehicles("```json\n{\"vehicles\": []}\n```").unwrap().is_empty(), "用代码块包着的也要认");
    }
}
