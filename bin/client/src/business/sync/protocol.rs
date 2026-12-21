use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::Mac;
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, CredentialResponse, Ristretto255,
    TripleDh, rand::rngs::OsRng,
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

mod wire {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../sync_wire.rs"));
}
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
    proof: String,
}

const MAX_REPLY: usize = 12 * 1024;

pub(super) fn endpoint(address: &str) -> Result<Url, String> {
    let mut url =
        Url::parse(address.trim()).map_err(|_| "请输入有效的 HTTP 或 HTTPS 服务器地址。")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || url.cannot_be_a_base()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("仅接受 HTTP 或 HTTPS 地址，不能包含账号、密码、查询参数或片段。".into());
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

pub(super) async fn verify(endpoint: Url, phrase: Secret) -> Result<(), String> {
    handshake(&sync_client(&endpoint)?, endpoint, phrase)
        .await
        .map(|_| ())
}

fn sync_client(endpoint: &Url) -> Result<Client, String> {
    let builder = Client::builder();
    let builder = if endpoint.scheme() == "http" {
        builder.no_proxy()
    } else {
        builder.https_only(true)
    };
    builder
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| "无法初始化同步连接。".into())
}

struct SessionKey {
    id: [u8; 16],
    key: Zeroizing<[u8; 64]>,
}

async fn handshake(client: &Client, endpoint: Url, phrase: Secret) -> Result<SessionKey, String> {
    let first = ClientLogin::<Suite>::start(&mut OsRng, phrase.expose().as_bytes())
        .map_err(|_| "无法启动短语验证。")?;
    let start = endpoint.join(wire::START).map_err(|_| "认证地址无效。")?;
    let reply: StartReply = request(
        client,
        start,
        &StartRequest {
            request: URL_SAFE_NO_PAD.encode(first.message.serialize()),
        },
    )
    .await?;
    let id = URL_SAFE_NO_PAD
        .decode(&reply.id)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("同步服务器返回了无效的验证编号。")?;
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
    let mut key = Zeroizing::new([0; 64]);
    key.copy_from_slice(finished.session_key.as_slice());
    finished.session_key.zeroize();
    let finish = endpoint.join(wire::FINISH).map_err(|_| "认证地址无效。")?;
    let ready: FinishReply = request(
        client,
        finish,
        &FinishRequest {
            id: reply.id,
            request: URL_SAFE_NO_PAD.encode(finished.message.serialize()),
        },
    )
    .await?;
    let proof = URL_SAFE_NO_PAD
        .decode(&ready.proof)
        .map_err(|_| "同步服务器返回了无效的握手确认。")?;
    wire::mac(key.as_ref(), &id, 0, wire::CONFIRM, 200, b"")
        .verify_slice(&proof)
        .map_err(|_| "同步服务器的握手确认无法验证。")?;
    Ok(SessionKey { id, key })
}

#[derive(Deserialize)]
struct RemoteSnapshot {
    revision: u64,
    ciphertext: Option<String>,
}
#[derive(Deserialize)]
struct Revision {
    revision: u64,
}
#[derive(Serialize)]
struct WriteSnapshot {
    revision: u64,
    ciphertext: String,
}

pub(crate) struct Session {
    client: Client,
    url: Url,
    session: SessionKey,
    sequence: AtomicU64,
}

#[derive(Clone, Copy)]
pub(super) enum Slot {
    Full,
    Auto,
}

impl Session {
    pub(super) async fn connect(endpoint: Url, phrase: Secret) -> Result<Self, String> {
        Self::connect_slot(endpoint, phrase, Slot::Full).await
    }

    pub(super) async fn connect_auto(endpoint: Url, phrase: Secret) -> Result<Self, String> {
        Self::connect_slot(endpoint, phrase, Slot::Auto).await
    }

    async fn connect_slot(endpoint: Url, phrase: Secret, slot: Slot) -> Result<Self, String> {
        let client = sync_client(&endpoint)?;
        let url = endpoint
            .join(match slot {
                Slot::Full => wire::SNAPSHOT,
                Slot::Auto => wire::AUTO_SNAPSHOT,
            })
            .map_err(|_| "快照地址无效。")?;
        let session = handshake(&client, endpoint, phrase).await?;
        Ok(Self {
            client,
            url,
            session,
            sequence: AtomicU64::new(0),
        })
    }

    pub(super) async fn download(&self) -> Result<(u64, Option<Vec<u8>>), String> {
        let snapshot: RemoteSnapshot = self
            .exchange(wire::READ, Vec::new(), wire::MAX_JSON)
            .await?;
        let bytes = snapshot
            .ciphertext
            .map(|v| URL_SAFE_NO_PAD.decode(v).map_err(|_| "快照格式无效。"))
            .transpose()?;
        if bytes
            .as_ref()
            .is_some_and(|b| b.is_empty() || b.len() > super::snapshot_crypto::MAX_CIPHERTEXT)
        {
            return Err("快照大小不合法。".into());
        }
        Ok((snapshot.revision, bytes))
    }

    pub(super) async fn upload(&self, revision: u64, ciphertext: Vec<u8>) -> Result<u64, String> {
        if ciphertext.is_empty() || ciphertext.len() > super::snapshot_crypto::MAX_CIPHERTEXT {
            return Err("快照大小不合法。".into());
        }
        let body = serde_json::to_vec(&WriteSnapshot {
            revision,
            ciphertext: URL_SAFE_NO_PAD.encode(ciphertext),
        })
        .map_err(|_| "无法编码快照。")?;
        let reply: Revision = self.exchange(wire::WRITE, body, MAX_REPLY).await?;
        Ok(reply.revision)
    }

    async fn exchange<T: DeserializeOwned>(
        &self,
        operation: u8,
        body: Vec<u8>,
        limit: usize,
    ) -> Result<T, String> {
        let sequence = self
            .sequence
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "同步会话已失效，请重新验证。")?
            + 1;
        let key = self.session.key.as_ref();
        let id = &self.session.id;
        let proof = wire::mac(key, id, sequence, operation, 0, &body)
            .finalize()
            .into_bytes();
        let request = if operation == wire::READ {
            self.client.get(self.url.clone())
        } else {
            self.client
                .put(self.url.clone())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body)
        };
        let mut response = request
            .header(wire::SESSION, URL_SAFE_NO_PAD.encode(id))
            .header(wire::SEQUENCE, sequence.to_string())
            .header(wire::PROOF, URL_SAFE_NO_PAD.encode(proof))
            .send()
            .await
            .map_err(|_| "同步请求失败，请检查连接。")?;
        let status = response.status();
        let mut proofs = response.headers().get_all(wire::PROOF).iter();
        let proof = proofs
            .next()
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.len() == 43 && proofs.next().is_none())
            .and_then(|v| URL_SAFE_NO_PAD.decode(v).ok());
        let Some(proof) = proof else {
            return Err(if status == StatusCode::UNAUTHORIZED {
                "同步验证已失效，请重新输入短语。".into()
            } else {
                "同步服务器响应无法验证。".into()
            });
        };
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "无法读取服务器快照。")?
        {
            if data.len().saturating_add(chunk.len()) > limit {
                return Err("服务器响应超出快照大小限制。".into());
            }
            data.extend_from_slice(&chunk);
        }
        wire::mac(key, id, sequence, operation, status.as_u16(), &data)
            .verify_slice(&proof)
            .map_err(|_| "同步服务器响应无法验证。")?;
        match status {
            StatusCode::CONFLICT => Err("服务器快照已更新，本次没有覆盖，请重新检查。".into()),
            status if !status.is_success() => {
                Err(format!("同步服务器返回 HTTP {}。", status.as_u16()))
            }
            _ => serde_json::from_slice(&data).map_err(|_| "服务器快照格式无效。".into()),
        }
    }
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
            } else if error.url().is_some_and(|url| url.scheme() == "http") {
                "无法连接同步服务，请检查地址、端口和网络。".to_owned()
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
                .err()
                .unwrap();
            assert!(error.contains("短语不正确"), "{error}");
        });
    }

    #[test]
    #[ignore = "requires fresh local HTTP or HTTPS server and isolated XDG_DATA_HOME"]
    fn encrypted_snapshot_roundtrip() {
        use crate::business::sync::snapshot_crypto;
        use crate::system::storage::hosts::snapshot::Backup;
        let endpoint = endpoint(&std::env::var("OSHELL_SYNC_FIXTURE_URL").unwrap()).unwrap();
        assert_eq!(endpoint.host_str(), Some("127.0.0.1"));
        assert!(
            std::env::var("XDG_DATA_HOME")
                .unwrap()
                .starts_with("/tmp/oshell-sync-roundtrip.")
        );
        let phrase = Secret::new(std::env::var("OSHELL_SYNC_FIXTURE_PHRASE").unwrap());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let connect = || async {
                if endpoint.scheme() == "http" {
                    return Session::connect(endpoint.clone(), phrase.clone()).await.unwrap();
                }
                let ca = std::fs::read(std::env::var_os("OSHELL_SYNC_FIXTURE_CA").unwrap()).unwrap();
                let cert = reqwest::Certificate::from_pem(&ca).unwrap();
                let client = Client::builder().https_only(true).tls_certs_merge([cert]).no_proxy()
                    .redirect(reqwest::redirect::Policy::none()).build().unwrap();
                let url = endpoint.join(wire::SNAPSHOT).unwrap();
                let session = handshake(&client,endpoint.clone(),phrase.clone()).await.unwrap();
                Session { client, url, session, sequence: AtomicU64::new(0) }
            };
            if endpoint.scheme() == "http" {
                verify(endpoint.clone(), phrase.clone()).await.unwrap();
                assert!(verify(endpoint.clone(), Secret::new("incorrect-fixture-word".into())).await.is_err());
            }
            let first = connect().await;
            let (revision, old) = first.download().await.unwrap();
            assert_eq!(revision,0);
            assert!(old.is_none());
            let plain = Zeroizing::new(br#"{"version":1,"groups":[],"hosts":[{"id":"0123456789abcdef0123456789abcdef","name":"Synthetic fixture","address":"example.invalid","port":22,"user":"developer","group":null,"tags":["test"],"jumps":[],"favorite":false}]}"#.to_vec());
            let wire = snapshot_crypto::encrypt(&phrase,plain).unwrap();
            assert_eq!(first.upload(revision,wire.clone()).await.unwrap(),1);
            assert!(first.upload(revision,wire.clone()).await.unwrap_err().contains("已更新"));
            let second = connect().await;
            let (revision, downloaded) = second.download().await.unwrap();
            assert_eq!(revision,1);
            assert_eq!(downloaded.as_deref(),Some(wire.as_slice()));
            let bytes = snapshot_crypto::decrypt(&phrase, &downloaded.unwrap()).unwrap();
            let backup = Backup::parse(&bytes).unwrap();
            assert_eq!(backup.restore().unwrap(),(1,0));
            assert_eq!(backup.restore().unwrap(),(0,1));
        });
    }

    #[test]
    fn endpoint_accepts_http_and_https_without_userinfo() {
        for invalid in [
            "ftp://example.com",
            "http://name:secret@localhost:9797",
            "http://localhost:9797/?token=abc",
            "http://localhost:9797/#token",
            "http://localhost:99999",
            "file:///tmp/path",
            "https://user:pass@host/path",
            "https://host/path?q=a",
            "https://host/#token",
        ] {
            assert!(endpoint(invalid).is_err(), "{invalid}");
        }
        let direct = endpoint("http://192.168.1.2:9797").unwrap();
        assert_eq!(
            direct.join(wire::SNAPSHOT).unwrap().as_str(),
            "http://192.168.1.2:9797/v1/snapshot"
        );
        let server = endpoint(" https://sync.example.com/oshell ").unwrap();
        assert_eq!(
            server.join(wire::START).unwrap().as_str(),
            "https://sync.example.com/oshell/v1/auth/start"
        );
        assert_eq!(
            server.join(wire::AUTO_SNAPSHOT).unwrap().as_str(),
            "https://sync.example.com/oshell/v1/auto-snapshot"
        );
    }
}
