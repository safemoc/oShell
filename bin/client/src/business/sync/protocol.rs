use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hmac::Mac;
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

mod wire {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../sync_wire.rs"));
}
use zeroize::Zeroizing;

use crate::system::credentials::Secret;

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
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "无法初始化同步连接。".into())
}

struct SessionKey {
    id: [u8; 16],
    key: Zeroizing<[u8; 32]>,
    instance: [u8; wire::INSTANCE_ID_LEN],
    max_ciphertext: usize,
}

#[derive(Serialize)]
struct StartRequest {
    client_nonce: String,
}
#[derive(Deserialize)]
struct StartReply {
    protocol_version: u32,
    sync_instance_id: String,
    auth_salt: String,
    kdf_m_cost: u32,
    kdf_t_cost: u32,
    kdf_p_cost: u32,
    max_ciphertext: usize,
    challenge_id: String,
    server_nonce: String,
}
#[derive(Serialize)]
struct FinishRequest {
    challenge_id: String,
    proof: String,
}
#[derive(Deserialize)]
struct FinishReply {
    session_id: String,
    proof: String,
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| "无法获取系统随机数。")?;
    Ok(bytes)
}

fn derive_verifier(
    phrase: &Secret,
    salt: &[u8; wire::AUTH_SALT_LEN],
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<Zeroizing<[u8; 32]>, String> {
    if (m_cost, t_cost, p_cost) != (wire::KDF_M_COST, wire::KDF_T_COST, wire::KDF_P_COST) {
        return Err("同步服务器的口令派生参数不受支持，请更新客户端或服务器。".into());
    }
    let params =
        Params::new(m_cost, t_cost, p_cost, Some(32)).map_err(|_| "同步口令派生参数无效。")?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut verifier = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(phrase.expose().as_bytes(), salt, verifier.as_mut())
        .map_err(|_| "无法派生同步凭证。")?;
    Ok(verifier)
}

async fn handshake(client: &Client, endpoint: Url, phrase: Secret) -> Result<SessionKey, String> {
    let client_nonce = random::<{ wire::NONCE_LEN }>()?;
    let start = endpoint.join(wire::START).map_err(|_| "认证地址无效。")?;
    let reply: StartReply = request(
        client,
        start,
        &StartRequest {
            client_nonce: B64.encode(client_nonce),
        },
    )
    .await?;
    if reply.protocol_version != wire::PROTOCOL_VERSION {
        return Err("同步服务器协议版本不匹配，请同时更新客户端和服务器。".into());
    }
    if reply.max_ciphertext == 0 {
        return Err("同步服务器返回了无效的快照大小上限。".into());
    }
    let max_ciphertext = reply.max_ciphertext.min(wire::MAX_CIPHERTEXT);
    let instance = decode_fixed::<{ wire::INSTANCE_ID_LEN }>(
        &reply.sync_instance_id,
        "同步服务器返回了无效的同步实例。",
    )?;
    let auth_salt = decode_fixed::<{ wire::AUTH_SALT_LEN }>(
        &reply.auth_salt,
        "同步服务器返回了无效的认证盐值。",
    )?;
    let challenge_id = decode_fixed::<{ wire::CHALLENGE_LEN }>(
        &reply.challenge_id,
        "同步服务器返回了无效的验证编号。",
    )?;
    let server_nonce = decode_fixed::<{ wire::NONCE_LEN }>(
        &reply.server_nonce,
        "同步服务器返回了无效的服务器随机数。",
    )?;
    let verifier = derive_verifier(
        &phrase,
        &auth_salt,
        reply.kdf_m_cost,
        reply.kdf_t_cost,
        reply.kdf_p_cost,
    )?;
    let proof = wire::auth_proof(
        verifier.as_ref(),
        &instance,
        &challenge_id,
        &client_nonce,
        &server_nonce,
    )
    .finalize()
    .into_bytes();
    let finish = endpoint.join(wire::FINISH).map_err(|_| "认证地址无效。")?;
    let ready: FinishReply = request(
        client,
        finish,
        &FinishRequest {
            challenge_id: B64.encode(challenge_id),
            proof: B64.encode(proof),
        },
    )
    .await?;
    let session_id = decode_fixed::<{ wire::SESSION_VALUES_LEN }>(
        &ready.session_id,
        "同步服务器返回了无效的会话编号。",
    )?;
    let key = Zeroizing::new(wire::session_secret(
        verifier.as_ref(),
        &instance,
        &challenge_id,
        &client_nonce,
        &server_nonce,
        &session_id,
    ));
    let confirmation = B64
        .decode(ready.proof)
        .map_err(|_| "同步服务器返回了无效的握手确认。")?;
    wire::mac(key.as_ref(), &session_id, 0, wire::CONFIRM, 200, b"")
        .verify_slice(&confirmation)
        .map_err(|_| "同步服务器的握手确认无法验证。")?;
    Ok(SessionKey {
        id: session_id,
        key,
        instance,
        max_ciphertext,
    })
}

fn decode_fixed<const N: usize>(value: &str, error: &str) -> Result<[u8; N], String> {
    B64.decode(value)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| error.to_owned())
}

#[derive(Deserialize)]
struct RemoteSnapshot {
    sync_instance_id: String,
    revision: u64,
    ciphertext: Option<String>,
}
#[derive(Deserialize)]
struct Revision {
    revision: u64,
}
#[derive(Serialize)]
struct WriteSnapshot {
    sync_instance_id: String,
    base_revision: u64,
    ciphertext: String,
}

pub(crate) struct Snapshot {
    pub sync_instance_id: [u8; wire::INSTANCE_ID_LEN],
    pub revision: u64,
    pub ciphertext: Option<Vec<u8>>,
}

pub(crate) struct Session {
    client: Client,
    url: Url,
    session: SessionKey,
    sequence: AtomicU64,
}

impl Session {
    pub(super) async fn connect(endpoint: Url, phrase: Secret) -> Result<Self, String> {
        let client = sync_client(&endpoint)?;
        let url = endpoint
            .join(wire::SNAPSHOT)
            .map_err(|_| "快照地址无效。")?;
        let session = handshake(&client, endpoint, phrase).await?;
        Ok(Self {
            client,
            url,
            session,
            sequence: AtomicU64::new(0),
        })
    }

    pub(super) async fn download(&self) -> Result<Snapshot, String> {
        let snapshot: RemoteSnapshot = self
            .exchange(
                wire::READ,
                Vec::new(),
                wire::max_json(self.session.max_ciphertext),
            )
            .await?;
        let instance = decode_fixed::<{ wire::INSTANCE_ID_LEN }>(
            &snapshot.sync_instance_id,
            "服务器快照的同步实例无效。",
        )?;
        if instance != self.session.instance {
            return Err("服务器返回的同步实例与认证实例不一致。".into());
        }
        let bytes = snapshot
            .ciphertext
            .map(|v| B64.decode(v).map_err(|_| "快照格式无效。"))
            .transpose()?;
        if bytes
            .as_ref()
            .is_some_and(|b| b.is_empty() || b.len() > self.session.max_ciphertext)
        {
            return Err("快照大小不合法。".into());
        }
        Ok(Snapshot {
            sync_instance_id: instance,
            revision: snapshot.revision,
            ciphertext: bytes,
        })
    }

    pub(super) async fn upload(
        &self,
        base_revision: u64,
        ciphertext: Vec<u8>,
    ) -> Result<u64, String> {
        if ciphertext.is_empty() || ciphertext.len() > self.session.max_ciphertext {
            return Err("快照大小不合法。".into());
        }
        let body = serde_json::to_vec(&WriteSnapshot {
            sync_instance_id: B64.encode(self.session.instance),
            base_revision,
            ciphertext: B64.encode(ciphertext),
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
            .header(wire::SESSION, B64.encode(id))
            .header(wire::SEQUENCE, sequence.to_string())
            .header(wire::PROOF, B64.encode(proof))
            .send()
            .await
            .map_err(|_| "同步请求失败，请检查连接。")?;
        let status = response.status();
        let mut proofs = response.headers().get_all(wire::PROOF).iter();
        let proof = proofs
            .next()
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.len() == 43 && proofs.next().is_none())
            .and_then(|v| B64.decode(v).ok());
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
            return Err("同步口令不正确或已过期，请重新输入。".into());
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
    }
}
