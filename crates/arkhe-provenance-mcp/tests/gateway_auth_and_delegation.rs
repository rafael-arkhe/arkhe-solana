use arkhe_provenance_mcp::{
    build_mcp_router,
    runtime_client::{
        verify_delegated_runtime_token, HttpRuntimeEvidenceClient, RuntimeEvidencePort,
    },
    validate_bind_addr, ArkheMcp, ArkheMcpConfig, GatewayAssertionClaims, GatewayAssertionVerifier,
    GATEWAY_ASSERTION_HEADER,
};
use axum::{
    extract::Path,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use reqwest::Client;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

fn lazy_pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .connect_lazy("postgres://arkhe:arkhe@127.0.0.1:5432/arkhe_unused")
        .expect("connect_lazy must succeed without opening a socket")
}

fn sign_assertion(verifier: &GatewayAssertionVerifier, tenant_id: &str, ttl_secs: i64) -> String {
    let now = Utc::now().timestamp();
    verifier
        .sign(&GatewayAssertionClaims {
            tenant_id: tenant_id.to_owned(),
            sub: format!("spiffe://arkhe.internal/ns/prod/sa/{tenant_id}"),
            iat: now - 2,
            exp: now + ttl_secs,
            jti: Some(uuid::Uuid::new_v4().to_string()),
            cert_thumbprint: Some("aa".repeat(32)),
        })
        .expect("signing assertion must succeed")
}

async fn initialize_mcp_session(
    http: &Client,
    base_url: &str,
    assertion: &str,
) -> (StatusCode, Option<String>) {
    let resp = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, assertion)
        .header("accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "gateway-test", "version": "1.0.0" }
            }
        }))
        .send()
        .await
        .expect("HTTP request to /mcp failed");

    let status = resp.status();
    let session_id = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    (status, session_id)
}

#[tokio::test]
async fn unsigned_forged_and_expired_mcp_requests_return_401_and_runtime_uses_delegated_tenant_tokens(
) {
    let digest = "d".repeat(64);
    let delegation_key = "runtime-delegation-signing-secret-32b";
    let observed_runtime_tokens: Arc<Mutex<Vec<(String, String)>>> =
        Arc::new(Mutex::new(Vec::new()));

    // Mock arkhe-runtime verifying delegated per-tenant credentials.
    let observed_clone = Arc::clone(&observed_runtime_tokens);
    let expected_digest = digest.clone();
    let runtime_app = Router::new().route(
        "/v1/evidence/{digest}",
        get(move |headers: HeaderMap, Path(req_digest): Path<String>| {
            let observed = Arc::clone(&observed_clone);
            let expected = expected_digest.clone();
            async move {
                let bearer = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.strip_prefix("Bearer "))
                    .unwrap_or("");
                let claims = match verify_delegated_runtime_token(
                    bearer,
                    delegation_key.as_bytes(),
                    Utc::now().timestamp(),
                ) {
                    Ok(c) => c,
                    Err(_) => {
                        return (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"error": "invalid_delegated_token"})),
                        );
                    }
                };
                observed
                    .lock()
                    .unwrap()
                    .push((claims.tenant_id.clone(), bearer.to_owned()));

                if req_digest != expected {
                    return (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"})));
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "record_hash": req_digest,
                        "kind": "EvidenceEnvelope",
                        "subject": claims.tenant_id,
                    })),
                )
            }
        }),
    );

    let runtime_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let runtime_addr = runtime_listener.local_addr().unwrap();
    let runtime_handle = tokio::spawn(async move {
        let _ = axum::serve(runtime_listener, runtime_app).await;
    });

    let gateway_verifier =
        Arc::new(GatewayAssertionVerifier::new(b"gateway-hmac-secret-32-bytes-key").unwrap());
    let config = ArkheMcpConfig {
        price_book_version: "phase-b-settlement-v1".into(),
        runtime_url: Some(format!("http://{runtime_addr}")),
        runtime_delegation_key: Some(delegation_key.into()),
        ..Default::default()
    };
    let shared = ArkheMcp::new(
        lazy_pool(),
        "http://127.0.0.1:18081",
        "phase-b-settlement-v1",
        config,
    )
    .expect("ArkheMcp::new must succeed with runtime delegation key");

    let cancellation = CancellationToken::new();
    let app = build_mcp_router(
        shared,
        Arc::clone(&gateway_verifier),
        cancellation.child_token(),
    );
    let mcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp_addr = mcp_listener.local_addr().unwrap();
    let mcp_handle = tokio::spawn(async move {
        let _ = axum::serve(mcp_listener, app).await;
    });

    let base_url = format!("http://{mcp_addr}");
    let http = Client::new();

    // 1. /health remains a minimal liveness route with no sensitive data.
    let health = http.get(format!("{base_url}/health")).send().await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(health.text().await.unwrap(), "ok");

    // 2. Direct unsigned POST /mcp must fail closed with HTTP 401.
    let unsigned = http
        .post(format!("{base_url}/mcp"))
        .header("accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);

    // 3. Raw unsigned X-Tenant-Id header must NEVER be trusted -> HTTP 401.
    let raw_header = http
        .post(format!("{base_url}/mcp"))
        .header("x-tenant-id", "tenant-alpha")
        .header("accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(raw_header.status(), StatusCode::UNAUTHORIZED);

    // 4. Forged assertion signed with wrong key -> HTTP 401.
    let attacker_verifier = GatewayAssertionVerifier::new(b"attacker-forged-key").unwrap();
    let forged_assertion = sign_assertion(&attacker_verifier, "tenant-alpha", 60);
    let (forged_status, _) = initialize_mcp_session(&http, &base_url, &forged_assertion).await;
    assert_eq!(forged_status, StatusCode::UNAUTHORIZED);

    // 5. Expired assertion -> HTTP 401.
    let expired_assertion = gateway_verifier
        .sign(&GatewayAssertionClaims {
            tenant_id: "tenant-alpha".into(),
            sub: "spiffe://arkhe/alpha".into(),
            iat: Utc::now().timestamp() - 120,
            exp: Utc::now().timestamp() - 10,
            jti: None,
            cert_thumbprint: None,
        })
        .unwrap();
    let (expired_status, _) = initialize_mcp_session(&http, &base_url, &expired_assertion).await;
    assert_eq!(expired_status, StatusCode::UNAUTHORIZED);

    // 6. Valid signed gateway assertion for tenant-alpha invokes get_runtime_evidence and
    //    delegates a verifiable tenant-alpha credential to arkhe-runtime.
    let alpha_assertion = sign_assertion(&gateway_verifier, "tenant-alpha", 60);
    let (init_status, session_id) =
        initialize_mcp_session(&http, &base_url, &alpha_assertion).await;
    assert_eq!(init_status, StatusCode::OK);

    if let Some(ref sid) = session_id {
        let initialized_resp = http
            .post(format!("{base_url}/mcp"))
            .header(GATEWAY_ASSERTION_HEADER, &alpha_assertion)
            .header("mcp-session-id", sid)
            .header("accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }))
            .send()
            .await
            .unwrap();
        assert!(initialized_resp.status().is_success());
    }

    let mut req_alpha = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, &alpha_assertion)
        .header("accept", "application/json, text/event-stream");
    if let Some(ref sid) = session_id {
        req_alpha = req_alpha.header("mcp-session-id", sid);
    }
    let call_alpha = req_alpha
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_runtime_evidence",
                "arguments": { "digest": digest }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(call_alpha.status(), StatusCode::OK);
    let alpha_body: Value = call_alpha.json().await.unwrap();
    let alpha_text = alpha_body["result"]["content"][0]["text"]
        .as_str()
        .expect("tool result text");
    let alpha_payload: Value = serde_json::from_str(alpha_text).unwrap();
    assert_eq!(alpha_payload["tenant_id"], "tenant-alpha");
    assert_eq!(alpha_payload["envelope"]["subject"], "tenant-alpha");

    // 7. Calling with a valid tenant-beta assertion produces a distinct tenant-beta runtime token.
    let beta_assertion = sign_assertion(&gateway_verifier, "tenant-beta", 60);
    let (beta_init_status, beta_session_id) =
        initialize_mcp_session(&http, &base_url, &beta_assertion).await;
    assert_eq!(beta_init_status, StatusCode::OK);

    if let Some(ref sid) = beta_session_id {
        let _ = http
            .post(format!("{base_url}/mcp"))
            .header(GATEWAY_ASSERTION_HEADER, &beta_assertion)
            .header("mcp-session-id", sid)
            .header("accept", "application/json, text/event-stream")
            .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .send()
            .await
            .unwrap();
    }

    let mut req_beta = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, &beta_assertion)
        .header("accept", "application/json, text/event-stream");
    if let Some(ref sid) = beta_session_id {
        req_beta = req_beta.header("mcp-session-id", sid);
    }
    let call_beta = req_beta
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_runtime_evidence",
                "arguments": { "digest": digest }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(call_beta.status(), StatusCode::OK);

    // Verify arkhe-runtime saw distinct, tenant-scoped credentials (never a shared static token).
    {
        let tokens = observed_runtime_tokens.lock().unwrap();
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].0, "tenant-alpha");
        assert_eq!(tokens[1].0, "tenant-beta");
        assert_ne!(
            tokens[0].1, tokens[1].1,
            "outbound arkhe-runtime requests must never share a static token across tenants"
        );
    }

    // 8. Authenticated tenant-alpha attempting to spoof tenant-beta in JSON-RPC body fails closed.
    let mut req_spoof = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, &alpha_assertion)
        .header("accept", "application/json, text/event-stream");
    if let Some(ref sid) = session_id {
        req_spoof = req_spoof.header("mcp-session-id", sid);
    }
    let spoof_call = req_spoof
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "get_royalty_status",
                "arguments": {
                    "tenant_id": "tenant-beta",
                    "idempotency_key": "spoof-attempt-1",
                    "work_id": "00000000-0000-0000-0000-000000000001"
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(spoof_call.status(), StatusCode::OK);
    let spoof_body: Value = spoof_call.json().await.unwrap();
    assert!(
        spoof_body.get("error").is_some(),
        "spoofed tenant_id in JSON-RPC body must fail closed: {spoof_body}"
    );
    assert!(
        spoof_body["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("tenant_id mismatch"),
        "expected tenant_id mismatch error, got: {spoof_body}"
    );

    cancellation.cancel();
    mcp_handle.abort();
    runtime_handle.abort();
}

#[tokio::test]
async fn runtime_client_supports_per_request_token_exchange_and_rejects_static_token_config() {
    let digest = "e".repeat(64);
    let exchange_app = Router::new().route(
        "/v1/token-exchange",
        post(|Json(body): Json<Value>| async move {
            let tenant = body["tenant_id"].as_str().unwrap_or("");
            (
                StatusCode::OK,
                Json(json!({
                    "access_token": format!("exchanged-token-for-{tenant}"),
                    "tenant_id": tenant,
                })),
            )
        }),
    );
    let exchange_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let exchange_addr = exchange_listener.local_addr().unwrap();
    let exchange_handle = tokio::spawn(async move {
        let _ = axum::serve(exchange_listener, exchange_app).await;
    });

    let expected_digest = digest.clone();
    let runtime_app = Router::new().route(
        "/v1/evidence/{digest}",
        get(move |headers: HeaderMap, Path(req_digest): Path<String>| {
            let expected = expected_digest.clone();
            async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if auth != "Bearer exchanged-token-for-tenant-gamma" || req_digest != expected {
                    return (StatusCode::UNAUTHORIZED, Json(json!({"error": "denied"})));
                }
                (
                    StatusCode::OK,
                    Json(json!({"record_hash": req_digest, "kind": "EvidenceEnvelope"})),
                )
            }
        }),
    );
    let runtime_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let runtime_addr = runtime_listener.local_addr().unwrap();
    let runtime_handle = tokio::spawn(async move {
        let _ = axum::serve(runtime_listener, runtime_app).await;
    });

    let client = HttpRuntimeEvidenceClient::with_token_exchange(
        format!("http://{runtime_addr}"),
        format!("http://{exchange_addr}/v1/token-exchange"),
    )
    .unwrap();
    let env = client.get_evidence("tenant-gamma", &digest).await.unwrap();
    assert_eq!(env.record_hash, digest);

    // ArkheMcp::new must fail closed when runtime_url is configured without delegation/exchange.
    let misconfigured = ArkheMcp::new(
        lazy_pool(),
        "http://127.0.0.1:18081",
        "phase-b-settlement-v1",
        ArkheMcpConfig {
            runtime_url: Some(format!("http://{runtime_addr}")),
            ..Default::default()
        },
    );
    assert!(
        misconfigured.is_err(),
        "runtime_url without delegation key or token exchange URL must fail closed"
    );

    // Non-loopback bind without mTLS must fail closed.
    assert!(validate_bind_addr(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080),
        false
    )
    .is_err());

    exchange_handle.abort();
    runtime_handle.abort();
}
