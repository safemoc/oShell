use argon2::{Algorithm, Argon2, Params, Version};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use std::{cell::Cell, path::Path};
use tower::ServiceExt;
use zeroize::Zeroizing;

use super::*;

const PHRASE: &[u8] = b"test-only-copper-inbox-signal";
const PEER: &str = "127.0.0.1:49900";
const REAL_IP: &str = "192.0.2.10";
const OTHER_IP: &str = "192.0.2.20";
const AUTH_SALT: [u8; wire::AUTH_SALT_LEN] = [3; wire::AUTH_SALT_LEN];
const INSTANCE: [u8; wire::INSTANCE_ID_LEN] = [7; wire::INSTANCE_ID_LEN];

struct Fixture {
    app: Router,
    verifier: Zeroizing<[u8; wire::VERIFIER_LEN]>,
    max_ciphertext: usize,
}

fn derive_verifier(
    phrase: &[u8],
    salt: &[u8; wire::AUTH_SALT_LEN],
) -> Zeroizing<[u8; wire::VERIFIER_LEN]> {
    let params = Params::new(
        wire::KDF_M_COST,
        wire::KDF_T_COST,
        wire::KDF_P_COST,
        Some(wire::VERIFIER_LEN),
    )
    .unwrap();
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; wire::VERIFIER_LEN]);
    argon
        .hash_password_into(phrase, salt, out.as_mut())
        .unwrap();
    out
}

fn fixture() -> Fixture {
    fixture_with_max(wire::MAX_CIPHERTEXT)
}

fn fixture_with_max(max_ciphertext: usize) -> Fixture {
    let verifier = derive_verifier(PHRASE, &AUTH_SALT);
    let kdf = format!(
        "argon2id,m={},t={},p={}",
        wire::KDF_M_COST,
        wire::KDF_T_COST,
        wire::KDF_P_COST
    );
    let auth = auth::Auth::new(
        auth::Policy {
            window: Duration::from_secs(180),
            attempts: 10,
            ban: Duration::from_secs(1800),
            proof_ttl: Duration::from_secs(60),
            session_ttl: Duration::from_secs(60),
        },
        &B64.encode(AUTH_SALT),
        &B64.encode(verifier.as_ref()),
        &B64.encode(INSTANCE),
        &kdf,
        max_ciphertext,
    )
    .unwrap();
    Fixture {
        app: router(App {
            auth: Arc::new(Mutex::new(auth)),
            store: Arc::new(Mutex::new(
                store::Store::open(Path::new(":memory:")).unwrap(),
            )),
            trusted_proxy: Some("127.0.0.1".parse().unwrap()),
            instance: INSTANCE,
            max_ciphertext,
        }),
        verifier,
        max_ciphertext,
    }
}

struct TestSession {
    id: [u8; 16],
    key: Zeroizing<[u8; 32]>,
    seq: Cell<u64>,
}

impl TestSession {
    fn headers(&self, operation: u8, seq: u64, body: &[u8]) -> AuthHeaders {
        AuthHeaders {
            id: B64.encode(self.id),
            seq,
            proof: B64.encode(
                wire::mac(self.key.as_ref(), &self.id, seq, operation, 0, body)
                    .finalize()
                    .into_bytes(),
            ),
        }
    }
}

#[derive(Clone)]
struct AuthHeaders {
    id: String,
    seq: u64,
    proof: String,
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    ip: &str,
    session: Option<&TestSession>,
    data: Value,
) -> (StatusCode, HeaderMap, Value) {
    call_from(app, method, uri, PEER, ip, session, data).await
}

async fn call_from(
    app: &Router,
    method: &str,
    uri: &str,
    peer: &str,
    ip: &str,
    session: Option<&TestSession>,
    data: Value,
) -> (StatusCode, HeaderMap, Value) {
    let body = if method == "GET" {
        String::new()
    } else {
        data.to_string()
    };
    let auth = session.map(|session| {
        let seq = session.seq.get() + 1;
        session.seq.set(seq);
        session.headers(
            if method == "GET" {
                wire::READ
            } else {
                wire::WRITE
            },
            seq,
            body.as_bytes(),
        )
    });
    let (status, headers, bytes) = raw_call(app, method, uri, peer, ip, auth.as_ref(), &body).await;
    if let Some(session) = session
        && let Some(proof) = headers.get(wire::PROOF)
    {
        let proof = B64.decode(proof.as_bytes()).unwrap();
        wire::mac(
            session.key.as_ref(),
            &session.id,
            session.seq.get(),
            if method == "GET" {
                wire::READ
            } else {
                wire::WRITE
            },
            status.as_u16(),
            &bytes,
        )
        .verify_slice(&proof)
        .unwrap();
    }
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| panic!("non-JSON: {}", String::from_utf8_lossy(&bytes)))
    };
    (status, headers, json)
}

async fn raw_call(
    app: &Router,
    method: &str,
    uri: &str,
    peer: &str,
    ip: &str,
    auth: Option<&AuthHeaders>,
    body: &str,
) -> (StatusCode, HeaderMap, axum::body::Bytes) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()))
        .header(PROXY_IP_HEADER, ip)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(auth) = auth {
        request = request
            .header(wire::SESSION, &auth.id)
            .header(wire::SEQUENCE, auth.seq.to_string())
            .header(wire::PROOF, &auth.proof);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    assert_eq!(parts.headers[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(body, 1 << 20).await.unwrap();
    (parts.status, parts.headers, bytes)
}

async fn start(app: &Router, ip: &str, client_nonce: &[u8; wire::NONCE_LEN]) -> Value {
    let (status, _, challenge) = call(
        app,
        "POST",
        "/v1/auth/start",
        ip,
        None,
        json!({
            "client_nonce": B64.encode(client_nonce)
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    challenge
}

async fn verify_client(fixture: &Fixture, ip: &str) -> TestSession {
    let client_nonce = [0x42; wire::NONCE_LEN];
    let challenge = start(&fixture.app, ip, &client_nonce).await;
    assert_eq!(challenge["protocol_version"], wire::PROTOCOL_VERSION);
    assert_eq!(challenge["max_ciphertext"], fixture.max_ciphertext);
    let instance = B64
        .decode(challenge["sync_instance_id"].as_str().unwrap())
        .unwrap();
    assert_eq!(instance.as_slice(), INSTANCE);
    let id: [u8; 16] = B64
        .decode(challenge["challenge_id"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let server_nonce: [u8; wire::NONCE_LEN] = B64
        .decode(challenge["server_nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let proof = wire::auth_proof(
        fixture.verifier.as_ref(),
        &INSTANCE,
        &id,
        &client_nonce,
        &server_nonce,
    )
    .finalize()
    .into_bytes();
    let body = json!({
        "challenge_id": challenge["challenge_id"],
        "proof": B64.encode(proof),
    });
    let (status, _, reply) = call(&fixture.app, "POST", "/v1/auth/finish", ip, None, body).await;
    assert_eq!(status, StatusCode::OK);
    let session_id: [u8; 16] = B64
        .decode(reply["session_id"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let key = wire::session_secret(
        fixture.verifier.as_ref(),
        &INSTANCE,
        &id,
        &client_nonce,
        &server_nonce,
        &session_id,
    );
    let confirmation = B64.decode(reply["proof"].as_str().unwrap()).unwrap();
    wire::mac(&key, &session_id, 0, wire::CONFIRM, 200, b"")
        .verify_slice(&confirmation)
        .unwrap();
    TestSession {
        id: session_id,
        key: Zeroizing::new(key),
        seq: Cell::new(0),
    }
}

#[tokio::test]
async fn read_requires_auth_and_snapshots_use_optimistic_revision() {
    let fixture = fixture();
    let initial = call(
        &fixture.app,
        "GET",
        "/v1/snapshot",
        REAL_IP,
        None,
        Value::Null,
    )
    .await;
    assert_eq!(initial.0, StatusCode::UNAUTHORIZED);

    let session = verify_client(&fixture, REAL_IP).await;
    let empty = call(
        &fixture.app,
        "GET",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        Value::Null,
    )
    .await;
    assert_eq!(empty.0, StatusCode::OK);
    assert_eq!(
        empty.2,
        json!({
            "sync_instance_id": B64.encode(INSTANCE),
            "revision": 0,
            "ciphertext": null,
        })
    );

    let bytes = B64.encode([122, 162, 98, 187, 81]);
    let upload = call(
        &fixture.app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        json!({
            "sync_instance_id": B64.encode(INSTANCE),
            "base_revision": 0,
            "ciphertext": bytes,
        }),
    )
    .await;
    assert_eq!(upload.0, StatusCode::OK);
    assert_eq!(upload.2["revision"], 1);

    let stale = call(
        &fixture.app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        json!({
            "sync_instance_id": B64.encode(INSTANCE),
            "base_revision": 0,
            "ciphertext": "dGVzdA",
        }),
    )
    .await;
    assert_eq!(stale.0, StatusCode::CONFLICT);
    assert_eq!(stale.2["revision"], 1);

    let read = call(
        &fixture.app,
        "GET",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        Value::Null,
    )
    .await;
    assert_eq!(read.2["revision"], 1);
    assert_eq!(read.2["ciphertext"], bytes);
}

#[tokio::test]
async fn wrong_instance_is_rejected_and_removed_auto_endpoint_is_gone() {
    let fixture = fixture();
    let session = verify_client(&fixture, REAL_IP).await;
    let wrong = call(
        &fixture.app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        json!({
            "sync_instance_id": B64.encode([9u8; wire::INSTANCE_ID_LEN]),
            "base_revision": 0,
            "ciphertext": "dGVzdA",
        }),
    )
    .await;
    assert_eq!(wrong.0, StatusCode::BAD_REQUEST);
    let auto = call(
        &fixture.app,
        "GET",
        "/v1/auto-snapshot",
        REAL_IP,
        Some(&session),
        Value::Null,
    )
    .await;
    assert_eq!(auto.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn challenges_are_single_use_bound_to_ip_and_wrong_proofs_are_rejected() {
    let fixture = fixture();
    let client_nonce = [0x55; wire::NONCE_LEN];
    let challenge = start(&fixture.app, REAL_IP, &client_nonce).await;
    let id: [u8; 16] = B64
        .decode(challenge["challenge_id"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let server_nonce: [u8; wire::NONCE_LEN] = B64
        .decode(challenge["server_nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let good = wire::auth_proof(
        fixture.verifier.as_ref(),
        &INSTANCE,
        &id,
        &client_nonce,
        &server_nonce,
    )
    .finalize()
    .into_bytes();
    let mut bad = good;
    bad[0] ^= 1;
    let wrong_body = json!({
        "challenge_id": challenge["challenge_id"],
        "proof": B64.encode(bad),
    });
    assert_eq!(
        call(
            &fixture.app,
            "POST",
            "/v1/auth/finish",
            REAL_IP,
            None,
            wrong_body
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let unknown = json!({
        "challenge_id": challenge["challenge_id"],
        "proof": B64.encode(good),
    });
    assert_eq!(
        call(
            &fixture.app,
            "POST",
            "/v1/auth/finish",
            REAL_IP,
            None,
            unknown
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let client_nonce = [0x56; wire::NONCE_LEN];
    let challenge = start(&fixture.app, REAL_IP, &client_nonce).await;
    let id: [u8; 16] = B64
        .decode(challenge["challenge_id"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let server_nonce: [u8; wire::NONCE_LEN] = B64
        .decode(challenge["server_nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let proof = wire::auth_proof(
        fixture.verifier.as_ref(),
        &INSTANCE,
        &id,
        &client_nonce,
        &server_nonce,
    )
    .finalize()
    .into_bytes();
    let body = json!({
        "challenge_id": challenge["challenge_id"],
        "proof": B64.encode(proof),
    });
    assert_eq!(
        call(
            &fixture.app,
            "POST",
            "/v1/auth/finish",
            OTHER_IP,
            None,
            body.clone()
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, reply) =
        call(&fixture.app, "POST", "/v1/auth/finish", REAL_IP, None, body).await;
    assert_eq!(status, StatusCode::OK);
    let session_id = reply["session_id"].as_str().unwrap();
    assert!(!session_id.is_empty());
}

#[tokio::test]
async fn signed_requests_reject_replay_tampering_and_cross_session_use() {
    let fixture = fixture();
    let session = verify_client(&fixture, REAL_IP).await;
    let other = verify_client(&fixture, REAL_IP).await;
    let body = json!({
        "sync_instance_id": B64.encode(INSTANCE),
        "base_revision": 0,
        "ciphertext": "dGVzdA",
    })
    .to_string();
    let changed = json!({
        "sync_instance_id": B64.encode(INSTANCE),
        "base_revision": 0,
        "ciphertext": "dGVzdDI",
    })
    .to_string();
    let auth = session.headers(wire::WRITE, 1, body.as_bytes());
    let mut cross = auth.clone();
    cross.id = B64.encode(other.id);
    for (method, ip, proof, data) in [
        ("PUT", REAL_IP, &auth, changed.as_str()),
        ("PUT", OTHER_IP, &auth, body.as_str()),
        ("PUT", REAL_IP, &cross, body.as_str()),
        ("GET", REAL_IP, &auth, ""),
    ] {
        assert_eq!(
            raw_call(
                &fixture.app,
                method,
                "/v1/snapshot",
                PEER,
                ip,
                Some(proof),
                data
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, headers, reply) = raw_call(
        &fixture.app,
        "PUT",
        "/v1/snapshot",
        PEER,
        REAL_IP,
        Some(&auth),
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tag = B64.decode(headers[wire::PROOF].as_bytes()).unwrap();
    for (seq, status, operation, payload) in [
        (1, 200, wire::WRITE, reply.as_ref()),
        (2, 200, wire::WRITE, reply.as_ref()),
        (1, 409, wire::WRITE, reply.as_ref()),
        (1, 200, wire::READ, reply.as_ref()),
        (1, 200, wire::WRITE, b"{\"revision\":2}".as_slice()),
    ] {
        let valid = wire::mac(
            session.key.as_ref(),
            &session.id,
            seq,
            operation,
            status,
            payload,
        )
        .verify_slice(&tag)
        .is_ok();
        assert_eq!(
            valid,
            seq == 1 && status == 200 && operation == wire::WRITE && payload == reply.as_ref()
        );
    }
    assert_eq!(
        raw_call(
            &fixture.app,
            "PUT",
            "/v1/snapshot",
            PEER,
            REAL_IP,
            Some(&auth),
            &body
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &fixture.app,
            "GET",
            "/v1/snapshot",
            REAL_IP,
            Some(&other),
            Value::Null
        )
        .await
        .2["revision"],
        1
    );
}

#[tokio::test]
async fn rate_limit_counts_unfinished_challenges_and_is_per_origin() {
    let fixture = fixture();
    for _ in 0..10 {
        let challenge = call(
            &fixture.app,
            "POST",
            "/v1/auth/start",
            REAL_IP,
            None,
            json!({"client_nonce": B64.encode([1u8; wire::NONCE_LEN])}),
        )
        .await;
        assert_eq!(challenge.0, StatusCode::OK);
    }
    let limited = call(
        &fixture.app,
        "POST",
        "/v1/auth/start",
        REAL_IP,
        None,
        json!({"client_nonce": B64.encode([1u8; wire::NONCE_LEN])}),
    )
    .await;
    assert_eq!(limited.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.1[header::RETRY_AFTER], "1800");

    verify_client(&fixture, OTHER_IP).await;
}

#[tokio::test]
async fn spoofed_header_does_not_rotate_rate_limit_for_untrusted_socket_peer() {
    let fixture = fixture();
    for last in 1..=10 {
        let result = call_from(
            &fixture.app,
            "POST",
            "/v1/auth/start",
            "127.0.0.2:40001",
            &format!("192.0.2.{last}"),
            None,
            json!({"client_nonce": B64.encode([1u8; wire::NONCE_LEN])}),
        )
        .await;
        assert_eq!(result.0, StatusCode::OK);
    }
    let limit = call_from(
        &fixture.app,
        "POST",
        "/v1/auth/start",
        "127.0.0.2:40001",
        "192.0.2.11",
        None,
        json!({"client_nonce": B64.encode([1u8; wire::NONCE_LEN])}),
    )
    .await;
    assert_eq!(limit.0, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn bearer_is_not_an_authentication_fallback() {
    let fixture = fixture();
    for (path, expected) in [
        ("/snapshot", StatusCode::NOT_FOUND),
        ("/v1/snapshot", StatusCode::UNAUTHORIZED),
    ] {
        let request = Request::builder()
            .uri(path)
            .extension(ConnectInfo(PEER.parse::<SocketAddr>().unwrap()))
            .header(PROXY_IP_HEADER, REAL_IP)
            .header(header::AUTHORIZATION, "Bearer test-obsolete-token")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            fixture.app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
}

#[tokio::test]
async fn configured_snapshot_limit_is_advertised_and_enforced() {
    let fixture = fixture_with_max(wire::MIN_CIPHERTEXT);
    let session = verify_client(&fixture, REAL_IP).await;
    let challenge = start(&fixture.app, REAL_IP, &[0x11; wire::NONCE_LEN]).await;
    assert_eq!(challenge["max_ciphertext"], wire::MIN_CIPHERTEXT);

    let over = call(
        &fixture.app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        json!({
            "sync_instance_id": B64.encode(INSTANCE),
            "base_revision": 0,
            "ciphertext": B64.encode(vec![1u8; wire::MIN_CIPHERTEXT + 1]),
        }),
    )
    .await;
    assert_eq!(over.0, StatusCode::PAYLOAD_TOO_LARGE);

    let at_limit = call(
        &fixture.app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&session),
        json!({
            "sync_instance_id": B64.encode(INSTANCE),
            "base_revision": 0,
            "ciphertext": B64.encode(vec![1u8; wire::MIN_CIPHERTEXT]),
        }),
    )
    .await;
    assert_eq!(at_limit.0, StatusCode::OK);
    assert_eq!(at_limit.2["revision"], 1);
}
