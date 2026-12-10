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
                    token_ttl: Duration::from_secs(60),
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

use std::path::Path;

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    ip: &str,
    token: Option<&str>,
    data: Value,
) -> (StatusCode, HeaderMap, Value) {
    call_from(app, method, uri, PEER, ip, token, data).await
}

async fn call_from(
    app: &Router,
    method: &str,
    uri: &str,
    peer: &str,
    ip: &str,
    token: Option<&str>,
    data: Value,
) -> (StatusCode, HeaderMap, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()))
        .header(PROXY_IP_HEADER, ip)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(data.to_string())).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    assert_eq!(parts.headers[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(body, 1 << 20).await.unwrap();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| panic!("non-JSON: {}", String::from_utf8_lossy(&bytes)));
    (parts.status, parts.headers, json)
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
) -> Option<Vec<u8>> {
    let response = B64.decode(challenge["response"].as_str().unwrap()).unwrap();
    state
        .finish(
            &mut OsRng,
            password,
            CredentialResponse::deserialize(&response).unwrap(),
            ClientLoginFinishParameters::default(),
        )
        .ok()
        .map(|result| result.message.serialize().to_vec())
}

async fn verify_client(app: &Router, ip: &str) -> (String, Value) {
    let (state, challenge) = challenge(app, ip, PASSWORD).await;
    let proof = client_finish(state, PASSWORD, &challenge).unwrap();
    let body = json!({ "id": challenge["id"], "request": B64.encode(proof) });
    let result = call(app, "POST", "/v1/auth/finish", ip, None, body.clone()).await;
    assert_eq!(result.0, StatusCode::OK);
    (result.2["token"].as_str().unwrap().to_owned(), body)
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
    let mut proof = client_finish(state, PASSWORD, &response).unwrap();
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
async fn different_ip_cannot_consume_challenge_or_use_bearer() {
    let app = fixture();
    let (state, challenge) = challenge(&app, REAL_IP, PASSWORD).await;
    let proof = client_finish(state, PASSWORD, &challenge).unwrap();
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
