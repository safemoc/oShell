use crate::system::credentials::Secret;
use futures_util::{Sink, SinkExt};
use reqwest::{Client, StatusCode, header::HeaderValue};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub(super) const DEFAULT_MODEL: &str = "gpt-4o-mini";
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
    !model.is_empty()
        && model.len() <= 100
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub(super) async fn saved_key() -> Result<bool, &'static str> {
    tokio::task::spawn_blocking(|| load_key().map(|key| key.is_some()))
        .await
        .map_err(|_| KEYRING_ERROR)?
}

pub(super) async fn change_key(secret: Option<Secret>) -> Result<bool, &'static str> {
    tokio::task::spawn_blocking(move || {
        let entry =
            keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT).map_err(|_| KEYRING_ERROR)?;
        if let Some(secret) = secret {
            if !valid_key(secret.expose()) {
                return Err("请输入有效的 OpenAI API Key，不能包含空格。");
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

fn load_key() -> Result<Option<Secret>, &'static str> {
    match keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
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

pub(super) async fn reply<S>(
    system: &'static str,
    model: String,
    messages: Vec<Turn>,
    updates: &mut S,
) -> Result<bool, &'static str>
where
    S: Sink<Event> + Unpin,
{
    let secret = tokio::task::spawn_blocking(load_key)
        .await
        .map_err(|_| KEYRING_ERROR)??
        .ok_or("尚未保存 OpenAI API Key。请在 AI 选项中设置。")?;
    if !valid_key(secret.expose()) {
        return Err("钥匙串中的 API Key 格式无效，请重新保存。");
    }
    let mut authorization = HeaderValue::from_str(&format!("Bearer {}", secret.expose()))
        .map_err(|_| "API Key 格式无效。")?;
    authorization.set_sensitive(true);
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| "无法初始化安全连接。")?;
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
    send(&client, ENDPOINT, authorization, request, updates).await
}

async fn send<S>(
    client: &Client,
    endpoint: &str,
    authorization: HeaderValue,
    request: Request,
    updates: &mut S,
) -> Result<bool, &'static str>
where
    S: Sink<Event> + Unpin,
{
    let mut response = client
        .post(endpoint)
        .header("Authorization", authorization)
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
    model: String,
    messages: Vec<serde_json::Value>,
    tools: Vec<serde_json::Value>,
) -> Result<super::harness::Round, &'static str> {
    let secret = tokio::task::spawn_blocking(load_key)
        .await
        .map_err(|_| KEYRING_ERROR)??
        .ok_or("尚未保存 OpenAI API Key。请在 AI 选项中设置。")?;
    if !valid_key(secret.expose()) {
        return Err("钥匙串中的 API Key 格式无效，请重新保存。");
    }
    let mut authorization = HeaderValue::from_str(&format!("Bearer {}", secret.expose()))
        .map_err(|_| "API Key 格式无效。")?;
    authorization.set_sensitive(true);
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| "无法初始化安全连接。")?;
    harness_send(&client, ENDPOINT, authorization, model, messages, tools).await
}

pub(super) async fn harness_send(
    client: &Client,
    endpoint: &str,
    authorization: HeaderValue,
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
    let mut response = client
        .post(endpoint)
        .header("Authorization", authorization)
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
        "OpenAI 请求超时，未自动重试。"
    } else {
        "无法连接 OpenAI，请检查网络。"
    }
}

fn status_message(status: StatusCode) -> &'static str {
    match status.as_u16() {
        400 | 404 => "OpenAI 未接受请求，请检查所选模型和配置。",
        401 | 403 => "OpenAI 未授权，请检查 API Key 和模型权限。",
        402 => "OpenAI 账户余额不足，请检查账单。",
        429 => "OpenAI 请求频率或额度受限，请稍后再试。",
        500..=599 => "OpenAI 服务暂不可用，未自动重试。",
        _ => "OpenAI 拒绝了请求。",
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
        let url = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            {
                let mut reader = BufReader::new(&mut stream);
                let mut raw = String::new();
                reader.read_line(&mut raw).unwrap();
                assert_eq!(raw.trim(), "POST /v1/chat/completions HTTP/1.1");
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
                assert_eq!(json["model"], DEFAULT_MODEL);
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
            let client = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap();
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
                        content: "explicit text".into(),
                    },
                ],
            };
            let (mut tx, mut rx) = iced::futures::channel::mpsc::channel(8);
            let result = send(
                &client,
                &url,
                HeaderValue::from_static("Bearer test-only-not-a-key"),
                request,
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
    fn credentials_and_models_are_validated() {
        assert!(valid_key("test-not-a-live-key"));
        assert!(!valid_key("fake\nheader"));
        assert!(!valid_key("fake key"));
        assert!(valid_model(DEFAULT_MODEL));
        assert!(!valid_model("sent via /bad"));
    }
}
