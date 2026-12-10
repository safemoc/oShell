use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, CredentialResponse, Ristretto255,
    TripleDh, rand::rngs::OsRng,
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

use crate::system::credentials::Secret;

struct Suite;
impl CipherSuite for Suite {
    type OprfCs = Ristretto255;
    type KeyExchange = TripleDh<Ristretto255, sha2::Sha512>;
    type Ksf = argon2::Argon2<'static>;
}

#[derive(Serialize)]
struct StartRequest {
    request: String,
}
#[derive(Deserialize)]
struct StartReply {
    id: String,
    response: String,
}
#[derive(Serialize)]
struct FinishRequest {
    id: String,
    request: String,
}
#[derive(Deserialize)]
struct FinishReply {
    token: String,
}

const MAX_REPLY: usize = 12 * 1024;

pub(super) fn endpoint(address: &str) -> Result<Url, String> {
    let mut url = Url::parse(address.trim()).map_err(|_| "请输入有效的 HTTPS 服务器地址。")?;
    if url.scheme() != "https"
        || url.host().is_none()
        || url.cannot_be_a_base()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("仅接受 HTTPS 地址，不允许包含账号、密码、查询参数或片段。".into());
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

pub(super) async fn verify(endpoint: Url, phrase: Secret) -> Result<(), String> {
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| "无法启动 HTTPS 验证。")?;
    handshake(&client, endpoint, phrase).await
}

async fn handshake(client: &Client, endpoint: Url, phrase: Secret) -> Result<(), String> {
    let first = ClientLogin::<Suite>::start(&mut OsRng, phrase.expose().as_bytes())
        .map_err(|_| "无法启动短语验证。")?;
    let start = endpoint
        .join("v1/auth/start")
        .map_err(|_| "认证地址无效。")?;
    let reply: StartReply = request(
        client,
        start,
        &StartRequest {
            request: URL_SAFE_NO_PAD.encode(first.message.serialize()),
        },
    )
    .await?;
    if reply.id.is_empty() || reply.id.len() > 256 {
        return Err("同步服务器返回了无效的验证编号。".into());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(reply.response.as_bytes())
        .map_err(|_| "同步服务器的验证响应格式无效。")?;
    let challenge = CredentialResponse::<Suite>::deserialize(&bytes)
        .map_err(|_| "同步服务器的认证协议或响应格式不匹配。")?;
    let mut finished = tokio::task::spawn_blocking(move || {
        first.state.finish(
            &mut OsRng,
            phrase.expose().as_bytes(),
            challenge,
            ClientLoginFinishParameters::default(),
        )
    })
    .await
    .map_err(|_| "短语验证未完成。")?
    .map_err(|_| "短语不正确，或与服务器的注册配置不匹配。")?;
    finished.export_key.zeroize();
    finished.session_key.zeroize();
    let finish = endpoint
        .join("v1/auth/finish")
        .map_err(|_| "认证地址无效。")?;
    let ready: FinishReply = request(
        client,
        finish,
        &FinishRequest {
            id: reply.id,
            request: URL_SAFE_NO_PAD.encode(finished.message.serialize()),
        },
    )
    .await?;
    let token = Zeroizing::new(ready.token);
    if token.is_empty() || token.len() > 4096 {
        return Err("同步服务器返回了无效的临时凭据。".into());
    }
    // Verification only: drop the opaque export/session keys and the bearer token without saving.
    Ok(())
}

async fn request<Out: DeserializeOwned>(
    client: &Client,
    url: Url,
    payload: &impl Serialize,
) -> Result<Out, String> {
    let mut response = client
        .post(url)
        .json(payload)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                "连接或验证超时。".to_owned()
            } else {
                "无法连接同步服务，请检查地址、网络或 HTTPS 证书。".to_owned()
            }
        })?;
    match response.status() {
        StatusCode::TOO_MANY_REQUESTS => {
            if let Some(seconds) = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
            {
                return Err(format!(
                    "验证次数过多，请约 {} 分钟后重试。",
                    seconds.div_ceil(60).max(1)
                ));
            }
            return Err("验证次数过多，请等待服务器限流解除。".into());
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Err("短语验证失败或已过期，请重新输入。".into());
        }
        status if !status.is_success() => {
            return Err(format!(
                "同步服务器无法完成验证（HTTP {}）。",
                status.as_u16()
            ));
        }
        _ => {}
    }
    let mut body = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| "无法读取验证结果。")? {
        if body.len().saturating_add(chunk.len()) > MAX_REPLY {
            return Err("同步服务器的验证结果超过大小限制。".into());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| "同步服务器的验证结果格式无效。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires an isolated local oshell-server fixture"]
    fn desktop_verification_matches_real_server() {
        let spec = std::env::var("OSHELL_SYNC_FIXTURE_URL").unwrap();
        let url = Url::parse(&spec).unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        let pass = std::env::var("OSHELL_SYNC_FIXTURE_PHRASE").unwrap();
        let ca = std::fs::read(std::env::var_os("OSHELL_SYNC_FIXTURE_CA").unwrap()).unwrap();
        let ca = reqwest::Certificate::from_pem(&ca).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let client = Client::builder()
                .https_only(true)
                .tls_certs_merge([ca])
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(8))
                .build()
                .unwrap();
            handshake(&client, url.clone(), Secret::new(pass))
                .await
                .unwrap();
            let error = handshake(&client, url, Secret::new("incorrect-fixture-word".into()))
                .await
                .unwrap_err();
            assert!(error.contains("短语不正确"), "{error}");
        });
    }

    #[test]
    fn public_endpoint_requires_https_without_userinfo() {
        for invalid in [
            "http://127.0.0.1",
            "http://example.com",
            "file:///tmp/path",
            "https://user:pass@host/path",
            "https://host/path?q=a",
            "https://host/#token",
        ] {
            assert!(endpoint(invalid).is_err(), "{invalid}");
        }
        let server = endpoint(" https://sync.example.com/oshell ").unwrap();
        assert_eq!(
            server.join("v1/auth/start").unwrap().as_str(),
            "https://sync.example.com/oshell/v1/auth/start"
        );
    }
}
