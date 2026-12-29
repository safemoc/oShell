use crate::system::credentials::Secret;
use futures_util::{Sink, SinkExt};
use reqwest::{Client, StatusCode, Url, header::HeaderValue};
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub(super) use crate::config::DEFAULT_AI_MODEL as DEFAULT_MODEL;
const ENDPOINT: &str = "https://api.openai.com/v1/chat/completions";
const MAX_RESPONSE_BYTES: usize = 192 * 1024;
const MAX_STREAM_BYTES: usize = 2 * 1024 * 1024;
const KEYRING_SERVICE: &str = crate::system::PROFILE.ai_service;
const KEYRING_ACCOUNT: &str = "openai-api-key";
const KEYRING_ERROR: &str = "无法访问系统钥匙串。请检查系统凭据服务。";
pub(super) const PROMPT_LIMIT: usize = 12 * 1024;
const HISTORY_LIMIT: usize = 64 * 1024;
const MAX_TURNS: usize = 16;

#[derive(Clone, Serialize)]
pub(super) struct Turn {
    pub role: &'static str,
    pub content: String,
}

#[derive(Serialize)]
struct Request {
    model: String,
    max_tokens: u32,
    stream: bool,
    messages: Vec<Turn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    Delta(String),
    Finished(Result<bool, &'static str>), // true: reached model output limit
}

#[derive(Deserialize)]
struct StreamResponse {
    choices: Vec<StreamChoice>,
}

#[derive(Deserialize)]
struct StreamChoice {
    delta: StreamDelta,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct StreamDelta {
    content: Option<String>,
}

#[derive(Default)]
struct SseDecoder {
    buffer: Vec<u8>,
    data: Vec<u8>,
    wire_bytes: usize,
    response_bytes: usize,
    finish_reason: Option<bool>,
    done: bool,
}

impl SseDecoder {
    fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, &'static str> {
        self.wire_bytes = self.wire_bytes.saturating_add(chunk.len());
        if self.wire_bytes > MAX_STREAM_BYTES {
            return Err("模型响应超出大小限制。");
        }
        self.buffer.extend_from_slice(chunk);
        let mut deltas = Vec::new();
        while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            let mut raw: Vec<u8> = self.buffer.drain(..=end).collect();
            raw.pop();
            if raw.last() == Some(&b'\r') {
                raw.pop();
            }
            if raw.is_empty() && !self.data.is_empty() {
                let data = std::mem::take(&mut self.data);
                if self.done {
                    break;
                }
                if data == b"[DONE]" {
                    self.done = true;
                    break;
                }
                let response: StreamResponse =
                    serde_json::from_slice(&data).map_err(|_| "无法解析模型流式响应。")?;
                for choice in response.choices.into_iter().take(1) {
                    if let Some(delta) = choice.delta.content {
                        self.response_bytes = self.response_bytes.saturating_add(delta.len());
                        if self.response_bytes > MAX_RESPONSE_BYTES {
                            return Err("模型响应超出大小限制。");
                        }
                        if !delta.is_empty() {
                            deltas.push(delta);
                        }
                    }
                    if let Some(reason) = choice.finish_reason {
                        self.finish_reason = match reason.as_str() {
                            "stop" => Some(false),
                            "length" => Some(true),
                            _ => return Err("模型响应未正常完成，请调整提问后重试。"),
                        };
                    }
                }
            } else if let Some(data) = raw.strip_prefix(b"data:") {
                let data = data.strip_prefix(b" ").unwrap_or(data);
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data.extend_from_slice(data);
            }
        }
        Ok(deltas)
    }

    fn result(&self) -> Result<bool, &'static str> {
        if !self.done {
            return Err("模型连接提前结束，已保留收到的部分回复。");
        }
        if self.response_bytes == 0 {
            return Err("模型未返回文本。");
        }
        self.finish_reason.ok_or("模型未提供正常结束状态。")
    }
}

pub(super) fn valid_model(model: &str) -> bool {
    !model.is_empty() && model.len() <= 200
        && !model.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub(super) fn endpoint(base_url: &str) -> Result<Url, &'static str> {
    let base_url = base_url.trim();
    let mut url = Url::parse(base_url)
        .map_err(|_| "请输入有效的兼容接口 Base URL。")?;
    if base_url.len() > 1000
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || base_url.chars().any(char::is_whitespace)
        || base_url.split("://").nth(1).is_some_and(|part| part.split('/').next().is_some_and(|host| host.contains('@')))
    {
        return Err("Base URL 不能包含账号密码、查询参数或片段。");
    }
    if !matches!(url.scheme(), "https") && !(url.scheme() == "http" && loopback(&url)) {
        return Err("远程模型接口须使用 HTTPS；本地回环地址可使用 HTTP。");
    }
    let path = url.path().trim_end_matches('/');
    if !path.ends_with("/chat/completions") {
        let path = format!("{path}/chat/completions");
        url.set_path(&path);
    } else if url.path() != path {
        let path = path.to_owned();
        url.set_path(&path);
    }
    Ok(url)
}

pub(super) fn loopback(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

fn key_account(endpoint: &Url) -> String {
    // Preserve the original system-keyring entry, and never reuse it for a different endpoint.
    if endpoint.as_str() == ENDPOINT {
        KEYRING_ACCOUNT.into()
    } else {
        format!("compatible-{:x}", Sha256::digest(endpoint.as_str()))
    }
}

pub(super) async fn saved_key(endpoint: Url) -> Result<bool, &'static str> {
    tokio::task::spawn_blocking(move || load_key(&endpoint).map(|key| key.is_some()))
        .await
        .map_err(|_| KEYRING_ERROR)?
}

pub(super) async fn change_key(endpoint: Url, secret: Option<Secret>) -> Result<bool, &'static str> {
    tokio::task::spawn_blocking(move || {
        let entry =
            keyring::Entry::new(KEYRING_SERVICE, &key_account(&endpoint)).map_err(|_| KEYRING_ERROR)?;
        if let Some(secret) = secret {
            if !valid_key(secret.expose()) {
                return Err("请输入有效的服务商 API Key，不能包含空格。");
            }
            entry
                .set_password(secret.expose())
                .map_err(|_| KEYRING_ERROR)?;
            Ok(true)
        } else {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(false),
                Err(_) => Err(KEYRING_ERROR),
            }
        }
    })
    .await
    .map_err(|_| KEYRING_ERROR)?
}

fn load_key(endpoint: &Url) -> Result<Option<Secret>, &'static str> {
    match keyring::Entry::new(KEYRING_SERVICE, &key_account(endpoint))
        .map_err(|_| KEYRING_ERROR)?
        .get_password()
    {
        Ok(secret) => Ok(Some(Secret::new(secret))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(KEYRING_ERROR),
    }
}

fn valid_key(value: &str) -> bool {
    !value.is_empty() && value.len() <= 512 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

pub(super) fn history(turns: &[Turn], prompt: &str) -> Vec<Turn> {
    let mut size = prompt.len();
    let mut start = turns.len();
    // Conversation state stores completed user/reply pairs only. Keep whole pairs.
    for pair in turns.rchunks_exact(2).take(MAX_TURNS - 1) {
        size += pair.iter().map(|item| item.content.len()).sum::<usize>();
        if size > HISTORY_LIMIT {
            break;
        }
        start -= 2;
    }
    let mut messages = turns[start..].to_vec();
    messages.push(Turn {
        role: "user",
        content: prompt.into(),
    });
    messages
}

fn client(endpoint: &Url) -> Result<Client, &'static str> {
    Client::builder()
        .https_only(endpoint.scheme() == "https")
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| "无法初始化安全连接。")
}

async fn credentials(endpoint: &Url) -> Result<Option<HeaderValue>, &'static str> {
    let target = endpoint.clone();
    let result = tokio::task::spawn_blocking(move || load_key(&target))
        .await
        .map_err(|_| KEYRING_ERROR)?;
    match result {
        Ok(Some(secret)) => Ok(Some(authorization(&secret)?)),
        Ok(None) | Err(_) if loopback(endpoint) => Ok(None),
        Ok(None) => Err("尚未保存 API Key。请在设置 → 基础 → AI 助手设置中配置。"),
        Err(error) => Err(error),
    }
}

fn authorization(secret: &Secret) -> Result<HeaderValue, &'static str> {
    if !valid_key(secret.expose()) {
        return Err("钥匙串中的 API Key 格式无效，请重新保存。");
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {}", secret.expose()))
        .map_err(|_| "API Key 格式无效。")?;
    value.set_sensitive(true);
    Ok(value)
}

pub(super) async fn reply<S>(
    endpoint: Url,
    system: &'static str,
    model: String,
    messages: Vec<Turn>,
    updates: &mut S,
) -> Result<bool, &'static str>
where
    S: Sink<Event> + Unpin,
{
    let authorization = credentials(&endpoint).await?;
    reply_at(endpoint, authorization, system, model, messages, updates).await
}

async fn reply_at<S>(
    endpoint: Url,
    authorization: Option<HeaderValue>,
    system: &'static str,
    model: String,
    messages: Vec<Turn>,
    updates: &mut S,
) -> Result<bool, &'static str>
where
    S: Sink<Event> + Unpin,
{
    let client = client(&endpoint)?;
    let mut wire_messages = Vec::with_capacity(messages.len() + 1);
    wire_messages.push(Turn {
        role: "system",
        content: system.to_owned(),
    });
    wire_messages.extend(messages);
    let request = Request {
        model,
        max_tokens: 2048,
        stream: true,
        messages: wire_messages,
    };
    send(&client, endpoint.as_str(), authorization, request, updates).await
}

async fn send<S>(
    client: &Client,
    endpoint: &str,
    authorization: Option<HeaderValue>,
    request: Request,
    updates: &mut S,
) -> Result<bool, &'static str>
where
    S: Sink<Event> + Unpin,
{
    let builder = client.post(endpoint);
    let builder = match authorization {
        Some(value) => builder.header("Authorization", value),
        None => builder,
    };
    let mut response = builder
        .json(&request)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_message(status));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_STREAM_BYTES as u64)
    {
        return Err("模型响应超出大小限制。");
    }
    let mut decoder = SseDecoder::default();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        for delta in decoder.push(&chunk)? {
            updates
                .send(Event::Delta(delta))
                .await
                .map_err(|_| "回复已停止。")?;
        }
        if decoder.done {
            break;
        }
    }
    decoder.result()
}

#[derive(Deserialize)]
struct HarnessResponse {
    choices: Vec<HarnessChoice>,
}

#[derive(Deserialize)]
struct HarnessChoice {
    message: HarnessResponseMessage,
    finish_reason: String,
}

#[derive(Deserialize)]
struct HarnessResponseMessage {
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<super::harness::Call>,
}

pub(super) async fn harness_reply(
    endpoint: Url,
    model: String,
    messages: Vec<serde_json::Value>,
    tools: Vec<serde_json::Value>,
) -> Result<super::harness::Round, &'static str> {
    let authorization = credentials(&endpoint).await?;
    let client = client(&endpoint)?;
    harness_send(&client, endpoint.as_str(), authorization, model, messages, tools).await
}

pub(super) async fn harness_send(
    client: &Client,
    endpoint: &str,
    authorization: Option<HeaderValue>,
    model: String,
    messages: Vec<serde_json::Value>,
    tools: Vec<serde_json::Value>,
) -> Result<super::harness::Round, &'static str> {
    use serde_json::json;
    let mut request = json!({"model":model,"max_tokens":2048,"stream":false,"messages":messages});
    if !tools.is_empty() {
        request["tools"] = json!(tools);
        request["tool_choice"] = json!("auto");
        request["parallel_tool_calls"] = json!(false);
    }
    let builder = client.post(endpoint);
    let builder = match authorization {
        Some(value) => builder.header("Authorization", value),
        None => builder,
    };
    let mut response = builder
        .json(&request)
        .send()
        .await
        .map_err(network_error)?;
    if !response.status().is_success() {
        return Err(status_message(response.status()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("模型响应超出大小限制。");
        }
        body.extend_from_slice(&chunk);
    }
    let reply: HarnessResponse =
        serde_json::from_slice(&body).map_err(|_| "无法解析模型工具响应。")?;
    let choice = reply.choices.into_iter().next().ok_or("模型未返回响应。")?;
    let text = choice.message.content.unwrap_or_default();
    let mut calls = choice.message.tool_calls;
    if calls.len() > 1 {
        return Err("模型返回了多个并行工具请求，已拒绝执行。");
    }
    if calls.iter().any(|call| !call.valid_wire()) {
        return Err("模型工具请求格式或大小无效，未执行。");
    }
    match (&choice.finish_reason[..], calls.len()) {
        ("tool_calls", 1) => Ok(super::harness::Round {
            text,
            call: calls.pop(),
            limited: false,
        }),
        ("stop", 0) => Ok(super::harness::Round {
            text,
            call: None,
            limited: false,
        }),
        ("length", 0) => Ok(super::harness::Round {
            text,
            call: None,
            limited: true,
        }),
        _ => Err("模型工具请求未完整结束，未执行。"),
    }
}

fn network_error(error: reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "模型接口请求超时，未自动重试。"
    } else {
        "无法连接模型接口，请检查网络。"
    }
}

fn status_message(status: StatusCode) -> &'static str {
    match status.as_u16() {
        400 | 404 => "模型接口未接受请求，请检查所选模型和配置。",
        401 | 403 => "模型接口未授权，请检查 API Key 和模型权限。",
        402 => "模型服务账户余额不足，请检查账单。",
        429 => "模型接口请求频率或额度受限，请稍后再试。",
        500..=599 => "模型服务暂不可用，未自动重试。",
        _ => "模型接口拒绝了请求。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_history_keeps_complete_pairs() {
        let turns = [
            Turn {
                role: "user",
                content: "a".repeat(HISTORY_LIMIT),
            },
            Turn {
                role: "assistant",
                content: "old".into(),
            },
            Turn {
                role: "user",
                content: "new".into(),
            },
            Turn {
                role: "assistant",
                content: "answer".into(),
            },
        ];
        let sent = history(&turns, "next");
        assert_eq!(
            sent.iter()
                .map(|turn| (turn.role, turn.content.as_str()))
                .collect::<Vec<_>>(),
            [("user", "new"), ("assistant", "answer"), ("user", "next")]
        );
    }

    #[test]
    fn streamed_response_handles_fragmented_utf8_and_crlf() {
        let mut parser = SseDecoder::default();
        let wire = concat!(
            ": keep-alive\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"你\"},\"finish_reason\":null}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"好\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let mut chunks = Vec::new();
        for piece in wire.as_bytes().chunks(3) {
            chunks.extend(parser.push(piece).unwrap());
        }
        assert_eq!(chunks, ["你", "好"]);
        assert_eq!(parser.result(), Ok(false));
    }

    #[test]
    fn premature_eof_and_output_limit_are_distinguished() {
        let mut parser = SseDecoder::default();
        assert_eq!(parser.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"draft\"},\"finish_reason\":null}]}\n\n").unwrap(), ["draft"]);
        assert!(parser.result().is_err());
        parser.push(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n").unwrap();
        assert_eq!(parser.result(), Ok(true));
    }

    #[test]
    fn request_contains_only_explicit_text_history_and_configuration() {
        let request = Request {
            model: DEFAULT_MODEL.into(),
            max_tokens: 2048,
            stream: true,
            messages: vec![
                Turn {
                    role: "system",
                    content: "local instruction".into(),
                },
                Turn {
                    role: "user",
                    content: "my input".into(),
                },
            ],
        };
        let data = serde_json::to_value(request).unwrap();
        assert_eq!(data.as_object().unwrap().len(), 4);
        assert_eq!(data["stream"], true);
        assert_eq!(data["messages"][0]["role"], "system");
        assert_eq!(data["messages"][0]["content"], "local instruction");
        assert_eq!(data["messages"][1]["role"], "user");
        assert_eq!(data["messages"][1]["content"], "my input");
        assert!(data.get("tools").is_none());
    }

    #[test]
    fn mock_http_transport_posts_the_expected_request() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/some-provider/v1/", listener.local_addr().unwrap());
        let model = "vendor/NonOpenAI:latest";
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            {
                let mut reader = BufReader::new(&mut stream);
                let mut raw = String::new();
                reader.read_line(&mut raw).unwrap();
                assert_eq!(raw.trim(), "POST /some-provider/v1/chat/completions HTTP/1.1");
                let mut wire_auth = String::new();
                let mut length = 0;
                loop {
                    raw.clear();
                    reader.read_line(&mut raw).unwrap();
                    if raw.trim().is_empty() {
                        break;
                    }
                    let (name, value) = raw.split_once(':').unwrap();
                    match name.to_ascii_lowercase().as_str() {
                        "authorization" => wire_auth = value.trim().to_owned(),
                        "content-length" => length = value.trim().parse::<usize>().unwrap(),
                        _ => {}
                    }
                }
                assert_eq!(wire_auth, "Bearer test-only-not-a-key");
                assert!(length > 0 && length < 4096);
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(json["model"], model);
                assert_eq!(json["stream"], true);
                assert_eq!(json["messages"][0]["role"], "system");
                assert_eq!(json["messages"][0]["content"], "local instruction");
                assert_eq!(json["messages"][1]["content"], "explicit text");
                assert!(json.get("tools").is_none());
                assert!(
                    std::str::from_utf8(&bytes)
                        .unwrap()
                        .find(&wire_auth)
                        .is_none()
                );
            }
            let body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"mock model reply\"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            ).as_bytes();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime.block_on(async {
            let endpoint = endpoint(&url).unwrap();
            let (mut tx, mut rx) = iced::futures::channel::mpsc::channel(8);
            let result = reply_at(
                endpoint,
                Some(HeaderValue::from_static("Bearer test-only-not-a-key")),
                "local instruction",
                model.into(),
                vec![Turn { role: "user", content: "explicit text".into() }],
                &mut tx,
            )
            .await;
            drop(tx);
            use futures_util::StreamExt;
            let events: Vec<_> = rx.by_ref().collect().await;
            (result, events)
        });
        server.join().unwrap();
        assert_eq!(
            result,
            (Ok(false), vec![Event::Delta("mock model reply".into())])
        );
    }

    #[test]
    fn harness_reply_uses_configured_endpoint_and_custom_model() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let configured_base = format!("http://{}/another/compatible/v2", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "POST /another/compatible/v2/chat/completions HTTP/1.1");
            let mut size = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                let (key, value) = line.split_once(':').unwrap();
                if key.eq_ignore_ascii_case("content-length") {
                    size = value.trim().parse::<usize>().unwrap();
                }
            }
            assert!((1..4096).contains(&size));
            let mut body = vec![0; size];
            reader.read_exact(&mut body).unwrap();
            let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(req["model"], "vendor/agent-model:latest");
            assert_eq!(req["stream"], false);
            assert_eq!(req["messages"][0]["content"], "test");
            assert_eq!(req["tools"][0]["function"]["name"], "fixture");
            let body = r#"{"choices":[{"message":{"content":"mock agent reply"},"finish_reason":"stop"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let result = runtime.block_on(harness_reply(
            endpoint(&configured_base).unwrap(),
            "vendor/agent-model:latest".into(),
            vec![serde_json::json!({"role":"user","content":"test"})],
            vec![serde_json::json!({"type":"function","function":{"name":"fixture"}})],
        ));
        server.join().unwrap();
        let round = result.unwrap();
        assert_eq!(round.text, "mock agent reply");
        assert!(round.call.is_none());
    }

    #[test]
    fn custom_paths_and_credentials_are_scoped_without_falling_back_to_openai() {
        let official = endpoint(crate::config::DEFAULT_AI_BASE_URL).unwrap();
        assert_eq!(official.as_str(), ENDPOINT);
        assert_eq!(key_account(&official), KEYRING_ACCOUNT);
        let custom = endpoint("https://example.invalid/api/compat/v2/").unwrap();
        assert_eq!(custom.as_str(), "https://example.invalid/api/compat/v2/chat/completions");
        assert_eq!(custom, endpoint(custom.as_str()).unwrap());
        assert_ne!(key_account(&custom), KEYRING_ACCOUNT);
        assert_ne!(key_account(&custom), key_account(&endpoint("https://example.invalid/proxy/v3").unwrap()));
        assert!(endpoint("http://[::1]:11434/v1").is_ok());
        assert!(endpoint("http://127.0.0.1:11434/v1").is_ok());
        assert!(endpoint("http://example.invalid/v1").is_err());
        assert!(endpoint("https://user:password@example.invalid/v1").is_err());
        assert!(endpoint("https://example.invalid/v1?token=leak").is_err());
        assert!(endpoint("https://example.invalid/v1#frag").is_err());
    }

    #[test]
    fn credentials_and_models_are_validated() {
        assert!(valid_key("test-not-a-live-key"));
        assert!(!valid_key("fake\nheader"));
        assert!(!valid_key("fake key"));
        assert!(valid_model(DEFAULT_MODEL));
        assert!(valid_model("vendor/NonOpenAI:latest"));
        assert!(!valid_model("sent via /bad"));
    }
}
