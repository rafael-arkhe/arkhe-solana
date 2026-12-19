use arkhe_provenance_mcp::{
    build_mcp_router, prepare_listener_mtls,
    runtime_client::{
        verify_delegated_runtime_token, HttpRuntimeEvidenceClient, RuntimeEvidencePort,
    },
    serve_router_with_mtls, validate_bind_addr, ArkheMcp, ArkheMcpConfig, GatewayAssertionClaims,
    GatewayAssertionVerifier, MtlsConfig, GATEWAY_ASSERTION_HEADER,
};
use axum::{
    extract::Path,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use reqwest::Client;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool, Row};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn lazy_pool() -> PgPool {
    PgPoolOptions::new()
        .connect_lazy("postgres://arkhe:arkhe@127.0.0.1:5432/arkhe_unused")
        .expect("connect_lazy must succeed without opening a socket")
}

async fn temporary_postgres(db_name: &str) -> anyhow::Result<(Option<PostgreSQL>, PgPool)> {
    let (postgres, pool) = if let Ok(url) = std::env::var("TEST_DATABASE_URL") {
        let pool = PgPool::connect(&url).await?;
        (None, pool)
    } else {
        let settings = SettingsBuilder::new()
            .version(VersionReq::parse("=16.4.0")?)
            .host("127.0.0.1")
            .port(0)
            .username("postgres")
            .password("arkhe-test")
            .timeout(Some(Duration::from_secs(60)))
            .temporary(true)
            .build();

        let mut postgres = PostgreSQL::new(settings);
        postgres.setup().await?;
        postgres.start().await?;
        postgres.create_database(db_name).await?;

        let database_url = postgres.settings().url(db_name);
        let pool = PgPool::connect(&database_url).await?;
        (Some(postgres), pool)
    };

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/003_phase_a_metering.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/007_works_tenant_binding.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/009_usage_events_evidence_indexes.sql"
    ))
    .execute(&pool)
    .await?;

    Ok((postgres, pool))
}

async fn seed_evidence_usage(pool: &PgPool, tenant_id: &str, digest: &str) {
    sqlx::query(
        r#"
        INSERT INTO usage_events (
            request_id, idempotency_key, request_digest, tenant_id,
            tool, tool_version, price_book_version, pricing_rule_id,
            started_at, duration_ms, bytes_in, bytes_out,
            execution_status, domain_outcome, verification_level,
            estimated_cost_usd, billable_units, billable_amount_usd,
            evidence_hash, metadata
        ) VALUES (
            $1, $2, $3, $4,
            'verify_provenance', '0.2.1', 'phase-b-settlement-v1', 'phase-a-free-verify',
            NOW(), 5, 100, 100,
            'completed', 'PASS', 'release',
            NULL, 1, $5,
            $6, $7
        )
        "#,
    )
    .bind(Uuid::new_v4())
    .bind(format!("seed-{}", Uuid::new_v4()))
    .bind("1".repeat(64))
    .bind(tenant_id)
    .bind(Decimal::ZERO)
    .bind(digest)
    .bind(json!({ "runtime_evidence_digest": digest }))
    .execute(pool)
    .await
    .unwrap();
}

async fn usage_count_for_tenant(pool: &PgPool, tenant_id: &str) -> i64 {
    sqlx::query("SELECT COUNT(*) AS count FROM usage_events WHERE tenant_id = $1")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("count")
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
) -> anyhow::Result<()> {
    let (postgres, pool) = temporary_postgres("arkhe_gateway_auth_test").await?;
    let alpha_digest = "a".repeat(64);
    let beta_digest = "b".repeat(64);
    seed_evidence_usage(&pool, "tenant-alpha", &alpha_digest).await;
    seed_evidence_usage(&pool, "tenant-beta", &beta_digest).await;

    let delegation_key = "runtime-delegation-signing-secret-32b";
    let observed_runtime_tokens: Arc<Mutex<Vec<(String, String)>>> =
        Arc::new(Mutex::new(Vec::new()));

    // Mock arkhe-runtime verifying delegated per-tenant credentials.
    let observed_clone = Arc::clone(&observed_runtime_tokens);
    let allowed_digests = vec![alpha_digest.clone(), beta_digest.clone()];
    let runtime_app = Router::new().route(
        "/v1/evidence/{digest}",
        get(move |headers: HeaderMap, Path(req_digest): Path<String>| {
            let observed = Arc::clone(&observed_clone);
            let allowed = allowed_digests.clone();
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

                if !allowed.iter().any(|d| d == &req_digest) {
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
        pool.clone(),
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
                "arguments": { "digest": alpha_digest }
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
                "arguments": { "digest": beta_digest }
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
    pool.close().await;
    if let Some(postgres) = postgres {
        postgres.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn gateway_assertion_rejects_unowned_runtime_evidence_and_meters_owned_reads(
) -> anyhow::Result<()> {
    let db_name = "arkhe_gateway_ownership_test";
    let (postgres, admin_pool) = temporary_postgres(db_name).await?;

    // Enforce PostgreSQL Row-Level Security so tenant_owns_evidence, find_idempotency,
    // and append are exercised under real RLS policies.
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/008_tenant_rls.sql"
    ))
    .execute(&admin_pool)
    .await?;

    let app_pool = if let Some(ref pg) = postgres {
        sqlx::raw_sql(
            r#"
            DO $$
            BEGIN
                IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'arkhe_app') THEN
                    CREATE ROLE arkhe_app LOGIN PASSWORD 'arkhe-app-pass' NOSUPERUSER NOCREATEDB NOCREATEROLE;
                END IF;
            END $$;
            GRANT SELECT, INSERT ON works, royalty_status, usage_events TO arkhe_app;
            "#,
        )
        .execute(&admin_pool)
        .await?;

        let app_url = format!(
            "postgres://arkhe_app:arkhe-app-pass@127.0.0.1:{}/{db_name}",
            pg.settings().port
        );
        PgPool::connect(&app_url).await?
    } else {
        admin_pool.clone()
    };

    let alpha_digest = "a".repeat(64);
    let beta_digest = "b".repeat(64);
    seed_evidence_usage(&admin_pool, "tenant-alpha", &alpha_digest).await;
    seed_evidence_usage(&admin_pool, "tenant-beta", &beta_digest).await;

    let alpha_initial_usage = usage_count_for_tenant(&admin_pool, "tenant-alpha").await;
    let beta_initial_usage = usage_count_for_tenant(&admin_pool, "tenant-beta").await;
    assert_eq!(alpha_initial_usage, 1);
    assert_eq!(beta_initial_usage, 1);

    let delegation_key = "runtime-delegation-signing-secret-32b";
    let runtime_hits = Arc::new(AtomicUsize::new(0));
    let runtime_hits_clone = Arc::clone(&runtime_hits);

    let runtime_app = Router::new().route(
        "/v1/evidence/{digest}",
        get(move |headers: HeaderMap, Path(req_digest): Path<String>| {
            let hits = Arc::clone(&runtime_hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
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

    let runtime_listener = TcpListener::bind("127.0.0.1:0").await?;
    let runtime_addr = runtime_listener.local_addr()?;
    let runtime_handle = tokio::spawn(async move {
        let _ = axum::serve(runtime_listener, runtime_app).await;
    });

    let gateway_verifier = Arc::new(GatewayAssertionVerifier::new(
        b"gateway-hmac-secret-32-bytes-key",
    )?);
    let config = ArkheMcpConfig {
        price_book_version: "phase-b-settlement-v1".into(),
        runtime_url: Some(format!("http://{runtime_addr}")),
        runtime_delegation_key: Some(delegation_key.into()),
        ..Default::default()
    };
    let shared = ArkheMcp::new(
        app_pool.clone(),
        "http://127.0.0.1:18081",
        "phase-b-settlement-v1",
        config,
    )?;

    let cancellation = CancellationToken::new();
    let app = build_mcp_router(
        shared,
        Arc::clone(&gateway_verifier),
        cancellation.child_token(),
    );
    let mcp_listener = TcpListener::bind("127.0.0.1:0").await?;
    let mcp_addr = mcp_listener.local_addr()?;
    let mcp_handle = tokio::spawn(async move {
        let _ = axum::serve(mcp_listener, app).await;
    });

    let base_url = format!("http://{mcp_addr}");
    let http = Client::new();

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
            .await?;
        assert!(initialized_resp.status().is_success());
    }

    // 1. tenant-alpha requesting tenant-beta's digest must fail closed with an authorization error
    //    and zero upstream arkhe-runtime hits.
    let mut req_unowned = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, &alpha_assertion)
        .header("accept", "application/json, text/event-stream");
    if let Some(ref sid) = session_id {
        req_unowned = req_unowned.header("mcp-session-id", sid);
    }
    let unowned_resp = req_unowned
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_runtime_evidence",
                "arguments": { "digest": beta_digest }
            }
        }))
        .send()
        .await?;
    assert_eq!(unowned_resp.status(), StatusCode::OK);
    let unowned_body: Value = unowned_resp.json().await?;
    assert!(
        unowned_body.get("error").is_some()
            || unowned_body
                .pointer("/result/isError")
                .and_then(Value::as_bool)
                == Some(true),
        "expected authorization error for unowned digest, got: {unowned_body}"
    );
    let error_msg = unowned_body
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| {
            unowned_body
                .pointer("/result/content/0/text")
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    assert!(
        error_msg.contains("authorization denied"),
        "expected authorization denied message, got: {unowned_body}"
    );
    assert_eq!(
        runtime_hits.load(Ordering::SeqCst),
        0,
        "arkhe-runtime must not be called for another tenant's digest"
    );
    assert_eq!(
        usage_count_for_tenant(&admin_pool, "tenant-alpha").await,
        alpha_initial_usage
    );
    assert_eq!(
        usage_count_for_tenant(&admin_pool, "tenant-beta").await,
        beta_initial_usage
    );

    // 2. tenant-alpha requesting its own digest succeeds, hits arkhe-runtime once,
    //    and records a metered usage_events row for tenant-alpha.
    let mut req_owned = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, &alpha_assertion)
        .header("accept", "application/json, text/event-stream");
    if let Some(ref sid) = session_id {
        req_owned = req_owned.header("mcp-session-id", sid);
    }
    let owned_resp = req_owned
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_runtime_evidence",
                "arguments": {
                    "digest": alpha_digest,
                    "idempotency_key": "gateway-owned-read-1"
                }
            }
        }))
        .send()
        .await?;
    assert_eq!(owned_resp.status(), StatusCode::OK);
    let owned_body: Value = owned_resp.json().await?;
    let owned_text = owned_body
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("expected runtime evidence tool result text");
    let owned_payload: Value = serde_json::from_str(owned_text)?;
    assert_eq!(owned_payload["tenant_id"], "tenant-alpha");
    assert_eq!(
        owned_payload["envelope"]["record_hash"],
        json!(alpha_digest)
    );
    assert_eq!(runtime_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        usage_count_for_tenant(&admin_pool, "tenant-alpha").await,
        alpha_initial_usage + 1
    );
    assert_eq!(
        usage_count_for_tenant(&admin_pool, "tenant-beta").await,
        beta_initial_usage
    );

    // 3. Replaying the same idempotency_key is rejected without hitting arkhe-runtime again.
    let mut req_replay = http
        .post(format!("{base_url}/mcp"))
        .header(GATEWAY_ASSERTION_HEADER, &alpha_assertion)
        .header("accept", "application/json, text/event-stream");
    if let Some(ref sid) = session_id {
        req_replay = req_replay.header("mcp-session-id", sid);
    }
    let replay_resp = req_replay
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "get_runtime_evidence",
                "arguments": {
                    "digest": alpha_digest,
                    "idempotency_key": "gateway-owned-read-1"
                }
            }
        }))
        .send()
        .await?;
    assert_eq!(replay_resp.status(), StatusCode::OK);
    let replay_body: Value = replay_resp.json().await?;
    assert!(
        replay_body.get("error").is_some()
            || replay_body
                .pointer("/result/isError")
                .and_then(Value::as_bool)
                == Some(true),
        "expected duplicate idempotency error, got: {replay_body}"
    );
    assert_eq!(runtime_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        usage_count_for_tenant(&admin_pool, "tenant-alpha").await,
        alpha_initial_usage + 1
    );

    cancellation.cancel();
    mcp_handle.abort();
    runtime_handle.abort();
    app_pool.close().await;
    admin_pool.close().await;
    if let Some(postgres) = postgres {
        postgres.stop().await?;
    }
    Ok(())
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

fn run_openssl(args: &[&str]) {
    let output = std::process::Command::new("openssl")
        .args(args)
        .output()
        .expect("openssl binary must be available for mTLS integration tests");
    assert!(
        output.status.success(),
        "openssl {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn attempt_mtls_health_request(
    addr: SocketAddr,
    client_config: Arc<rustls::ClientConfig>,
) -> std::io::Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let connector = tokio_rustls::TlsConnector::from(client_config);
    let tcp = tokio::net::TcpStream::connect(addr).await?;
    let server_name = rustls_pki_types::ServerName::try_from("localhost")
        .expect("localhost must be a valid DNS ServerName");
    let mut tls = connector.connect(server_name, tcp).await?;
    tls.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await?;
    tls.flush().await?;
    let mut response = Vec::new();
    tls.read_to_end(&mut response).await?;
    Ok(String::from_utf8_lossy(&response).into_owned())
}

#[tokio::test]
async fn non_loopback_bind_requires_active_mtls_acceptor() -> anyhow::Result<()> {
    use rustls_pki_types::pem::PemObject;
    use rustls_pki_types::{CertificateDer, PrivateKeyDer};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();

    // Generate trusted CA, server cert (with localhost/127.0.0.1 SAN), valid client cert,
    // and an untrusted CA + client cert for negative verification.
    let ca_key = dir.join("ca.key");
    let ca_crt = dir.join("ca.crt");
    let server_key = dir.join("server.key");
    let server_csr = dir.join("server.csr");
    let server_crt = dir.join("server.crt");
    let server_ext = dir.join("server.ext");
    let client_key = dir.join("client.key");
    let client_csr = dir.join("client.csr");
    let client_crt = dir.join("client.crt");
    let client_ext = dir.join("client.ext");
    let untrusted_ca_key = dir.join("untrusted_ca.key");
    let untrusted_ca_crt = dir.join("untrusted_ca.crt");
    let untrusted_client_key = dir.join("untrusted_client.key");
    let untrusted_client_csr = dir.join("untrusted_client.csr");
    let untrusted_client_crt = dir.join("untrusted_client.crt");
    let corrupt_pem = dir.join("corrupt.pem");

    std::fs::write(
        &server_ext,
        "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n",
    )?;
    std::fs::write(
        &client_ext,
        "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=clientAuth\n",
    )?;
    std::fs::write(&corrupt_pem, "not a valid pem block\n")?;

    run_openssl(&[
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        ca_key.to_str().unwrap(),
        "-out",
        ca_crt.to_str().unwrap(),
        "-days",
        "2",
        "-subj",
        "/CN=Arkhe Test CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    ]);

    run_openssl(&[
        "req",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        server_key.to_str().unwrap(),
        "-out",
        server_csr.to_str().unwrap(),
        "-subj",
        "/CN=localhost",
    ]);
    run_openssl(&[
        "x509",
        "-req",
        "-in",
        server_csr.to_str().unwrap(),
        "-CA",
        ca_crt.to_str().unwrap(),
        "-CAkey",
        ca_key.to_str().unwrap(),
        "-CAcreateserial",
        "-out",
        server_crt.to_str().unwrap(),
        "-days",
        "2",
        "-extfile",
        server_ext.to_str().unwrap(),
    ]);

    run_openssl(&[
        "req",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        client_key.to_str().unwrap(),
        "-out",
        client_csr.to_str().unwrap(),
        "-subj",
        "/CN=arkhe-gateway-client",
    ]);
    run_openssl(&[
        "x509",
        "-req",
        "-in",
        client_csr.to_str().unwrap(),
        "-CA",
        ca_crt.to_str().unwrap(),
        "-CAkey",
        ca_key.to_str().unwrap(),
        "-CAcreateserial",
        "-out",
        client_crt.to_str().unwrap(),
        "-days",
        "2",
        "-extfile",
        client_ext.to_str().unwrap(),
    ]);

    run_openssl(&[
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        untrusted_ca_key.to_str().unwrap(),
        "-out",
        untrusted_ca_crt.to_str().unwrap(),
        "-days",
        "2",
        "-subj",
        "/CN=Untrusted Attacker CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    ]);
    run_openssl(&[
        "req",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        untrusted_client_key.to_str().unwrap(),
        "-out",
        untrusted_client_csr.to_str().unwrap(),
        "-subj",
        "/CN=untrusted-client",
    ]);
    run_openssl(&[
        "x509",
        "-req",
        "-in",
        untrusted_client_csr.to_str().unwrap(),
        "-CA",
        untrusted_ca_crt.to_str().unwrap(),
        "-CAkey",
        untrusted_ca_key.to_str().unwrap(),
        "-CAcreateserial",
        "-out",
        untrusted_client_crt.to_str().unwrap(),
        "-days",
        "2",
        "-extfile",
        client_ext.to_str().unwrap(),
    ]);

    let non_loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080);
    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);

    // 1. Non-loopback bind without mTLS configuration must fail closed.
    assert!(
        prepare_listener_mtls(non_loopback, None).is_err(),
        "non-loopback bind without mTLS must fail closed"
    );
    assert!(
        prepare_listener_mtls(loopback, None)?.is_none(),
        "loopback bind without mTLS is permitted without TLS acceptor"
    );

    // 2. Partial mTLS configuration must fail closed rather than falling back to plaintext.
    assert!(
        MtlsConfig::from_optional_paths(Some(server_crt.to_string_lossy().into()), None, None)
            .is_err()
    );
    assert!(MtlsConfig::from_optional_paths(
        Some(server_crt.to_string_lossy().into()),
        Some(server_key.to_string_lossy().into()),
        None,
    )
    .is_err());

    // 3. Invalid, missing, corrupt, or mismatched PEM paths must fail startup before bind validation.
    let missing_cfg = MtlsConfig {
        cert_path: dir.join("missing.crt"),
        key_path: server_key.clone(),
        client_ca_path: ca_crt.clone(),
    };
    assert!(
        prepare_listener_mtls(non_loopback, Some(&missing_cfg)).is_err(),
        "missing cert path must fail startup for non-loopback bind"
    );
    assert!(
        prepare_listener_mtls(loopback, Some(&missing_cfg)).is_err(),
        "missing cert path must fail startup even for loopback bind when mTLS is configured"
    );

    let corrupt_cfg = MtlsConfig {
        cert_path: corrupt_pem.clone(),
        key_path: server_key.clone(),
        client_ca_path: ca_crt.clone(),
    };
    assert!(
        prepare_listener_mtls(non_loopback, Some(&corrupt_cfg)).is_err(),
        "corrupt PEM file must fail startup"
    );

    let mismatched_key_cfg = MtlsConfig {
        cert_path: server_crt.clone(),
        key_path: client_key.clone(),
        client_ca_path: ca_crt.clone(),
    };
    assert!(
        prepare_listener_mtls(non_loopback, Some(&mismatched_key_cfg)).is_err(),
        "mismatched server cert/key pair must fail startup"
    );

    // 4. Valid PEM configuration constructs an active mTLS acceptor and satisfies non-loopback bind.
    let valid_cfg = MtlsConfig {
        cert_path: server_crt.clone(),
        key_path: server_key.clone(),
        client_ca_path: ca_crt.clone(),
    };
    let acceptor = prepare_listener_mtls(non_loopback, Some(&valid_cfg))?
        .expect("valid mTLS config must produce an active TlsAcceptor");

    let app = Router::new().route("/health", get(|| async { "ok" }));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let bound_addr = listener.local_addr()?;
    let shutdown = CancellationToken::new();
    let shutdown_signal = shutdown.clone();
    let server_handle = tokio::spawn(async move {
        serve_router_with_mtls(listener, app, acceptor, async move {
            shutdown_signal.cancelled().await;
        })
        .await
    });

    // 5a. Plaintext HTTP request against the mTLS listener must fail (never return HTTP 200).
    let mut plain_tcp = tokio::net::TcpStream::connect(bound_addr).await?;
    let _ = plain_tcp
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await;
    let mut plain_buf = Vec::new();
    let plain_res = plain_tcp.read_to_end(&mut plain_buf).await;
    let plain_text = String::from_utf8_lossy(&plain_buf);
    assert!(
        plain_res.is_err() || !plain_text.contains("200 OK"),
        "plaintext HTTP client must never succeed against mTLS listener, got: {plain_text:?}"
    );

    // Build shared client root store trusting the test server CA.
    let mut client_roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(&ca_crt)? {
        client_roots.add(cert?)?;
    }
    let client_roots = Arc::new(client_roots);
    let provider = Arc::new(rustls::crypto::ring::default_provider());

    // 5b. TLS client without a client certificate must be rejected by WebPkiClientVerifier.
    let no_cert_client = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(Arc::clone(&client_roots))
            .with_no_client_auth(),
    );
    let no_cert_result = attempt_mtls_health_request(bound_addr, no_cert_client).await;
    assert!(
        no_cert_result.is_err() || !no_cert_result.as_deref().unwrap_or("").contains("200 OK"),
        "TLS client without client certificate must be rejected, got: {no_cert_result:?}"
    );

    // 5c. TLS client presenting a certificate signed by an untrusted CA must be rejected.
    let untrusted_certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(&untrusted_client_crt)?.collect::<Result<Vec<_>, _>>()?;
    let untrusted_key = PrivateKeyDer::from_pem_file(&untrusted_client_key)?;
    let untrusted_client = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(Arc::clone(&client_roots))
            .with_client_auth_cert(untrusted_certs, untrusted_key)?,
    );
    let untrusted_result = attempt_mtls_health_request(bound_addr, untrusted_client).await;
    assert!(
        untrusted_result.is_err() || !untrusted_result.as_deref().unwrap_or("").contains("200 OK"),
        "TLS client signed by untrusted CA must be rejected, got: {untrusted_result:?}"
    );

    // 5d. TLS client presenting a valid certificate signed by the trusted client CA succeeds.
    let valid_certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(&client_crt)?.collect::<Result<Vec<_>, _>>()?;
    let valid_key = PrivateKeyDer::from_pem_file(&client_key)?;
    let valid_client = Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(client_roots)
            .with_client_auth_cert(valid_certs, valid_key)?,
    );
    let valid_response = attempt_mtls_health_request(bound_addr, valid_client).await?;
    assert!(
        valid_response.starts_with("HTTP/1.1 200 OK"),
        "valid mTLS client must receive HTTP 200 OK, got: {valid_response}"
    );
    assert!(
        valid_response.ends_with("\r\n\r\nok"),
        "valid mTLS client must receive /health body 'ok', got: {valid_response}"
    );

    shutdown.cancel();
    server_handle.await??;
    Ok(())
}
