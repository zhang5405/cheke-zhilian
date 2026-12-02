mod ai;
mod asr;
mod db;
mod engine;
mod extract;
mod import;
mod local_asr;
mod matching;
mod models;
mod scripts;
mod secret;
mod silk;
mod tags;
#[cfg(test)]
mod testutil;
mod vehicle_parse;
mod vectors;
mod vehicles;
mod workbench;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde::Serialize;
use serde_json::json;
use tauri::{Emitter, Manager};

/// 整个程序共用的状态
pub struct AppState {
    /// 加密库。入库进行中被入库流程借走，那段时间这里是 None
    db: Mutex<Option<db::Db>>,
    /// 启动时打不开数据库的原因，给界面看
    db_error: Mutex<Option<String>>,
    /// 加密库在哪。标签分析要自己另开一个连接，不能占着上面那个
    db_path: PathBuf,
}

#[derive(Serialize)]
struct EngineStatus {
    /// 找没找到导入引擎
    found: bool,
    /// 去哪找的：找到时是它的位置，没找到时是开发时预期的位置
    path: String,
    /// 有没有一次扫描或导入正在进行
    busy: bool,
}

/// 一个客户的详情：画像、标签、全部聊天记录
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CustomerDetail {
    row: tags::LibraryRow,
    tags: Vec<tags::Tag>,
    messages: Vec<db::ChatLine>,
    note: Option<String>,
    model: Option<String>,
}

fn busy_error(doing: &str) -> engine::EngineError {
    engine::EngineError {
        code: "BUSY".into(),
        message: format!("已经有一次{doing}在进行，等它结束再试。"),
    }
}

fn db_error(message: impl Into<String>) -> engine::EngineError {
    engine::EngineError { code: "DB_UNAVAILABLE".into(), message: message.into() }
}

fn internal(message: impl Into<String>) -> engine::EngineError {
    engine::EngineError { code: "INTERNAL".into(), message: message.into() }
}

fn unavailable(state: &AppState) -> String {
    state
        .db_error
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_else(|| "数据库还没准备好，或者正在导入。".into())
}

/// 借出数据库做一件事。借不到（正在导入）或者做失败了，都报成能直接给用户看的话
fn with_db<T>(
    state: &AppState,
    job: impl FnOnce(&mut db::Db) -> Result<T, String>,
) -> Result<T, engine::EngineError> {
    let mut slot = state.db.lock().map_err(|_| db_error("数据库状态读不了，请重启程序。"))?;
    let Some(db) = slot.as_mut() else {
        return Err(db_error(unavailable(state)));
    };
    job(db).map_err(db_error)
}

/// 本程序放数据的目录：加密库和引擎输出都在这里。平时是系统给应用数据目录
/// （`%LOCALAPPDATA%\com.cheke.zhilian`）。
fn data_dir(app: &tauri::AppHandle) -> tauri::Result<PathBuf> {
    // 调试构建和测试构建里设了测试用的数据目录，就一点真实数据都不碰（开关见 build.rs 的 `test_hooks_cfg`）
    #[cfg(cheke_test_hooks)]
    if let Some(dir) = std::env::var_os("CHEKE_TEST_DATA_DIR").map(PathBuf::from).filter(|p| p.exists()) {
        return Ok(dir);
    }
    app.path().app_local_data_dir()
}

/// 引擎的输出目录：`<数据目录>\engine\<用途>`
fn engine_dir(app: &tauri::AppHandle, purpose: &str) -> Result<PathBuf, engine::EngineError> {
    data_dir(app).map(|d| d.join("engine").join(purpose)).map_err(|e| engine::EngineError {
        code: "NO_CACHE_DIR".into(),
        message: format!("找不到放引擎输出的目录：{e}"),
    })
}

// ---------------------------------------------------------------- 扫描、导入、预览

#[tauri::command]
fn engine_status() -> EngineStatus {
    let (found, path) = match engine::Engine::locate() {
        Some(e) => (true, e.describe()),
        None => (false, engine::expected_path().display().to_string()),
    };
    EngineStatus { found, path, busy: engine::is_busy() }
}

/// 扫描微信记录，回来的是联系人清单。明文文件不落盘，读完就删了。
#[tauri::command]
async fn scan_wechat(app: tauri::AppHandle) -> Result<serde_json::Value, engine::EngineError> {
    if !engine::try_acquire() {
        return Err(busy_error("扫描"));
    }
    let out_dir = engine_dir(&app, "scan")?;
    // 引擎要跑几秒到几分钟，放到后台线程，别堵着界面
    let task = tauri::async_runtime::spawn_blocking(move || engine::scan(&app, &out_dir));
    let result = match task.await {
        Ok(inner) => inner,
        Err(e) => Err(internal(format!("扫描任务异常结束：{e}"))),
    };
    engine::release();
    result
}

/// 已经导入过的客户，给界面判断「导入状态」「有没有新消息」用。
#[tauri::command]
fn imported_customers(state: tauri::State<'_, AppState>) -> Result<Vec<db::ImportedCustomer>, engine::EngineError> {
    with_db(&state, |db| db.imported().map_err(|e| format!("读数据库出错：{e}")))
}

/// 导入选中的客户：引擎导出聊天记录 → 写进加密库 → 明文随手删。
///
/// 进度通过 `import-progress` 事件报给界面；全部做完才返回汇总。
#[tauri::command]
async fn import_selected(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Vec<String>,
    scan_id: Option<String>,
) -> Result<import::ImportSummary, engine::EngineError> {
    let ids: Vec<String> = {
        let mut seen = std::collections::HashSet::new();
        ids.into_iter().filter(|id| !id.is_empty() && seen.insert(id.clone())).collect()
    };
    if ids.is_empty() {
        return Err(engine::EngineError { code: "NOTHING_SELECTED".into(), message: "没有选中要导入的客户。".into() });
    }
    if extract::is_running() {
        return Err(busy_error("标签分析"));
    }
    if !engine::try_acquire() {
        return Err(busy_error("扫描或导入"));
    }
    let result = import_in_background(&app, &state, ids, scan_id).await;
    engine::release();
    if result.is_ok() {
        transcribe_new_voices(&app, &state);
    }
    result
}

async fn import_in_background(
    app: &tauri::AppHandle,
    state: &AppState,
    ids: Vec<String>,
    scan_id: Option<String>,
) -> Result<import::ImportSummary, engine::EngineError> {
    let out_dir = engine_dir(app, "import")?;
    let emitter = app.clone();
    let on_event: import::OnEvent = Arc::new(move |event| {
        let _ = emitter.emit("import-progress", event);
    });

    // 把库借给后台线程：连接不能跨线程共享，只能整个交出去，做完再还回来
    let taken = state.db.lock().map_err(|_| db_error("数据库状态读不了，请重启程序。"))?.take();
    let Some(mut db) = taken else {
        return Err(db_error(unavailable(state)));
    };
    let task = tauri::async_runtime::spawn_blocking(move || {
        // 入库流程万一崩了，也得把库还回去，不然这次运行里再也导不了
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            import::run(&mut db, &out_dir, &ids, scan_id.as_deref(), on_event)
        }));
        let outcome =
            outcome.unwrap_or_else(|_| Err(internal("入库流程异常中止。已经写进库的都还在，重新导入会接着来。")));
        (db, outcome)
    });
    let (db, outcome) = match task.await {
        Ok(pair) => pair,
        Err(e) => return Err(internal(format!("入库任务异常结束：{e}"))),
    };
    if let Ok(mut slot) = state.db.lock() {
        *slot = Some(db);
    }
    outcome
}

/// 预览一个客户最近的聊天记录，导入之前看一眼。明文文件读完就删了。
#[tauri::command]
async fn preview_contact(
    app: tauri::AppHandle,
    contact_id: String,
) -> Result<import::ChatPreview, engine::EngineError> {
    if contact_id.is_empty() {
        return Err(engine::EngineError {
            code: "NOTHING_SELECTED".into(),
            message: "没有指定要预览的客户。".into(),
        });
    }
    // 预览和扫描、导入共用引擎，同一时间只能跑一个
    if !engine::try_acquire() {
        return Err(busy_error("扫描或导入"));
    }
    let out_dir = engine_dir(&app, "preview")?;
    let task = tauri::async_runtime::spawn_blocking(move || import::preview(&out_dir, &contact_id));
    let result = match task.await {
        Ok(inner) => inner,
        Err(e) => Err(internal(format!("预览任务异常结束：{e}"))),
    };
    engine::release();
    result
}

// ---------------------------------------------------------------- 语音转写

/// 等着转写的语音。给了 `customer_id` 只看这个客户的
#[tauri::command]
fn pending_voice(
    state: tauri::State<'_, AppState>,
    customer_id: Option<i64>,
) -> Result<Vec<asr::PendingVoice>, engine::EngineError> {
    with_db(&state, |db| asr::pending(db, customer_id))
}

/// 转写语音：把微信语音解成 WAV，发给「语音转写」配的模型，文字写回消息。
/// `ids` 是消息的 id；不给就是全部等着转写的。
/// 进度通过 `asr-progress` 事件报给界面；全部做完才返回汇总
#[tauri::command]
async fn start_transcribe(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Option<Vec<i64>>,
) -> Result<asr::AsrSummary, engine::EngineError> {
    // 先看有没有活儿要干，再看模型配没配：没有语音要转的时候不该报「模型没配」
    let ids: Vec<i64> = match ids {
        Some(list) => list.into_iter().filter(|id| *id > 0).collect(),
        None => with_db(&state, |db| asr::pending(db, None))?
            .into_iter()
            .map(|p| p.message_id)
            .collect(),
    };
    if ids.is_empty() {
        return Ok(asr::AsrSummary::default());
    }
    let endpoint = transcribe_endpoint(&state)?;
    if !asr::try_start() {
        return Err(busy_error("语音转写"));
    }
    let db_path = state.db_path.clone();
    let emitter = app.clone();
    // 自己另开一个连接，主连接留给大家用
    let result = run_blocking(move || {
        let outcome = db::Db::open_local(&db_path)
            .map_err(|e| (e,))
            .and_then(|mut db| {
                asr::run(&mut db, &endpoint, &ids, &|event| {
                    let _ = emitter.emit("asr-progress", event);
                })
                .map_err(|e| (e.message(),))
            });
        asr::finish();
        outcome
    })
    .await;
    result
}

/// 用户点了「停止」：手头这条做完就不再往下转
#[tauri::command]
fn cancel_transcribe() {
    asr::cancel();
}

/// 「语音转写」走哪条路：路由设的是本机就回一个代表本机的配置（不调接口）；
/// 设的是接口就要有配好的模型。两种都没准备好时，报能直接给用户看的话
fn transcribe_endpoint(state: &AppState) -> Result<models::Endpoint, engine::EngineError> {
    if with_db(state, |db| Ok(db.uses_local_asr()))? {
        if !local_asr::installed() {
            return Err(engine::EngineError {
                code: "ASR_MODEL_MISSING".into(),
                message: "语音转写设的是在本机跑，模型还没下载。到「设置」里「语音转写」那一行点「下载模型」（239 MB，下一次就好）。".into(),
            });
        }
        return Ok(asr::local_endpoint());
    }
    match configured_endpoint(state, "asr", "转写语音要用语音识别模型。") {
        Ok(endpoint) => Ok(endpoint),
        Err(e) if e.code == "MODEL_NOT_CONFIGURED" => Err(engine::EngineError {
            code: "ASR_NOT_CONFIGURED".into(),
            message: "语音转写还没配好。到「设置」的「任务路由」里，给「语音转写」选「走接口」并填模型名（智谱填 glm-asr-2512），或者选「在本机」然后下载模型。".into(),
        }),
        Err(e) => Err(e),
    }
}

/// 本机转写的模型现在的样子：下没下载、下到哪了
#[tauri::command]
fn local_asr_status() -> local_asr::LocalModelStatus {
    local_asr::status()
}

/// 下载本机转写的模型。进度通过 `asr-model-progress` 事件报给界面；下完才返回
#[tauri::command]
async fn local_asr_download(app: tauri::AppHandle) -> Result<local_asr::LocalModelStatus, engine::EngineError> {
    let emitter = app.clone();
    run_blocking(move || {
        local_asr::download(&|event| {
            let _ = emitter.emit("asr-model-progress", event);
        })
        .map_err(|message| (message,))
    })
    .await
}

#[tauri::command]
fn local_asr_cancel_download() {
    local_asr::cancel_download();
}

/// 试一下本机转写能不能跑：加载模型，报用了多久
#[tauri::command]
async fn local_asr_test() -> Result<String, engine::EngineError> {
    run_blocking(move || local_asr::probe().map_err(|message| (message,))).await
}

/// 开始分析之前估一估：每个客户大概多久。没记录时是 None
#[tauri::command]
fn extract_estimate(state: tauri::State<'_, AppState>) -> Result<Option<extract::Estimate>, engine::EngineError> {
    with_db(&state, |db| Ok(extract::estimate(db)))
}

// ---------------------------------------------------------------- 客户库与标签

/// 客户库：导入过的客户，带着意向、预算和分析状态
#[tauri::command]
fn library_customers(state: tauri::State<'_, AppState>) -> Result<Vec<tags::LibraryRow>, engine::EngineError> {
    let now = chrono::Local::now();
    with_db(&state, |db| db.library(now).map_err(|e| format!("读数据库出错：{e}")))
}

#[tauri::command]
fn customer_detail(state: tauri::State<'_, AppState>, id: i64) -> Result<CustomerDetail, engine::EngineError> {
    let now = chrono::Local::now();
    with_db(&state, |db| {
        let row = db
            .library(now)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| "这个客户不在客户库里".to_string())?;
        let tags = db.tags_for(id).map_err(|e| e.to_string())?;
        let messages = db.customer_messages(id).map_err(|e| e.to_string())?;
        let (note, model): (Option<String>, Option<String>) = db
            .con
            .query_row("SELECT profile_note, profile_model FROM customers WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(|e| e.to_string())?;
        Ok(CustomerDetail { row, tags, messages, note, model })
    })
}

/// 给选中的客户分析标签。聊天记录会发给「设置」里配好的模型。
/// 进度通过 `extract-progress` 事件报给界面；全部做完才返回汇总。
#[tauri::command]
async fn start_extract(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Vec<i64>,
) -> Result<extract::ExtractSummary, engine::EngineError> {
    let ids: Vec<i64> =
        ids.into_iter().filter(|id| *id > 0).collect::<std::collections::HashSet<_>>().into_iter().collect();
    if ids.is_empty() {
        return Err(engine::EngineError { code: "NOTHING_SELECTED".into(), message: "没有选中要分析的客户。".into() });
    }
    if engine::is_busy() {
        return Err(busy_error("扫描或导入"));
    }
    if !extract::try_start() {
        return Err(busy_error("标签分析"));
    }
    let outcome = extract_in_background(&app, &state, ids).await;
    extract::finish();
    // 客户的标签变了，向量也该跟着变。配了向量模型的话在后台悄悄补上
    if outcome.is_ok() {
        refresh_vectors(&app, &state);
    }
    outcome
}

/// 导进来新语音了，配了转写模型的话在后台悄悄转掉。界面靠着 `asr-progress` 事件显示进度。
/// 补不上也不耽误事，客户库里还有按钮
fn transcribe_new_voices(app: &tauri::AppHandle, state: &AppState) {
    let ids: Vec<i64> = match with_db(state, |db| asr::pending(db, None)) {
        Ok(list) => list.into_iter().map(|p| p.message_id).collect(),
        Err(_) => return,
    };
    if ids.is_empty() {
        return;
    }
    let Ok(endpoint) = transcribe_endpoint(state) else { return };
    if !asr::try_start() {
        return;
    }
    let db_path = state.db_path.clone();
    let emitter = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Ok(mut db) = db::Db::open_local(&db_path) {
            let _ = asr::run(&mut db, &endpoint, &ids, &|event| {
                let _ = emitter.emit("asr-progress", event);
            });
        }
        asr::finish();
    });
}

async fn extract_in_background(
    app: &tauri::AppHandle,
    state: &AppState,
    ids: Vec<i64>,
) -> Result<extract::ExtractSummary, engine::EngineError> {
    // 先把模型配置取好。没配的话在这里就报出来，不用等进了后台；
    // 界面靠 MODEL_NOT_CONFIGURED 这个码直接给出「去设置」按钮
    let endpoint = match with_db(state, |db| db.endpoint_for("extract")) {
        Ok(endpoint) => Ok(endpoint),
        Err(e) if e.message.starts_with(models::NOT_CONFIGURED) => Err(engine::EngineError {
            code: "MODEL_NOT_CONFIGURED".into(),
            message: e.message[models::NOT_CONFIGURED.len()..].trim().to_string(),
        }),
        Err(e) => Err(e),
    }?;
    let db_path = state.db_path.clone();
    let emitter = app.clone();
    let on_event: extract::OnEvent = Arc::new(move |event| {
        let _ = emitter.emit("extract-progress", event);
    });
    // 自己另开一个连接，主连接留给大家用
    let task = tauri::async_runtime::spawn_blocking(move || match db::Db::open_local(&db_path) {
        Ok(mut db) => extract::run(&mut db, &ids, &endpoint, on_event),
        Err(e) => Err(e),
    });
    match task.await {
        Ok(inner) => inner.map_err(internal),
        Err(e) => Err(internal(format!("标签分析任务异常结束：{e}"))),
    }
}

/// 用户点了「停止」：手头这个客户做完就不再往下分析
#[tauri::command]
fn cancel_extract() {
    extract::cancel();
}

// ---------------------------------------------------------------- 设置：模型、路由、用量

#[tauri::command]
fn list_providers(state: tauri::State<'_, AppState>) -> Result<Vec<models::Provider>, engine::EngineError> {
    with_db(&state, |db| db.providers().map_err(|e| format!("读数据库出错：{e}")))
}

#[tauri::command]
fn save_provider(state: tauri::State<'_, AppState>, input: models::ProviderInput) -> Result<i64, engine::EngineError> {
    with_db(&state, |db| {
        let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        db.save_provider(&input, &now)
    })
}

#[tauri::command]
fn delete_provider(state: tauri::State<'_, AppState>, id: i64) -> Result<(), engine::EngineError> {
    with_db(&state, |db| db.delete_provider(id).map_err(|e| format!("删除失败：{e}")))
}

/// 这套配置下有哪些模型能用。表单还没保存也能查：key 用表单里填的，没填就用已经存着的。
/// 要联网，放到后台线程去做，不占着界面。
#[tauri::command]
async fn list_models(
    state: tauri::State<'_, AppState>,
    input: models::ProviderInput,
) -> Result<models::ModelList, engine::EngineError> {
    let key = form_api_key(&state, &input)?;
    let base_url = input.base_url.clone();
    let (models, latency_ms) =
        run_blocking(move || ai::list_models(&base_url, &key).map_err(|message| (message,))).await?;
    Ok(models::ModelList { models, latency_ms })
}

/// 试一下这类任务配的模型通不通。`provider` 是表单里正在填的内容，没传就用已经存着的。
/// 模型慢的时候要等上一阵，所以也放后台线程。
#[tauri::command]
async fn test_routing(
    state: tauri::State<'_, AppState>,
    routing: models::Routing,
    provider: Option<models::ProviderInput>,
) -> Result<ai::TestReport, engine::EngineError> {
    // 向量、转写模型走别的接口，测法不一样
    let embedding = routing.task == "embed";
    let transcribing = routing.task == "asr";
    let endpoint = match provider {
        Some(input) => {
            let key = form_api_key(&state, &input)?;
            endpoint_from_form(&input, key, routing)
        }
        None => with_db(&state, |db| db.endpoint_for(&routing.task))?,
    };
    if transcribing && endpoint.routing.engine != "local" {
        run_blocking(move || ai::test_transcribe(&endpoint).map_err(|e| (e.message(),))).await
    } else if transcribing {
        run_blocking(move || {
            local_asr::probe()
                .map(|reply| ai::TestReport { latency_ms: 0, model: local_asr::MODEL_LABEL.into(), reply, prompt_tokens: 0 })
                .map_err(|message| (message,))
        })
        .await
    } else if embedding {
        run_blocking(move || ai::test_embedding(&endpoint).map_err(|e| (e.message(),))).await
    } else {
        run_blocking(move || ai::test_call(&endpoint).map_err(|e| (e.message(),))).await
    }
}

/// 把一件要联网的活儿交给后台线程，等它做完。失败时报出来的都是能直接给用户看的话。
/// 同步的命令是跑在界面线程上的，联网这种事不能放那儿。
async fn run_blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, (String,)> + Send + 'static,
) -> Result<T, engine::EngineError> {
    match tauri::async_runtime::spawn_blocking(job).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err((message,))) => Err(engine::EngineError { code: "MODEL_CALL".into(), message }),
        Err(e) => Err(internal(format!("任务异常结束：{e}"))),
    }
}

/// 表单里的 key：填了就用填的；没填、而且这套配置已经存过，就用存着的
fn form_api_key(state: &AppState, input: &models::ProviderInput) -> Result<Option<String>, engine::EngineError> {
    if let Some(key) = input.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        return Ok(Some(key.to_string()));
    }
    match input.id {
        Some(id) => with_db(state, |db| db.provider_api_key(id)),
        None => Ok(None),
    }
}

fn endpoint_from_form(input: &models::ProviderInput, api_key: Option<String>, routing: models::Routing) -> models::Endpoint {
    models::Endpoint {
        provider_name: input.name.clone(),
        provider_id: input.id,
        base_url: input.base_url.trim().trim_end_matches('/').to_string(),
        api_key,
        extra_json: serde_json::from_str(input.extra_json.as_deref().unwrap_or("{}")).unwrap_or_default(),
        price_in: input.price_in,
        price_out: input.price_out,
        routing,
    }
}

#[tauri::command]
fn get_routing(state: tauri::State<'_, AppState>) -> Result<Vec<models::Routing>, engine::EngineError> {
    with_db(&state, |db| db.routing().map_err(|e| format!("读数据库出错：{e}")))
}

#[tauri::command]
fn set_routing(state: tauri::State<'_, AppState>, routing: models::Routing) -> Result<(), engine::EngineError> {
    with_db(&state, |db| db.set_routing(&routing).map_err(|e| format!("保存失败：{e}")))
}

#[tauri::command]
fn get_usage(state: tauri::State<'_, AppState>) -> Result<Vec<models::UsageRow>, engine::EngineError> {
    with_db(&state, |db| db.usage().map_err(|e| format!("读数据库出错：{e}")))
}

// ---------------------------------------------------------------- 车源

fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// 这类任务配好的模型。没配的话报成 MODEL_NOT_CONFIGURED，界面靠这个码给出「去设置」按钮
fn configured_endpoint(
    state: &AppState,
    task: &str,
    hint: &str,
) -> Result<models::Endpoint, engine::EngineError> {
    match with_db(state, |db| db.endpoint_for(task)) {
        Ok(endpoint) => Ok(endpoint),
        Err(e) if e.message.starts_with(models::NOT_CONFIGURED) => Err(engine::EngineError {
            code: "MODEL_NOT_CONFIGURED".into(),
            message: format!("{hint}{}", e.message[models::NOT_CONFIGURED.len()..].trim()),
        }),
        Err(e) => Err(e),
    }
}

/// 车源清单。`status` 给了就只列那一种（active 在售、sold 已售），没给就全列
#[tauri::command]
fn list_vehicles(
    state: tauri::State<'_, AppState>,
    status: Option<String>,
) -> Result<Vec<vehicles::Vehicle>, engine::EngineError> {
    with_db(&state, |db| {
        db.vehicles(status.as_deref().filter(|s| !s.is_empty()))
            .map_err(|e| format!("读数据库出错：{e}"))
    })
}

/// 车源有哪些项、每一项给销售看的叫法。录入表单和导入向导都照这个排
#[tauri::command]
fn vehicle_fields() -> Vec<(&'static str, &'static str)> {
    vehicles::FIELDS.to_vec()
}

/// 新添一台车，或者改一台车。进来先认一遍写法，回来的是存进去的样子
#[tauri::command]
fn save_vehicle(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: Option<i64>,
    mut input: vehicle_parse::VehicleInput,
) -> Result<vehicles::Vehicle, engine::EngineError> {
    input.tidy();
    if input.title == vehicle_parse::UNNAMED {
        return Err(engine::EngineError {
            code: "NOTHING_TO_SAVE".into(),
            message: "看不出是什么车。至少填一下标题，或者品牌和车型。".into(),
        });
    }
    let saved = with_db(&state, |db| {
        let id = db.save_vehicle(id, &input, &now()).map_err(|e| format!("保存失败：{e}"))?;
        db.vehicle(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "这台车已经不在了".to_string())
    })?;
    refresh_vectors(&app, &state);
    Ok(saved)
}

/// 加进车源的汇总
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Added {
    added: usize,
    duplicates: usize,
}

/// 把模型认出来的几台车加进车源。和库里重复的不重复放
#[tauri::command]
fn add_vehicles(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    mut inputs: Vec<vehicle_parse::VehicleInput>,
) -> Result<Added, engine::EngineError> {
    let (added, duplicates) = with_db(&state, |db| {
        vehicles::add_unique(db, &mut inputs, &now()).map_err(|e| format!("写进数据库出错：{e}"))
    })?;
    if added > 0 {
        refresh_vectors(&app, &state);
    }
    Ok(Added { added, duplicates })
}

#[tauri::command]
fn delete_vehicle(state: tauri::State<'_, AppState>, id: i64) -> Result<(), engine::EngineError> {
    with_db(&state, |db| db.delete_vehicle(id).map_err(|e| format!("删除失败：{e}")))
}

/// 标成卖掉了（sold），或者改回在售（active）
#[tauri::command]
fn set_vehicle_status(
    state: tauri::State<'_, AppState>,
    id: i64,
    status: String,
) -> Result<vehicles::Vehicle, engine::EngineError> {
    let status = if status == "sold" { "sold" } else { "active" };
    with_db(&state, |db| {
        db.set_vehicle_status(id, status, &now()).map_err(|e| format!("保存失败：{e}"))?;
        db.vehicle(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "这台车已经不在了".to_string())
    })
}

/// 看一眼表格：有哪些工作表、表头是什么、长什么样。表格可能很大，放后台线程读。
/// 上次导过表头一样的表，那次的记法一起带回来
#[tauri::command]
async fn read_vehicle_sheet(
    state: tauri::State<'_, AppState>,
    path: String,
    sheet: Option<String>,
    header_row: usize,
) -> Result<vehicles::SheetPreview, engine::EngineError> {
    let templates = with_db(&state, |db| db.vehicle_templates().map_err(|e| format!("读数据库出错：{e}")))?;
    run_blocking(move || {
        let remembered =
            |pattern: &str| templates.iter().find(|t| t.file_pattern == pattern).map(|t| t.mapping.clone());
        vehicles::preview_sheet(std::path::Path::new(&path), sheet.as_deref(), header_row, &remembered)
            .map_err(|message| (message,))
    })
    .await
}

/// 一句话 → 一台车的各项。只认不存，给录入表单「写一句、自动填」用，不用联网
#[tauri::command]
fn recognize_vehicle(text: String) -> vehicle_parse::VehicleInput {
    let mut input = vehicle_parse::VehicleInput { title: text.trim().to_string(), ..Default::default() };
    input.tidy();
    input
}

/// 导入之前试读前几行，看看指的记法认得对不对。表格可能很大，放后台线程读
#[tauri::command]
async fn preview_vehicle_rows(
    plan: vehicles::ImportPlan,
) -> Result<Vec<vehicle_parse::VehicleInput>, engine::EngineError> {
    run_blocking(move || vehicles::preview_rows(&plan).map_err(|message| (message,))).await
}

/// 按用户指的记法把表格导进来。导完把记法存成模板，下次表头一样就自动套上
#[tauri::command]
async fn import_vehicles(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    plan: vehicles::ImportPlan,
) -> Result<vehicles::ImportResult, engine::EngineError> {
    let result = with_db(&state, |db| vehicles::import_vehicles(db, &plan, &now()))?;
    if result.added > 0 {
        refresh_vectors(&app, &state);
    }
    Ok(result)
}

/// 一段文字（车商发来的车单、朋友圈文案）→ 几台车。文字会发给「标签抽取」配的模型去认
#[tauri::command]
async fn parse_vehicle_text(
    state: tauri::State<'_, AppState>,
    text: String,
) -> Result<Vec<vehicle_parse::VehicleInput>, engine::EngineError> {
    let endpoint = configured_endpoint(&state, "extract", "认车要用大模型。")?;
    run_blocking(move || {
        vehicles::parse_vehicle_text(&text, &endpoint, &mut |_, _| {}).map_err(|e| (e.message(),))
    })
    .await
}

/// 存下来的表格记法，按表头认。设置页里可以删
#[tauri::command]
fn vehicle_templates(state: tauri::State<'_, AppState>) -> Result<Vec<vehicles::Template>, engine::EngineError> {
    with_db(&state, |db| db.vehicle_templates().map_err(|e| format!("读数据库出错：{e}")))
}

#[tauri::command]
fn delete_vehicle_template(state: tauri::State<'_, AppState>, id: i64) -> Result<(), engine::EngineError> {
    with_db(&state, |db| db.delete_vehicle_template(id).map_err(|e| format!("删除失败：{e}")))
}

// ---------------------------------------------------------------- 工作台

#[tauri::command]
fn workbench_overview(state: tauri::State<'_, AppState>) -> Result<workbench::Overview, engine::EngineError> {
    with_db(&state, |db| workbench::overview(db, chrono::Local::now()))
}

/// 今日行动清单。要给每个人算一遍匹配，放后台线程做，不占着界面
#[tauri::command]
async fn workbench_actions(
    state: tauri::State<'_, AppState>,
    limit: Option<usize>,
) -> Result<workbench::ActionList, engine::EngineError> {
    let limit = limit.unwrap_or(workbench::DAILY_LIMIT);
    with_db(&state, |db| workbench::actions(db, chrono::Local::now(), limit))
}

#[tauri::command]
fn workbench_monthly(state: tauri::State<'_, AppState>, months: Option<usize>) -> Result<Vec<workbench::MonthStat>, engine::EngineError> {
    let months = months.unwrap_or(6).clamp(1, 24);
    with_db(&state, |db| workbench::monthly(db, chrono::Local::now(), months))
}

// ---------------------------------------------------------------- 话术

/// 六个场景、三种语气、三个角度。界面照这个排
#[tauri::command]
fn script_options() -> serde_json::Value {
    json!({
        "scenes": scripts::SCENES,
        "tones": scripts::TONES,
        "angles": scripts::ANGLES,
        "outcomes": scripts::OUTCOMES,
    })
}

/// 给一个客户写一组话术。聊天记录的片段和标签会发给「话术生成」配的模型。
/// 字是边生成边送出来的，走 `script-progress` 事件；全部写完才返回这一组
#[tauri::command]
async fn generate_scripts(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: scripts::ScriptRequest,
) -> Result<scripts::Generation, engine::EngineError> {
    // 「话术生成」没单独配模型的话，退一步用「画像标签抽取」那套：能分析客户就能写话术
    let endpoint = match configured_endpoint(&state, "copy", "写话术要用大模型。") {
        Ok(endpoint) => Ok(endpoint),
        Err(e) if e.code == "MODEL_NOT_CONFIGURED" => configured_endpoint(&state, "extract", "写话术要用大模型。"),
        Err(e) => Err(e),
    }?;
    if !scripts::try_start() {
        return Err(busy_error("话术生成"));
    }
    let db_path = state.db_path.clone();
    let emitter = app.clone();
    // 自己另开一个连接，主连接留给大家用
    run_blocking(move || {
        let outcome = db::Db::open_local(&db_path)
            .map_err(|e| (e,))
            .and_then(|mut db| {
                scripts::generate(&mut db, &endpoint, &request, &|event| {
                    let _ = emitter.emit("script-progress", event);
                })
                .map_err(|e| (e.message(),))
            });
        scripts::finish();
        outcome
    })
    .await
}

/// 话术记录，新的在前。给了 `customer_id` 只看这个客户的；`favorites` 为真只看收藏的
#[tauri::command]
fn list_scripts(
    state: tauri::State<'_, AppState>,
    customer_id: Option<i64>,
    favorites: Option<bool>,
) -> Result<Vec<scripts::Script>, engine::EngineError> {
    with_db(&state, |db| {
        db.scripts(customer_id, favorites.unwrap_or(false), 300)
            .map_err(|e| format!("读数据库出错：{e}"))
    })
}

/// 改字、收藏、标效果。没传的那项不动
#[tauri::command]
fn update_script(
    state: tauri::State<'_, AppState>,
    id: i64,
    content: Option<String>,
    favorite: Option<bool>,
    outcome: Option<String>,
) -> Result<scripts::Script, engine::EngineError> {
    with_db(&state, |db| {
        db.update_script(id, content.as_deref(), favorite, outcome.as_deref(), &now())?
            .ok_or_else(|| "这条话术已经不在了".to_string())
    })
}

#[tauri::command]
fn delete_script(state: tauri::State<'_, AppState>, id: i64) -> Result<(), engine::EngineError> {
    with_db(&state, |db| db.delete_script(id).map_err(|e| format!("删除失败：{e}")))
}

// ---------------------------------------------------------------- 向量与匹配

/// 向量层现在的样子：配没配向量模型、算了多少
#[tauri::command]
fn embedding_status(state: tauri::State<'_, AppState>) -> Result<vectors::EmbedStatus, engine::EngineError> {
    with_db(&state, |db| Ok(vectors::status(db)))
}

/// 把缺的、过时的向量补上。进度通过 `embed-progress` 事件报给界面；全部做完才返回汇总
#[tauri::command]
async fn rebuild_embeddings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<vectors::EmbedSummary, engine::EngineError> {
    let endpoint = configured_endpoint(&state, "embed", "要先配好向量模型。")?;
    if !vectors::try_start() {
        return Err(busy_error("向量更新"));
    }
    let db_path = state.db_path.clone();
    let emitter = app.clone();
    run_blocking(move || {
        // 自己另开一个连接，主连接留给大家用
        let outcome = db::Db::open_local(&db_path)
            .map_err(|e| (e,))
            .and_then(|mut db| {
                vectors::rebuild(&mut db, &endpoint, &|event| {
                    let _ = emitter.emit("embed-progress", event);
                })
                .map_err(|e| (e.message(),))
            });
        vectors::finish();
        outcome
    })
    .await
}

/// 车源有增有改之后，配了向量模型的话，悄悄把新车的向量补上。
/// 在后台做，补不上也不耽误事——设置页里能看出来，也能手动再来一遍
fn refresh_vectors(app: &tauri::AppHandle, state: &AppState) {
    let Ok(endpoint) = with_db(state, |db| db.endpoint_for("embed")) else {
        return;
    };
    if !vectors::try_start() {
        return;
    }
    let db_path = state.db_path.clone();
    let emitter = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Ok(mut db) = db::Db::open_local(&db_path) {
            let _ = vectors::rebuild(&mut db, &endpoint, &|event| {
                let _ = emitter.emit("embed-progress", event);
            });
        }
        vectors::finish();
    });
}

/// 人找车：给一个客户排在售的车，每台带分数和理由
#[tauri::command]
fn match_customer(state: tauri::State<'_, AppState>, id: i64) -> Result<matching::VehicleMatches, engine::EngineError> {
    with_db(&state, |db| matching::for_customer(db, id, chrono::Local::now()))
}

/// 车找人：给一台车排分析过的客户
#[tauri::command]
fn match_vehicle(state: tauri::State<'_, AppState>, id: i64) -> Result<matching::CustomerMatches, engine::EngineError> {
    with_db(&state, |db| matching::for_vehicle(db, id, chrono::Local::now()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            // 上次运行要是中途被掐断，引擎的明文输出会留在硬盘上。一启动就清掉
            if let Ok(dir) = data_dir(app.handle()) {
                for stale in ["scan", "import", "preview"] {
                    let _ = std::fs::remove_dir_all(dir.join("engine").join(stale));
                }
            }
            // 加密库放在本程序自己的数据目录里。打不开也不拦着启动，原因记下来给界面看
            let path = data_dir(app.handle())?.join("cheke.db");
            // 本机转写的模型也放数据目录里
            if let Ok(dir) = data_dir(app.handle()) {
                local_asr::set_model_dir(dir.join("models").join("sense-voice"));
            }
            let (db, db_error) = match db::Db::open_local(&path) {
                Ok(db) => (Some(db), None),
                Err(e) => (None, Some(format!("数据库打不开（{}）：{e}", path.display()))),
            };
            app.manage(AppState { db: Mutex::new(db), db_error: Mutex::new(db_error), db_path: path });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            engine_status,
            scan_wechat,
            pending_voice,
            start_transcribe,
            cancel_transcribe,
            local_asr_status,
            local_asr_download,
            local_asr_cancel_download,
            local_asr_test,
            extract_estimate,
            imported_customers,
            import_selected,
            preview_contact,
            library_customers,
            customer_detail,
            start_extract,
            cancel_extract,
            list_providers,
            save_provider,
            delete_provider,
            list_models,
            test_routing,
            get_routing,
            set_routing,
            get_usage,
            list_vehicles,
            vehicle_fields,
            save_vehicle,
            add_vehicles,
            delete_vehicle,
            set_vehicle_status,
            read_vehicle_sheet,
            preview_vehicle_rows,
            recognize_vehicle,
            import_vehicles,
            parse_vehicle_text,
            vehicle_templates,
            delete_vehicle_template,
            embedding_status,
            rebuild_embeddings,
            match_customer,
            match_vehicle,
            workbench_overview,
            workbench_actions,
            workbench_monthly,
            script_options,
            generate_scripts,
            list_scripts,
            update_script,
            delete_script,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    /// 读一个最简单的 WAV（16 位 PCM，单声道）：回（采样，采样率）。别的格式不管
    fn read_wav(path: &std::path::Path) -> Option<(Vec<i16>, i32)> {
        let bytes = std::fs::read(path).ok()?;
        let data = bytes.windows(4).position(|w| w == b"data")? + 8;
        let rate = i32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?);
        let samples = bytes[data..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        Some((samples, rate))
    }

    /// 给界面测试准备一个沙盘库：几个分析过的客户（标签、预算、画像都是编的），没有车。
    /// 不跑模型。默认不跑，要跑先设 `CHEKE_SEED_DB` 指向沙盘库文件：
    /// `cargo test --lib seed_a_sandbox -- --ignored`
    /// 再设 `CHEKE_SEED_FAKE_MODEL`（比如 `http://127.0.0.1:18100/v1`）的话，顺手加一套模型配置、
    /// 把四类任务都指到它上面，配合 `fixtures\fake_model.py` 就能把要模型的几条路也走一遍
    #[test]
    #[ignore]
    fn seed_a_sandbox_database_for_ui_tests() {
        use crate::db::{CustomerRow, NewMessage};
        use crate::tags::{NewTag, ProfileUpdate};
        let path = std::env::var("CHEKE_SEED_DB").expect("没设 CHEKE_SEED_DB，这个测试不跑");
        let _ = std::fs::remove_file(&path);
        let mut db = crate::db::Db::open_local(std::path::Path::new(&path)).expect("沙盘库打不开");

        let tag = |key: &str, value: &str, quote: &str| NewTag {
            key: key.into(),
            value: value.into(),
            confidence: Some(0.9),
            evidence_message_id: None,
            evidence_text: Some(quote.into()),
            evidence_time: None,
            source: "model",
        };
        let mut customer = |name: &str, idle_days: i64, tags: Vec<NewTag>, budget: Option<(f64, f64)>, summary: &str| {
            let now = chrono::Local::now();
            let last = (now - chrono::TimeDelta::try_days(idle_days).unwrap()).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let now = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let (id, _) = db
                .import_contact(
                    &format!("wxid_sandbox_{name}"),
                    &CustomerRow { name: name.into(), nickname: String::new(), remark: String::new(), is_group: false },
                    vec![NewMessage {
                        local_id: Some(1),
                        sender: "them".into(),
                        sender_name: String::new(),
                        sent_at: last,
                        msg_type: "text".into(),
                        content: "你好".into(),
                        content_hash: format!("seed_{name}"),
                        media_type: "none".into(),
                        voice: None,
                        media: None,
                    }],
                    Some(&format!("seed:{name}")),
                    &now,
                )
                .unwrap();
            if !tags.is_empty() {
                db.save_profile(
                    id,
                    &ProfileUpdate { tags, summary: summary.into(), budget, note: String::new(), model: "seed".into() },
                    &now,
                )
                .unwrap();
            }
        };

        customer(
            "张师傅",
            2,
            vec![
                tag("intent_level", "A", "这个月就买"),
                tag("budget", "8-10万", "预算十万以内，最好八九万落地"),
                tag("body_pref", "SUV", "空间得大，轿车不考虑"),
                tag("usage", "家用、拉货", "平时拉点货"),
                tag("sensitive_point", "空间", "空间得大"),
                tag("brand_pref", "哈弗H6", "哈弗那个七座还有吗"),
                tag("finance", "是", "能分期吗"),
            ],
            Some((8.0, 10.0)),
            "张师傅自己开店，平时要拉点货，家里两个孩子，想换一台十万以内落地的七座，最在意空间。",
        );
        customer(
            "王姐",
            40,
            vec![
                tag("intent_level", "B", "再看看"),
                tag("budget", "6-8万", "六到八万吧"),
                tag("brand_pref", "飞度", "飞度省油"),
                tag("usage", "代步", "上下班代步"),
                tag("new_or_used", "里程别超过十万公里", "里程别超过十万公里"),
            ],
            Some((6.0, 8.0)),
            "王姐想给家里添一台代步车，六到八万，看重省油和好停车。",
        );
        customer(
            "赵哥",
            120,
            vec![tag("intent_level", "C", "不急"), tag("budget", "15-18万", "十五六万落地"), tag("brand_pref", "帕萨特", "看过帕萨特")],
            Some((15.0, 18.0)),
            "赵哥预算十五六万，在看帕萨特，比较了好几家，之后没再回消息。",
        );
        customer("刘总", 10, vec![tag("intent_level", "D", "先不换了")], None, "刘总说了先不换车。");
        // 李哥没分析过。他那句话故意说得特别一点：假服务认出这句，第一次回 401、之后两回回限流，
        // 好测分析遇到这两种情况怎么办
        {
            let now = chrono::Local::now();
            let at = (now - chrono::TimeDelta::try_hours(6).unwrap()).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let stamp = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            db.import_contact(
                "wxid_sandbox_李哥",
                &CustomerRow { name: "李哥".into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(1), sender: "them".into(), sender_name: String::new(), sent_at: at,
                    msg_type: "text".into(), content: "我想看看十万左右的白色SUV，周末能去看吗".into(),
                    content_hash: "seed_li".into(), media_type: "none".into(), voice: None, media: None,
                }],
                Some("seed:李哥"),
                &stamp,
            )
            .unwrap();
        }
        // 给张师傅再放一条语音，等着转写。`CHEKE_SEED_VOICE_WAV` 指着一段 16 位 PCM 的 WAV 就用它的声音
        // （比如 sherpa-onnx 自带的测试音频），没设就编一段「嘟」
        {
            let (samples, rate, seconds) = match std::env::var("CHEKE_SEED_VOICE_WAV").ok().and_then(|p| read_wav(std::path::Path::new(&p))) {
                Some((samples, rate)) => (samples.clone(), rate, samples.len() as f64 / rate as f64),
                None => ((0..24_000).map(|i| if i % 109 < 54 { 6_000 } else { 0 }).collect(), 24_000, 1.0),
            };
            let audio = crate::silk::encode(&samples, rate);
            let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let last = (chrono::Local::now() - chrono::TimeDelta::try_hours(6).unwrap()).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            db.import_contact(
                "wxid_sandbox_张师傅",
                &CustomerRow { name: "张师傅".into(), nickname: String::new(), remark: String::new(), is_group: false },
                vec![NewMessage {
                    local_id: Some(2), sender: "them".into(), sender_name: String::new(), sent_at: last,
                    msg_type: "voice".into(), content: format!("[语音 {seconds:.1}秒]"), content_hash: "seed_voice".into(),
                    media_type: "voice".into(), voice: Some((seconds, String::new())),
                    media: Some(("voice", "silk_v3", audio[1..].to_vec())),
                }],
                Some("seed:张师傅:voice"),
                &now,
            )
            .unwrap();
        }
        if let Ok(base_url) = std::env::var("CHEKE_SEED_FAKE_MODEL") {
            let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let provider = db
                .save_provider(
                    &crate::models::ProviderInput {
                        id: None,
                        name: "本地假模型".into(),
                        base_url,
                        // 假的服务不看 key，但配置这里非要填一个
                        api_key: Some("fake-key".into()),
                        price_in: None,
                        price_out: None,
                        extra_json: None,
                    },
                    &now,
                )
                .expect("存模型配置");
            for (task, model_name, temperature) in [
                ("extract", "fake-chat", 0.1),
                ("copy", "fake-chat", 0.8),
                ("embed", "fake-embed", 0.0),
                ("asr", "fake-asr", 0.0),
            ] {
                db.set_routing(&crate::models::Routing {
                    task: task.into(),
                    provider_id: Some(provider),
                    model_name: model_name.into(),
                    temperature,
                    max_tokens: 1024,
                    timeout_sec: 60,
                    retries: 1,
                    engine: String::new(),
                })
                .expect("存路由");
            }
        }
        println!("沙盘库准备好了：{path}");
    }
}
