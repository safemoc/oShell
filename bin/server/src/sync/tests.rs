use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use opaque_ke::{ClientLogin, ClientLoginFinishParameters, CredentialResponse};
use rand::rngs::OsRng;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;

const PASSWORD: &[u8] = b"test-only-copper-inbox-signal";
const PEER: &str = "127.0.0.1:49900";
const REAL_IP: &str = "192.0.2.10";
const OTHER_IP: &str = "192.0.2.20";

fn fixture() -> Router {
    let (setup, registration) = auth::register(PASSWORD).unwrap();
    router(App {
        auth: Arc::new(Mutex::new(
            auth::Auth::new(
                auth::Policy {
                    window: Duration::from_secs(180),
                    attempts: 10,
                    ban: Duration::from_secs(1800),
                    proof_ttl: Duration::from_secs(60),
                    session_ttl: Duration::from_secs(60),
                },
                &setup,
                &registration,
            )
            .unwrap(),
        )),
        store: Arc::new(Mutex::new(
            store::Store::open(Path::new(":memory:")).unwrap(),
        )),
        trusted_proxy: Some("127.0.0.1".parse().unwrap()),
    })
}

use std::{cell::Cell, path::Path};

struct TestSession {
    id: [u8; 16],
    key: zeroize::Zeroizing<[u8; 64]>,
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
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| panic!("non-JSON: {}", String::from_utf8_lossy(&bytes)));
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

async fn challenge(app: &Router, ip: &str, password: &[u8]) -> (ClientLogin<auth::Suite>, Value) {
    let client = ClientLogin::<auth::Suite>::start(&mut OsRng, password).unwrap();
    let result = call(
        app,
        "POST",
        "/v1/auth/start",
        ip,
        None,
        json!({
            "request": B64.encode(client.message.serialize())
        }),
    )
    .await;
    assert_eq!(result.0, StatusCode::OK);
    (client.state, result.2)
}

fn client_finish(
    state: ClientLogin<auth::Suite>,
    password: &[u8],
    challenge: &Value,
) -> Option<(Vec<u8>, zeroize::Zeroizing<[u8; 64]>)> {
    let response = B64.decode(challenge["response"].as_str().unwrap()).unwrap();
    state
        .finish(
            &mut OsRng,
            password,
            CredentialResponse::deserialize(&response).unwrap(),
            ClientLoginFinishParameters::default(),
        )
        .ok()
        .map(|result| {
            let mut key = zeroize::Zeroizing::new([0; 64]);
            key.copy_from_slice(result.session_key.as_slice());
            (result.message.serialize().to_vec(), key)
        })
}

async fn verify_client(app: &Router, ip: &str) -> (TestSession, Value) {
    let (state, challenge) = challenge(app, ip, PASSWORD).await;
    let (proof, key) = client_finish(state, PASSWORD, &challenge).unwrap();
    let body = json!({ "id": challenge["id"], "request": B64.encode(proof) });
    let result = call(app, "POST", "/v1/auth/finish", ip, None, body.clone()).await;
    assert_eq!(result.0, StatusCode::OK);
    assert!(result.2.get("token").is_none());
    let id = B64
        .decode(challenge["id"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let proof = B64.decode(result.2["proof"].as_str().unwrap()).unwrap();
    wire::mac(key.as_ref(), &id, 0, wire::CONFIRM, 200, b"")
        .verify_slice(&proof)
        .unwrap();
    (
        TestSession {
            id,
            key,
            seq: Cell::new(0),
        },
        body,
    )
}

#[tokio::test]
async fn verifies_before_read_persists_ciphertext_and_rejects_stale_revision() {
    let app = fixture();
    let initial = call(&app, "GET", "/v1/snapshot", REAL_IP, None, Value::Null).await;
    assert_eq!(initial.0, StatusCode::UNAUTHORIZED);
    let (token, _) = verify_client(&app, REAL_IP).await;
    assert_eq!(
        call(
            &app,
            "GET",
            "/v1/snapshot",
            REAL_IP,
            Some(&token),
            Value::Null
        )
        .await
        .2,
        json!({ "revision": 0, "ciphertext": null })
    );
    let bytes = B64.encode([122, 162, 98, 187, 81]);
    let upload = call(
        &app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&token),
        json!({
            "revision": 0, "ciphertext": bytes
        }),
    )
    .await;
    assert_eq!(upload.0, StatusCode::OK);
    assert_eq!(upload.2["revision"], 1);
    let stale = call(
        &app,
        "PUT",
        "/v1/snapshot",
        REAL_IP,
        Some(&token),
        json!({
            "revision": 0, "ciphertext": "dGVzdA"
        }),
    )
    .await;
    assert_eq!(stale.0, StatusCode::CONFLICT);
    assert_eq!(stale.2["revision"], 1);
    assert_eq!(
        call(
            &app,
            "GET",
            "/v1/snapshot",
            REAL_IP,
            Some(&token),
            Value::Null
        )
        .await
        .2,
        json!({ "revision": 1, "ciphertext": bytes })
    );
}

#[tokio::test]
async fn automatic_snapshot_is_independent_from_the_manual_backup() {
    let app = fixture();
    let (token, _) = verify_client(&app, REAL_IP).await;
    let bytes = B64.encode([9, 8, 7, 6]);
    let upload = call(
        &app,
        "PUT",
        "/v1/auto-snapshot",
        REAL_IP,
        Some(&token),
        json!({ "revision": 0, "ciphertext": bytes }),
    )
    .await;
    assert_eq!(upload.0, StatusCode::OK);
    assert_eq!(upload.2["revision"], 1);
    assert_eq!(
        call(
            &app,
            "GET",
            "/v1/snapshot",
            REAL_IP,
            Some(&token),
            Value::Null,
        )
        .await
        .2,
        json!({ "revision": 0, "ciphertext": null })
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/v1/auto-snapshot",
            REAL_IP,
            Some(&token),
            Value::Null,
        )
        .await
        .2,
        json!({ "revision": 1, "ciphertext": bytes })
    );
}

#[tokio::test]
async fn completed_verification_does_not_count_and_proof_is_single_use() {
    let app = fixture();
    for _ in 0..11 {
        verify_client(&app, REAL_IP).await;
    }
    let (token, proof) = verify_client(&app, REAL_IP).await;
    assert_eq!(
        call(&app, "POST", "/v1/auth/finish", REAL_IP, None, proof)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/v1/snapshot",
            OTHER_IP,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn abandoned_wrong_password_and_wrong_proof_count_against_same_rolling_window() {
    let app = fixture();
    let (token, _) = verify_client(&app, REAL_IP).await;
    let wrong_password = b"test-incorrect-password";
    let (state, response) = challenge(&app, REAL_IP, wrong_password).await;
    assert!(client_finish(state, wrong_password, &response).is_none());
    let (state, response) = challenge(&app, REAL_IP, PASSWORD).await;
    let (mut proof, _) = client_finish(state, PASSWORD, &response).unwrap();
    proof[0] ^= 1;
    let invalid = call(
        &app,
        "POST",
        "/v1/auth/finish",
        REAL_IP,
        None,
        json!({
            "id": response["id"], "request": B64.encode(proof)
        }),
    )
    .await;
    assert_eq!(invalid.0, StatusCode::UNAUTHORIZED);
    for _ in 0..8 {
        challenge(&app, REAL_IP, PASSWORD).await;
    }
    let limit = call(
        &app,
        "POST",
        "/v1/auth/start",
        REAL_IP,
        None,
        json!({"request": "AAAA"}),
    )
    .await;
    assert_eq!(limit.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limit.1[header::RETRY_AFTER], "1800");
    assert_eq!(
        call(
            &app,
            "GET",
            "/v1/snapshot",
            REAL_IP,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );

    verify_client(&app, OTHER_IP).await;
}

#[tokio::test]
async fn spoofed_header_does_not_rotate_rate_limit_for_untrusted_socket_peer() {
    let app = fixture();
    for last in 1..=10 {
        let result = call_from(
            &app,
            "POST",
            "/v1/auth/start",
            "127.0.0.2:40001",
            &format!("192.0.2.{last}"),
            None,
            json!({"request": "AAAA"}),
        )
        .await;
        assert_eq!(result.0, StatusCode::UNAUTHORIZED);
    }
    let limit = call_from(
        &app,
        "POST",
        "/v1/auth/start",
        "127.0.0.2:40001",
        "192.0.2.11",
        None,
        json!({"request": "AAAA"}),
    )
    .await;
    assert_eq!(limit.0, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn different_ip_cannot_consume_challenge() {
    let app = fixture();
    let (state, challenge) = challenge(&app, REAL_IP, PASSWORD).await;
    let (proof, _) = client_finish(state, PASSWORD, &challenge).unwrap();
    let body = json!({ "id": challenge["id"], "request": B64.encode(proof) });
    assert_eq!(
        call(
            &app,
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
    assert_eq!(
        call(&app, "POST", "/v1/auth/finish", REAL_IP, None, body)
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn signed_requests_reject_replay_tampering_and_cross_session_use() {
    let app = fixture();
    let (session, _) = verify_client(&app, REAL_IP).await;
    let (other, _) = verify_client(&app, REAL_IP).await;
    let body = json!({"revision": 0, "ciphertext": "dGVzdA"}).to_string();
    let changed = json!({"revision": 0, "ciphertext": "dGVzdDI"}).to_string();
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
            raw_call(&app, method, "/v1/snapshot", PEER, ip, Some(proof), data)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, headers, reply) = raw_call(
        &app,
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
            &app,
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
            &app,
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
async fn bearer_is_not_an_authentication_fallback() {
    let app = fixture();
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
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
}
