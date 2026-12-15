use arkhe_provenance_mcp::royalty::{ReconciliationState, RoyaltyStore};
use arkhe_provenance_mcp::settlement::{
    AnchorSettlementInput, BridgeDispatchSpec, BridgeRelayerConfig,
    DurableBridgeSettlementDispatcher, PgCrossChainReceiptStore, PgSettlementNonceStore,
    PgVaaReplayStore, SettlementAnchorPort, SettlementError, SettlementProtocol,
};
use async_trait::async_trait;
use base64::Engine as _;
use circle_gateway::{
    AttestationProvider, CctpBurnEvent, CctpError, CctpRelayer, CircleAttestation, RoyaltySplit,
    SolanaSettlementPort as CctpSolanaPort,
};
use k256::ecdsa::SigningKey;
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use rust_decimal::Decimal;
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;
use wormhole_ntt::{
    ethereum_address_from_verifying_key, sign_vaa, GuardianSet, NttMode, NttRoyaltyPayload,
    SolanaNttPort, StaticGuardianSetProvider, VaaEnvelopeParams, VerifiedVaa, WormholeNttError,
    WormholeNttRelayer,
};

async fn temporary_postgres() -> anyhow::Result<(PostgreSQL, PgPool)> {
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
    postgres.create_database("arkhe_test").await?;

    let database_url = postgres.settings().url("arkhe_test");
    let pool = PgPool::connect(&database_url).await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/003_phase_a_metering.sql"
    ))
    .execute(&pool)
    .await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/004_bridge_replay_stores.sql"
    ))
    .execute(&pool)
    .await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;

    Ok((postgres, pool))
}

async fn insert_usage(pool: &PgPool, idempotency_key: &str) -> anyhow::Result<Uuid> {
    let request_id = Uuid::new_v4();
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
            $1,$2,$3,$4,$5,$6,$7,$8,
            NOW(),10,100,200,$9,$10,$11,
            NULL,1,$12,$13,$14
        )
        "#,
    )
    .bind(request_id)
    .bind(idempotency_key)
    .bind("a".repeat(64))
    .bind("tenant-a")
    .bind("verify_provenance")
    .bind("0.2.1")
    .bind("phase-a-free-v1")
    .bind("phase-a-free-verify")
    .bind("completed")
    .bind("PASS")
    .bind("release")
    .bind(Decimal::ZERO)
    .bind("b".repeat(64))
    .bind(serde_json::json!({"phase":"A"}))
    .execute(pool)
    .await?;
    Ok(request_id)
}

#[derive(Clone)]
struct StubIrisAttestationProvider;

#[async_trait]
impl AttestationProvider for StubIrisAttestationProvider {
    async fn fetch_attestation(&self, _message_hash: &str) -> Result<CircleAttestation, CctpError> {
        Ok(CircleAttestation {
            status: "complete".into(),
            attestation: Some("0xdeadbeef01020304".into()),
        })
    }
}

#[derive(Clone)]
struct StubCctpSolanaPort;

#[async_trait]
impl CctpSolanaPort for StubCctpSolanaPort {
    async fn mint_and_settle(
        &self,
        _event: &CctpBurnEvent,
        _attestation_hex: &str,
        _deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        Ok("5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into())
    }
}

#[derive(Clone)]
struct StubNttSolanaPort;

#[async_trait]
impl SolanaNttPort for StubNttSolanaPort {
    async fn complete_ntt_settlement(
        &self,
        _vaa: &VerifiedVaa,
        _deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        Ok("4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi".into())
    }
}

fn deterministic_guardian_keys(count: usize) -> (Vec<SigningKey>, GuardianSet) {
    let mut signing_keys = Vec::with_capacity(count);
    let mut addresses = Vec::with_capacity(count);
    for i in 0..count {
        let mut seed = [0u8; 32];
        seed[0] = (i as u8).wrapping_add(1);
        seed[31] = (i as u8).wrapping_add(0xA5);
        let sk = SigningKey::from_bytes(&seed.into()).expect("valid secp256k1 key");
        let addr = ethereum_address_from_verifying_key(sk.verifying_key());
        signing_keys.push(sk);
        addresses.push(addr);
    }
    (signing_keys, GuardianSet::new(3, addresses))
}

fn build_durable_dispatcher(
    pool: &PgPool,
    trusted_emitters: HashMap<u16, String>,
    guardian_set: GuardianSet,
) -> DurableBridgeSettlementDispatcher {
    let cctp_relayer = CctpRelayer::new(
        Arc::new(StubIrisAttestationProvider),
        Arc::new(StubCctpSolanaPort),
        Arc::new(PgSettlementNonceStore::new(pool.clone())),
    );
    let ntt_relayer = WormholeNttRelayer::new(
        Arc::new(StubNttSolanaPort),
        Arc::new(PgVaaReplayStore::new(pool.clone())),
        Arc::new(StaticGuardianSetProvider::new([guardian_set])),
        trusted_emitters,
        2,
    );
    DurableBridgeSettlementDispatcher::from_parts(
        None,
        Some(cctp_relayer),
        Some(ntt_relayer),
        PgCrossChainReceiptStore::new(pool.clone()),
    )
}

#[tokio::test]
async fn usage_events_are_append_only_and_idempotent() -> anyhow::Result<()> {
    let (postgres, pool) = temporary_postgres().await?;

    let request_id = insert_usage(&pool, "idem-001").await?;

    let count: i64 =
        sqlx::query("SELECT COUNT(*) AS count FROM usage_events WHERE request_id = $1")
            .bind(request_id)
            .fetch_one(&pool)
            .await?
            .get("count");
    assert_eq!(count, 1);

    let update = sqlx::query("UPDATE usage_events SET duration_ms = 999 WHERE request_id = $1")
        .bind(request_id)
        .execute(&pool)
        .await;
    assert!(update.is_err(), "UPDATE unexpectedly succeeded");

    let delete = sqlx::query("DELETE FROM usage_events WHERE request_id = $1")
        .bind(request_id)
        .execute(&pool)
        .await;
    assert!(delete.is_err(), "DELETE unexpectedly succeeded");

    let duplicate = insert_usage(&pool, "idem-001").await;
    assert!(
        duplicate.is_err(),
        "duplicate idempotency unexpectedly succeeded"
    );

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}

#[tokio::test]
async fn durable_cctp_and_wormhole_receipts_prevent_replay_and_reconcile_after_restart(
) -> anyhow::Result<()> {
    let (postgres, pool) = temporary_postgres().await?;

    // Seed works + royalty_status tables for RoyaltyStore reconciliation.
    sqlx::raw_sql(
        r#"
        CREATE TABLE works (
            uuid UUID PRIMARY KEY,
            blake3_hash TEXT NOT NULL
        );
        CREATE TABLE royalty_status (
            work_uuid UUID PRIMARY KEY REFERENCES works(uuid),
            state TEXT NOT NULL,
            split JSONB,
            currency TEXT,
            source TEXT,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        );
        "#,
    )
    .execute(&pool)
    .await?;

    let work_uuid = Uuid::new_v4();
    let blake3_hash = "ab".repeat(32);
    sqlx::query("INSERT INTO works (uuid, blake3_hash) VALUES ($1, $2)")
        .bind(work_uuid)
        .bind(&blake3_hash)
        .execute(&pool)
        .await?;
    sqlx::query(
        "INSERT INTO royalty_status (work_uuid, state, currency, source) VALUES ($1, 'pending', 'USDC', 'postgres')",
    )
    .bind(work_uuid)
    .execute(&pool)
    .await?;

    let emitter_bytes = [0x44u8; 32];
    let mut trusted_emitters = HashMap::new();
    trusted_emitters.insert(2u16, hex::encode(emitter_bytes));
    let (guardian_keys, guardian_set) = deterministic_guardian_keys(3);

    // Instance #1 dispatches one CCTP settlement and one Wormhole NTT settlement.
    let instance_1 =
        build_durable_dispatcher(&pool, trusted_emitters.clone(), guardian_set.clone());

    let cctp_input = AnchorSettlementInput {
        work_id: work_uuid.to_string(),
        content_hash: blake3_hash.clone(),
        evidence_hash: "cd".repeat(32),
        idempotency_key: "idem-cctp-1".into(),
        bridge: Some(BridgeDispatchSpec {
            protocol: SettlementProtocol::CircleCctp,
            work_id: work_uuid.to_string(),
            amount_minor_units: 2_500_000,
            currency: "USDC".into(),
            source_chain_id: 0,
            destination_chain_id: 5,
            recipient: "So11111111111111111111111111111111111111112".into(),
            source_tx_hash: Some("0xabc123".into()),
            bridge_nonce: 42,
            splits: vec![RoyaltySplit {
                recipient: "creator-1".into(),
                bps: 10_000,
            }],
            ntt_mode: None,
            message_hash: Some(
                "0x1111111111111111111111111111111111111111111111111111111111111111".into(),
            ),
            message_bytes_hex: None,
            raw_vaa_base64: None,
            provenance_hash: Some(blake3_hash.clone()),
        }),
    };

    let cctp_outcome = instance_1.anchor_and_dispatch(cctp_input.clone()).await?;
    assert!(cctp_outcome.onchain_write);
    assert_eq!(
        cctp_outcome.bridge_protocol,
        Some(SettlementProtocol::CircleCctp)
    );
    assert_eq!(
        cctp_outcome.solana_tx_signatures,
        vec!["5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d"]
    );

    let vaa_bytes = sign_vaa(
        &VaaEnvelopeParams {
            guardian_set_index: 3,
            signature_count: 3,
            timestamp: 1_700_000_000,
            nonce: 7,
            emitter_chain: 2,
            emitter_address_32: emitter_bytes,
            sequence: 99,
            consistency_level: 1,
        },
        &NttRoyaltyPayload {
            work_id: work_uuid.to_string(),
            provenance_hash: blake3_hash.clone(),
            amount_minor_units: 750_000,
            recipient: "So11111111111111111111111111111111111111112".into(),
            mode: NttMode::Burning,
        },
        &[
            (0, &guardian_keys[0]),
            (1, &guardian_keys[1]),
            (2, &guardian_keys[2]),
        ],
    )?;

    let ntt_input = AnchorSettlementInput {
        work_id: work_uuid.to_string(),
        content_hash: blake3_hash.clone(),
        evidence_hash: "ef".repeat(32),
        idempotency_key: "idem-ntt-1".into(),
        bridge: Some(BridgeDispatchSpec {
            protocol: SettlementProtocol::WormholeNtt,
            work_id: work_uuid.to_string(),
            amount_minor_units: 750_000,
            currency: "ARKHE".into(),
            source_chain_id: 2,
            destination_chain_id: 1,
            recipient: "So11111111111111111111111111111111111111112".into(),
            source_tx_hash: None,
            bridge_nonce: 99,
            splits: Vec::new(),
            ntt_mode: Some(NttMode::Burning),
            message_hash: None,
            message_bytes_hex: None,
            raw_vaa_base64: Some(base64::engine::general_purpose::STANDARD.encode(&vaa_bytes)),
            provenance_hash: Some(blake3_hash.clone()),
        }),
    };

    let ntt_outcome = instance_1.anchor_and_dispatch(ntt_input.clone()).await?;
    assert!(ntt_outcome.onchain_write);
    assert_eq!(
        ntt_outcome.bridge_protocol,
        Some(SettlementProtocol::WormholeNtt)
    );
    assert_eq!(
        ntt_outcome.solana_tx_signatures,
        vec!["4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi"]
    );

    // Simulate full process restart: drop instance #1 and create fresh instance #2 + fresh RoyaltyStore.
    drop(instance_1);
    let instance_2 = build_durable_dispatcher(&pool, trusted_emitters, guardian_set);

    // Replaying the same CCTP nonce on instance #2 must be rejected.
    let cctp_replay = instance_2.anchor_and_dispatch(cctp_input).await;
    assert!(
        matches!(cctp_replay, Err(SettlementError::DuplicateReceipt(_))),
        "expected DuplicateReceipt on CCTP replay, got {cctp_replay:?}"
    );

    // Replaying the same Wormhole VAA on instance #2 must be rejected.
    let ntt_replay = instance_2.anchor_and_dispatch(ntt_input).await;
    assert!(
        matches!(ntt_replay, Err(SettlementError::DuplicateReceipt(_))),
        "expected DuplicateReceipt on Wormhole VAA replay, got {ntt_replay:?}"
    );

    // Fresh RoyaltyStore after restart loads persisted cross_chain_receipts from PostgreSQL.
    let royalty_store = RoyaltyStore::new(pool.clone());
    let status = royalty_store.get(&work_uuid.to_string()).await?;
    assert!(status.found);
    assert_eq!(status.bridge_receipts.len(), 2);
    assert_eq!(status.reconciled_total_minor_units, 3_250_000);
    assert!(status.discrepancy_detected);
    assert_eq!(status.reconciliation, ReconciliationState::Drifted);

    // Unconfigured bridge dispatcher fails closed.
    let unconfigured = DurableBridgeSettlementDispatcher::from_config(
        pool.clone(),
        None,
        &BridgeRelayerConfig::default(),
    )?;
    assert!(!unconfigured.cctp_enabled());
    assert!(!unconfigured.wormhole_ntt_enabled());
    let err = unconfigured
        .anchor_and_dispatch(AnchorSettlementInput {
            work_id: work_uuid.to_string(),
            content_hash: blake3_hash,
            evidence_hash: "cd".repeat(32),
            idempotency_key: "idem-fail-closed".into(),
            bridge: Some(BridgeDispatchSpec {
                protocol: SettlementProtocol::CircleCctp,
                work_id: work_uuid.to_string(),
                amount_minor_units: 100,
                currency: "USDC".into(),
                source_chain_id: 0,
                destination_chain_id: 5,
                recipient: "So11111111111111111111111111111111111111112".into(),
                source_tx_hash: Some("0x123".into()),
                bridge_nonce: 1,
                splits: Vec::new(),
                ntt_mode: None,
                message_hash: Some("0x222".into()),
                message_bytes_hex: None,
                raw_vaa_base64: None,
                provenance_hash: None,
            }),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SettlementError::InvalidConfig(_)));

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}
