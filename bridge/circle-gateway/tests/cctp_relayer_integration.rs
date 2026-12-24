use async_trait::async_trait;
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use circle_gateway::{
    deterministic_settlement_nonce, parse_gateway_abi, validate_bridge_endpoint_url,
    validate_endpoint_url, AttestationProvider, BridgeHttpConfig, CctpBurnEvent, CctpBurnRequest,
    CctpDomain, CctpError, CctpRelayer, CircleAttestation, CircleIrisClient, InMemoryNonceStore,
    ManagedCctpSolanaConfig, ManagedCctpSolanaPort, PostgresNonceStore, RoyaltySplit,
    SettlementNonceStore, SolanaSettlementPort, DEFAULT_SOLANA_HTTP_CONNECT_TIMEOUT,
    DEFAULT_SOLANA_HTTP_REQUEST_TIMEOUT, MAX_BRIDGE_HTTP_RESPONSE_BYTES,
    MAX_SOLANA_HTTP_RESPONSE_BYTES,
};
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use sqlx::PgPool;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

struct MockAttestations {
    status: String,
    attestation: Option<String>,
}

#[async_trait]
impl AttestationProvider for MockAttestations {
    async fn fetch_attestation(
        &self,
        _source_domain: u32,
        _source_tx_hash: &str,
        _message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        Ok(CircleAttestation {
            status: self.status.clone(),
            attestation: self.attestation.clone(),
            message: None,
        })
    }
}

#[derive(Default)]
struct MockSolanaPort {
    calls: AtomicUsize,
}

#[async_trait]
impl SolanaSettlementPort for MockSolanaPort {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        _attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(format!(
            "sol_sig_{}_{}",
            event.cctp_nonce,
            &deterministic_nonce[..12]
        ))
    }
}

const HIGH_CCTP_NONCE_HEX: &str =
    "0x000000000000000000000000000000000000000100000000000000000000002a";

fn sample_event() -> CctpBurnEvent {
    CctpBurnEvent {
        work_id: "arkhe:work:001".into(),
        provenance_hash: "a".repeat(64),
        source_domain: CctpDomain::Ethereum.id(),
        destination_domain: CctpDomain::Solana.id(),
        cctp_nonce: HIGH_CCTP_NONCE_HEX.into(),
        source_tx_hash: format!("0x{}", "1".repeat(64)),
        amount_minor_units: 2_500_000,
        mint_recipient: "So11111111111111111111111111111111111111112".into(),
        message_bytes: vec![1, 2, 3, 4],
        message_hash: format!("0x{}", "b".repeat(64)),
    }
}

#[test]
fn embedded_circle_abi_is_valid_and_complete() {
    let abi = parse_gateway_abi().expect("Circle CCTP ABI must parse");
    assert!(abi.len() >= 10);
}

#[test]
fn burn_request_validates_splits_and_fields() {
    let valid = CctpBurnRequest {
        work_id: "work-1".into(),
        provenance_hash: "a".repeat(64),
        source_domain: CctpDomain::Base.id(),
        destination_domain: CctpDomain::Solana.id(),
        amount_minor_units: 1_000_000,
        mint_recipient: "0x1111".into(),
        destination_caller: None,
        splits: vec![
            RoyaltySplit {
                recipient: "creator-a".into(),
                bps: 7_000,
            },
            RoyaltySplit {
                recipient: "creator-b".into(),
                bps: 3_000,
            },
        ],
        client_nonce: "nonce-1".into(),
    };
    assert!(valid.validate().is_ok());

    let mut bad = valid.clone();
    bad.splits[0].bps = 6_000;
    assert!(matches!(bad.validate(), Err(CctpError::InvalidSplits(_))));
}

#[tokio::test]
async fn relayer_settles_once_and_rejects_duplicate_attestations() {
    let attestations = Arc::new(MockAttestations {
        status: "complete".into(),
        attestation: Some(format!("0x{}", "c".repeat(130))),
    });
    let solana = Arc::new(MockSolanaPort::default());
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(attestations, solana.clone(), store);

    let event = sample_event();
    let receipt = relayer
        .relay_burn_event(&event)
        .await
        .expect("first relay must succeed");
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        receipt.deterministic_nonce,
        deterministic_settlement_nonce(
            event.source_domain,
            event.destination_domain,
            &event.cctp_nonce,
            &event.message_hash
        )
    );

    // Replaying the same attestation must fail idempotently without double-settling
    let dup = relayer.relay_burn_event(&event).await;
    assert!(matches!(dup, Err(CctpError::DuplicateNonce { .. })));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn relayer_releases_nonce_when_attestation_is_pending() {
    let attestations = Arc::new(MockAttestations {
        status: "pending_confirmations".into(),
        attestation: None,
    });
    let solana = Arc::new(MockSolanaPort::default());
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(attestations, solana.clone(), store);

    let event = sample_event();
    let err = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(err, CctpError::AttestationPending { .. }));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Retrying while still pending returns AttestationPending (not DuplicateNonce)
    let err2 = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(err2, CctpError::AttestationPending { .. }));
}

async fn temporary_postgres() -> (PostgreSQL, PgPool) {
    let settings = SettingsBuilder::new()
        .version(VersionReq::parse("=16.4.0").unwrap())
        .host("127.0.0.1")
        .port(0)
        .username("postgres")
        .password("arkhe-test")
        .timeout(Some(Duration::from_secs(60)))
        .temporary(true)
        .build();

    let mut postgres = PostgreSQL::new(settings);
    postgres.setup().await.expect("pg setup");
    postgres.start().await.expect("pg start");
    postgres
        .create_database("arkhe_cctp_test")
        .await
        .expect("create db");

    let url = postgres.settings().url("arkhe_cctp_test");
    let pool = PgPool::connect(&url).await.expect("pg connect");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/004_bridge_replay_stores.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply migration 004");
    (postgres, pool)
}

#[tokio::test]
async fn postgres_nonce_store_prevents_replay_across_instances_and_recovers_stale_leases() {
    let (postgres, pool) = temporary_postgres().await;

    let attestations = Arc::new(MockAttestations {
        status: "complete".into(),
        attestation: Some(format!("0x{}", "c".repeat(130))),
    });
    let solana = Arc::new(MockSolanaPort::default());

    let store_a = Arc::new(PostgresNonceStore::new(pool.clone()));
    let store_b = Arc::new(PostgresNonceStore::new(pool.clone()));

    let relayer_a = CctpRelayer::new(attestations.clone(), solana.clone(), store_a.clone());
    let relayer_b = CctpRelayer::new(attestations, solana.clone(), store_b.clone());

    let event = sample_event();
    let receipt = relayer_a
        .relay_burn_event(&event)
        .await
        .expect("first relay must succeed");
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    // Separate store instance (simulating pod restart) rejects duplicate and reads receipt
    let dup = relayer_b.relay_burn_event(&event).await;
    assert!(matches!(dup, Err(CctpError::DuplicateNonce { .. })));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    let persisted = relayer_b
        .get_receipt(&receipt.deterministic_nonce)
        .await
        .expect("persisted receipt must survive across store instances");
    assert_eq!(persisted.solana_tx_signature, receipt.solana_tx_signature);
    assert_eq!(persisted.cctp_nonce, HIGH_CCTP_NONCE_HEX);

    // Stale in-flight lease recovery
    let short_lease_store =
        PostgresNonceStore::new(pool.clone()).with_lease_duration(Duration::from_millis(150));
    let stale_nonce = "99".repeat(32);
    short_lease_store
        .try_reserve(&stale_nonce)
        .await
        .expect("initial lease reservation must succeed");

    // While lease is active, store_b sees DuplicateNonce
    assert!(matches!(
        store_b.try_reserve(&stale_nonce).await,
        Err(CctpError::DuplicateNonce { .. })
    ));

    // After lease expires, store_b recovers the stale in-flight lease
    tokio::time::sleep(Duration::from_millis(250)).await;
    store_b
        .try_reserve(&stale_nonce)
        .await
        .expect("expired in-flight lease must be recoverable");

    pool.close().await;
    postgres.stop().await.expect("pg stop");
}

#[tokio::test]
async fn circle_iris_client_times_out_on_stalled_socket() {
    assert!(matches!(
        CircleIrisClient::with_timeouts(
            "http://127.0.0.1:1",
            Duration::ZERO,
            Duration::from_secs(1),
        ),
        Err(CctpError::InvalidRequest(_))
    ));
    assert!(matches!(
        CircleIrisClient::with_timeouts(
            "http://127.0.0.1:1",
            Duration::from_secs(1),
            Duration::ZERO,
        ),
        Err(CctpError::InvalidRequest(_))
    ));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut held_streams = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held_streams.push(stream);
        }
    });

    let client = Arc::new(
        CircleIrisClient::with_timeouts(
            format!("http://{addr}"),
            Duration::from_secs(1),
            Duration::from_millis(150),
        )
        .expect("valid CircleIrisClient timeouts"),
    );

    let start = Instant::now();
    let err = tokio::time::timeout(
        Duration::from_secs(1),
        client.fetch_attestation(
            CctpDomain::Ethereum.id(),
            &format!("0x{}", "1".repeat(64)),
            &format!("0x{}", "a".repeat(64)),
        ),
    )
    .await
    .expect("CircleIrisClient must time out before outer 1s guard")
    .expect_err("stalled socket must fail with timeout error");
    let elapsed = start.elapsed();

    assert!(
        matches!(err, CctpError::Transport(_)),
        "expected Transport error on stalled socket, got {err:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(2),
        "expected request to time out near 150ms, elapsed={elapsed:?}"
    );

    // Verify that when wired into CctpRelayer, a timed-out attestation fetch releases
    // the in-flight nonce so a subsequent attempt is not blocked by DuplicateNonce.
    let solana = Arc::new(MockSolanaPort::default());
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(client, solana.clone(), store);
    let event = sample_event();

    let first_err = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(first_err, CctpError::Transport(_)));
    let second_err = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(
        matches!(second_err, CctpError::Transport(_)),
        "timed-out attempt must release in-flight nonce rather than stranding DuplicateNonce, got {second_err:?}"
    );
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    server.abort();
}

#[derive(Default)]
struct TimeoutAfterDispatchSolanaCctp {
    calls: AtomicUsize,
}

#[async_trait]
impl SolanaSettlementPort for TimeoutAfterDispatchSolanaCctp {
    async fn mint_and_settle(
        &self,
        _event: &CctpBurnEvent,
        _attestation_hex: &str,
        _deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(CctpError::ReconciliationRequired {
            solana_tx_signature: Some("sol_cctp_sig_timeout_001".into()),
            reason: "timed out waiting for Solana confirmation".into(),
        })
    }
}

#[tokio::test]
async fn relayer_post_dispatch_timeout_enters_reconciliation_required_and_blocks_replay() {
    let attestations = Arc::new(MockAttestations {
        status: "complete".into(),
        attestation: Some(format!("0x{}", "c".repeat(130))),
    });
    let solana = Arc::new(TimeoutAfterDispatchSolanaCctp::default());
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(attestations, solana.clone(), store);

    let event = sample_event();
    let first_err = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(
        first_err,
        CctpError::ReconciliationRequired {
            solana_tx_signature: Some(ref sig),
            ..
        } if sig == "sol_cctp_sig_timeout_001"
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    // Second attempt must fail closed with ReconciliationRequired and NEVER re-dispatch
    let second_err = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(
        second_err,
        CctpError::ReconciliationRequired {
            solana_tx_signature: Some(ref sig),
            ..
        } if sig == "sol_cctp_sig_timeout_001"
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
}

fn spawn_chunked_oversized_http_server(payload: Vec<u8>) -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind chunked server");
    let addr = listener.local_addr().expect("chunked server addr");
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = stream.read(&mut req_buf);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            );
            for chunk in payload.chunks(16 * 1024) {
                let header = format!("{:x}\r\n", chunk.len());
                if stream.write_all(header.as_bytes()).is_err()
                    || stream.write_all(chunk).is_err()
                    || stream.write_all(b"\r\n").is_err()
                {
                    break;
                }
            }
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
        }
    });
    addr
}

#[tokio::test]
async fn managed_cctp_solana_port_enforces_timeout_no_redirect_url_validation_and_body_limit() {
    // 1. Fail-closed URL validation on both executor_base_url and solana_rpc_url.
    for invalid_url in [
        "",
        "not-a-url",
        "file:///etc/passwd",
        "ftp://executor.example/v2",
        "https://user:secret@executor.example",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::ffff:169.254.169.254]/latest/meta-data/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://0.0.0.0:8899",
    ] {
        assert!(
            matches!(
                ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
                    invalid_url,
                    "http://127.0.0.1:8899",
                )),
                Err(CctpError::InvalidRequest(_))
            ),
            "expected invalid executor_base_url to be rejected: {invalid_url}"
        );
        assert!(
            matches!(
                ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
                    "http://127.0.0.1:8080",
                    invalid_url,
                )),
                Err(CctpError::InvalidRequest(_))
            ),
            "expected invalid solana_rpc_url to be rejected: {invalid_url}"
        );
    }

    // 2. Reject zero timeouts via BridgeHttpConfig.
    assert!(matches!(
        ManagedCctpSolanaPort::new(
            ManagedCctpSolanaConfig::new("http://127.0.0.1:8080", "http://127.0.0.1:8899")
                .with_http_config(BridgeHttpConfig {
                    connect_timeout: Duration::ZERO,
                    ..BridgeHttpConfig::default()
                })
        ),
        Err(CctpError::InvalidRequest(_))
    ));
    assert!(matches!(
        ManagedCctpSolanaPort::new(
            ManagedCctpSolanaConfig::new("http://127.0.0.1:8080", "http://127.0.0.1:8899")
                .with_http_config(BridgeHttpConfig {
                    request_timeout: Duration::ZERO,
                    ..BridgeHttpConfig::default()
                })
        ),
        Err(CctpError::InvalidRequest(_))
    ));

    let event = sample_event();
    let attestation = format!("0x{}", "c".repeat(130));
    let nonce = "11".repeat(32);

    // 3. Enforce request_timeout on stalled executor socket.
    let stalled_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stalled_addr = stalled_listener.local_addr().unwrap();
    let stalled_server = tokio::spawn(async move {
        let mut held_streams = Vec::new();
        while let Ok((stream, _)) = stalled_listener.accept().await {
            held_streams.push(stream);
        }
    });

    let timed_port = ManagedCctpSolanaPort::new(
        ManagedCctpSolanaConfig::new(format!("http://{stalled_addr}"), "http://127.0.0.1:8899")
            .with_http_config(BridgeHttpConfig {
                connect_timeout: Duration::from_secs(1),
                request_timeout: Duration::from_millis(150),
                max_transient_retries: 0,
            }),
    )
    .expect("valid timed ManagedCctpSolanaPort");

    let start = Instant::now();
    let timeout_err = tokio::time::timeout(
        Duration::from_secs(1),
        timed_port.mint_and_settle(&event, &attestation, &nonce),
    )
    .await
    .expect("ManagedCctpSolanaPort must time out before outer 1s guard")
    .expect_err("stalled executor socket must fail with timeout error");
    let elapsed = start.elapsed();
    assert!(
        matches!(timeout_err, CctpError::ReconciliationRequired { .. }),
        "expected ReconciliationRequired on stalled executor, got {timeout_err:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(1),
        "expected executor timeout near 150ms, elapsed={elapsed:?}"
    );
    stalled_server.abort();

    // 4. Enforce Policy::none(): 302 redirect must fail closed without contacting target (protecting bearer token).
    let redirect_target_hits = Arc::new(AtomicUsize::new(0));
    let target_hits_clone = redirect_target_hits.clone();
    let target_app = Router::new().route(
        "/steal-token",
        post(move || {
            let hits = target_hits_clone.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::OK,
                    r#"{"solana_tx_signature":"should_never_happen"}"#,
                )
            }
        }),
    );
    let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_addr = target_listener.local_addr().unwrap();
    let target_server = tokio::spawn(async move {
        let _ = axum::serve(target_listener, target_app).await;
    });

    let redirect_location = format!("http://{target_addr}/steal-token");
    let redirect_app = Router::new().route(
        "/v2/cctp/execute",
        post(move || {
            let loc = redirect_location.clone();
            async move { (StatusCode::FOUND, [(header::LOCATION, loc)]) }
        }),
    );
    let redirect_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_addr = redirect_listener.local_addr().unwrap();
    let redirect_server = tokio::spawn(async move {
        let _ = axum::serve(redirect_listener, redirect_app).await;
    });

    let redirect_port = ManagedCctpSolanaPort::new(
        ManagedCctpSolanaConfig::new(format!("http://{redirect_addr}"), "http://127.0.0.1:8899")
            .with_api_key("super-secret-bearer-token"),
    )
    .expect("valid redirect test port");
    let redirect_err = redirect_port
        .mint_and_settle(&event, &attestation, &nonce)
        .await
        .expect_err("302 redirect from managed executor must be rejected");
    assert!(
        matches!(redirect_err, CctpError::SolanaDispatch(ref msg) if msg.contains("302")),
        "expected SolanaDispatch 302 error on redirect, got {redirect_err:?}"
    );
    assert_eq!(
        redirect_target_hits.load(Ordering::SeqCst),
        0,
        "redirect target must never be contacted when Policy::none() is enforced"
    );
    redirect_server.abort();
    target_server.abort();

    // 5. Enforce bounded response body limit (both Content-Length and chunked).
    let oversized_payload = format!(
        r#"{{"solana_tx_signature":"sig_ok","padding":"{}"}}"#,
        "A".repeat(MAX_BRIDGE_HTTP_RESPONSE_BYTES + 1024)
    )
    .into_bytes();
    assert!(oversized_payload.len() > MAX_BRIDGE_HTTP_RESPONSE_BYTES);

    let cl_payload = oversized_payload.clone();
    let cl_app = Router::new().route(
        "/v2/cctp/execute",
        post(move || {
            let body = cl_payload.clone();
            async move {
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "application/json")],
                    body,
                )
            }
        }),
    );
    let cl_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cl_addr = cl_listener.local_addr().unwrap();
    let cl_server = tokio::spawn(async move {
        let _ = axum::serve(cl_listener, cl_app).await;
    });

    let cl_port = ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
        format!("http://{cl_addr}"),
        "http://127.0.0.1:8899",
    ))
    .expect("valid Content-Length oversized test port");
    let cl_err = cl_port
        .mint_and_settle(&event, &attestation, &nonce)
        .await
        .expect_err("oversized Content-Length executor response must be rejected");
    assert!(
        matches!(cl_err, CctpError::ReconciliationRequired { .. }),
        "expected ReconciliationRequired on oversized Content-Length response, got {cl_err:?}"
    );
    cl_server.abort();

    let chunked_addr = spawn_chunked_oversized_http_server(oversized_payload);
    let chunked_port = ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
        format!("http://{chunked_addr}"),
        "http://127.0.0.1:8899",
    ))
    .expect("valid chunked oversized test port");
    let chunked_err = chunked_port
        .mint_and_settle(&event, &attestation, &nonce)
        .await
        .expect_err("oversized chunked executor response must be rejected");
    assert!(
        matches!(chunked_err, CctpError::ReconciliationRequired { .. }),
        "expected ReconciliationRequired on oversized chunked response, got {chunked_err:?}"
    );
}

#[tokio::test]
async fn circle_iris_client_rejects_redirects_and_oversized_responses() {
    // 1. Reject invalid schemes, insecure non-loopback HTTP, embedded credentials, and cloud metadata hosts.
    for invalid_url in [
        "",
        "file:///etc/passwd",
        "ftp://iris-api.circle.com",
        "http://iris-api.circle.com",
        "https://user:pass@iris-api.circle.com",
        "http://169.254.169.254/latest/meta-data/",
        "http://metadata.google.internal/computeMetadata/v1/",
    ] {
        assert!(
            matches!(
                CircleIrisClient::new(invalid_url),
                Err(CctpError::InvalidRequest(_))
            ),
            "expected invalid Circle Iris URL to be rejected: {invalid_url}"
        );
    }

    // 2. Reject 302 redirect without following redirect target.
    let target_hits = Arc::new(AtomicUsize::new(0));
    let target_hits_clone = target_hits.clone();
    let target_app = Router::new().route(
        "/redirected-iris",
        get(move || {
            let hits = target_hits_clone.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::OK,
                    r#"{"messages":[{"status":"complete","attestation":"0xabcd"}]}"#,
                )
            }
        }),
    );
    let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_addr = target_listener.local_addr().unwrap();
    let target_server = tokio::spawn(async move {
        let _ = axum::serve(target_listener, target_app).await;
    });

    let redirect_location = format!("http://{target_addr}/redirected-iris");
    let redirect_app = Router::new().route(
        "/v2/messages/{source_domain}",
        get(move || {
            let loc = redirect_location.clone();
            async move { (StatusCode::FOUND, [(header::LOCATION, loc)]) }
        }),
    );
    let redirect_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_addr = redirect_listener.local_addr().unwrap();
    let redirect_server = tokio::spawn(async move {
        let _ = axum::serve(redirect_listener, redirect_app).await;
    });

    let redirect_client =
        CircleIrisClient::new(format!("http://{redirect_addr}")).expect("valid redirect client");
    let redirect_err = redirect_client
        .fetch_attestation(CctpDomain::Ethereum.id(), "0xdeadbeef", "0x1111")
        .await
        .expect_err("302 redirect from Circle Iris must be rejected fail-closed");
    assert!(
        matches!(redirect_err, CctpError::AttestationFailed(ref msg) if msg.contains("302")),
        "expected AttestationFailed 302 on redirect, got {redirect_err:?}"
    );
    assert_eq!(
        target_hits.load(Ordering::SeqCst),
        0,
        "Circle Iris redirect target must never be contacted when Policy::none() is enforced"
    );
    redirect_server.abort();
    target_server.abort();

    // 3. Reject oversized response bodies (both Content-Length and chunked).
    let oversized_payload = format!(
        r#"{{"messages":[{{"status":"complete","attestation":"0x{}"}}]}}"#,
        "a".repeat(MAX_BRIDGE_HTTP_RESPONSE_BYTES + 1024)
    )
    .into_bytes();
    assert!(oversized_payload.len() > MAX_BRIDGE_HTTP_RESPONSE_BYTES);

    let cl_payload = oversized_payload.clone();
    let cl_app = Router::new().route(
        "/v2/messages/{source_domain}",
        get(move || {
            let body = cl_payload.clone();
            async move {
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "application/json")],
                    body,
                )
            }
        }),
    );
    let cl_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cl_addr = cl_listener.local_addr().unwrap();
    let cl_server = tokio::spawn(async move {
        let _ = axum::serve(cl_listener, cl_app).await;
    });

    let cl_client = CircleIrisClient::with_http_config(
        format!("http://{cl_addr}"),
        BridgeHttpConfig {
            max_transient_retries: 0,
            ..BridgeHttpConfig::default()
        },
    )
    .expect("valid oversized Content-Length client");
    let cl_err = cl_client
        .fetch_attestation(CctpDomain::Ethereum.id(), "0xdeadbeef", "0x1111")
        .await
        .expect_err("oversized Content-Length Iris response must be rejected");
    assert!(
        matches!(cl_err, CctpError::Transport(ref msg) if msg.contains("exceeds maximum allowed")),
        "expected Transport size-limit error on Content-Length response, got {cl_err:?}"
    );
    cl_server.abort();

    let chunked_addr = spawn_chunked_oversized_http_server(oversized_payload);
    let chunked_client = CircleIrisClient::with_http_config(
        format!("http://{chunked_addr}"),
        BridgeHttpConfig {
            max_transient_retries: 0,
            ..BridgeHttpConfig::default()
        },
    )
    .expect("valid oversized chunked client");
    let chunked_err = chunked_client
        .fetch_attestation(CctpDomain::Ethereum.id(), "0xdeadbeef", "0x1111")
        .await
        .expect_err("oversized chunked Iris response must be rejected");
    assert!(
        matches!(chunked_err, CctpError::Transport(ref msg) if msg.contains("exceeds maximum allowed")),
        "expected Transport size-limit error on chunked response, got {chunked_err:?}"
    );
}

#[test]
fn managed_cctp_solana_port_rejects_ssrf_and_insecure_urls() {
    assert_eq!(DEFAULT_SOLANA_HTTP_CONNECT_TIMEOUT, Duration::from_secs(5));
    assert_eq!(DEFAULT_SOLANA_HTTP_REQUEST_TIMEOUT, Duration::from_secs(15));
    assert_eq!(
        MAX_SOLANA_HTTP_RESPONSE_BYTES,
        MAX_BRIDGE_HTTP_RESPONSE_BYTES
    );
    assert_eq!(MAX_SOLANA_HTTP_RESPONSE_BYTES, 2 * 1024 * 1024);

    let defaults = ManagedCctpSolanaConfig::new(
        "https://executor.arkhe.example",
        "https://api.mainnet-beta.solana.com",
    );
    assert_eq!(
        defaults.http_config.connect_timeout,
        DEFAULT_SOLANA_HTTP_CONNECT_TIMEOUT
    );
    assert_eq!(
        defaults.http_config.request_timeout,
        DEFAULT_SOLANA_HTTP_REQUEST_TIMEOUT
    );

    for valid in [
        "https://executor.arkhe.example",
        "https://api.mainnet-beta.solana.com/",
        "http://127.0.0.1:8899",
        "http://localhost:8080",
        "http://[::1]:8080",
    ] {
        assert!(
            validate_bridge_endpoint_url("endpoint", valid).is_ok(),
            "expected valid bridge endpoint URL to pass: {valid}"
        );
        assert!(
            validate_endpoint_url("endpoint", valid).is_ok(),
            "expected valid endpoint URL to pass: {valid}"
        );
    }

    let invalid_urls = [
        "",
        "   ",
        "not-a-url",
        "http://169.254.169.254/latest/meta-data",
        "https://169.254.169.254/latest/meta-data",
        "http://executor.arkhe.example",
        "https://user:pass@executor.arkhe.example",
        "http://user:pass@127.0.0.1:8080",
        "https://[fe80::1]/rpc",
        "http://0.0.0.0:8899",
        "https://0.0.0.0:8899",
        "https://[::]:8899",
        "https://[::ffff:169.254.169.254]/latest/meta-data",
        "https://metadata.google.internal/computeMetadata/v1/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "file:///etc/passwd",
        "ftp://executor.arkhe.example/rpc",
    ];
    for bad in invalid_urls {
        assert!(
            validate_bridge_endpoint_url("endpoint", bad).is_err(),
            "expected insecure/SSRF URL to be rejected: {bad}"
        );
        assert!(
            matches!(
                ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
                    bad,
                    "https://api.mainnet-beta.solana.com",
                )),
                Err(CctpError::InvalidRequest(_))
            ),
            "executor_base_url '{bad}' must be rejected"
        );
        assert!(
            matches!(
                ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
                    "https://executor.arkhe.example",
                    bad,
                )),
                Err(CctpError::InvalidRequest(_))
            ),
            "solana_rpc_url '{bad}' must be rejected"
        );
    }

    assert!(matches!(
        ManagedCctpSolanaPort::new(
            ManagedCctpSolanaConfig::new(
                "https://executor.arkhe.example",
                "https://api.mainnet-beta.solana.com",
            )
            .with_timeouts(Duration::ZERO, Duration::from_secs(1)),
        ),
        Err(CctpError::InvalidRequest(_))
    ));
    assert!(matches!(
        ManagedCctpSolanaPort::new(
            ManagedCctpSolanaConfig::new(
                "https://executor.arkhe.example",
                "https://api.mainnet-beta.solana.com",
            )
            .with_timeouts(Duration::from_secs(1), Duration::ZERO),
        ),
        Err(CctpError::InvalidRequest(_))
    ));
}

#[tokio::test]
async fn managed_cctp_solana_port_rejects_http_302_without_leaking_authorization() {
    let target_hits = Arc::new(AtomicUsize::new(0));
    let leaked_auth = Arc::new(AtomicBool::new(false));
    let hits_for_route = target_hits.clone();
    let leaked_for_route = leaked_auth.clone();

    let target_app = Router::new().route(
        "/steal",
        axum::routing::any(move |headers: HeaderMap| {
            let hits = hits_for_route.clone();
            let leaked = leaked_for_route.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                if headers.contains_key(axum::http::header::AUTHORIZATION) {
                    leaked.store(true, Ordering::SeqCst);
                }
                (
                    StatusCode::OK,
                    r#"{"solana_tx_signature":"redirected_sig"}"#,
                )
            }
        }),
    );

    let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_addr = target_listener.local_addr().unwrap();
    let target_server = tokio::spawn(async move {
        let _ = axum::serve(target_listener, target_app).await;
    });

    let redirect_location = format!("http://{target_addr}/steal");
    let redirect_app = Router::new().route(
        "/v2/cctp/execute",
        post(move || {
            let location = redirect_location.clone();
            async move {
                (
                    StatusCode::FOUND,
                    [(axum::http::header::LOCATION, location)],
                )
            }
        }),
    );

    let redirect_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_addr = redirect_listener.local_addr().unwrap();
    let redirect_server = tokio::spawn(async move {
        let _ = axum::serve(redirect_listener, redirect_app).await;
    });

    let port = ManagedCctpSolanaPort::new(
        ManagedCctpSolanaConfig::new(
            format!("http://{redirect_addr}"),
            format!("http://{target_addr}"),
        )
        .with_api_key("super-secret-cctp-token"),
    )
    .expect("valid loopback URLs");

    let err = port
        .mint_and_settle(&sample_event(), "0xabcd", "nonce-redirect-test")
        .await
        .expect_err("HTTP 302 redirect must be rejected fail-closed");

    assert!(
        matches!(err, CctpError::SolanaDispatch(_)),
        "expected SolanaDispatch on HTTP 302 redirect, got {err:?}"
    );
    assert_eq!(
        target_hits.load(Ordering::SeqCst),
        0,
        "redirect target must never be contacted when Policy::none() is enforced"
    );
    assert!(
        !leaked_auth.load(Ordering::SeqCst),
        "Authorization header must never leak across HTTP redirects"
    );

    redirect_server.abort();
    target_server.abort();
}

#[tokio::test]
async fn managed_cctp_solana_port_times_out_on_stalled_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut held_streams = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held_streams.push(stream);
        }
    });

    let port = ManagedCctpSolanaPort::new(
        ManagedCctpSolanaConfig::new(format!("http://{addr}"), format!("http://{addr}"))
            .with_http_config(BridgeHttpConfig {
                connect_timeout: Duration::from_secs(1),
                request_timeout: Duration::from_millis(150),
                max_transient_retries: 0,
            }),
    )
    .expect("valid ManagedCctpSolanaPort config");

    let start = Instant::now();
    let err = tokio::time::timeout(
        Duration::from_secs(1),
        port.mint_and_settle(&sample_event(), "0xabcd", "nonce-timeout-test"),
    )
    .await
    .expect("ManagedCctpSolanaPort must time out before outer 1s guard")
    .expect_err("stalled socket must fail with timeout error");
    let elapsed = start.elapsed();

    assert!(
        matches!(
            err,
            CctpError::ReconciliationRequired {
                solana_tx_signature: None,
                ..
            }
        ),
        "expected ReconciliationRequired on stalled executor socket, got {err:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(1),
        "expected request to time out near 150ms, elapsed={elapsed:?}"
    );

    server.abort();
}

#[tokio::test]
async fn managed_cctp_solana_port_rejects_oversized_response_body() {
    let oversized_len = MAX_BRIDGE_HTTP_RESPONSE_BYTES + 1024;
    let oversized_json = format!(
        r#"{{"solana_tx_signature":"sig_oversized","padding":"{}"}}"#,
        "A".repeat(oversized_len)
    );
    assert!(oversized_json.len() > MAX_BRIDGE_HTTP_RESPONSE_BYTES);

    // Case 1: Oversized response with explicit Content-Length header
    let body_for_route = oversized_json.clone();
    let app = Router::new().route(
        "/v2/cctp/execute",
        post(move || {
            let body = body_for_route.clone();
            async move {
                (
                    StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    body,
                )
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let port = ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
        format!("http://{addr}"),
        format!("http://{addr}"),
    ))
    .expect("valid loopback URLs");

    let err = port
        .mint_and_settle(&sample_event(), "0xabcd", "nonce-oversized-cl")
        .await
        .expect_err("oversized Content-Length response must be rejected");
    assert!(
        matches!(
            err,
            CctpError::ReconciliationRequired {
                solana_tx_signature: None,
                ref reason,
            } if reason.contains("exceeds maximum allowed")
        ),
        "expected ReconciliationRequired citing maximum allowed bytes for oversized Content-Length body, got {err:?}"
    );
    server.abort();

    // Case 2: Oversized response with chunked transfer encoding (no Content-Length)
    let raw_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let raw_addr = raw_listener.local_addr().unwrap();
    let chunked_body = oversized_json.into_bytes();
    let chunked_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = raw_listener.accept() {
            let mut req_buf = [0u8; 4096];
            let _ = stream.read(&mut req_buf);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
            );
            for chunk in chunked_body.chunks(32 * 1024) {
                if write!(stream, "{:x}\r\n", chunk.len()).is_err()
                    || stream.write_all(chunk).is_err()
                    || stream.write_all(b"\r\n").is_err()
                {
                    break;
                }
            }
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
        }
    });

    let chunked_port = ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(
        format!("http://{raw_addr}"),
        format!("http://{raw_addr}"),
    ))
    .expect("valid loopback URLs");

    let chunked_err = chunked_port
        .mint_and_settle(&sample_event(), "0xabcd", "nonce-oversized-chunked")
        .await
        .expect_err("oversized chunked response must be rejected");
    assert!(
        matches!(
            chunked_err,
            CctpError::ReconciliationRequired {
                solana_tx_signature: None,
                ref reason,
            } if reason.contains("exceeds maximum allowed")
        ),
        "expected ReconciliationRequired citing maximum allowed bytes for oversized chunked body, got {chunked_err:?}"
    );
    let _ = chunked_thread.join();
}
