use arkhe_provenance_mcp::{
    build_router, ArkheMcp, ArkheMcpConfig, JwtAuthConfig, JwtAuthenticator, JwtKeySource,
    SCOPE_RUNTIME_EVIDENCE_READ,
};
use axum::{
    extract::Path,
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use base64::Engine;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use reqwest::Client;
use ring::signature::{Ed25519KeyPair, KeyPair};
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TEST_ISSUER: &str = "https://auth.arkhe.test";
const TEST_AUDIENCE: &str = "arkhe-provenance-mcp";
const TEST_RUNTIME_SECRET: &str = "internal-runtime-secret-token";

#[derive(Serialize)]
struct TestJwtClaims {
    sub: String,
    iss: String,
    aud: String,
    exp: usize,
    tenant_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
}

fn generate_ed25519_pems() -> (String, String) {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();

    let priv_pem = encode_pem("PRIVATE KEY", pkcs8.as_ref());
    let mut spki = vec![
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    spki.extend_from_slice(keypair.public_key().as_ref());
    let pub_pem = encode_pem("PUBLIC KEY", &spki);

    (priv_pem, pub_pem)
}

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn now_secs() -> usize {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as usize
}

fn sign_token(
    priv_pem: &str,
    tenant_id: &str,
    scope: Option<&str>,
    issuer: &str,
    audience: &str,
    exp: usize,
) -> String {
    encode(
        &Header::new(Algorithm::EdDSA),
        &TestJwtClaims {
            sub: format!("user-{tenant_id}"),
            iss: issuer.to_owned(),
            aud: audience.to_owned(),
            exp,
            tenant_id: tenant_id.to_owned(),
            scope: scope.map(ToOwned::to_owned),
        },
        &EncodingKey::from_ed_pem(priv_pem.as_bytes()).unwrap(),
    )
    .unwrap()
}

fn unsigned_none_jwt(tenant_id: &str) -> String {
    let header =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        json!({
            "sub": "attacker",
            "iss": TEST_ISSUER,
            "aud": TEST_AUDIENCE,
            "exp": now_secs() + 300,
            "tenant_id": tenant_id,
            "scope": SCOPE_RUNTIME_EVIDENCE_READ,
        })
        .to_string(),
    );
    format!("{header}.{payload}.")
}

async fn temporary_postgres() -> anyhow::Result<(Option<PostgreSQL>, PgPool)> {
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
        postgres.create_database("arkhe_auth_test").await?;

        let database_url = postgres.settings().url("arkhe_auth_test");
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

    Ok((postgres, pool))
}

async fn start_mock_runtime_server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);

    let app = Router::new().route(
        "/v1/evidence/{digest}",
        get(move |headers: HeaderMap, Path(digest): Path<String>| {
            let hits = Arc::clone(&hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let bearer = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.strip_prefix("Bearer "))
                    .unwrap_or("");
                if bearer != TEST_RUNTIME_SECRET {
                    return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "denied" })));
                }
                let mut bytes = [0u8; 32];
                if let Ok(decoded) = hex::decode(&digest) {
                    if decoded.len() == 32 {
                        bytes.copy_from_slice(&decoded);
                    }
                }
                let digest32 = arkhe_runtime_client::Digest32(bytes);
                let envelope = arkhe_runtime_client::EvidenceEnvelope {
                    record_hash: digest32,
                    kind: "EvidenceEnvelope".into(),
                    subject: digest32,
                    payload_digest: digest32,
                    policy_digest: None,
                    causal_parents: vec![],
                };
                (
                    StatusCode::OK,
                    Json(serde_json::to_value(envelope).unwrap()),
                )
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (format!("http://{addr}"), hits, handle)
}

async fn init_mcp_session(client: &Client, mcp_url: &str, token: &str) -> Option<String> {
    let init_resp = client
        .post(mcp_url)
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "auth-integration-test", "version": "0.1.0" }
            }
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(
        init_resp.status(),
        reqwest::StatusCode::OK,
        "initialize failed: {}",
        init_resp.text().await.unwrap_or_default()
    );
    let session_id = init_resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let mut notif_req = client
        .post(mcp_url)
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream");
    if let Some(sid) = &session_id {
        notif_req = notif_req.header("mcp-session-id", sid);
    }
    let notif_resp = notif_req
        .json(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .send()
        .await
        .unwrap();
    assert!(notif_resp.status().is_success());

    session_id
}

async fn call_mcp_tool(
    client: &Client,
    mcp_url: &str,
    token: &str,
    session_id: Option<&str>,
    tool_name: &str,
    arguments: Value,
) -> (reqwest::StatusCode, Value) {
    let mut req = client
        .post(mcp_url)
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream");
    if let Some(sid) = session_id {
        req = req.header("mcp-session-id", sid);
    }
    let resp = req
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": tool_name,
                "arguments": arguments
            }
        }))
        .send()
        .await
        .unwrap();

    let status = resp.status();
    let body: Value = resp.json().await.unwrap();
    (status, body)
}

async fn seed_work(pool: &PgPool, tenant_id: &str, work_uuid: Uuid, blake3_hash: &str) {
    sqlx::query("INSERT INTO works (uuid, blake3_hash, tenant_id) VALUES ($1, $2, $3)")
        .bind(work_uuid)
        .bind(blake3_hash)
        .bind(tenant_id)
        .execute(pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO royalty_status (work_uuid, state, currency, source) VALUES ($1, 'settled', 'USDC', 'indexer')",
    )
    .bind(work_uuid)
    .execute(pool)
    .await
    .unwrap();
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
            'verify_provenance', '0.2.1', 'phase-a-free-v1', 'phase-a-free-verify',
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

#[tokio::test]
async fn mcp_enforces_jwt_auth_tenant_isolation_and_runtime_evidence_scope() -> anyhow::Result<()> {
    let (postgres, pool) = temporary_postgres().await?;
    let (runtime_url, runtime_hits, runtime_handle) = start_mock_runtime_server().await;
    let (priv_pem, pub_pem) = generate_ed25519_pems();

    // Seed tenant-a and tenant-b works and evidence.
    let work_a = Uuid::new_v4();
    let hash_a = "a".repeat(64);
    seed_work(&pool, "tenant-a", work_a, &hash_a).await;

    let work_b = Uuid::new_v4();
    let hash_b = "b".repeat(64);
    seed_work(&pool, "tenant-b", work_b, &hash_b).await;

    let digest_a = "c".repeat(64);
    let digest_b = "d".repeat(64);
    seed_evidence_usage(&pool, "tenant-a", &digest_a).await;
    seed_evidence_usage(&pool, "tenant-b", &digest_b).await;

    let tenant_b_initial_usage = usage_count_for_tenant(&pool, "tenant-b").await;
    assert_eq!(tenant_b_initial_usage, 1);

    let mcp_config = ArkheMcpConfig {
        price_book_version: "phase-a-free-v1".into(),
        runtime_url: Some(runtime_url),
        runtime_token: Some(TEST_RUNTIME_SECRET.into()),
        ..Default::default()
    };
    let mcp = ArkheMcp::new(
        pool.clone(),
        "http://127.0.0.1:1",
        "phase-a-free-v1",
        mcp_config,
    )?;
    let authenticator = Arc::new(JwtAuthenticator::from_static_config(JwtAuthConfig {
        issuer: TEST_ISSUER.into(),
        audience: TEST_AUDIENCE.into(),
        key_source: JwtKeySource::PublicKeyPem(pub_pem),
        leeway_secs: 0,
    })?);

    let cancel = CancellationToken::new();
    let app = build_router(mcp, authenticator, cancel.child_token());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let base_url = format!("http://{addr}");
    let mcp_url = format!("{base_url}/mcp");
    let client = Client::new();

    // 1. /health remains unauthenticated and returns static "ok".
    let health = client.get(format!("{base_url}/health")).send().await?;
    assert_eq!(health.status(), reqwest::StatusCode::OK);
    assert_eq!(health.text().await?, "ok");

    // 2. Unauthenticated POST /mcp JSON-RPC tools/call for get_royalty_status and get_runtime_evidence -> 401.
    for tool_call in [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "get_royalty_status",
                "arguments": {
                    "tenant_id": "tenant-b",
                    "idempotency_key": "unauth-royalty-1",
                    "work_id": work_b.to_string()
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_runtime_evidence",
                "arguments": {
                    "digest": digest_b
                }
            }
        }),
    ] {
        let resp = client
            .post(&mcp_url)
            .header("accept", "application/json, text/event-stream")
            .json(&tool_call)
            .send()
            .await?;
        assert_eq!(resp.status(), reqwest::StatusCode::UNAUTHORIZED);
    }

    // 3. Invalid JWTs (expired, unsigned alg=none, wrong audience, wrong issuer) -> 401.
    let expired_jwt = sign_token(
        &priv_pem,
        "tenant-a",
        Some(SCOPE_RUNTIME_EVIDENCE_READ),
        TEST_ISSUER,
        TEST_AUDIENCE,
        now_secs() - 60,
    );
    let wrong_aud_jwt = sign_token(
        &priv_pem,
        "tenant-a",
        Some(SCOPE_RUNTIME_EVIDENCE_READ),
        TEST_ISSUER,
        "wrong-audience",
        now_secs() + 300,
    );
    let wrong_iss_jwt = sign_token(
        &priv_pem,
        "tenant-a",
        Some(SCOPE_RUNTIME_EVIDENCE_READ),
        "https://evil-issuer.test",
        TEST_AUDIENCE,
        now_secs() + 300,
    );
    let none_jwt = unsigned_none_jwt("tenant-a");

    for bad_token in [&expired_jwt, &wrong_aud_jwt, &wrong_iss_jwt, &none_jwt] {
        let resp = client
            .post(&mcp_url)
            .bearer_auth(bad_token)
            .header("accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 99,
                "method": "tools/call",
                "params": {
                    "name": "get_royalty_status",
                    "arguments": {
                        "idempotency_key": "bad-jwt-1",
                        "work_id": work_a.to_string()
                    }
                }
            }))
            .send()
            .await?;
        assert_eq!(resp.status(), reqwest::StatusCode::UNAUTHORIZED);
    }

    // 4. Authenticated tenant-a WITHOUT runtime:evidence:read scope.
    let token_a_no_scope = sign_token(
        &priv_pem,
        "tenant-a",
        None,
        TEST_ISSUER,
        TEST_AUDIENCE,
        now_secs() + 300,
    );
    let session_a = init_mcp_session(&client, &mcp_url, &token_a_no_scope).await;

    // 4a. Cross-tenant billing spoofing attempt (tenant-a supplies tenant_id="tenant-b"):
    //     Must be rejected and bill ZERO rows to tenant-b.
    let (status, spoof_body) = call_mcp_tool(
        &client,
        &mcp_url,
        &token_a_no_scope,
        session_a.as_deref(),
        "get_royalty_status",
        json!({
            "tenant_id": "tenant-b",
            "idempotency_key": "spoof-attempt-1",
            "work_id": work_b.to_string()
        }),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert!(
        spoof_body.get("error").is_some()
            || spoof_body
                .pointer("/result/isError")
                .and_then(Value::as_bool)
                == Some(true),
        "expected authorization error for tenant_id mismatch, got: {spoof_body}"
    );
    assert_eq!(
        usage_count_for_tenant(&pool, "tenant-b").await,
        tenant_b_initial_usage,
        "victim tenant-b must not be billed on spoofed request"
    );

    // 4b. Cross-tenant IDOR attempt (tenant-a requests tenant-b's work_id without spoofing tenant_id):
    //     Must return found=false and bill tenant-a (not tenant-b).
    let (status, cross_body) = call_mcp_tool(
        &client,
        &mcp_url,
        &token_a_no_scope,
        session_a.as_deref(),
        "get_royalty_status",
        json!({
            "idempotency_key": "cross-tenant-work-1",
            "work_id": work_b.to_string()
        }),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    let cross_text = cross_body
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("expected tool result text");
    let cross_royalty: Value = serde_json::from_str(cross_text)?;
    assert_eq!(cross_royalty["found"], json!(false));
    assert_eq!(
        usage_count_for_tenant(&pool, "tenant-b").await,
        tenant_b_initial_usage,
        "victim tenant-b must have zero new usage_events rows"
    );

    // 4c. Same-tenant royalty lookup succeeds and meters under tenant-a.
    let (status, own_body) = call_mcp_tool(
        &client,
        &mcp_url,
        &token_a_no_scope,
        session_a.as_deref(),
        "get_royalty_status",
        json!({
            "idempotency_key": "own-work-1",
            "work_id": work_a.to_string()
        }),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    let own_text = own_body
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("expected tool result text");
    let own_royalty: Value = serde_json::from_str(own_text)?;
    assert_eq!(own_royalty["found"], json!(true));
    assert_eq!(own_royalty["state"], json!("settled"));

    // 4d. get_runtime_evidence WITHOUT required scope is rejected BEFORE hitting arkhe-runtime.
    let (status, no_scope_body) = call_mcp_tool(
        &client,
        &mcp_url,
        &token_a_no_scope,
        session_a.as_deref(),
        "get_runtime_evidence",
        json!({ "digest": digest_a }),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert!(
        no_scope_body.get("error").is_some()
            || no_scope_body
                .pointer("/result/isError")
                .and_then(Value::as_bool)
                == Some(true),
        "expected scope denial, got: {no_scope_body}"
    );
    assert_eq!(
        runtime_hits.load(Ordering::SeqCst),
        0,
        "arkhe-runtime must not be called when scope is missing"
    );

    // 5. Authenticated tenant-a WITH runtime:evidence:read scope.
    let token_a_scoped = sign_token(
        &priv_pem,
        "tenant-a",
        Some(SCOPE_RUNTIME_EVIDENCE_READ),
        TEST_ISSUER,
        TEST_AUDIENCE,
        now_secs() + 300,
    );
    let session_a_scoped = init_mcp_session(&client, &mcp_url, &token_a_scoped).await;

    // 5a. Requesting tenant-b's digest is denied BEFORE hitting arkhe-runtime.
    let (status, foreign_ev_body) = call_mcp_tool(
        &client,
        &mcp_url,
        &token_a_scoped,
        session_a_scoped.as_deref(),
        "get_runtime_evidence",
        json!({ "digest": digest_b }),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    assert!(
        foreign_ev_body.get("error").is_some()
            || foreign_ev_body
                .pointer("/result/isError")
                .and_then(Value::as_bool)
                == Some(true),
        "expected cross-tenant evidence denial, got: {foreign_ev_body}"
    );
    assert_eq!(
        runtime_hits.load(Ordering::SeqCst),
        0,
        "arkhe-runtime must not be called for another tenant's digest"
    );

    // 5b. Requesting tenant-a's own digest succeeds, hits arkhe-runtime once, and meters usage_events.
    let tenant_a_before_ev = usage_count_for_tenant(&pool, "tenant-a").await;
    let (status, own_ev_body) = call_mcp_tool(
        &client,
        &mcp_url,
        &token_a_scoped,
        session_a_scoped.as_deref(),
        "get_runtime_evidence",
        json!({
            "digest": digest_a,
            "idempotency_key": "runtime-ev-own-1"
        }),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    let own_ev_text = own_ev_body
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("expected runtime evidence tool result text");
    let own_ev_json: Value = serde_json::from_str(own_ev_text)?;
    assert_eq!(own_ev_json["envelope"]["record_hash"], json!(digest_a));
    assert_eq!(runtime_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        usage_count_for_tenant(&pool, "tenant-a").await,
        tenant_a_before_ev + 1
    );
    assert_eq!(
        usage_count_for_tenant(&pool, "tenant-b").await,
        tenant_b_initial_usage
    );

    cancel.cancel();
    server_handle.abort();
    runtime_handle.abort();
    pool.close().await;
    if let Some(postgres) = postgres {
        postgres.stop().await?;
    }
    Ok(())
}
