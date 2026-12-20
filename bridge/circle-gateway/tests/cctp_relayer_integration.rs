use async_trait::async_trait;
use circle_gateway::{
    deterministic_settlement_nonce, parse_gateway_abi, AttestationProvider, CctpBurnEvent,
    CctpBurnRequest, CctpDomain, CctpError, CctpRelayer, CircleAttestation, CircleIrisClient,
    InMemoryNonceStore, PostgresNonceStore, RoyaltySplit, SettlementNonceStore,
    SolanaSettlementPort,
};
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use sqlx::PgPool;
use std::sync::atomic::{AtomicUsize, Ordering};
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
