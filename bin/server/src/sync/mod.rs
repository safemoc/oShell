mod auth;
mod store;
mod wire {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../sync_wire.rs"));
}
use axum::body::{Bytes, to_bytes};
use hmac::Mac;

use std::{
    env,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, FromRequest, Request, State, rejection::JsonRejection,
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};

const PROXY_IP_HEADER: &str = "x-oshell-client-ip";
const MAX_CIPHERTEXT: usize = 4 * 1024 * 1024;

struct Config {
    addr: SocketAddr,
    trusted_proxy: Option<IpAddr>,
    db: PathBuf,
    auth: auth::Policy,
}

type Startup<T> = Result<T, &'static str>;

impl Config {
    fn from_env() -> Startup<Self> {
        let addr = value("OSHELL_SYNC_BIND", "127.0.0.1:9797")
            .parse::<SocketAddr>()
            .map_err(|_| "OSHELL_SYNC_BIND must be an IP and port")?;
        if addr.port() == 0 {
            return Err("OSHELL_SYNC_BIND requires a port from 1 to 65535");
        }
        let trusted_proxy = env::var_os("OSHELL_SYNC_TRUST_PROXY")
            .map(|addr| {
                addr.to_str()
                    .and_then(|s| s.parse::<IpAddr>().ok())
                    .filter(|ip| ip.is_loopback())
                    .map(|ip| ip.to_canonical())
                    .ok_or("OSHELL_SYNC_TRUST_PROXY must be the exact loopback proxy IP")
            })
            .transpose()?;
        Ok(Self {
            addr,
            trusted_proxy,
            db: env::var_os("OSHELL_SYNC_DB")
                .unwrap_or_else(|| "oshell-sync.sqlite3".into())
                .into(),
            auth: auth::Policy {
                window: Duration::from_secs(number(
                    "OSHELL_SYNC_ATTEMPT_WINDOW_SECS",
                    180,
                    10,
                    3600,
                )?),
                attempts: number("OSHELL_SYNC_ATTEMPT_LIMIT", 10, 1, 100)? as usize,
                ban: Duration::from_secs(number("OSHELL_SYNC_IP_BAN_SECS", 1800, 1, 86400)?),
                proof_ttl: Duration::from_secs(number("OSHELL_SYNC_PROOF_TTL_SECS", 60, 5, 300)?),
                session_ttl: Duration::from_secs(number(
                    "OSHELL_SYNC_SESSION_TTL_SECS",
                    60,
                    5,
                    300,
                )?),
            },
        })
    }
}

fn value(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_owned())
}

fn number(name: &'static str, default: u64, min: u64, max: u64) -> Startup<u64> {
    match env::var(name) {
        Err(env::VarError::NotPresent) => Ok(default),
        Ok(raw) => raw
            .parse::<u64>()
            .ok()
            .filter(|n| (min..=max).contains(n))
            .ok_or(name),
        Err(_) => Err(name),
    }
}

#[derive(Clone)]
struct App {
    auth: Arc<Mutex<auth::Auth>>,
    store: Arc<Mutex<store::Store>>,
    trusted_proxy: Option<IpAddr>,
}

pub async fn run() -> Startup<()> {
    let config = Config::from_env()?;
    let auth = auth::Auth::new(
        config.auth,
        &env::var("OSHELL_SYNC_OPAQUE_SETUP").map_err(|_| "Missing OSHELL_SYNC_OPAQUE_SETUP")?,
        &env::var("OSHELL_SYNC_OPAQUE_RECORD").map_err(|_| "Missing OSHELL_SYNC_OPAQUE_RECORD")?,
    )?;
    let app = App {
        auth: Arc::new(Mutex::new(auth)),
        store: Arc::new(Mutex::new(store::Store::open(&config.db)?)),
        trusted_proxy: config.trusted_proxy,
    };
    let socket = tokio::net::TcpListener::bind(config.addr)
        .await
        .map_err(|_| "Could not bind sync listener")?;
    if !config.addr.ip().is_loopback() {
        eprintln!(
            "Warning: HTTP exposes traffic metadata and permits disruption. Prefer HTTPS or a trusted VPN."
        );
    }
    eprintln!("oShell Sync listening on {}", config.addr);
    axum::serve(
        socket,
        router(app).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
    .map_err(|_| "Sync listener stopped unexpectedly")
}

pub use auth::provision;

fn router(app: App) -> Router {
    Router::new()
        .route(
            &format!("/{}", wire::START),
            post(start).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            &format!("/{}", wire::FINISH),
            post(finish).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            &format!("/{}", wire::SNAPSHOT),
            get(read_snapshot)
                .put(write_snapshot)
                .layer(DefaultBodyLimit::max(wire::MAX_JSON)),
        )
        .route(
            &format!("/{}", wire::AUTO_SNAPSHOT),
            get(read_auto_snapshot)
                .put(write_auto_snapshot)
                .layer(DefaultBodyLimit::max(wire::MAX_JSON)),
        )
        .layer(axum::middleware::map_response(
            |mut response: Response| async {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                response
            },
        ))
        .with_state(app)
}

type Api<T> = Result<Json<T>, ApiError>;

#[derive(Debug)]
enum ApiError {
    BadRequest,
    AuthFailed,
    RateLimited(u64),
    Busy,
    TooLarge,
    Conflict(u64),
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::RateLimited(seconds) => (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, seconds.to_string())],
                Json(ErrorBody {
                    error: "rate_limited",
                }),
            )
                .into_response(),
            Self::Conflict(revision) => (
                StatusCode::CONFLICT,
                Json(ConflictBody {
                    error: "revision_conflict",
                    revision,
                }),
            )
                .into_response(),
            other => {
                let (status, error) = match other {
                    Self::BadRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
                    Self::AuthFailed => (StatusCode::UNAUTHORIZED, "verification_failed"),
                    Self::Busy => (StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable"),
                    Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "snapshot_too_large"),
                    Self::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "storage_unavailable"),
                    _ => unreachable!(),
                };
                (status, Json(ErrorBody { error })).into_response()
            }
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}
#[derive(Serialize)]
struct ConflictBody {
    error: &'static str,
    revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    request: String,
}

#[derive(Serialize)]
struct Challenge {
    id: String,
    response: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finish {
    id: String,
    request: String,
}

#[derive(Serialize)]
struct Verified {
    proof: String,
}

fn origin(app: &App, peer: SocketAddr, headers: &HeaderMap) -> Result<IpAddr, ApiError> {
    let peer = peer.ip().to_canonical();
    if app.trusted_proxy != Some(peer) {
        return Ok(peer);
    }
    let mut values = headers.get_all(PROXY_IP_HEADER).iter();
    let ip = values
        .next()
        .and_then(|field| field.to_str().ok())
        .and_then(|field| field.parse::<IpAddr>().ok())
        .filter(|_| values.next().is_none())
        .ok_or(ApiError::BadRequest)?;
    Ok(ip.to_canonical())
}

async fn start(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<Start>, JsonRejection>,
) -> Api<Challenge> {
    let ip = origin(&app, peer, &headers)?;
    app.auth
        .lock()
        .map_err(|_| ApiError::Busy)?
        .start(ip, body.ok().map(|json| json.0))
        .map(Json)
}

async fn finish(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<Finish>, JsonRejection>,
) -> Api<Verified> {
    let ip = origin(&app, peer, &headers)?;
    app.auth
        .lock()
        .map_err(|_| ApiError::Busy)?
        .finish(ip, body.ok().map(|json| json.0))
        .map(Json)
}

fn verify(
    app: &App,
    peer: SocketAddr,
    headers: &HeaderMap,
    operation: u8,
    body: &[u8],
) -> Result<(auth::RequestProof, zeroize::Zeroizing<[u8; 64]>), ApiError> {
    let ip = origin(app, peer, headers)?;
    let field = |name| {
        let mut values = headers.get_all(name).iter();
        let result = values.next()?.to_str().ok()?;
        values.next().is_none().then_some(result)
    };
    let fixed = |name, len| {
        field(name)
            .filter(|v| v.len() == len)
            .and_then(|v| B64.decode(v).ok())
            .ok_or(ApiError::AuthFailed)
    };
    let sequence = field(wire::SEQUENCE)
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or(ApiError::AuthFailed)?;
    let proof = auth::RequestProof {
        id: fixed(wire::SESSION, 22)?
            .try_into()
            .map_err(|_| ApiError::AuthFailed)?,
        sequence,
        operation,
        proof: fixed(wire::PROOF, 43)?
            .try_into()
            .map_err(|_| ApiError::AuthFailed)?,
    };
    let key = app
        .auth
        .lock()
        .map_err(|_| ApiError::Busy)?
        .verify(ip, &proof, body)?;
    Ok((proof, key))
}

async fn signed(
    proof: auth::RequestProof,
    key: zeroize::Zeroizing<[u8; 64]>,
    response: Response,
) -> Result<Response, ApiError> {
    let (mut parts, body) = response.into_parts();
    let bytes = to_bytes(body, wire::MAX_JSON)
        .await
        .map_err(|_| ApiError::Internal)?;
    let tag = wire::mac(
        key.as_ref(),
        &proof.id,
        proof.sequence,
        proof.operation,
        parts.status.as_u16(),
        &bytes,
    )
    .finalize()
    .into_bytes();
    parts.headers.insert(
        wire::PROOF,
        HeaderValue::from_str(&B64.encode(tag)).map_err(|_| ApiError::Internal)?,
    );
    Ok(Response::from_parts(parts, axum::body::Body::from(bytes)))
}

#[derive(Serialize)]
struct Snapshot {
    revision: u64,
    ciphertext: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    revision: u64,
    ciphertext: String,
}

#[derive(Serialize)]
struct Revision {
    revision: u64,
}

async fn read_snapshot(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Result<Response, ApiError> {
    read_slot(app, peer, request, store::Slot::Full).await
}

async fn read_auto_snapshot(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Result<Response, ApiError> {
    read_slot(app, peer, request, store::Slot::Auto).await
}

async fn read_slot(
    app: App,
    peer: SocketAddr,
    request: Request,
    slot: store::Slot,
) -> Result<Response, ApiError> {
    let (headers, body) = raw(&app, request).await?;
    if !body.is_empty() {
        return Err(ApiError::BadRequest);
    }
    let (proof, key) = verify(&app, peer, &headers, wire::READ, &body)?;
    let result = tokio::task::spawn_blocking(move || {
        app.store.lock().map_err(|_| ApiError::Internal)?.read(slot)
    })
    .await
    .map_err(|_| ApiError::Internal)
    .and_then(|result| result)
    .map(Json);
    signed(proof, key, result.into_response()).await
}

async fn raw(app: &App, request: Request) -> Result<(HeaderMap, Bytes), ApiError> {
    let headers = request.headers().clone();
    let body = Bytes::from_request(request, app).await.map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::TooLarge
        } else {
            ApiError::BadRequest
        }
    })?;
    Ok((headers, body))
}

async fn write_snapshot(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Result<Response, ApiError> {
    write_slot(app, peer, request, store::Slot::Full).await
}

async fn write_auto_snapshot(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Result<Response, ApiError> {
    write_slot(app, peer, request, store::Slot::Auto).await
}

async fn write_slot(
    app: App,
    peer: SocketAddr,
    request: Request,
    slot: store::Slot,
) -> Result<Response, ApiError> {
    let (headers, body) = raw(&app, request).await?;
    let (proof, key) = verify(&app, peer, &headers, wire::WRITE, &body)?;
    let result = store_snapshot(app, &body, slot).await;
    signed(proof, key, result.into_response()).await
}

async fn store_snapshot(app: App, body: &[u8], slot: store::Slot) -> Api<Revision> {
    let upload: Upload = serde_json::from_slice(body).map_err(|_| ApiError::BadRequest)?;
    if upload.ciphertext.len() > MAX_CIPHERTEXT.div_ceil(3) * 4 {
        return Err(ApiError::TooLarge);
    }
    let bytes = B64
        .decode(upload.ciphertext)
        .map_err(|_| ApiError::BadRequest)?;
    if bytes.is_empty() {
        return Err(ApiError::BadRequest);
    }
    if bytes.len() > MAX_CIPHERTEXT {
        return Err(ApiError::TooLarge);
    }
    tokio::task::spawn_blocking(move || {
        app.store
            .lock()
            .map_err(|_| ApiError::Internal)?
            .write(slot, upload.revision, bytes)
    })
    .await
    .map_err(|_| ApiError::Internal)?
    .map(Json)
}

#[cfg(test)]
mod tests;
