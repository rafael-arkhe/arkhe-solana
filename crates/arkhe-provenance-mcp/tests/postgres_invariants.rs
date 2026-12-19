use arkhe_provenance_mcp::auth::{AuthSource, AuthenticatedTenant};
use arkhe_provenance_mcp::metering::UsageLedger;
use arkhe_provenance_mcp::preflight::{
    PreflightEvidence, PreflightPort, PreflightRequest, VerifiedPreflight,
};
use arkhe_provenance_mcp::royalty::{ReconciliationState, RoyaltyStore};
use arkhe_provenance_mcp::settlement::{
    AnchorSettlementInput, BridgeDispatchSpec, BridgeRelayerConfig,
    DurableBridgeSettlementDispatcher, PgCrossChainReceiptStore, PgSettlementNonceStore,
    PgVaaReplayStore, SettlementAnchorPort, SettlementError, SettlementProtocol,
};
use arkhe_provenance_mcp::tools::provenance::{
    ProvenanceError, ProvenanceService, VerifyProvenanceRequest,
};
use async_trait::async_trait;
use base64::Engine as _;
use circle_gateway::{
    AttestationProvider, CctpBurnEvent, CctpError, CctpRelayer, CircleAttestation, RoyaltySplit,
    SolanaSettlementPort as CctpSolanaPort,
};
use k256::ecdsa::SigningKey as GuardianSigningKey;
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
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/009_usage_events_evidence_indexes.sql"
    ))
    .execute(&pool)
    .await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/010_bridge_settlement_outbox.sql"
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
    async fn fetch_attestation(
        &self,
        _source_domain: u32,
        _source_tx_hash: &str,
        _message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        Ok(CircleAttestation {
            status: "complete".into(),
            attestation: Some("0xdeadbeef01020304".into()),
            message: None,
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

fn deterministic_guardian_set(
    guardian_set_index: u32,
    count: usize,
) -> (Vec<GuardianSigningKey>, GuardianSet) {
    let mut keys = Vec::with_capacity(count);
    let mut addresses = Vec::with_capacity(count);
    for i in 0..count {
        let mut seed = [0u8; 32];
        seed[0] = (i as u8).wrapping_add(1);
        seed[31] = (i as u8).wrapping_add(0xA5);
        let sk = GuardianSigningKey::from_bytes(&seed.into()).expect("valid secp256k1 key");
        let addr = ethereum_address_from_verifying_key(sk.verifying_key());
        keys.push(sk);
        addresses.push(addr);
    }
    (keys, GuardianSet::new(guardian_set_index, addresses))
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
    )
    .with_settlement_enabled(true);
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
async fn rls_and_royalty_store_block_cross_tenant_reads_and_billing_spoofing() -> anyhow::Result<()>
{
    use arkhe_provenance_mcp::metering::{UsageEvent, UsageLedger, UsageLedgerPort};
    use arkhe_provenance_mcp::royalty::RoyaltyStore;
    use arkhe_provenance_mcp::settlement::{
        CrossChainReceipt, RoyaltyReceiptSource, SettlementProtocol,
    };
    use chrono::Utc;
    use std::sync::Arc;

    struct StaticReceiptSource(Vec<CrossChainReceipt>);

    #[async_trait::async_trait]
    impl RoyaltyReceiptSource for StaticReceiptSource {
        async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
            self.0
                .iter()
                .filter(|r| r.work_id == work_id)
                .cloned()
                .collect()
        }
    }

    let (postgres, admin_pool) = temporary_postgres().await?;

    // Apply RLS migration on top of 003_phase_a_metering.sql.
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/008_tenant_rls.sql"
    ))
    .execute(&admin_pool)
    .await?;

    // Create a non-superuser application role so PostgreSQL RLS policies are enforced.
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

    let work_a_uuid = Uuid::new_v4();
    let work_a_hash = "a".repeat(64);
    sqlx::query("INSERT INTO works (uuid, tenant_id, blake3_hash) VALUES ($1, $2, $3)")
        .bind(work_a_uuid)
        .bind("tenant-a")
        .bind(&work_a_hash)
        .execute(&admin_pool)
        .await?;
    sqlx::query(
        "INSERT INTO royalty_status (work_uuid, state, currency, source) VALUES ($1, 'settled', 'USDC', 'indexer')",
    )
    .bind(work_a_uuid)
    .execute(&admin_pool)
    .await?;

    // Seed an external bridge receipt for tenant-a's work to ensure tenant-b cannot leak it.
    let dispatcher = Arc::new(StaticReceiptSource(vec![CrossChainReceipt {
        receipt_id: "cctp-tenant-a".into(),
        work_id: work_a_uuid.to_string(),
        protocol: SettlementProtocol::CircleCctp,
        status: "settled".into(),
        amount_minor_units: 1_000_000,
        currency: "USDC".into(),
        solana_tx_signature: "sol_sig_tenant_a".into(),
        source_tx_hash: Some("0x123".into()),
        recorded_at: Utc::now(),
    }]));

    // Connect as non-superuser arkhe_app role.
    let app_url = format!(
        "postgres://arkhe_app:arkhe-app-pass@127.0.0.1:{}/arkhe_test",
        postgres.settings().port
    );
    let app_pool = PgPool::connect(&app_url).await?;

    let store = RoyaltyStore::with_receipt_source(app_pool.clone(), dispatcher);

    // 1. Owning tenant-a can read its work and royalty_status.
    let own = store.get(&work_a_uuid.to_string(), "tenant-a").await?;
    assert!(own.found);
    assert_eq!(own.work_uuid, Some(work_a_uuid));
    assert_eq!(own.state.as_deref(), Some("settled"));
    assert_eq!(own.bridge_receipts.len(), 1);

    // 2. Cross-tenant read by tenant-b (by UUID and by BLAKE3 hash) must return found=false and 0 receipts.
    let cross_by_uuid = store.get(&work_a_uuid.to_string(), "tenant-b").await?;
    assert!(!cross_by_uuid.found);
    assert!(cross_by_uuid.work_uuid.is_none());
    assert!(cross_by_uuid.bridge_receipts.is_empty());

    let cross_by_hash = store.get(&work_a_hash, "tenant-b").await?;
    assert!(!cross_by_hash.found);
    assert!(cross_by_hash.work_uuid.is_none());

    // 3. Direct SQL under RLS with app.current_tenant_id = 'tenant-b' sees 0 rows in works & royalty_status.
    let mut tx = app_pool.begin().await?;
    sqlx::query("SELECT set_config('app.current_tenant_id', 'tenant-b', true)")
        .execute(&mut *tx)
        .await?;
    let visible_works: i64 = sqlx::query("SELECT COUNT(*) AS c FROM works")
        .fetch_one(&mut *tx)
        .await?
        .get("c");
    let visible_royalties: i64 = sqlx::query("SELECT COUNT(*) AS c FROM royalty_status")
        .fetch_one(&mut *tx)
        .await?
        .get("c");
    assert_eq!(visible_works, 0);
    assert_eq!(visible_royalties, 0);

    // 4. Attempting to INSERT a usage_event for tenant-a while session is scoped to tenant-b is blocked by RLS.
    let spoofed_insert = sqlx::query(
        r#"
        INSERT INTO usage_events (
            request_id, idempotency_key, request_digest, tenant_id,
            tool, tool_version, price_book_version, pricing_rule_id,
            started_at, duration_ms, bytes_in, bytes_out,
            execution_status, domain_outcome, verification_level,
            estimated_cost_usd, billable_units, billable_amount_usd,
            evidence_hash, metadata
        ) VALUES (
            $1, 'spoof-key', $2, 'tenant-a',
            'get_royalty_status', '0.2.1', 'phase-b-settlement-v1', 'rule',
            NOW(), 1, 10, 10, 'completed', 'FOUND', NULL,
            NULL, 1, 0, NULL, '{}'::jsonb
        )
        "#,
    )
    .bind(Uuid::new_v4())
    .bind("c".repeat(64))
    .execute(&mut *tx)
    .await;
    assert!(
        spoofed_insert.is_err(),
        "RLS must reject cross-tenant usage_events INSERT"
    );
    tx.rollback().await?;

    // 5. UsageLedger append + find_idempotency succeed for the owning tenant under RLS,
    //    and append-only triggers still block UPDATE/DELETE.
    let ledger = UsageLedger::new(app_pool.clone());
    let req_id = Uuid::new_v4();
    ledger
        .append(UsageEvent {
            request_id: req_id,
            idempotency_key: "rls-idem-1".into(),
            request_digest: "d".repeat(64),
            tenant_id: "tenant-a".into(),
            tool: "get_royalty_status".into(),
            tool_version: "0.2.1".into(),
            price_book_version: "phase-b-settlement-v1".into(),
            pricing_rule_id: "royalty-status-reconciled".into(),
            started_at: Utc::now(),
            duration_ms: 5,
            bytes_in: 42,
            bytes_out: 64,
            execution_status: "completed".into(),
            domain_outcome: "FOUND".into(),
            verification_level: None,
            estimated_cost_usd: None,
            billable_units: 1,
            billable_amount_usd: Decimal::ZERO,
            evidence_hash: None,
            metadata: serde_json::json!({}),
        })
        .await?;

    assert!(ledger
        .find_idempotency("tenant-a", "rls-idem-1")
        .await?
        .is_some());
    assert!(ledger
        .find_idempotency("tenant-b", "rls-idem-1")
        .await?
        .is_none());

    let update_err = sqlx::query("UPDATE usage_events SET duration_ms = 123 WHERE request_id = $1")
        .bind(req_id)
        .execute(&admin_pool)
        .await;
    assert!(
        update_err.is_err(),
        "append-only UPDATE trigger must remain intact"
    );

    let delete_err = sqlx::query("DELETE FROM usage_events WHERE request_id = $1")
        .bind(req_id)
        .execute(&admin_pool)
        .await;
    assert!(
        delete_err.is_err(),
        "append-only DELETE trigger must remain intact"
    );

    app_pool.close().await;
    admin_pool.close().await;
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
            tenant_id TEXT NOT NULL,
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
    sqlx::query("INSERT INTO works (uuid, tenant_id, blake3_hash) VALUES ($1, $2, $3)")
        .bind(work_uuid)
        .bind("tenant-durable")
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
    let (guardian_keys, guardian_set) = deterministic_guardian_set(3, 3);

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

    // In non-custodial outbox mode, DurableBridgeSettlementDispatcher enqueues validated CCTP
    // specs into PostgreSQL without holding Solana signing keys and returns a queued outcome.
    let cctp_outcome = instance_1.anchor_and_dispatch(cctp_input.clone()).await?;
    assert_eq!(cctp_outcome.bridge_status.as_deref(), Some("queued"));
    assert_eq!(
        cctp_outcome.bridge_protocol,
        Some(SettlementProtocol::CircleCctp)
    );
    assert!(!cctp_outcome.onchain_write);
    assert_eq!(cctp_outcome.solana_tx_count, 0);
    assert_eq!(
        cctp_outcome.bridge_receipt_id.as_deref(),
        Some("outbox:circle_cctp:idem-cctp-1")
    );

    // Re-enqueuing the same (idempotency_key, protocol) is idempotent and leaves a single row.
    let cctp_duplicate = instance_1.anchor_and_dispatch(cctp_input.clone()).await?;
    assert_eq!(cctp_duplicate.bridge_status.as_deref(), Some("queued"));
    let cctp_rows: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM bridge_settlement_outbox WHERE idempotency_key = $1 AND protocol = 'circle_cctp'",
    )
    .bind("idem-cctp-1")
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(cctp_rows, 1);

    let guardian_signers: Vec<(u8, &GuardianSigningKey)> = guardian_keys
        .iter()
        .take(3)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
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
        &guardian_signers,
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
    assert_eq!(ntt_outcome.bridge_status.as_deref(), Some("queued"));
    assert_eq!(
        ntt_outcome.bridge_protocol,
        Some(SettlementProtocol::WormholeNtt)
    );
    assert_eq!(
        ntt_outcome.bridge_receipt_id.as_deref(),
        Some("outbox:wormhole_ntt:idem-ntt-1")
    );

    // Durable PgCrossChainReceiptStore records externally verified CCTP & Wormhole receipts
    // and rejects duplicate replay across process restarts.
    let receipt_store_1 = PgCrossChainReceiptStore::new(pool.clone());
    let cctp_receipt = arkhe_provenance_mcp::settlement::CrossChainReceipt {
        receipt_id: "cctp-durable-1".into(),
        work_id: work_uuid.to_string(),
        protocol: SettlementProtocol::CircleCctp,
        status: "settled".into(),
        amount_minor_units: 2_500_000,
        currency: "USDC".into(),
        solana_tx_signature: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
        source_tx_hash: Some("0xaaaabbbb".into()),
        recorded_at: chrono::Utc::now(),
    };
    let ntt_receipt = arkhe_provenance_mcp::settlement::CrossChainReceipt {
        receipt_id: "ntt-durable-1".into(),
        work_id: work_uuid.to_string(),
        protocol: SettlementProtocol::WormholeNtt,
        status: "settled".into(),
        amount_minor_units: 750_000,
        currency: "ARKHE".into(),
        solana_tx_signature: "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi".into(),
        source_tx_hash: None,
        recorded_at: chrono::Utc::now(),
    };
    receipt_store_1.insert_receipt(&cctp_receipt).await?;
    receipt_store_1.insert_receipt(&ntt_receipt).await?;

    // Simulate full process restart: drop instance #1 and create fresh stores + RoyaltyStore.
    drop(instance_1);
    drop(receipt_store_1);
    let receipt_store_2 = PgCrossChainReceiptStore::new(pool.clone());

    // Replaying the same CCTP receipt on instance #2 must be rejected.
    let cctp_replay = receipt_store_2.insert_receipt(&cctp_receipt).await;
    assert!(
        matches!(cctp_replay, Err(SettlementError::DuplicateReceipt(_))),
        "expected DuplicateReceipt on CCTP replay, got {cctp_replay:?}"
    );

    // Replaying the same Wormhole receipt on instance #2 must be rejected.
    let ntt_replay = receipt_store_2.insert_receipt(&ntt_receipt).await;
    assert!(
        matches!(ntt_replay, Err(SettlementError::DuplicateReceipt(_))),
        "expected DuplicateReceipt on Wormhole VAA replay, got {ntt_replay:?}"
    );

    // Fresh RoyaltyStore after restart loads persisted cross_chain_receipts from PostgreSQL.
    // Also insert a receipt keyed by blake3_hash to verify batched ANY($1) lookup across aliases.
    let hash_receipt = arkhe_provenance_mcp::settlement::CrossChainReceipt {
        receipt_id: "sol-hash-durable-1".into(),
        work_id: blake3_hash.clone(),
        protocol: SettlementProtocol::SolanaNative,
        status: "settled".into(),
        amount_minor_units: 250_000,
        currency: "USDC".into(),
        solana_tx_signature: "3k9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi".into(),
        source_tx_hash: None,
        recorded_at: chrono::Utc::now(),
    };
    receipt_store_2.insert_receipt(&hash_receipt).await?;

    assert!(receipt_store_2.list_for_work_keys(&[]).await?.is_empty());
    let batched = receipt_store_2
        .list_for_work_keys(&[work_uuid.to_string(), blake3_hash.clone()])
        .await?;
    assert_eq!(batched.len(), 3);

    let royalty_store = RoyaltyStore::with_receipt_source(pool.clone(), Arc::new(receipt_store_2));
    let status = royalty_store
        .get(&work_uuid.to_string(), "tenant-durable")
        .await?;
    assert!(status.found);
    assert_eq!(status.bridge_receipts.len(), 2);
    assert_eq!(status.solana_receipts.len(), 1);
    assert_eq!(status.reconciled_total_minor_units, 3_500_000);
    assert!(status.discrepancy_detected);
    assert_eq!(status.reconciliation, ReconciliationState::Drifted);

    // Non-custodial outbox dispatcher works with zero Solana signing keys configured,
    // enqueues valid specs, and rejects invalid bridge specs fail-closed.
    let non_custodial = DurableBridgeSettlementDispatcher::from_config(
        pool.clone(),
        None,
        &BridgeRelayerConfig::default(),
    )?;
    assert!(!non_custodial.cctp_enabled());
    assert!(!non_custodial.wormhole_ntt_enabled());
    let queued = non_custodial
        .anchor_and_dispatch(AnchorSettlementInput {
            work_id: work_uuid.to_string(),
            content_hash: blake3_hash.clone(),
            evidence_hash: "cd".repeat(32),
            idempotency_key: "idem-non-custodial-outbox".into(),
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
        .await?;
    assert_eq!(queued.bridge_status.as_deref(), Some("queued"));

    // Invalid CCTP spec (missing message_hash) is rejected before writing any outbox row.
    let invalid_err = non_custodial
        .anchor_and_dispatch(AnchorSettlementInput {
            work_id: work_uuid.to_string(),
            content_hash: blake3_hash,
            evidence_hash: "cd".repeat(32),
            idempotency_key: "idem-invalid-spec".into(),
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
                message_hash: None,
                message_bytes_hex: None,
                raw_vaa_base64: None,
                provenance_hash: None,
            }),
        })
        .await
        .unwrap_err();
    assert!(matches!(invalid_err, SettlementError::InvalidBridgeSpec(_)));
    let invalid_rows: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM bridge_settlement_outbox WHERE idempotency_key = $1",
    )
    .bind("idem-invalid-spec")
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(invalid_rows, 0);

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}

#[derive(Clone)]
struct SeamStubPreflight {
    result: String,
    content_hash: String,
}

#[async_trait]
impl PreflightPort for SeamStubPreflight {
    async fn verify(
        &self,
        _request: PreflightRequest,
    ) -> Result<VerifiedPreflight, arkhe_provenance_mcp::preflight::PreflightError> {
        let evidence = PreflightEvidence {
            result: self.result.clone(),
            mode: "release".into(),
            verifier_version: "1.0.0".into(),
            verifier_sha256: "b".repeat(64),
            content_hash: self.content_hash.clone(),
            envelope_hash: None,
            hard_failures: 0,
            checks: Vec::new(),
        };
        let raw_response = serde_json::to_vec(&evidence).unwrap();
        Ok(VerifiedPreflight {
            evidence,
            raw_response,
        })
    }
}

#[tokio::test]
async fn provenance_service_and_durable_outbox_dispatcher_seam() -> anyhow::Result<()> {
    let (postgres, pool) = temporary_postgres().await?;

    let ledger = Arc::new(UsageLedger::new(pool.clone()));
    let preflight = Arc::new(SeamStubPreflight {
        result: "PASS".into(),
        content_hash: "a".repeat(64),
    });
    let dispatcher = Arc::new(DurableBridgeSettlementDispatcher::new_outbox(pool.clone()));
    assert!(!dispatcher.cctp_enabled());
    assert!(!dispatcher.wormhole_ntt_enabled());

    let service = ProvenanceService::with_bridge_settlement(
        ledger,
        preflight,
        dispatcher,
        "phase-b-outbox-v1",
        None,
    );
    let auth = AuthenticatedTenant {
        tenant_id: "tenant-seam".into(),
        subject: "sub-seam".into(),
        scopes: std::collections::BTreeSet::from(["provenance:verify".to_string()]),
        cert_thumbprint: None,
        exp: 4_102_444_800,
        auth_source: AuthSource::GatewayAssertion,
    };

    // Baseline verification without bridge_settlement passes cleanly and writes 0 outbox rows.
    let resp = service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-seam".into(),
                idempotency_key: "idem-seam-plain".into(),
                report: serde_json::json!({ "content_hash": "a".repeat(64) }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;
    assert_eq!(resp.result, "PASS");

    // Malformed bridge_settlement JSON fails closed at the seam before touching the outbox.
    let bad_err = service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-seam".into(),
                idempotency_key: "idem-seam-bad".into(),
                report: serde_json::json!({
                    "content_hash": "a".repeat(64),
                    "bridge_settlement": { "protocol": "unknown_bridge" }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(bad_err, ProvenanceError::InvalidRequest(_)));

    // Valid bridge_settlement enqueues into bridge_settlement_outbox after preflight PASS.
    let queued_resp = service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-seam".into(),
                idempotency_key: "idem-seam-cctp-queued".into(),
                report: serde_json::json!({
                    "content_hash": "a".repeat(64),
                    "bridge_settlement": {
                        "protocol": "circle_cctp",
                        "work_id": "work-seam-001",
                        "amount_minor_units": 500_000,
                        "currency": "USDC",
                        "source_chain_id": 0,
                        "destination_chain_id": 5,
                        "recipient": "So11111111111111111111111111111111111111112",
                        "source_tx_hash": "0xaaa111",
                        "message_hash": "0x2222222222222222222222222222222222222222222222222222222222222222",
                        "bridge_nonce": 7
                    }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;
    assert_eq!(queued_resp.result, "PASS");
    let handle = queued_resp
        .bridge_settlement
        .expect("bridge_settlement handle must be present after preflight PASS");
    assert_eq!(handle.bridge_status.as_deref(), Some("queued"));
    assert_eq!(
        handle.bridge_receipt_id.as_deref(),
        Some("outbox:circle_cctp:idem-seam-cctp-queued")
    );

    let outbox_count: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM bridge_settlement_outbox WHERE idempotency_key = $1 AND status = 'queued'",
    )
    .bind("idem-seam-cctp-queued")
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(outbox_count, 1);

    // Preflight FAIL must never enqueue into bridge_settlement_outbox.
    let failing_service = ProvenanceService::with_bridge_settlement(
        Arc::new(UsageLedger::new(pool.clone())),
        Arc::new(SeamStubPreflight {
            result: "FAIL".into(),
            content_hash: "a".repeat(64),
        }),
        Arc::new(DurableBridgeSettlementDispatcher::new_outbox(pool.clone())),
        "phase-b-outbox-v1",
        None,
    );
    let fail_resp = failing_service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-seam".into(),
                idempotency_key: "idem-seam-preflight-fail".into(),
                report: serde_json::json!({
                    "content_hash": "a".repeat(64),
                    "bridge_settlement": {
                        "protocol": "circle_cctp",
                        "work_id": "work-seam-fail",
                        "amount_minor_units": 500_000,
                        "currency": "USDC",
                        "source_chain_id": 0,
                        "destination_chain_id": 5,
                        "recipient": "So11111111111111111111111111111111111111112",
                        "source_tx_hash": "0xaaa111",
                        "message_hash": "0x3333333333333333333333333333333333333333333333333333333333333333",
                        "bridge_nonce": 8
                    }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;
    assert_eq!(fail_resp.result, "FAIL");
    assert!(fail_resp.bridge_settlement.is_none());

    let fail_outbox_count: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM bridge_settlement_outbox WHERE idempotency_key = $1",
    )
    .bind("idem-seam-preflight-fail")
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(fail_outbox_count, 0);

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}

fn collect_plan_nodes(
    node: &serde_json::Value,
    node_types: &mut Vec<String>,
    index_names: &mut Vec<String>,
) {
    if let Some(node_type) = node.get("Node Type").and_then(serde_json::Value::as_str) {
        node_types.push(node_type.to_owned());
    }
    if let Some(index_name) = node.get("Index Name").and_then(serde_json::Value::as_str) {
        index_names.push(index_name.to_owned());
    }
    if let Some(plans) = node.get("Plans").and_then(serde_json::Value::as_array) {
        for child in plans {
            collect_plan_nodes(child, node_types, index_names);
        }
    }
}

#[tokio::test]
async fn usage_events_evidence_lookups_use_partial_indexes_without_seq_scan() -> anyhow::Result<()>
{
    use arkhe_provenance_mcp::metering::{
        UsageLedger, FIND_BY_EVIDENCE_HASH_QUERY, TENANT_OWNS_EVIDENCE_QUERY,
    };

    let (postgres, pool) = temporary_postgres().await?;

    // Seed 5,000 rows for tenant-a (mix of evidence_hash rows, metadata-only digest rows,
    // and NULL evidence_hash rows such as royalty lookups) plus 500 rows for tenant-b.
    sqlx::raw_sql(
        r#"
        INSERT INTO usage_events (
            request_id, idempotency_key, request_digest, tenant_id,
            tool, tool_version, price_book_version, pricing_rule_id,
            started_at, duration_ms, bytes_in, bytes_out,
            execution_status, domain_outcome, verification_level,
            estimated_cost_usd, billable_units, billable_amount_usd,
            evidence_hash, metadata
        )
        SELECT
            md5('req-a-' || g::text)::uuid,
            'idem-a-' || g::text,
            repeat('a', 64),
            'tenant-a',
            CASE WHEN g % 3 = 0 THEN 'get_royalty_status' ELSE 'verify_provenance' END,
            '0.2.1',
            'phase-a-free-v1',
            'phase-a-free-verify',
            NOW() - ((5000 - g) || ' seconds')::interval,
            5,
            100,
            200,
            'completed',
            'PASS',
            'release',
            NULL,
            1,
            0,
            CASE
                WHEN g % 3 = 1 THEN lpad(to_hex(g), 64, '0')
                ELSE NULL
            END,
            CASE
                WHEN g % 3 = 2 THEN jsonb_build_object('runtime_evidence_digest', lpad(to_hex(g), 64, '0'))
                ELSE '{}'::jsonb
            END
        FROM generate_series(1, 5000) AS g;

        INSERT INTO usage_events (
            request_id, idempotency_key, request_digest, tenant_id,
            tool, tool_version, price_book_version, pricing_rule_id,
            started_at, duration_ms, bytes_in, bytes_out,
            execution_status, domain_outcome, verification_level,
            estimated_cost_usd, billable_units, billable_amount_usd,
            evidence_hash, metadata
        )
        SELECT
            md5('req-b-' || g::text)::uuid,
            'idem-b-' || g::text,
            repeat('b', 64),
            'tenant-b',
            'verify_provenance',
            '0.2.1',
            'phase-a-free-v1',
            'phase-a-free-verify',
            NOW() - ((500 - g) || ' seconds')::interval,
            5,
            100,
            200,
            'completed',
            'PASS',
            'release',
            NULL,
            1,
            0,
            lpad(to_hex(100000 + g), 64, '0'),
            '{}'::jsonb
        FROM generate_series(1, 500) AS g;

        ANALYZE usage_events;
        "#,
    )
    .execute(&pool)
    .await?;

    // Target digests:
    // - g = 4000 (4000 % 3 == 1): stored in evidence_hash for tenant-a
    // - g = 4001 (4001 % 3 == 2): stored only in metadata->>'runtime_evidence_digest' for tenant-a
    // - g = 100250: stored in evidence_hash for tenant-b
    // - missing: not present in usage_events
    let direct_digest = format!("{:064x}", 4000);
    let metadata_digest = format!("{:064x}", 4001);
    let tenant_b_digest = format!("{:064x}", 100250);
    let missing_digest = "f".repeat(64);

    // Insert a newer row with the same evidence_hash to verify ORDER BY started_at DESC LIMIT 1.
    let latest_request_id = Uuid::new_v4();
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
            $1, 'idem-a-latest-direct', $2, 'tenant-a',
            'verify_provenance', '0.2.1', 'phase-a-free-v1', 'phase-a-free-verify',
            NOW() + interval '10 seconds', 5, 100, 200,
            'completed', 'PASS_LATEST', 'release',
            NULL, 1, 0,
            $3, '{}'::jsonb
        )
        "#,
    )
    .bind(latest_request_id)
    .bind("a".repeat(64))
    .bind(&direct_digest)
    .execute(&pool)
    .await?;

    sqlx::raw_sql("VACUUM ANALYZE usage_events;")
        .execute(&pool)
        .await?;

    // 1. Functional assertions on UsageLedger methods.
    let ledger = UsageLedger::new(pool.clone());
    assert!(
        ledger
            .tenant_owns_evidence("tenant-a", &direct_digest)
            .await?
    );
    assert!(
        ledger
            .tenant_owns_evidence("tenant-a", &metadata_digest)
            .await?
    );
    assert!(
        !ledger
            .tenant_owns_evidence("tenant-a", &tenant_b_digest)
            .await?
    );
    assert!(
        !ledger
            .tenant_owns_evidence("tenant-a", &missing_digest)
            .await?
    );
    assert!(
        ledger
            .tenant_owns_evidence("tenant-b", &tenant_b_digest)
            .await?
    );

    let found_latest = ledger
        .find_by_evidence_hash(&direct_digest)
        .await?
        .expect("expected latest usage event for direct_digest");
    assert_eq!(found_latest.request_id, latest_request_id);
    assert_eq!(found_latest.domain_outcome, "PASS_LATEST");
    assert!(ledger
        .find_by_evidence_hash(&missing_digest)
        .await?
        .is_none());

    // 2. EXPLAIN (FORMAT JSON) assertions for tenant_owns_evidence (positive direct, positive metadata, negative).
    let explain_owns_sql = format!("EXPLAIN (FORMAT JSON) {TENANT_OWNS_EVIDENCE_QUERY}");
    for (label, digest) in [
        ("positive_direct", &direct_digest),
        ("positive_metadata", &metadata_digest),
        ("negative", &missing_digest),
    ] {
        let plan_json: serde_json::Value = sqlx::query_scalar(&explain_owns_sql)
            .bind("tenant-a")
            .bind(digest)
            .fetch_one(&pool)
            .await?;
        let plan_root = &plan_json[0]["Plan"];
        let mut node_types = Vec::new();
        let mut index_names = Vec::new();
        collect_plan_nodes(plan_root, &mut node_types, &mut index_names);

        assert!(
            !node_types.iter().any(|t| t == "Seq Scan"),
            "tenant_owns_evidence ({label}) unexpectedly used Seq Scan:\n{}",
            serde_json::to_string_pretty(&plan_json)?
        );
        assert!(
            index_names.iter().any(|idx| {
                idx == "usage_events_tenant_evidence_hash_idx"
                    || idx == "usage_events_evidence_hash_started_at_idx"
            }),
            "tenant_owns_evidence ({label}) did not use a partial evidence_hash index:\n{}",
            serde_json::to_string_pretty(&plan_json)?
        );
        assert!(
            index_names
                .iter()
                .any(|idx| idx == "usage_events_tenant_runtime_evidence_digest_idx"),
            "tenant_owns_evidence ({label}) did not use usage_events_tenant_runtime_evidence_digest_idx:\n{}",
            serde_json::to_string_pretty(&plan_json)?
        );
    }

    // 3. EXPLAIN (FORMAT JSON) assertions for find_by_evidence_hash (positive and negative).
    let explain_find_sql = format!("EXPLAIN (FORMAT JSON) {FIND_BY_EVIDENCE_HASH_QUERY}");
    for (label, digest) in [("positive", &direct_digest), ("negative", &missing_digest)] {
        let plan_json: serde_json::Value = sqlx::query_scalar(&explain_find_sql)
            .bind(digest)
            .fetch_one(&pool)
            .await?;
        let plan_root = &plan_json[0]["Plan"];
        let mut node_types = Vec::new();
        let mut index_names = Vec::new();
        collect_plan_nodes(plan_root, &mut node_types, &mut index_names);

        assert!(
            !node_types.iter().any(|t| t == "Seq Scan"),
            "find_by_evidence_hash ({label}) unexpectedly used Seq Scan:\n{}",
            serde_json::to_string_pretty(&plan_json)?
        );
        assert!(
            !node_types.iter().any(|t| t == "Sort"),
            "find_by_evidence_hash ({label}) unexpectedly performed a Sort:\n{}",
            serde_json::to_string_pretty(&plan_json)?
        );
        assert!(
            index_names
                .iter()
                .any(|idx| idx == "usage_events_evidence_hash_started_at_idx"),
            "find_by_evidence_hash ({label}) did not use usage_events_evidence_hash_started_at_idx:\n{}",
            serde_json::to_string_pretty(&plan_json)?
        );
    }

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}

#[tokio::test]
async fn mcp_royalty_status_overlaps_rpc_and_receipt_lookup() -> anyhow::Result<()> {
    use arkhe_provenance_mcp::settlement::{
        CrossChainReceipt, OnChainRoyaltyAccount, PreparedSolanaAnchorTx, RoyaltyReceiptSource,
        SolanaAnchorRequest, SolanaSettlementPort, VerifiedSolanaAnchor,
    };
    use chrono::Utc;
    use std::time::Instant;

    struct DelayedSolanaSettlement {
        delay: Duration,
        account: OnChainRoyaltyAccount,
    }

    #[async_trait]
    impl SolanaSettlementPort for DelayedSolanaSettlement {
        fn is_enabled(&self) -> bool {
            true
        }

        async fn prepare_anchor_transaction(
            &self,
            _request: SolanaAnchorRequest,
        ) -> Result<Option<PreparedSolanaAnchorTx>, SettlementError> {
            Ok(None)
        }

        async fn verify_anchor_transaction(
            &self,
            _tx_signature: &str,
            _record_hash: &str,
        ) -> Result<VerifiedSolanaAnchor, SettlementError> {
            Err(SettlementError::Rpc("unused in test".into()))
        }

        async fn get_royalty_settlement(
            &self,
            _work_key: &str,
        ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
            tokio::time::sleep(self.delay).await;
            Ok(Some(self.account.clone()))
        }
    }

    struct DelayedReceiptSource {
        delay: Duration,
        receipts: Vec<CrossChainReceipt>,
    }

    #[async_trait]
    impl RoyaltyReceiptSource for DelayedReceiptSource {
        async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
            tokio::time::sleep(self.delay).await;
            self.receipts
                .iter()
                .filter(|r| r.work_id == work_id)
                .cloned()
                .collect()
        }
    }

    let (postgres, pool) = temporary_postgres().await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/008_tenant_rls.sql"
    ))
    .execute(&pool)
    .await?;

    let work_uuid = Uuid::new_v4();
    let blake3_hash = "b".repeat(64);
    sqlx::query("INSERT INTO works (uuid, tenant_id, blake3_hash) VALUES ($1, $2, $3)")
        .bind(work_uuid)
        .bind("tenant-overlap")
        .bind(&blake3_hash)
        .execute(&pool)
        .await?;
    sqlx::query(
        "INSERT INTO royalty_status (work_uuid, state, currency, source) VALUES ($1, 'registered', 'USDC', 'indexer')",
    )
    .bind(work_uuid)
    .execute(&pool)
    .await?;

    let delay = Duration::from_millis(50);
    let settlement = Arc::new(DelayedSolanaSettlement {
        delay,
        account: OnChainRoyaltyAccount {
            account_address: "So1anaRoyaltyAccount111111111111111111111111".into(),
            work_key: blake3_hash.clone(),
            state: "anchored".into(),
            currency: Some("USDC".into()),
            authority: Some("4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA".into()),
            metadata_uri: Some("https://arkhe.example/c2pa/work-overlap".into()),
            anchored_at_slot: Some(312_440_500),
            tx_signature: None,
            slot: 312_440_500,
        },
    });
    let receipt_source = Arc::new(DelayedReceiptSource {
        delay,
        receipts: vec![CrossChainReceipt {
            receipt_id: "cctp-overlap-1".into(),
            work_id: blake3_hash.clone(),
            protocol: SettlementProtocol::CircleCctp,
            status: "settled".into(),
            amount_minor_units: 500_000,
            currency: "USDC".into(),
            solana_tx_signature: "sol_sig_overlap_1".into(),
            source_tx_hash: Some("0xoverlap".into()),
            recorded_at: Utc::now(),
        }],
    });

    let store =
        RoyaltyStore::with_settlement_and_receipts(pool.clone(), settlement, receipt_source);

    let started = Instant::now();
    let status = store.get(&work_uuid.to_string(), "tenant-overlap").await?;
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(90),
        "expected Solana RPC reconciliation and receipt lookups to overlap (<90ms), took {elapsed:?}"
    );
    assert!(status.found);
    assert_eq!(status.work_uuid, Some(work_uuid));
    assert!(status.onchain_settlement.is_some());
    assert_eq!(status.bridge_receipts.len(), 1);
    assert_eq!(status.reconciled_state.as_deref(), Some("settled"));
    assert_eq!(status.reconciled_total_minor_units, 500_000);
    assert!(status.discrepancy_detected);
    assert_eq!(status.reconciliation, ReconciliationState::Drifted);

    pool.close().await;
    postgres.stop().await?;
    Ok(())
}
