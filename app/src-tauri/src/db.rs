//! 本地数据库：一个加密的 SQLite 文件（SQLCipher）。
//!
//! 密钥从本机的机器码推出来，不落盘。把库文件拷到别的电脑上打不开。
//! 它防的是「文件被拷走」，不防能在本机运行程序的人，规划 4.2 节定的就是这个。
//!
//! 这里只管存取。表结构按规划 5.1 节。这个文件管连接、升级、导入相关的几张表；
//! 标签在 `tags.rs`，模型配置在 `models.rs`。

use std::{fs, path::Path, time::Duration};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

/// 表结构的版本。改表结构时加一，在 `migrate` 里补升级步骤。
const SCHEMA_VERSION: i64 = 6;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS customers (
  id INTEGER PRIMARY KEY,
  wx_contact_id TEXT NOT NULL UNIQUE,       -- 微信里的联系人 ID
  name TEXT NOT NULL,                       -- 备注优先，没备注用昵称
  nickname TEXT NOT NULL DEFAULT '',
  remark TEXT NOT NULL DEFAULT '',
  is_group INTEGER NOT NULL DEFAULT 0,
  -- 导入那一刻微信里这个人的消息数和最后一条的时间，用来判断「有新消息」
  wx_msg_count INTEGER NOT NULL DEFAULT 0,
  wx_last_msg_ts TEXT,
  wx_resume_token TEXT,                     -- 引擎给的续传点，形如 rowid:123
  -- 下面这些是画像字段，由标签抽取填（见 tags.rs）
  phone_hash TEXT, gender TEXT, age_band TEXT, city TEXT, occupation TEXT,
  intent_level TEXT, budget_min INTEGER, budget_max INTEGER,
  body_pref TEXT, brand_pref TEXT, usage TEXT,
  want_tradein INTEGER, want_finance INTEGER,
  contact_days INTEGER, profile_summary TEXT,
  profile_extracted_at TEXT,                -- 最近一次标签抽取的时间
  profile_model TEXT,                       -- 用哪个模型抽的
  profile_note TEXT,                        -- 抽取时的说明，比如「只分析了最近 800 条」
  last_imported_at TEXT,
  last_imported_msg_ts TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY,
  customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  wx_local_id INTEGER,                      -- 引擎那边每个会话内递增的号
  sender TEXT NOT NULL,                     -- me 或 them
  sender_name TEXT NOT NULL DEFAULT '',
  sent_at TEXT NOT NULL,                    -- 带时区的 ISO 8601
  msg_type TEXT NOT NULL,                   -- text、image、voice、file……
  content TEXT NOT NULL,
  -- 时间戳 + 发送方 + 内容的 SHA256。同一个客户下唯一，重复导入时靠它去重
  content_hash TEXT NOT NULL UNIQUE,
  media_type TEXT NOT NULL DEFAULT 'none',  -- none、voice、image_mark、file
  is_voice_transcript INTEGER NOT NULL DEFAULT 0,
  asr_confidence REAL,
  voice_duration_sec REAL
);
CREATE INDEX IF NOT EXISTS messages_customer ON messages(customer_id, sent_at);

-- 媒体的本体。规划里写的是存成文件，这里改成直接放进库里：
-- 跟着库一起加密，备份时也只有一个文件要管。
CREATE TABLE IF NOT EXISTS message_media (
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,                       -- voice
  format TEXT NOT NULL,                     -- silk_v3
  data BLOB NOT NULL
);

CREATE TABLE IF NOT EXISTS import_jobs (
  id INTEGER PRIMARY KEY,
  source_type TEXT NOT NULL,                -- wechat
  scan_id TEXT,
  contact_ids_json TEXT NOT NULL,
  status TEXT NOT NULL,                     -- running、ok、partial、failed
  result_json TEXT,
  created_at TEXT NOT NULL,
  finished_at TEXT
);

-- 标签。规划 2.2 节：一条标签 = 值 + 置信度 + 原文证据
CREATE TABLE IF NOT EXISTS tags (
  id INTEGER PRIMARY KEY,
  customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  category TEXT NOT NULL,                   -- 意向层、需求层、心理层、行为层、基础层、其他
  tag_key TEXT NOT NULL,                    -- intent_level、budget……
  value TEXT NOT NULL,
  confidence REAL,                          -- 0 到 1
  -- 证据指向的那条消息。点一下能跳回聊天原文
  evidence_message_id INTEGER REFERENCES messages(id) ON DELETE SET NULL,
  evidence_text TEXT,                       -- 模型引用的原话
  evidence_time TEXT,
  corrected_by_user INTEGER NOT NULL DEFAULT 0,
  source TEXT NOT NULL DEFAULT 'model',     -- model：模型给的；rule：程序按规则算的
  created_at TEXT NOT NULL,
  UNIQUE (customer_id, tag_key, value)
);
CREATE INDEX IF NOT EXISTS tags_customer ON tags(customer_id);

-- 人工修正标签的记录。修正的界面还没做，表先建好
CREATE TABLE IF NOT EXISTS tag_edits (
  id INTEGER PRIMARY KEY,
  tag_id INTEGER,
  customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  tag_key TEXT NOT NULL,
  old_value TEXT,
  new_value TEXT,
  edited_at TEXT NOT NULL
);

-- 模型配置。API key 用 Windows 的 DPAPI 加密后存在 key_ref 里，见 secret.rs
CREATE TABLE IF NOT EXISTS model_providers (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL DEFAULT 'openai',     -- 都走 OpenAI 兼容协议；ollama 也是
  base_url TEXT NOT NULL,
  key_ref BLOB,
  key_last4 TEXT,                           -- 只给界面看的后 4 位
  price_in REAL,                            -- 每百万输入 token 的价格（元），用来估费用
  price_out REAL,
  extra_json TEXT NOT NULL DEFAULT '{}',    -- 每次请求额外带上的参数
  created_at TEXT NOT NULL
);

-- 每类任务用哪个模型、怎么调。规划 2.7 节
CREATE TABLE IF NOT EXISTS task_routing (
  task TEXT PRIMARY KEY,                    -- extract、copy、embed、asr
  provider_id INTEGER REFERENCES model_providers(id) ON DELETE SET NULL,
  model_name TEXT NOT NULL DEFAULT '',
  temperature REAL NOT NULL DEFAULT 0.1,
  max_tokens INTEGER NOT NULL DEFAULT 4096,
  timeout_sec INTEGER NOT NULL DEFAULT 180,
  retries INTEGER NOT NULL DEFAULT 4,
  engine TEXT NOT NULL DEFAULT ''         -- 语音转写：'' 或 api 走接口，local 在本机跑
);

CREATE TABLE IF NOT EXISTS usage_logs (
  id INTEGER PRIMARY KEY,
  task TEXT NOT NULL,
  provider_id INTEGER,
  model_name TEXT NOT NULL,
  prompt_tokens INTEGER NOT NULL DEFAULT 0,
  completion_tokens INTEGER NOT NULL DEFAULT 0,
  latency_ms INTEGER NOT NULL DEFAULT 0,
  ok INTEGER NOT NULL DEFAULT 1,
  est_cost REAL NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS usage_logs_time ON usage_logs(created_at);

-- 车源。规划 5.1 节
CREATE TABLE IF NOT EXISTS vehicles (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,                    -- 一句话标题，如「2019款 凯美瑞 2.0 白」
  brand TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  year INTEGER,                           -- 年款
  mileage INTEGER,                        -- 公里
  price REAL,                             -- 万元
  body_type TEXT NOT NULL DEFAULT '',     -- 轿车、SUV、MPV、面包车、皮卡、跑车……
  transmission TEXT NOT NULL DEFAULT '',  -- 自动、手动
  displacement REAL,                      -- 排量，升
  color TEXT NOT NULL DEFAULT '',
  license_city TEXT NOT NULL DEFAULT '',  -- 上牌地
  highlights TEXT NOT NULL DEFAULT '',    -- 卖点，顿号分隔
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'active',  -- active 在售、sold 已售
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS vehicles_status ON vehicles(status);

-- 向量。一个客户一个、一台车一个。规划 5.1 节
CREATE TABLE IF NOT EXISTS embeddings (
  owner_type TEXT NOT NULL,               -- customer、vehicle
  owner_id INTEGER NOT NULL,
  model_name TEXT NOT NULL,
  dim INTEGER NOT NULL,
  vector BLOB NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (owner_type, owner_id)
);

-- 话术。一次生成三版，同一批的 batch 一样。规划 2.5 节
CREATE TABLE IF NOT EXISTS scripts (
  id INTEGER PRIMARY KEY,
  batch TEXT NOT NULL,                    -- 一次生成的几版是同一批
  customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  vehicle_id INTEGER REFERENCES vehicles(id) ON DELETE SET NULL,
  scene TEXT NOT NULL,                    -- wake、arrival、bargain、holiday、price_drop、compare
  tone TEXT NOT NULL,                     -- buddy、pro、brief
  angle TEXT NOT NULL,                    -- price、emotion、scarcity
  content TEXT NOT NULL,                  -- 现在的文字，改过就是改过的
  original TEXT,                          -- 模型最初写的，改过以后留着对照
  warnings TEXT NOT NULL DEFAULT '[]',    -- 程序检查出来的毛病，JSON 数组
  model TEXT,
  favorite INTEGER NOT NULL DEFAULT 0,    -- 收藏
  outcome TEXT NOT NULL DEFAULT '',       -- '' 没发、sent 已发、replied 已回、visited 已到店
  sent_at TEXT,                           -- 第一次标「已发」及以后的时刻，月度统计按它归月
  idle_at_send INTEGER,                   -- 那时候这个客户多少天没聊，用来算「唤醒了几个沉睡的」
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS scripts_customer ON scripts(customer_id);
CREATE INDEX IF NOT EXISTS scripts_batch ON scripts(batch);

-- 导入表格时「哪一列对哪一项」的记法。下次碰到表头一样的表自动对上
CREATE TABLE IF NOT EXISTS import_templates (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  source_type TEXT NOT NULL,              -- vehicle
  file_pattern TEXT NOT NULL,             -- 表头拼起来的样子，用来认「同一张表」
  field_mapping_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
"#;

pub struct Db {
    pub con: Connection,
}

/// 一个联系人导入时要记下的名字
pub struct CustomerRow {
    pub name: String,
    pub nickname: String,
    pub remark: String,
    pub is_group: bool,
}

/// 要写进库里的一条消息
#[derive(Debug)]
pub struct NewMessage {
    pub local_id: Option<i64>,
    pub sender: String,
    pub sender_name: String,
    pub sent_at: String,
    pub msg_type: String,
    /// 引擎给的原文。语音是「[语音 3.2秒]」这样的标记
    pub content: String,
    pub content_hash: String,
    pub media_type: String,
    /// 语音：时长和已有的转写文字
    pub voice: Option<(f64, String)>,
    /// 媒体文件的内容：(类别, 格式, 字节)
    pub media: Option<(&'static str, &'static str, Vec<u8>)>,
}

#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct ImportStats {
    pub added: usize,
    pub duplicates: usize,
    pub voice_files: usize,
}

/// 这个联系人之前导入过的话，带着它的续传点
#[derive(Debug, Clone)]
pub struct FoundCustomer {
    pub resume_token: Option<String>,
}

/// 给界面判断「导入状态」用的
#[derive(Debug, Serialize)]
pub struct ImportedCustomer {
    pub contact_id: String,
    pub imported_at: String,
    /// 库里这个客户有几条消息
    pub msg_count: usize,
    /// 导入那一刻微信里一共有几条
    pub wx_msg_count: usize,
    pub wx_last_msg_ts: Option<String>,
    pub last_imported_msg_ts: Option<String>,
}

/// 库里一共有多少客户、多少消息。目前只有测试在用
#[cfg(test)]
#[derive(Debug, Serialize)]
pub struct DbCounts {
    pub customers: i64,
    pub messages: i64,
}

/// 给界面看的一条聊天消息。导入前的预览和客户详情都用它
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ChatLine {
    /// 库里这条消息的 id。预览用的是引擎那边的 local_id
    pub local_id: i64,
    pub sent_at: String,
    /// me 或 them
    pub sender: String,
    pub sender_name: String,
    /// text、image、voice、file……
    pub msg_type: String,
    pub content: String,
    pub media_type: String,
    /// 语音：时长和已有的转写文字
    pub voice: Option<VoiceInfo>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VoiceInfo {
    pub duration_sec: f64,
    pub transcript: String,
}

/// 机器码 → 库的密钥。每台装 Windows 的电脑有一个不变的 MachineGuid。
#[cfg(windows)]
fn machine_key() -> Result<[u8; 32], String> {
    use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Cryptography")
        .map_err(|e| format!("读不到注册表里的机器码：{e}"))?;
    let guid: String = key.get_value("MachineGuid").map_err(|e| format!("读不到机器码：{e}"))?;
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"cheke-zhilian/database-key/v1\0");
    h.update(guid.trim().as_bytes());
    Ok(h.finalize().into())
}

#[cfg(not(windows))]
fn machine_key() -> Result<[u8; 32], String> {
    Err("这个程序只在 Windows 上用机器码加密".into())
}

/// 把表结构升到最新版。整段在一个事务里，中途出错就原样回滚。
///
/// 第 1 版只有导入那几张表。第 2 版加了标签、模型配置、任务路由、用量，
/// 客户表多了三列。第 3 版加了车源、向量、导入模板，都是新表，没有改老表。
/// 第 4 版加了话术表，并把「话术生成」那一路由的默认值换成适合写话术的（原来是和抽取一样的一套）。
/// 第 5 版给话术表加了「标已发的时刻」「当时多少天没聊」两列，工作台的月度统计用。
/// 第 6 版给路由表加了「走接口还是本机」（语音转写用），给客户表加了「上次分析用了多久」（估时间用）。
/// 以后再改表结构，在这里接着往后写。
fn migrate(con: &Connection, from: i64) -> rusqlite::Result<()> {
    con.execute_batch("BEGIN;")?;
    let done = con.execute_batch(SCHEMA).and_then(|_| {
        // 老库的 customers 表是建过的，CREATE IF NOT EXISTS 不会给它补列，要单独加
        for (column, decl) in [
            ("profile_extracted_at", "TEXT"),
            ("profile_model", "TEXT"),
            ("profile_note", "TEXT"),
            // 第 6 版：上一次分析这个客户用了多少毫秒，估时间用
            ("profile_ms", "INTEGER"),
        ] {
            if !has_column(con, "customers", column)? {
                con.execute_batch(&format!("ALTER TABLE customers ADD COLUMN {column} {decl};"))?;
            }
        }
        // 第 5 版：话术表的两列。建过表的库 CREATE IF NOT EXISTS 不会补，要单独加
        for (column, decl) in [("sent_at", "TEXT"), ("idle_at_send", "INTEGER")] {
            if !has_column(con, "scripts", column)? {
                con.execute_batch(&format!("ALTER TABLE scripts ADD COLUMN {column} {decl};"))?;
            }
        }
        // 第 6 版：路由表的「走接口还是本机」
        if !has_column(con, "task_routing", "engine")? {
            con.execute_batch("ALTER TABLE task_routing ADD COLUMN engine TEXT NOT NULL DEFAULT '';")?;
        }
        // 第 4 版以前「话术生成」那一路由的默认值和抽取一样，写话术太死板。
        // 只动还是老默认值的那一行，自己改过的不碰
        if from > 0 && from < 4 {
            con.execute_batch(
                "UPDATE task_routing SET temperature = 0.8, max_tokens = 1024, timeout_sec = 150, retries = 3
                  WHERE task = 'copy' AND temperature = 0.1 AND max_tokens = 4096 AND timeout_sec = 180 AND retries = 5;",
            )?;
        }
        con.pragma_update(None, "user_version", SCHEMA_VERSION)
    });
    match done {
        Ok(()) => con.execute_batch("COMMIT;")?,
        Err(e) => {
            let _ = con.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }
    Ok(())
}

fn has_column(con: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut stmt = con.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(1)? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Db {
    /// 给应用用：密钥来自本机的机器码。
    pub fn open_local(path: &Path) -> Result<Db, String> {
        let key = machine_key()?;
        Self::open(path, &key)
    }

    /// 给测试用：密钥直接给。
    pub fn open(path: &Path, key: &[u8; 32]) -> Result<Db, String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("建不了数据库所在的目录：{e}"))?;
        }
        let con = Connection::open(path).map_err(|e| format!("打不开数据库：{e}"))?;
        con.busy_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
        // SQLCipher 的原始密钥写法。必须是执行的第一条语句
        let key_hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        con.execute_batch(&format!("PRAGMA key = \"x'{key_hex}'\";"))
            .map_err(|e| format!("设不上数据库密钥：{e}"))?;
        // 密钥不对时，到这里才会暴露出来
        con.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|_| {
                "数据库打不开。它是由另一台电脑（或另一次系统安装）加密的，这个密钥解不开。".to_string()
            })?;
        con.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;")
            .map_err(|e| e.to_string())?;
        let version: i64 = con
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version < SCHEMA_VERSION {
            migrate(&con, version)
                .map_err(|e| format!("升级数据库（第 {version} 版到第 {SCHEMA_VERSION} 版）失败：{e}"))?;
        }
        Ok(Db { con })
    }

    pub fn find_customer(&self, wx_contact_id: &str) -> rusqlite::Result<Option<FoundCustomer>> {
        self.con
            .query_row(
                "SELECT wx_resume_token FROM customers WHERE wx_contact_id = ?1",
                [wx_contact_id],
                |r| Ok(FoundCustomer { resume_token: r.get(0)? }),
            )
            .optional()
    }

    pub fn start_import_job(
        &self,
        scan_id: Option<&str>,
        ids: &[String],
        now: &str,
    ) -> rusqlite::Result<i64> {
        self.con.execute(
            "INSERT INTO import_jobs (source_type, scan_id, contact_ids_json, status, created_at)
             VALUES ('wechat', ?1, ?2, 'running', ?3)",
            params![scan_id, serde_json::to_string(ids).unwrap_or_else(|_| "[]".into()), now],
        )?;
        Ok(self.con.last_insert_rowid())
    }

    pub fn finish_import_job(
        &self,
        job_id: i64,
        status: &str,
        result: &str,
        now: &str,
    ) -> rusqlite::Result<()> {
        self.con.execute(
            "UPDATE import_jobs SET status = ?2, result_json = ?3, finished_at = ?4 WHERE id = ?1",
            params![job_id, status, result, now],
        )?;
        Ok(())
    }

    /// 把一个联系人的消息写进库，一次事务。
    ///
    /// `resume_token` 是引擎这次导出给的续传点；这次一条都没导出来时传 None，保留原来的。
    pub fn import_contact(
        &mut self,
        wx_contact_id: &str,
        who: &CustomerRow,
        msgs: Vec<NewMessage>,
        resume_token: Option<&str>,
        now: &str,
    ) -> rusqlite::Result<(i64, ImportStats)> {
        let tx = self.con.transaction()?;
        let found = tx
            .query_row(
                "SELECT id, wx_msg_count, wx_resume_token FROM customers WHERE wx_contact_id = ?1",
                [wx_contact_id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)),
            )
            .optional()?;
        // 之前导入过（有续传点）的话，引擎这次只导了新增的部分
        let (customer_id, old_count, incremental) = match found {
            Some((id, count, token)) => {
                // 新名字是空的就留着旧的
                tx.execute(
                    "UPDATE customers SET
                        name = CASE WHEN ?2 <> '' THEN ?2 ELSE name END,
                        nickname = CASE WHEN ?3 <> '' THEN ?3 ELSE nickname END,
                        remark = CASE WHEN ?4 <> '' THEN ?4 ELSE remark END,
                        updated_at = ?5
                     WHERE id = ?1",
                    params![id, who.name, who.nickname, who.remark, now],
                )?;
                (id, count.max(0) as usize, token.is_some())
            }
            None => {
                tx.execute(
                    "INSERT INTO customers (wx_contact_id, name, nickname, remark, is_group, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    params![wx_contact_id, who.name, who.nickname, who.remark, who.is_group as i64, now],
                )?;
                (tx.last_insert_rowid(), 0, false)
            }
        };

        let mut stats = ImportStats::default();
        let mut newest: Option<String> = None;
        {
            // RETURNING：插进去了就带回这条消息的 id；撞上去重键被忽略时一行都不返回
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO messages
                   (customer_id, wx_local_id, sender, sender_name, sent_at, msg_type, content,
                    content_hash, media_type, is_voice_transcript, voice_duration_sec)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 RETURNING id",
            )?;
            let mut insert_media =
                tx.prepare_cached("INSERT INTO message_media (message_id, kind, format, data) VALUES (?1, ?2, ?3, ?4)")?;
            for m in msgs {
                // 已经有转写文字的语音，正文存转写结果；标记留给去重用
                let (content, is_transcript, duration) = match &m.voice {
                    Some((dur, text)) if !text.is_empty() => (text.clone(), 1, Some(*dur)),
                    Some((dur, _)) => (m.content.clone(), 0, Some(*dur)),
                    None => (m.content.clone(), 0, None),
                };
                let inserted = insert
                    .query_row(
                        params![
                            customer_id, m.local_id, m.sender, m.sender_name, m.sent_at, m.msg_type,
                            content, m.content_hash, m.media_type, is_transcript, duration,
                        ],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?;
                let Some(message_id) = inserted else {
                    stats.duplicates += 1;
                    continue;
                };
                stats.added += 1;
                if newest.as_deref() < Some(m.sent_at.as_str()) {
                    newest = Some(m.sent_at.clone());
                }
                if let Some((kind, format, data)) = m.media {
                    insert_media.execute(params![message_id, kind, format, data])?;
                    stats.voice_files += 1;
                }
            }
        }

        let total = if incremental { old_count + stats.added } else { stats.added + stats.duplicates };
        tx.execute(
            "UPDATE customers SET
                wx_msg_count = ?2,
                wx_last_msg_ts = CASE WHEN ?3 IS NULL THEN wx_last_msg_ts ELSE ?3 END,
                wx_resume_token = COALESCE(?4, wx_resume_token),
                last_imported_at = ?5,
                last_imported_msg_ts = COALESCE(?3, last_imported_msg_ts),
                updated_at = ?5
             WHERE id = ?1",
            params![customer_id, total as i64, newest, resume_token, now],
        )?;
        tx.commit()?;
        Ok((customer_id, stats))
    }

    pub fn imported(&self) -> rusqlite::Result<Vec<ImportedCustomer>> {
        let mut stmt = self.con.prepare(
            "SELECT c.wx_contact_id, c.last_imported_at, c.wx_msg_count, c.wx_last_msg_ts,
                    c.last_imported_msg_ts,
                    (SELECT COUNT(*) FROM messages m WHERE m.customer_id = c.id) AS n
             FROM customers c
             WHERE c.last_imported_at IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ImportedCustomer {
                contact_id: r.get(0)?,
                imported_at: r.get(1)?,
                wx_msg_count: r.get::<_, i64>(2)?.max(0) as usize,
                wx_last_msg_ts: r.get(3)?,
                last_imported_msg_ts: r.get(4)?,
                msg_count: r.get::<_, i64>(5)?.max(0) as usize,
            })
        })?;
        rows.collect()
    }

    #[cfg(test)]
    pub fn counts(&self) -> rusqlite::Result<DbCounts> {
        let customers = self.con.query_row("SELECT COUNT(*) FROM customers", [], |r| r.get(0))?;
        let messages = self.con.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
        Ok(DbCounts { customers, messages })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的固定密钥，和机器码无关
    const KEY: [u8; 32] = [7; 32];

    fn temp_db(name: &str) -> (Db, std::path::PathBuf) {
        let path = crate::testutil::temp(format!("cheke_db_test_{}_{}.db", name, std::process::id()));
        let _ = fs::remove_file(&path);
        (Db::open(&path, &KEY).expect("应该能打开"), path)
    }

    /// 入库流程算哈希时带上了客户 ID，这里的测试数据也要一样
    fn msg(contact: &str, id: i64, sent_at: &str, sender: &str, content: &str) -> NewMessage {
        NewMessage {
            local_id: Some(id),
            sender: sender.into(),
            sender_name: String::new(),
            sent_at: sent_at.into(),
            msg_type: "text".into(),
            content: content.into(),
            content_hash: format!("{contact}|{sent_at}|{sender}|{content}"),
            media_type: "none".into(),
            voice: None,
            media: None,
        }
    }

    fn who(name: &str) -> CustomerRow {
        CustomerRow { name: name.into(), nickname: name.into(), remark: String::new(), is_group: false }
    }

    #[test]
    fn file_on_disk_is_encrypted() {
        let (mut db, path) = temp_db("encrypted");
        db.import_contact("wxid_a", &who("测试客户"), vec![msg("wxid_a", 1, "2026-01-01T10:00:00+08:00", "them", "一句只有库里才有的话")], Some("rowid:1"), "2026-01-02T00:00:00+08:00").unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.starts_with(b"SQLite format 3\0"), "文件头不该是明文的 SQLite");
        assert!(!bytes.windows(18).any(|w| w == "一句只有库里才有的话".as_bytes()), "文件里不该出现明文");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn wrong_key_cannot_open() {
        let (_db, path) = temp_db("wrongkey");
        drop(_db);
        assert!(Db::open(&path, &[9; 32]).is_err(), "换一把密钥不该打得开");
        assert!(Db::open(&path, &KEY).is_ok(), "用原来的密钥应该打得开");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn reimport_dedups_and_incremental_counts() {
        let (mut db, path) = temp_db("dedup");
        let now = "2026-01-02T00:00:00+08:00";
        let first = vec![
            msg("wxid_a", 1, "2026-01-01T10:00:00+08:00", "them", "你好"),
            msg("wxid_a", 2, "2026-01-01T10:00:05+08:00", "me", "你好"),
        ];
        let (_, s) = db.import_contact("wxid_a", &who("李哥"), first, Some("rowid:2"), now).unwrap();
        assert_eq!((s.added, s.duplicates), (2, 0));

        // 同样的消息再来一遍：全部算重复
        let again = vec![
            msg("wxid_a", 1, "2026-01-01T10:00:00+08:00", "them", "你好"),
            msg("wxid_a", 2, "2026-01-01T10:00:05+08:00", "me", "你好"),
        ];
        let (_, s) = db.import_contact("wxid_a", &who("李哥"), again, Some("rowid:2"), now).unwrap();
        assert_eq!((s.added, s.duplicates), (0, 2), "重复导入不该多出消息");

        // 只导新增的一条
        let more = vec![msg("wxid_a", 3, "2026-01-03T09:00:00+08:00", "them", "落地多少")];
        let (_, s) = db.import_contact("wxid_a", &who("李哥"), more, Some("rowid:3"), now).unwrap();
        assert_eq!((s.added, s.duplicates), (1, 0));

        let rows = db.imported().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].msg_count, 3, "库里应该有 3 条");
        assert_eq!(rows[0].wx_msg_count, 3, "增量之后总数应该是 2 + 1");
        assert_eq!(rows[0].wx_last_msg_ts.as_deref(), Some("2026-01-03T09:00:00+08:00"));
        let found = db.find_customer("wxid_a").unwrap().expect("应该找得到");
        assert_eq!(found.resume_token.as_deref(), Some("rowid:3"), "续传点应该是新的");
        let counts = db.counts().unwrap();
        assert_eq!((counts.customers, counts.messages), (1, 3));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn same_words_from_different_people_both_count() {
        // 规划里的去重是「时间戳 + 发送方 + 内容」。两个客户在同一秒说了同一句话，
        // 不该被当成重复，所以哈希里要带上客户。
        let (mut db, path) = temp_db("twocustomers");
        let now = "2026-01-02T00:00:00+08:00";
        db.import_contact("wxid_a", &who("甲"), vec![msg("wxid_a", 1, "2026-01-01T10:00:00+08:00", "them", "好的")], Some("rowid:1"), now).unwrap();
        db.import_contact("wxid_b", &who("乙"), vec![msg("wxid_b", 1, "2026-01-01T10:00:00+08:00", "them", "好的")], Some("rowid:1"), now).unwrap();
        let counts = db.counts().unwrap();
        assert_eq!((counts.customers, counts.messages), (2, 2));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn voice_is_stored_with_transcript_and_audio() {
        let (mut db, path) = temp_db("voice");
        let now = "2026-01-02T00:00:00+08:00";
        let m = NewMessage {
            local_id: Some(4), sender: "them".into(), sender_name: String::new(),
            sent_at: "2026-01-01T10:00:00+08:00".into(), msg_type: "voice".into(),
            content: "[语音 3.2秒]".into(), content_hash: "h".into(), media_type: "voice".into(),
            voice: Some((3.2, "已经转过来的字".into())),
            media: Some(("voice", "silk_v3", vec![2, 35, 33])),
        };
        let (_, s) = db.import_contact("wxid_a", &who("甲"), vec![m], Some("rowid:4"), now).unwrap();
        assert_eq!(s.voice_files, 1);
        let row: (String, i64, f64, i64, Vec<u8>) = db.con.query_row(
            "SELECT m.content, m.is_voice_transcript, m.voice_duration_sec, g.kind = 'voice', g.data
             FROM messages m JOIN message_media g ON g.message_id = m.id",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap();
        assert_eq!(row.0, "已经转过来的字", "有转写文字时正文存转写结果");
        assert_eq!(row.1, 1);
        assert_eq!(row.2, 3.2);
        assert_eq!(row.4, vec![2, 35, 33], "音频本体应该在库里");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn empty_increment_keeps_old_resume_point() {
        let (mut db, path) = temp_db("emptyinc");
        let now = "2026-01-02T00:00:00+08:00";
        db.import_contact("wxid_a", &who("甲"), vec![msg("wxid_a", 1, "2026-01-01T10:00:00+08:00", "them", "你好")], Some("rowid:1"), now).unwrap();
        let (_, s) = db.import_contact("wxid_a", &who("甲"), vec![], None, now).unwrap();
        assert_eq!((s.added, s.duplicates), (0, 0));
        let found = db.find_customer("wxid_a").unwrap().unwrap();
        assert_eq!(found.resume_token.as_deref(), Some("rowid:1"), "没有新消息时续传点不该变");
        assert_eq!(db.imported().unwrap()[0].wx_msg_count, 1, "总数也不该变");
        let _ = fs::remove_file(&path);
    }

    /// 第 1 版的表结构，原样抄一份，用来测升级
    const SCHEMA_V1: &str = r#"
CREATE TABLE customers (
  id INTEGER PRIMARY KEY, wx_contact_id TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
  nickname TEXT NOT NULL DEFAULT '', remark TEXT NOT NULL DEFAULT '', is_group INTEGER NOT NULL DEFAULT 0,
  wx_msg_count INTEGER NOT NULL DEFAULT 0, wx_last_msg_ts TEXT, wx_resume_token TEXT,
  phone_hash TEXT, gender TEXT, age_band TEXT, city TEXT, occupation TEXT,
  intent_level TEXT, budget_min INTEGER, budget_max INTEGER,
  body_pref TEXT, brand_pref TEXT, usage TEXT, want_tradein INTEGER, want_finance INTEGER,
  contact_days INTEGER, profile_summary TEXT, last_imported_at TEXT, last_imported_msg_ts TEXT,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE messages (
  id INTEGER PRIMARY KEY,
  customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  wx_local_id INTEGER, sender TEXT NOT NULL, sender_name TEXT NOT NULL DEFAULT '',
  sent_at TEXT NOT NULL, msg_type TEXT NOT NULL, content TEXT NOT NULL,
  content_hash TEXT NOT NULL UNIQUE, media_type TEXT NOT NULL DEFAULT 'none',
  is_voice_transcript INTEGER NOT NULL DEFAULT 0, asr_confidence REAL, voice_duration_sec REAL);
CREATE INDEX messages_customer ON messages(customer_id, sent_at);
CREATE TABLE message_media (
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, format TEXT NOT NULL, data BLOB NOT NULL);
CREATE TABLE import_jobs (
  id INTEGER PRIMARY KEY, source_type TEXT NOT NULL, scan_id TEXT, contact_ids_json TEXT NOT NULL,
  status TEXT NOT NULL, result_json TEXT, created_at TEXT NOT NULL, finished_at TEXT);
PRAGMA user_version = 1;
"#;

    #[test]
    fn a_version_1_database_is_upgraded_and_keeps_its_data() {
        let path = crate::testutil::temp(format!("cheke_db_test_upgrade_{}.db", std::process::id()));
        let _ = fs::remove_file(&path);
        {
            // 先照第 1 版的结构建一个库，里面放一个客户、一条消息
            let con = Connection::open(&path).unwrap();
            let hex: String = KEY.iter().map(|b| format!("{b:02x}")).collect();
            con.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";")).unwrap();
            con.execute_batch(SCHEMA_V1).unwrap();
            con.execute_batch(
                "INSERT INTO customers (wx_contact_id, name, created_at, updated_at, last_imported_at)
                 VALUES ('wxid_old', '老客户', 't', 't', 't');
                 INSERT INTO messages (customer_id, sender, sent_at, msg_type, content, content_hash)
                 VALUES (1, 'them', '2026-01-01T10:00:00+08:00', 'text', '以前导进来的话', 'h1');",
            )
            .unwrap();
        }

        let db = Db::open(&path, &KEY).expect("老库应该升级之后能打开");
        let version: i64 = db.con.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let newer: i64 = db
            .con
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('vehicles', 'embeddings', 'import_templates', 'scripts')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(newer, 4, "第 3、4 版新增的表也要建出来");
        let row: (String, Option<String>, Option<String>, Option<String>) = db
            .con
            .query_row(
                "SELECT name, profile_extracted_at, profile_model, profile_note FROM customers WHERE wx_contact_id = 'wxid_old'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, ("老客户".into(), None, None, None), "老数据要还在，新列要是空的");
        let kept: i64 = db.con.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, 1, "消息不能丢");
        let tables: i64 = db
            .con
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
                   AND name IN ('tags', 'tag_edits', 'model_providers', 'task_routing', 'usage_logs')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 5, "第 2 版新增的表都要建出来");
        drop(db);
        assert!(Db::open(&path, &KEY).is_ok(), "升过级的库再打开不该出事");
        let _ = fs::remove_file(&path);
    }
}
