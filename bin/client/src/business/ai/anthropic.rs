use crate::system::credentials::Secret;
use reqwest::{Client, StatusCode, header::HeaderValue};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub(super) const DEFAULT_MODEL: &str = "claude-haiku-5-5";
const ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2026-10-21";
const MAX_RESPONSE_BYTES: usize = 192 * 1024;
const KEYRING_SERVICE: &str = crate::system::PROFILE.ai_service;
const KEYRING_ACCOUNT: &str = "anthropic-api-key";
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
    system: &'static str,
    messages: Vec<Turn>,
}

#[derive(Deserialize)]
struct Response {
    content: Vec<Block>,
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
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
                return Err("请输入有效的 Anthropic API Key，不能包含空格。");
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

pub(super) async fn reply(
    system: &'static str,
    model: String,
    messages: Vec<Turn>,
) -> Result<String, &'static str> {
    let secret = tokio::task::spawn_blocking(load_key)
        .await
        .map_err(|_| KEYRING_ERROR)??
        .ok_or("尚未保存 Anthropic API Key。请在 AI 选项中设置。")?;
    if !valid_key(secret.expose()) {
        return Err("钥匙串中的 API Key 格式无效，请重新保存。");
    }
    let mut key = HeaderValue::from_str(secret.expose()).map_err(|_| "API Key 格式无效。")?;
    key.set_sensitive(true);
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| "无法初始化安全连接。")?;
    let request = Request {
        model,
        max_tokens: 2048,
        system,
        messages,
    };
    send(&client, ENDPOINT, key, request).await
}

async fn send(
    client: &Client,
    endpoint: &str,
    key: HeaderValue,
    request: Request,
) -> Result<String, &'static str> {
    let mut response = client
        .post(endpoint)
        .header("x-api-key", key)
        .header("anthropic-version", VERSION)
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
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err("模型响应超出大小限制。");
    }
    let mut payload = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if payload.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("模型响应超出大小限制。");
        }
        payload.extend_from_slice(&chunk);
    }
    decode(&payload)
}

fn decode(payload: &[u8]) -> Result<String, &'static str> {
    let message: Response = serde_json::from_slice(payload).map_err(|_| "无法解析模型响应。")?;
    let text = message
        .content
        .into_iter()
        .filter(|block| block.kind == "text")
        .filter_map(|block| block.text)
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        Err("模型未返回文本。")
    } else {
        Ok(text)
    }
}

fn network_error(error: reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "Anthropic 请求超时，未自动重试。"
    } else {
        "无法连接 Anthropic，请检查网络。"
    }
}

fn status_message(status: StatusCode) -> &'static str {
    match status.as_u16() {
        400 | 404 => "Anthropic 未接受请求，请检查所选模型和配置。",
        401 | 403 => "Anthropic 未授权，请检查 API Key 和模型权限。",
        402 => "Anthropic 账户的余额或计费状态异常。",
        429 => "Anthropic 请求受限，请稍后再试。",
        500..=599 => "Anthropic 服务暂不可用，未自动重试。",
        _ => "Anthropic 拒绝了请求。",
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
    fn mocked_api_response_reads_text_without_invoking_tools() {
        assert_eq!(decode(br#"{"content":[{"type":"tool_use","input":{"shell":"ignored"}},{"type":"text","text":"answer"}]}"#), Ok("answer".into()));
        assert!(decode(br#"{"content":[{"type":"tool_use"}]}"#).is_err());
        assert!(decode(br#"not-json"#).is_err());
    }

    #[test]
    fn request_contains_only_explicit_text_history_and_configuration() {
        let request = Request {
            model: DEFAULT_MODEL.into(),
            max_tokens: 2048,
            system: "local instruction",
            messages: history(&[], "my input"),
        };
        let data = serde_json::to_value(request).unwrap();
        assert_eq!(data.as_object().unwrap().len(), 4);
        assert_eq!(data["messages"][0]["content"], "my input");
        assert!(data.get("tools").is_none());
    }

    #[test]
    fn mock_http_transport_posts_the_expected_request() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/messages", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            {
                let mut reader = BufReader::new(&mut stream);
                let mut raw = String::new();
                reader.read_line(&mut raw).unwrap();
                assert_eq!(raw.trim(), "POST /v1/messages HTTP/1.1");
                let mut wire_key = String::new();
                let mut wire_version = String::new();
                let mut length = 0;
                loop {
                    raw.clear();
                    reader.read_line(&mut raw).unwrap();
                    if raw.trim().is_empty() {
                        break;
                    }
                    let (name, value) = raw.split_once(':').unwrap();
                    match name.to_ascii_lowercase().as_str() {
                        "x-api-key" => wire_key = value.trim().to_owned(),
                        "anthropic-version" => wire_version = value.trim().to_owned(),
                        "content-length" => length = value.trim().parse::<usize>().unwrap(),
                        _ => {}
                    }
                }
                assert_eq!(wire_key, "test-only-not-a-key");
                assert_eq!(wire_version, VERSION);
                assert!(length > 0 && length < 4096);
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(json["messages"][0]["content"], "explicit text");
                assert!(json.get("tools").is_none());
                assert!(
                    std::str::from_utf8(&bytes)
                        .unwrap()
                        .find(&wire_key)
                        .is_none()
                );
            }
            let body = br#"{"content":[{"type":"text","text":"mock model reply"}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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
                system: "local instruction",
                messages: history(&[], "explicit text"),
            };
            send(
                &client,
                &url,
                HeaderValue::from_static("test-only-not-a-key"),
                request,
            )
            .await
        });
        server.join().unwrap();
        assert_eq!(result, Ok("mock model reply".into()));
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
