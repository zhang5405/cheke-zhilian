//! 模型配置、任务路由、用量记录。规划 2.7 节和 5.1 节。
//!
//! 这里只管存取。真正去调模型在 `ai.rs`。

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{db::Db, secret};

/// 模型没配好时，报错的开头。`start_extract` 靠它认出这种错，给界面一个专门的错误码
pub const NOT_CONFIGURED: &str = "【模型没配好】";

/// 四类任务，以及每一类新配上时的默认调法：温度、最大输出、超时（秒）、重试次数。
/// 标签抽取要老实，温度低；话术要活泼，温度高、输出短；向量、转写没有温度可言
pub const TASKS: [(&str, &str, f64, i64, i64, i64); 4] = [
    ("extract", "画像标签抽取", 0.1, 4096, 180, 5),
    ("copy", "话术生成", 0.8, 1024, 150, 3),
    ("embed", "向量检索", 0.0, 256, 60, 3),
    ("asr", "语音转写", 0.0, 1024, 120, 3),
];

/// 一套模型配置在界面上的样子。key 只给后 4 位
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: i64,
    pub name: String,
    /// 都是 OpenAI 兼容协议，现在只有 `openai` 一种
    pub kind: String,
    pub base_url: String,
    /// 后 4 位。没设 key 是 None
    pub key_last4: Option<String>,
    /// 每百万 token 的价格（元），没填是 None
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
    /// 每次请求额外带上的参数，JSON
    pub extra_json: String,
}

/// 前端保存时传来的内容。`id` 是 None 表示新建；`api_key` 是 None 表示 key 不改
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInput {
    pub id: Option<i64>,
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
    pub extra_json: Option<String>,
}

/// 一类任务的调法
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routing {
    pub task: String,
    pub provider_id: Option<i64>,
    pub model_name: String,
    pub temperature: f64,
    pub max_tokens: i64,
    pub timeout_sec: i64,
    pub retries: i64,
    /// 语音转写走哪条路：空或 api 走接口，local 在本机跑模型。别的任务不用
    #[serde(default)]
    pub engine: String,
}

/// 调用模型时要知道的一切，由路由和模型配置拼出来
pub struct Endpoint {
    pub provider_name: String,
    pub provider_id: Option<i64>,
    pub base_url: String,
    pub api_key: Option<String>,
    pub extra_json: serde_json::Map<String, serde_json::Value>,
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
    pub routing: Routing,
}

/// 一次调用的用量，用来记账
pub struct UsageRecord {
    pub task: String,
    pub provider_id: Option<i64>,
    pub model_name: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub latency_ms: i64,
    pub ok: bool,
}

/// 一套配置下能用的模型
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelList {
    pub models: Vec<String>,
    pub latency_ms: i64,
}

/// 用量汇总里的一行
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRow {
    pub task: String,
    pub model_name: String,
    pub calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub est_cost: f64,
}

impl Db {
    pub fn providers(&self) -> rusqlite::Result<Vec<Provider>> {
        let mut stmt = self.con.prepare(
            "SELECT id, name, kind, base_url, key_last4, price_in, price_out, extra_json
               FROM model_providers ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Provider {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                base_url: r.get(3)?,
                key_last4: r.get(4)?,
                price_in: r.get(5)?,
                price_out: r.get(6)?,
                extra_json: r.get(7)?,
            })
        })?;
        rows.collect()
    }

    /// 新建或改一套配置，返回它的 id。key 用 DPAPI 加密后存，界面上只留后 4 位
    pub fn save_provider(&mut self, input: &ProviderInput, now: &str) -> Result<i64, String> {
        let name = input.name.trim();
        let base_url = input.base_url.trim().trim_end_matches('/');
        if name.is_empty() {
            return Err("模型配置要有个名字".into());
        }
        if base_url.is_empty() {
            return Err("模型配置要填接口地址".into());
        }
        let extra_json = input.extra_json.clone().unwrap_or_else(|| "{}".into());
        if serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&extra_json).is_err() {
            return Err("额外参数不是合格的 JSON 对象".into());
        }
        // 没传 key，或者传了个空的：表示不改原来的 key
        let key = input.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty());
        let (key_ref, key_last4): (Option<Vec<u8>>, Option<String>) = match key {
            Some(key) => {
                let cipher = secret::protect(key.as_bytes())?;
                let last4: String = key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                (Some(cipher), Some(last4))
            }
            None => (None, None),
        };

        if input.id.is_none() && key_ref.is_none() {
            return Err("新建的模型配置要填 API key".into());
        }
        let unique_name = |e: rusqlite::Error| match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::ConstraintViolation) => format!("已经有一套配置叫「{name}」了"),
            _ => format!("保存模型配置失败：{e}"),
        };

        let Some(id) = input.id else {
            self.con
                .execute(
                    "INSERT INTO model_providers
                       (name, kind, base_url, key_ref, key_last4, price_in, price_out, extra_json, created_at)
                     VALUES (?1, 'openai', ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![name, base_url, key_ref, key_last4, input.price_in, input.price_out, extra_json, now],
                )
                .map_err(unique_name)?;
            return Ok(self.con.last_insert_rowid());
        };

        let changed = if key_ref.is_some() {
            self.con
                .execute(
                    "UPDATE model_providers
                        SET name = ?2, base_url = ?3, key_ref = ?4, key_last4 = ?5,
                            price_in = ?6, price_out = ?7, extra_json = ?8
                      WHERE id = ?1",
                    params![id, name, base_url, key_ref, key_last4, input.price_in, input.price_out, extra_json],
                )
                .map_err(unique_name)?
        } else {
            self.con
                .execute(
                    "UPDATE model_providers
                        SET name = ?2, base_url = ?3, price_in = ?4, price_out = ?5, extra_json = ?6
                      WHERE id = ?1",
                    params![id, name, base_url, input.price_in, input.price_out, extra_json],
                )
                .map_err(unique_name)?
        };
        if changed == 0 {
            return Err("这套模型配置已经不在了，刷新一下再看".into());
        }
        Ok(id)
    }

    pub fn delete_provider(&mut self, id: i64) -> rusqlite::Result<()> {
        self.con.execute("DELETE FROM model_providers WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 取出某套配置的 key（解密之后）。给「还没保存就要测试」的场合用
    pub fn provider_api_key(&self, id: i64) -> Result<Option<String>, String> {
        let cipher: Option<Option<Vec<u8>>> = self
            .con
            .query_row("SELECT key_ref FROM model_providers WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(cipher) = cipher.flatten() else {
            return Ok(None);
        };
        let plain = secret::unprotect(&cipher)?;
        String::from_utf8(plain).map(Some).map_err(|_| "API key 不是合格的文字".to_string())
    }

    /// 拼出调模型要的一切。没配、配不全都报成能直接给用户看的话
    pub fn endpoint_for(&self, task: &str) -> Result<Endpoint, String> {
        self.ensure_routing().map_err(|e| e.to_string())?;
        let routing = self
            .routing()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.task == task)
            .ok_or_else(|| format!("没有「{task}」这类任务"))?;
        let Some(provider_id) = routing.provider_id else {
            return Err(format!("{NOT_CONFIGURED}还没有设置用哪个模型。请到「设置」里配一下。"));
        };
        let (name, base_url, key_ref, price_in, price_out, extra_json): (
            String,
            String,
            Option<Vec<u8>>,
            Option<f64>,
            Option<f64>,
            String,
        ) = self
            .con
            .query_row(
                "SELECT name, base_url, key_ref, price_in, price_out, extra_json
                   FROM model_providers WHERE id = ?1",
                [provider_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{NOT_CONFIGURED}设置里选的那套模型配置已经不在了。请到「设置」里重新选。"))?;
        let api_key = match key_ref {
            Some(cipher) => {
                let plain = secret::unprotect(&cipher)?;
                Some(String::from_utf8(plain).map_err(|_| "API key 不是合格的文字".to_string())?)
            }
            None => None,
        };
        let extra_json: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&extra_json).unwrap_or_default();
        if routing.model_name.trim().is_empty() {
            return Err(format!("{NOT_CONFIGURED}还没有填模型名。请到「设置」里填一下。"));
        }
        Ok(Endpoint {
            provider_name: name,
            provider_id: Some(provider_id),
            base_url,
            api_key,
            extra_json,
            price_in,
            price_out,
            routing,
        })
    }

    /// 四类任务各有一行路由，缺的按默认值补上
    pub fn ensure_routing(&self) -> rusqlite::Result<()> {
        for (task, _, temperature, max_tokens, timeout_sec, retries) in TASKS {
            self.con.execute(
                "INSERT OR IGNORE INTO task_routing (task, temperature, max_tokens, timeout_sec, retries)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![task, temperature, max_tokens, timeout_sec, retries],
            )?;
        }
        Ok(())
    }

    pub fn routing(&self) -> rusqlite::Result<Vec<Routing>> {
        self.ensure_routing()?;
        let mut stmt = self.con.prepare(
            "SELECT task, provider_id, model_name, temperature, max_tokens, timeout_sec, retries, engine
               FROM task_routing ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Routing {
                task: r.get(0)?,
                provider_id: r.get(1)?,
                model_name: r.get(2)?,
                temperature: r.get(3)?,
                max_tokens: r.get(4)?,
                timeout_sec: r.get(5)?,
                retries: r.get(6)?,
                engine: r.get(7)?,
            })
        })?;
        let mut all: Vec<Routing> = rows.collect::<rusqlite::Result<_>>()?;
        // rowid 在 UPDATE 之后会变，按 TASKS 的顺序摆回来
        all.sort_by_key(|r| TASKS.iter().position(|(t, ..)| *t == r.task).unwrap_or(99));
        Ok(all)
    }

    pub fn set_routing(&mut self, routing: &Routing) -> rusqlite::Result<()> {
        if !TASKS.iter().any(|(t, ..)| *t == routing.task) {
            return Ok(());
        }
        // 四行路由是用到时才补的。一上来就保存的话，得先把行补出来再改
        self.ensure_routing()?;
        // 「走接口还是本机」只有语音转写有；别的任务存了也当空的
        let engine = match (routing.task.as_str(), routing.engine.as_str()) {
            ("asr", "local") => "local",
            _ => "",
        };
        self.con.execute(
            "UPDATE task_routing
                SET provider_id = ?2, model_name = ?3, temperature = ?4, max_tokens = ?5,
                    timeout_sec = ?6, retries = ?7, engine = ?8
              WHERE task = ?1",
            params![
                routing.task,
                routing.provider_id,
                routing.model_name.trim(),
                routing.temperature.clamp(0.0, 2.0),
                routing.max_tokens.clamp(256, 131_072),
                routing.timeout_sec.clamp(5, 3600),
                routing.retries.clamp(0, 10),
                engine,
            ],
        )?;
        Ok(())
    }

    /// 语音转写是不是设成了在本机跑
    pub fn uses_local_asr(&self) -> bool {
        self.con
            .query_row("SELECT engine FROM task_routing WHERE task = 'asr'", [], |r| r.get::<_, String>(0))
            .is_ok_and(|engine| engine == "local")
    }

    pub fn log_usage(&self, usage: &UsageRecord, endpoint: &Endpoint, now: &str) -> rusqlite::Result<()> {
        // 费用按用户填的单价估。没填单价的不算钱
        let per = |tokens: i64, price: Option<f64>| tokens as f64 / 1_000_000.0 * price.unwrap_or(0.0);
        let est_cost = per(usage.prompt_tokens, endpoint.price_in) + per(usage.completion_tokens, endpoint.price_out);
        self.con.execute(
            "INSERT INTO usage_logs (task, provider_id, model_name, prompt_tokens, completion_tokens, latency_ms, ok, est_cost, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                usage.task,
                usage.provider_id,
                usage.model_name,
                usage.prompt_tokens,
                usage.completion_tokens,
                usage.latency_ms,
                usage.ok as i64,
                est_cost,
                now
            ],
        )?;
        Ok(())
    }

    pub fn usage(&self) -> rusqlite::Result<Vec<UsageRow>> {
        let mut stmt = self.con.prepare(
            "SELECT task, model_name, COUNT(*), SUM(prompt_tokens), SUM(completion_tokens), SUM(est_cost)
               FROM usage_logs GROUP BY task, model_name ORDER BY COUNT(*) DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UsageRow {
                task: r.get(0)?,
                model_name: r.get(1)?,
                calls: r.get(2)?,
                prompt_tokens: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                completion_tokens: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                est_cost: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
            })
        })?;
        rows.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str) -> (Db, std::path::PathBuf) {
        let path = crate::testutil::temp(format!("cheke_models_test_{}_{}.db", name, std::process::id()));
        let _ = std::fs::remove_file(&path);
        (Db::open(&path, &[7; 32]).unwrap(), path)
    }

    fn input(id: Option<i64>, name: &str, key: Option<&str>) -> ProviderInput {
        ProviderInput {
            id,
            name: name.into(),
            base_url: "https://example.test/v1/".into(),
            api_key: key.map(str::to_string),
            price_in: Some(2.0),
            price_out: None,
            extra_json: None,
        }
    }

    #[test]
    fn a_provider_keeps_its_key_hidden_and_gives_it_back_decrypted() {
        let (mut db, path) = open("provider");
        let now = "2026-01-01T00:00:00+08:00";
        let id = db.save_provider(&input(None, "测试配置", Some("abcd-1234")), now).unwrap();
        assert_eq!(id, 1);

        let listed = db.providers().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].key_last4.as_deref(), Some("1234"), "界面上只给后 4 位");
        assert_eq!(listed[0].base_url, "https://example.test/v1", "结尾的斜线去掉");
        assert_eq!(listed[0].extra_json, "{}");

        // 库文件里不能出现明文的 key
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.windows(8).any(|w| w == b"abcd-1234"));

        assert_eq!(db.provider_api_key(id).unwrap().as_deref(), Some("abcd-1234"), "要用的时候能解回来");
        assert!(db.provider_api_key(999).unwrap().is_none());

        // 改名字、不传 key：key 不变
        db.save_provider(&input(Some(id), "改了名字", None), now).unwrap();
        assert_eq!(db.providers().unwrap()[0].name, "改了名字");
        assert_eq!(db.provider_api_key(id).unwrap().as_deref(), Some("abcd-1234"), "没传 key 就是key 不改");

        // 名字不能重复
        db.save_provider(&input(None, "另一套", Some("k2")), now).unwrap();
        assert!(db.save_provider(&input(Some(id), "另一套", None), now).unwrap_err().contains("已经有一套"));

        // 新建的必须有 key
        assert!(db.save_provider(&input(None, "没有 key", None), now).is_err());
        // 额外参数得是 JSON 对象
        assert!(db.save_provider(&ProviderInput { extra_json: Some("不是json".into()), ..input(None, "x", Some("k")) }, now).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn routing_picks_the_provider_and_the_endpoint_comes_out_ready_to_call() {
        let (mut db, path) = open("routing");
        let now = "2026-01-01T00:00:00+08:00";
        let err = db.endpoint_for("extract").err().expect("没配的时候应该报错");
        assert!(err.starts_with(NOT_CONFIGURED), "没配的时候要说清楚：{err}");

        let id = db.save_provider(&ProviderInput { extra_json: Some(r#"{"thinking": {"type": "disabled"}}"#.into()), ..input(None, "智谱", Some("key-xyz")) }, now).unwrap();
        let mut routing = db.routing().unwrap();
        assert_eq!(routing.len(), 4, "四类任务各一行");
        assert_eq!(routing[0].task, "extract");
        assert_eq!(routing[0].provider_id, None);

        routing[0].provider_id = Some(id);
        routing[0].model_name = " GLM-4.7-Flash ".into();
        routing[0].temperature = 5.0;
        routing[0].max_tokens = 10;
        routing[0].timeout_sec = 3;
        routing[0].retries = 99;
        db.set_routing(&routing[0]).unwrap();

        let saved = db.routing().unwrap();
        let extract = &saved[0];
        assert_eq!(extract.provider_id, Some(id));
        assert_eq!(extract.model_name, "GLM-4.7-Flash", "前后的空格去掉");
        assert_eq!((extract.temperature, extract.max_tokens, extract.timeout_sec, extract.retries), (2.0, 256, 5, 10), "离谱的值拉回合理范围");
        assert_eq!(saved[1].provider_id, None, "别的任务不受影响");

        let endpoint = db.endpoint_for("extract").unwrap();
        assert_eq!(endpoint.provider_name, "智谱");
        assert_eq!(endpoint.api_key.as_deref(), Some("key-xyz"));
        assert_eq!(endpoint.base_url, "https://example.test/v1");
        assert_eq!(endpoint.routing.model_name, "GLM-4.7-Flash");
        assert_eq!(endpoint.extra_json["thinking"]["type"], "disabled", "额外参数要带上");
        assert_eq!(endpoint.price_in, Some(2.0));
        assert!(db.endpoint_for("copy").err().expect("话术生成还没配").starts_with(NOT_CONFIGURED));

        // 删掉这套配置：路由变回没配，报错也跟着变
        db.delete_provider(id).unwrap();
        let err = db.endpoint_for("extract").err().expect("配置删了之后应该报错");
        assert!(err.starts_with(NOT_CONFIGURED));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn usage_is_counted_and_priced_only_when_prices_are_known() {
        let (mut db, path) = open("usage");
        let now = "2026-01-01T00:00:00+08:00";
        let id = db.save_provider(&input(None, "便宜的", Some("k")), now).unwrap();
        db.set_routing(&Routing { task: "extract".into(), provider_id: Some(id), model_name: "m1".into(), temperature: 0.1, max_tokens: 4096, timeout_sec: 60, retries: 2, engine: String::new() }).unwrap();
        let endpoint = db.endpoint_for("extract").unwrap();
        let record = |prompt: i64, completion: i64, ok: bool| UsageRecord {
            task: "extract".into(),
            provider_id: Some(id),
            model_name: "m1".into(),
            prompt_tokens: prompt,
            completion_tokens: completion,
            latency_ms: 1234,
            ok,
        };
        db.log_usage(&record(1_000_000, 500_000, true), &endpoint, now).unwrap();
        db.log_usage(&record(10, 20, false), &endpoint, now).unwrap();

        let usage = db.usage().unwrap();
        assert_eq!(usage.len(), 1);
        assert_eq!((usage[0].calls, usage[0].prompt_tokens, usage[0].completion_tokens), (2, 1_000_010, 500_020));
        // 输入 2 元每百万，输出没填单价：只算输入那部分
        let expected = 2.0 * 1_000_010.0 / 1_000_000.0;
        assert!((usage[0].est_cost - expected).abs() < 1e-9, "{} 对不上 {}", usage[0].est_cost, expected);
        let _ = std::fs::remove_file(&path);
    }
}

