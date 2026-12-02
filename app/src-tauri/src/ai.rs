//! 调模型的网关。规划 4.3 节：统一走 OpenAI 兼容协议。
//!
//! 这一层不知道「标签」是什么，只管把一段话发出去、把 JSON 拿回来，
//! 顺便处理限流重试和读出用量。要一段一段往外交的（话术）走 `chat_stream`，
//! 送一段录音回来一行字的（语音转写）走 `transcribe`。

use std::{
    io::{BufRead, BufReader},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};

use crate::models::Endpoint;

/// 一次调用的结果
#[derive(Debug, Clone)]
pub struct ChatOutcome {
    pub content: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    /// 其中花在「思考」上的
    pub reasoning_tokens: i64,
    /// 连重试在内的总用时
    pub latency_ms: i64,
    pub attempts: u32,
}

#[derive(Debug, Clone)]
pub enum CallError {
    /// 模型那边限流或者临时抽风，等一等还能再试
    Transient(String),
    /// 配置不对之类，再试也没用
    Fatal(String),
}

impl CallError {
    /// 给用户看的话。重试过程中说的是「正在重试…」，当成最终结论说出来时要改口气
    pub fn message(&self) -> String {
        let raw = match self {
            CallError::Transient(m) | CallError::Fatal(m) => m.clone(),
        };
        raw.replace("，正在等一会儿再试…", "。已经自动重试过还是不行，过几分钟再试一次。")
            .replace("，正在重试…", "。已经自动重试过还是不行，看看网络，或者过几分钟再试一次。")
    }

    #[cfg(test)]
    pub fn is_fatal(&self) -> bool {
        matches!(self, CallError::Fatal(_))
    }
}

/// 连接测试的结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub latency_ms: i64,
    pub model: String,
    pub reply: String,
    pub prompt_tokens: i64,
}

/// 限流之后各等几秒再试。免费的模型忙起来要等挺久，所以越往后等得越长
const RETRY_WAITS: [u64; 7] = [3, 6, 12, 20, 30, 45, 60];

fn base(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

fn agent(timeout: Duration) -> ureq::Agent {
    // 走 Windows 自带的 TLS（SChannel）。不用 OpenSSL，也不用再装别的工具
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
        // 4xx、5xx 也当正常回应拿回来，错误正文里写着原因（限流、余额不足……）
        .http_status_as_error(false)
        .build()
        .into()
}

/// 一次回应：状态码和正文
struct Reply {
    status: u16,
    body: String,
}

fn bearer(api_key: &Option<String>) -> Option<String> {
    api_key.as_ref().map(|key| format!("Bearer {}", key.trim()))
}

fn network_error(e: ureq::Error) -> CallError {
    match e {
        ureq::Error::Io(io) => CallError::Transient(format!("连不上模型那边（{io}），正在重试…")),
        ureq::Error::Timeout(_) => CallError::Transient("等模型回应等得太久了，正在重试…".into()),
        ureq::Error::HostNotFound => CallError::Fatal("接口地址里的域名解析不了。请检查接口地址，或者看看网络和代理。".into()),
        ureq::Error::InvalidProxyUrl => CallError::Fatal("代理设置不对，请检查系统代理。".into()),
        other => CallError::Fatal(format!("请求发不出去：{other}")),
    }
}

fn read(resp: ureq::http::Response<ureq::Body>) -> Reply {
    let status = resp.status().as_u16();
    let mut resp = resp;
    let body = resp.body_mut().read_to_string().unwrap_or_default();
    Reply { status, body }
}

/// 模型那边回的错误状态码 → 是等得起的还是没救的
fn classify(status: u16, body: &str) -> CallError {
    // 各家说法不一样，只能看关键词
    if body.contains("余额") || body.contains("欠费") || body.contains("充值") || body.contains("insufficient_quota") {
        return CallError::Fatal("模型账户的余额不足，请去充值后再试。".into());
    }
    match status {
        429 => CallError::Transient("模型那边限流了（访问量过大），正在等一会儿再试…".into()),
        500..=599 => CallError::Transient(format!("模型那边出了错（{status}），正在重试…")),
        401 | 403 => CallError::Fatal("API key 不对，或者这个账号没有权限用这个模型。请到「设置」里检查。".into()),
        404 => CallError::Fatal(
            "找不到这个模型，或者接口地址不对。请到「设置」里检查模型名和接口地址。".into(),
        ),
        400 | 422 => CallError::Fatal(format!(
            "请求被模型那边拒了。多半是模型名或参数不对（比如这个模型不支持某个参数）。\n\n{}",
            shorten(body)
        )),
        _ => CallError::Fatal(format!("模型那边回了 {status}。\n\n{}", shorten(body))),
    }
}

/// 错误正文只留前面一段，够看出原因就行
fn shorten(body: &str) -> String {
    body.trim().chars().take(300).collect()
}

fn from_reply(reply: Reply) -> Result<Value, CallError> {
    if reply.status >= 400 {
        return Err(classify(reply.status, &reply.body));
    }
    serde_json::from_str(&reply.body)
        .map_err(|e| CallError::Fatal(format!("模型那边的回应看不懂（不是合格的 JSON）：{e}")))
}

/// 发一次请求，拿回解析好的 JSON
fn post_json(url: &str, api_key: &Option<String>, body: &Value, timeout: Duration) -> Result<Value, CallError> {
    let mut req = agent(timeout).post(url).header("Content-Type", "application/json");
    if let Some(value) = bearer(api_key) {
        req = req.header("Authorization", value);
    }
    req.send_json(body).map(read).map_err(network_error).and_then(from_reply)
}

/// 从回应里取出内容和用量
fn parse_chat(value: Value) -> Result<ChatOutcome, CallError> {
    let choice = value
        .pointer("/choices/0")
        .ok_or_else(|| CallError::Fatal(format!("模型那边的回应里没有内容。\n\n{}", shorten(&value.to_string()))))?;
    let finish = choice.pointer("/finish_reason").and_then(Value::as_str).unwrap_or("");
    let content = choice
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let usage = value.pointer("/usage");
    let count = |name: &str| usage.and_then(|u| u.get(name)).and_then(Value::as_i64).unwrap_or(0);
    let reasoning = usage
        .and_then(|u| u.pointer("/completion_tokens_details/reasoning_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if content.is_empty() {
        return Err(CallError::Fatal(if finish == "length" {
            "模型没来得及写出结果就到输出上限了。把「设置」里的最大输出 token 调大一些再试。".into()
        } else {
            "模型没有给出任何内容。换个模型试试。".into()
        }));
    }
    Ok(ChatOutcome {
        content,
        prompt_tokens: count("prompt_tokens"),
        completion_tokens: count("completion_tokens"),
        reasoning_tokens: reasoning,
        latency_ms: 0,
        attempts: 1,
    })
}

/// 流式回应读完以后的结果
#[derive(Debug, Clone, Default)]
pub struct StreamOutcome {
    pub content: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    /// length：写到输出上限被截断了
    pub finish_reason: String,
}

/// 发一段话，模型边写边把新出来的字交给 `on_delta`。
///
/// 回应还没开始就失败的（限流、断网）照常重试。已经开始写字才断的不重试，直接报错：
/// 前面的字已经给人看见了，重来一遍对不上
pub fn chat_stream(
    endpoint: &Endpoint,
    system: &str,
    user: &str,
    on_retry: &mut dyn FnMut(&str, u64),
    on_delta: &mut dyn FnMut(&str),
) -> Result<StreamOutcome, CallError> {
    let url = format!("{}/chat/completions", base(&endpoint.base_url));
    let mut body = json!({
        "model": endpoint.routing.model_name,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ],
        "temperature": endpoint.routing.temperature,
        "max_tokens": endpoint.routing.max_tokens,
        "stream": true,
    });
    merge_extra(&mut body, endpoint);
    let timeout = Duration::from_secs(endpoint.routing.timeout_sec.max(5) as u64);
    let (outcome, _) = with_retries(endpoint.routing.retries, on_retry, || {
        let mut started = false;
        let attempt =
            stream_once(&url, &endpoint.api_key, &body, timeout, &mut |piece| {
                started = true;
                on_delta(piece);
            });
        match attempt {
            Err(CallError::Transient(message)) if started => Err(CallError::Fatal(message)),
            other => other,
        }
    })?;
    Ok(outcome)
}

fn stream_once(
    url: &str,
    api_key: &Option<String>,
    body: &Value,
    timeout: Duration,
    on_delta: &mut dyn FnMut(&str),
) -> Result<StreamOutcome, CallError> {
    let mut req = agent(timeout).post(url).header("Content-Type", "application/json");
    if let Some(value) = bearer(api_key) {
        req = req.header("Authorization", value);
    }
    let mut resp = req.send_json(body).map_err(network_error)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        let reply = read(resp);
        return Err(classify(status, &reply.body));
    }
    let streaming = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("event-stream"));
    if !streaming {
        // 这家不理会 stream：回的是一整块 JSON。当成一口气写完
        let outcome = parse_chat(from_reply(read(resp))?)?;
        on_delta(&outcome.content);
        return Ok(StreamOutcome {
            content: outcome.content,
            prompt_tokens: outcome.prompt_tokens,
            completion_tokens: outcome.completion_tokens,
            finish_reason: String::new(),
        });
    }
    let mut outcome = StreamOutcome::default();
    let reader = resp.body_mut().as_reader();
    for line in BufReader::new(reader).lines() {
        let line = line.map_err(|e| CallError::Transient(format!("模型写到一半连接断了（{e}），正在重试…")))?;
        if let Some(piece) = sse_piece(&line, &mut outcome) {
            on_delta(&piece);
        }
        if line.trim() == "data: [DONE]" {
            break;
        }
    }
    Ok(outcome)
}

/// 流式回应里的一行 → 这一回新出来的字。用量和结束原因顺手记进 `outcome`。
/// 不是数据行的（空行、注释、心跳）回 None
fn sse_piece(line: &str, outcome: &mut StreamOutcome) -> Option<String> {
    let data = line.trim_start().strip_prefix("data:")?.trim();
    if data == "[DONE]" {
        return None;
    }
    let value: Value = serde_json::from_str(data).ok()?;
    if let Some(usage) = value.get("usage").filter(|u| u.is_object()) {
        let count = |name: &str| usage.get(name).and_then(Value::as_i64);
        if let Some(n) = count("prompt_tokens") {
            outcome.prompt_tokens = n;
        }
        if let Some(n) = count("completion_tokens") {
            outcome.completion_tokens = n;
        }
    }
    let choice = value.pointer("/choices/0")?;
    if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
        outcome.finish_reason = reason.to_string();
    }
    // 正常流式回的是 delta；个别接口第一块就带整条 message
    let piece = choice
        .pointer("/delta/content")
        .or_else(|| choice.pointer("/message/content"))
        .and_then(Value::as_str)?;
    if piece.is_empty() {
        return None;
    }
    outcome.content.push_str(piece);
    Some(piece.to_string())
}

/// 要 JSON 的那次调用：要求模型只输出 JSON 对象，再带上配置里的额外参数
fn json_body(endpoint: &Endpoint, system: &str, user: &str) -> Value {
    let mut body = json!({
        "model": endpoint.routing.model_name,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ],
        "temperature": endpoint.routing.temperature,
        "max_tokens": endpoint.routing.max_tokens,
        "stream": false,
        "response_format": { "type": "json_object" },
    });
    merge_extra(&mut body, endpoint);
    body
}

/// `on_retry(原因, 等几秒)`：每重试一次报一声，界面上好让人知道程序没卡住。
/// 返回结果和一共试了几次
fn with_retries<T, F>(
    retries: i64,
    on_retry: &mut dyn FnMut(&str, u64),
    mut attempt: F,
) -> Result<(T, u32), CallError>
where
    F: FnMut() -> Result<T, CallError>,
{
    let mut tries: u32 = 0;
    loop {
        tries += 1;
        match attempt() {
            Ok(value) => return Ok((value, tries)),
            Err(CallError::Transient(message)) if tries <= retries.max(0) as u32 => {
                let wait = RETRY_WAITS[(tries as usize - 1).min(RETRY_WAITS.len() - 1)];
                on_retry(&message, wait);
                std::thread::sleep(Duration::from_secs(wait));
            }
            Err(e) => return Err(e),
        }
    }
}

/// 发一段话，拿回一个 JSON 对象。限流会自动重试，每重试一次调一下 `on_retry`。
pub fn chat_json(
    endpoint: &Endpoint,
    system: &str,
    user: &str,
    on_retry: &mut dyn FnMut(&str, u64),
) -> Result<ChatOutcome, CallError> {
    let url = format!("{}/chat/completions", base(&endpoint.base_url));
    let body = json_body(endpoint, system, user);
    let timeout = Duration::from_secs(endpoint.routing.timeout_sec.max(5) as u64);
    let started = Instant::now();
    let (mut outcome, tries) = with_retries(endpoint.routing.retries, on_retry, || {
        post_json(&url, &endpoint.api_key, &body, timeout).and_then(parse_chat)
    })?;
    outcome.latency_ms = started.elapsed().as_millis() as i64;
    outcome.attempts = tries;
    Ok(outcome)
}

/// 把几段文字变成向量。回来几段、每段多少维，都和送出去的对得上
pub fn embed(
    endpoint: &Endpoint,
    texts: &[String],
    on_retry: &mut dyn FnMut(&str, u64),
) -> Result<Vec<Vec<f32>>, CallError> {
    let url = format!("{}/embeddings", base(&endpoint.base_url));
    let mut body = json!({ "model": endpoint.routing.model_name, "input": texts });
    merge_extra(&mut body, endpoint);
    let timeout = Duration::from_secs(endpoint.routing.timeout_sec.max(5) as u64);
    let (value, _) = with_retries(endpoint.routing.retries, on_retry, || {
        post_json(&url, &endpoint.api_key, &body, timeout)
    })?;
    parse_embeddings(&value, texts.len())
}

/// 向量接口的回应 → 几串数字。各家回的顺序不保证，按 index 排
fn parse_embeddings(value: &Value, expected: usize) -> Result<Vec<Vec<f32>>, CallError> {
    let fatal = |message: String| CallError::Fatal(message);
    let Some(list) = value.get("data").and_then(Value::as_array) else {
        return Err(fatal(format!("向量模型的回应里没有数据。这个模型可能不是向量模型。\n\n{}", shorten(&value.to_string()))));
    };
    let mut items: Vec<(usize, Vec<f32>)> = list
        .iter()
        .filter_map(|d| {
            let index = d.get("index")?.as_u64()? as usize;
            let vector = d.get("embedding")?.as_array()?.iter().filter_map(Value::as_f64).map(|v| v as f32).collect();
            Some((index, vector))
        })
        .collect();
    items.sort_by_key(|(index, _)| *index);
    let vectors: Vec<Vec<f32>> = items.into_iter().map(|(_, vector)| vector).collect();
    if vectors.len() != expected {
        return Err(fatal(format!("向量模型回了 {} 条，送去的是 {expected} 条", vectors.len())));
    }
    if vectors.iter().any(Vec::is_empty) {
        return Err(fatal("向量模型回了一串空的向量".into()));
    }
    let dim = vectors[0].len();
    if vectors.iter().any(|v| v.len() != dim) {
        return Err(fatal("向量模型回的向量长短不一".into()));
    }
    Ok(vectors)
}

/// 试一下这套配置通不通：发一句最短的话，把模型的回话和用时带回来。
/// 额外参数照样带上，这样测出来的就是平时真正调用时的样子。
pub fn test_call(endpoint: &Endpoint) -> Result<TestReport, CallError> {
    let url = format!("{}/chat/completions", base(&endpoint.base_url));
    let mut body = json!({
        "model": endpoint.routing.model_name,
        "messages": [
            { "role": "system", "content": "这是连通性测试。" },
            { "role": "user", "content": "只回复两个字：通了" }
        ],
        "max_tokens": 64,
        "stream": false,
    });
    merge_extra(&mut body, endpoint);
    let timeout = Duration::from_secs(endpoint.routing.timeout_sec.max(5) as u64);
    let started = Instant::now();
    let mut tries = 1;
    // 也重试，但别太久：最多等两次
    let value = loop {
        match post_json(&url, &endpoint.api_key, &body, timeout) {
            Ok(value) => break value,
            Err(CallError::Transient(_)) if tries <= 2 => {
                std::thread::sleep(Duration::from_secs(RETRY_WAITS[tries - 1]));
                tries += 1;
            }
            Err(e) => return Err(e),
        }
    };
    let choice = value.pointer("/choices/0").cloned().unwrap_or(Value::Null);
    let reply: String =
        choice.pointer("/message/content").and_then(Value::as_str).unwrap_or("").trim().chars().take(40).collect();
    // 连是连上了，但一个字没回：多半是模型把输出额度都花在「思考」上了
    let reply = if reply.is_empty() {
        if choice.pointer("/finish_reason").and_then(Value::as_str) == Some("length") {
            "（连上了，但模型没写出回话：它把输出额度都花在思考上了。可以把最大输出 token 调大，或者关掉思考）".into()
        } else {
            "（连上了，但模型什么都没回）".into()
        }
    } else {
        reply
    };
    Ok(TestReport {
        latency_ms: started.elapsed().as_millis() as i64,
        model: value.get("model").and_then(Value::as_str).unwrap_or("").to_string(),
        reply,
        prompt_tokens: value.pointer("/usage/prompt_tokens").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// 把配置里的额外参数盖到请求上（比如智谱关掉思考的开关）
fn merge_extra(body: &mut Value, endpoint: &Endpoint) {
    if let Some(target) = body.as_object_mut() {
        for (key, value) in &endpoint.extra_json {
            target.insert(key.clone(), value.clone());
        }
    }
}

/// 试一下向量模型通不通：送一句话过去，看回几维的向量、要多久
pub fn test_embedding(endpoint: &Endpoint) -> Result<TestReport, CallError> {
    let texts = vec!["连通性测试".to_string()];
    let started = Instant::now();
    let vectors = embed(endpoint, &texts, &mut |_, _| {})?;
    Ok(TestReport {
        latency_ms: started.elapsed().as_millis() as i64,
        model: endpoint.routing.model_name.clone(),
        reply: format!("回了 {} 维的向量", vectors[0].len()),
        prompt_tokens: 0,
    })
}

/// 一次转写的结果
#[derive(Debug, Clone)]
pub struct AsrOutcome {
    pub text: String,
    pub latency_ms: i64,
}

/// multipart 表单里两个边界之间不会出现的一串字
const ASR_BOUNDARY: &str = "cheke-asr-7f3a9c1d5b";

/// 把一段 WAV 包成 multipart/form-data：一个 `model` 字段、一个 `file` 文件
fn multipart(model: &str, wav: &[u8]) -> Vec<u8> {
    let mut body: Vec<u8> = Vec::with_capacity(wav.len() + 512);
    body.extend_from_slice(
        format!(
            "--{ASR_BOUNDARY}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n\
             --{ASR_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"voice.wav\"\r\n\
             Content-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{ASR_BOUNDARY}--\r\n").as_bytes());
    body
}

/// 把一段 WAV 送去转写成字。走 OpenAI 兼容的 `audio/transcriptions`：
/// 智谱的 GLM-ASR、硅基流动的 SenseVoice、OpenAI 的 Whisper 都是这个样子，回来的是 `{"text": "…"}`。
/// 配置里的额外参数是聊天用的，这里不带
pub fn transcribe(
    endpoint: &Endpoint,
    wav: &[u8],
    on_retry: &mut dyn FnMut(&str, u64),
) -> Result<AsrOutcome, CallError> {
    let url = format!("{}/audio/transcriptions", base(&endpoint.base_url));
    let body = multipart(&endpoint.routing.model_name, wav);
    let timeout = Duration::from_secs(endpoint.routing.timeout_sec.max(5) as u64);
    let started = Instant::now();
    let (value, tries) = with_retries(endpoint.routing.retries, on_retry, || {
        let mut req = agent(timeout)
            .post(&url)
            .header("Content-Type", format!("multipart/form-data; boundary={ASR_BOUNDARY}"));
        if let Some(value) = bearer(&endpoint.api_key) {
            req = req.header("Authorization", value);
        }
        req.send(body.as_slice()).map(read).map_err(network_error).and_then(from_reply)
    })?;
    // 各家回法略有出入：OpenAI 是 {"text"}，有的套在 data 里
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| value.pointer("/data/text").and_then(Value::as_str))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            CallError::Fatal(format!(
                "转写模型没有回文字。这个模型可能不是语音识别模型。\n\n{}",
                shorten(&value.to_string())
            ))
        })?
        .to_string();
    let _ = tries;
    Ok(AsrOutcome { text, latency_ms: started.elapsed().as_millis() as i64 })
}

/// 试一下转写模型通不通：送半秒钟的一声「嘟」过去，看回不回文字、要多久
pub fn test_transcribe(endpoint: &Endpoint) -> Result<TestReport, CallError> {
    let samples: Vec<i16> = (0..8_000).map(|i| if i % 100 < 50 { 6_000 } else { 0 }).collect();
    let wav = crate::silk::wav(&crate::silk::Pcm { sample_rate: 16_000, samples });
    let outcome = transcribe(endpoint, &wav, &mut |_, _| {})?;
    Ok(TestReport {
        latency_ms: outcome.latency_ms,
        model: endpoint.routing.model_name.clone(),
        reply: format!("回的是「{}」", outcome.text.chars().take(40).collect::<String>()),
        prompt_tokens: 0,
    })
}

/// 这套配置下能用的模型，以及这一下用了多久
pub fn list_models(base_url: &str, api_key: &Option<String>) -> Result<(Vec<String>, i64), String> {
    let url = format!("{}/models", base(base_url));
    let started = Instant::now();
    let mut req = agent(Duration::from_secs(20)).get(&url);
    if let Some(value) = bearer(api_key) {
        req = req.header("Authorization", value);
    }
    let value = req
        .call()
        .map(read)
        .map_err(|e| network_error(e).message())
        .and_then(|reply| from_reply(reply).map_err(|e| e.message()))?;
    let mut models: Vec<String> = value
        .pointer("/data")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default();
    models.sort();
    Ok((models, started.elapsed().as_millis() as i64))
}

/// 模型输出里把 JSON 对象抠出来。有的模型会用 ```json …``` 包一层，有的前后带废话
pub fn extract_json_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    Some(&text[start..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_object_is_found_inside_fences_and_chatter() {
        assert_eq!(extract_json_object(r#"{"a":1}"#), Some(r#"{"a":1}"#));
        assert_eq!(extract_json_object("好的，结果如下：\n```json\n{\"a\": {\"b\": 2}}\n```\n以上。"), Some(r#"{"a": {"b": 2}}"#));
        assert_eq!(extract_json_object("没有 json"), None);
        assert_eq!(extract_json_object("} 反了 {"), None);
    }

    #[test]
    fn errors_are_sorted_into_retryable_and_fatal() {
        assert!(classify(429, r#"{"error":{"code":"1305","message":"该模型当前访问量过大"}}"#).is_fatal() == false);
        assert!(classify(503, "bad gateway").is_fatal() == false);
        assert!(classify(401, "unauthorized").is_fatal());
        assert!(classify(404, "not found").is_fatal());
        assert!(classify(429, r#"{"error":{"code":"1113","message":"您的余额不足，请充值"}}"#).is_fatal(), "余额不足是等不来的");
    }

    #[test]
    fn embedding_replies_are_sorted_by_index_and_checked() {
        let value = json!({"data": [
            {"index": 1, "embedding": [0.5, 0.25]},
            {"index": 0, "embedding": [1.0, 0.0]}
        ]});
        let vectors = parse_embeddings(&value, 2).unwrap();
        assert_eq!(vectors, vec![vec![1.0, 0.0], vec![0.5, 0.25]], "按 index 排回去");

        assert!(parse_embeddings(&json!({"choices": []}), 1).unwrap_err().message().contains("不是向量模型"));
        assert!(parse_embeddings(&value, 3).unwrap_err().message().contains("2 条"));
        assert!(parse_embeddings(&json!({"data": [{"index": 0, "embedding": []}]}), 1).is_err());
        assert!(parse_embeddings(
            &json!({"data": [{"index": 0, "embedding": [1.0]}, {"index": 1, "embedding": [1.0, 2.0]}]}),
            2
        ).is_err(), "长短不一的要报错");
    }

    #[test]
    fn streamed_replies_are_read_line_by_line() {
        let mut outcome = StreamOutcome::default();
        let lines = [
            ": keep-alive",
            "",
            r#"data: {"choices":[{"delta":{"role":"assistant","content":""},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"content":"张师傅"},"finish_reason":null}]}"#,
            "data: {\"choices\":[{\"delta\":{\"content\":\"，上回您说\"},\"finish_reason\":null}]}",
            r#"data: {"choices":[{"delta":{"content":"想要白色的"},"finish_reason":"stop"}]}"#,
            r#"data: {"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":9}}"#,
            "data: [DONE]",
        ];
        let pieces: Vec<String> = lines.iter().filter_map(|l| sse_piece(l, &mut outcome)).collect();
        assert_eq!(pieces, vec!["张师傅", "，上回您说", "想要白色的"]);
        assert_eq!(outcome.content, "张师傅，上回您说想要白色的");
        assert_eq!((outcome.prompt_tokens, outcome.completion_tokens), (120, 9));
        assert_eq!(outcome.finish_reason, "stop");

        // 第一块就带整条 message 的也认
        let mut whole = StreamOutcome::default();
        let piece = sse_piece(r#"data: {"choices":[{"message":{"content":"一口气写完"},"finish_reason":"stop"}]}"#, &mut whole).unwrap();
        assert_eq!(piece, "一口气写完");
        assert_eq!(whole.content, "一口气写完");
    }

    #[test]
    fn a_wav_goes_out_as_a_multipart_form() {
        let body = multipart("glm-asr-2512", b"RIFFxxxx");
        let text = String::from_utf8_lossy(&body).to_string();
        assert!(text.starts_with("--cheke-asr-7f3a9c1d5b\r\n"));
        assert!(text.contains("name=\"model\"\r\n\r\nglm-asr-2512\r\n"), "{text}");
        assert!(text.contains("name=\"file\"; filename=\"voice.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFxxxx\r\n"));
        assert!(text.ends_with("--cheke-asr-7f3a9c1d5b--\r\n"));
    }

    #[test]
    fn an_empty_answer_that_ran_out_of_length_is_explained() {
        let value = json!({"choices": [{"message": {"content": ""}, "finish_reason": "length"}], "usage": {}});
        let e = parse_chat(value).unwrap_err();
        assert!(e.message().contains("输出上限"));
    }
}
