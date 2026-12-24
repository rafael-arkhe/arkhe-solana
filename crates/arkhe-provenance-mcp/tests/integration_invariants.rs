use arkhe_provenance_mcp::auth::{AuthSource, AuthenticatedTenant, SCOPE_RUNTIME_EVIDENCE_READ};
use arkhe_provenance_mcp::metering::{ExistingUsage, MeteringError, UsageEvent, UsageLedgerPort};
use arkhe_provenance_mcp::preflight::{
    PreflightCheck, PreflightError, PreflightEvidence, PreflightPort, PreflightRequest,
    VerifiedPreflight,
};
use arkhe_provenance_mcp::royalty::{
    reconcile_royalty_with_sources, reconcile_with_settlement_port, ReconciliationState,
    RoyaltyStatus,
};
use arkhe_provenance_mcp::runtime_client::{
    RuntimeEvidenceEnvelope, RuntimeEvidenceError, RuntimeEvidencePort, RuntimeObjectRecord,
};
use arkhe_provenance_mcp::settlement::{
    anchor_account_discriminator, anchor_instruction_discriminator,
    build_anchor_authorization_message, derive_checkpoint_pda, derive_work_pda,
    deserialize_legacy_transaction, verify_ed25519_voucher_instruction, CrossChainReceipt,
    NoopSettlementAnchor, OnChainRoyaltyAccount, PreparedSolanaAnchorTx, RoyaltyReceiptSource,
    RpcSolanaSettlement, SettlementError, SettlementProtocol, SolanaAnchorRequest,
    SolanaSettlementPort, VerifiedSolanaAnchor, ANCHOR_AUTH_MESSAGE_LEN, DEFAULT_SOLANA_PROGRAM_ID,
};
use arkhe_provenance_mcp::tools::provenance::{
    ProvenanceError, ProvenanceService, VerifyProvenanceRequest,
};
use arkhe_provenance_mcp::{ArkheMcp, ArkheMcpConfig};
use async_trait::async_trait;
use axum::{routing::post, Json, Router};
use base64::Engine as _;
use borsh::BorshSerialize;
use ed25519_dalek::{Signer, SigningKey, Verifier};
use serde_json::{json, Value};
use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use sqlx::postgres::PgPoolOptions;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(Default)]
struct FakeLedgerState {
    existing: Option<ExistingUsage>,
    appended: Vec<UsageEvent>,
    owned_digests: std::collections::BTreeSet<(String, String)>,
    append_error: Option<String>,
    find_calls: usize,
}

#[derive(Clone, Default)]
struct FakeUsageLedger {
    state: Arc<Mutex<FakeLedgerState>>,
}

impl FakeUsageLedger {
    fn seed_owned_digest(&self, tenant_id: &str, digest: &str) {
        self.state
            .lock()
            .unwrap()
            .owned_digests
            .insert((tenant_id.to_owned(), digest.to_ascii_lowercase()));
    }

    fn with_append_failure(message: &str) -> Self {
        let state = FakeLedgerState {
            append_error: Some(message.to_owned()),
            ..Default::default()
        };
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn with_existing() -> Self {
        let state = FakeLedgerState {
            existing: Some(ExistingUsage {
                request_id: Uuid::new_v4(),
                request_digest: "existing".into(),
            }),
            ..Default::default()
        };
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn appended_count(&self) -> usize {
        self.state.lock().unwrap().appended.len()
    }
}

#[async_trait]
impl UsageLedgerPort for FakeUsageLedger {
    async fn find_idempotency(
        &self,
        _tenant_id: &str,
        _idempotency_key: &str,
    ) -> Result<Option<ExistingUsage>, MeteringError> {
        let mut state = self.state.lock().unwrap();
        state.find_calls += 1;
        Ok(state.existing.clone())
    }

    async fn append(&self, event: UsageEvent) -> Result<(), MeteringError> {
        let mut state = self.state.lock().unwrap();
        if let Some(message) = &state.append_error {
            return Err(MeteringError::Unavailable(message.clone()));
        }
        state.appended.push(event);
        Ok(())
    }

    async fn tenant_owns_evidence(
        &self,
        tenant_id: &str,
        digest: &str,
    ) -> Result<bool, MeteringError> {
        let state = self.state.lock().unwrap();
        let normalized = digest.to_ascii_lowercase();
        if state
            .owned_digests
            .contains(&(tenant_id.to_owned(), normalized.clone()))
        {
            return Ok(true);
        }
        Ok(state.appended.iter().any(|event| {
            event.tenant_id == tenant_id
                && (event
                    .evidence_hash
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&normalized))
                    || event
                        .metadata
                        .get("runtime_evidence_digest")
                        .and_then(Value::as_str)
                        .is_some_and(|h| h.eq_ignore_ascii_case(&normalized)))
        }))
    }
}

#[derive(Default)]
struct FakePreflightState {
    calls: usize,
    error: Option<String>,
}

#[derive(Clone, Default)]
struct FakePreflight {
    state: Arc<Mutex<FakePreflightState>>,
}

impl FakePreflight {
    fn calls(&self) -> usize {
        self.state.lock().unwrap().calls
    }

    fn pass() -> VerifiedPreflight {
        let evidence = PreflightEvidence {
            result: "PASS".into(),
            mode: "release".into(),
            verifier_version: "v23".into(),
            verifier_sha256: "a".repeat(64),
            content_hash: "a".repeat(64),
            envelope_hash: Some("b".repeat(64)),
            hard_failures: 0,
            checks: vec![PreflightCheck {
                id: "I1".into(),
                passed: true,
            }],
        };
        let raw_response = serde_json::to_vec(&evidence).unwrap();
        VerifiedPreflight {
            evidence,
            raw_response,
        }
    }
}

#[async_trait]
impl PreflightPort for FakePreflight {
    async fn verify(
        &self,
        _request: PreflightRequest,
    ) -> Result<VerifiedPreflight, PreflightError> {
        let mut state = self.state.lock().unwrap();
        state.calls += 1;
        if let Some(message) = &state.error {
            return Err(PreflightError::Transport(message.clone()));
        }
        Ok(Self::pass())
    }
}

fn auth_tenant() -> AuthenticatedTenant {
    AuthenticatedTenant::new("tenant-integration", ["provenance:verify"])
}

fn request(creator_wallet: Option<String>) -> VerifyProvenanceRequest {
    VerifyProvenanceRequest {
        tenant_id: "tenant-integration".into(),
        idempotency_key: "integration-idem".into(),
        report: serde_json::json!({"content_hash": "a".repeat(64)}),
        mode: "release".into(),
        online: true,
        c2pa_a: Some("a".into()),
        c2pa_b: Some("b".into()),
        runtime_evidence_digest: None,
        runtime_object_kind: None,
        creator_wallet,
        metadata_uri: Some("https://arkhe.example/c2pa/integration".into()),
    }
}

#[tokio::test]
async fn public_behavior_success_commits_usage_event() {
    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger.clone()), Arc::new(preflight.clone()));

    let response = service.verify(&auth_tenant(), request(None)).await.unwrap();

    assert_eq!(response.result, "PASS");
    assert!(!response.onchain_write);
    assert!(response.solana_tx_signature.is_none());
    assert_eq!(ledger.appended_count(), 1);
    assert_eq!(preflight.calls(), 1);
}

#[tokio::test]
async fn public_behavior_metering_failure_is_fail_closed() {
    let ledger = FakeUsageLedger::with_append_failure("ledger unavailable");
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));

    let result = service.verify(&auth_tenant(), request(None)).await;

    assert!(matches!(result, Err(ProvenanceError::Metering(_))));
}

#[tokio::test]
async fn public_behavior_duplicate_idempotency_does_not_execute_preflight() {
    let ledger = FakeUsageLedger::with_existing();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight.clone()));

    let result = service.verify(&auth_tenant(), request(None)).await;

    assert!(matches!(result, Err(ProvenanceError::DuplicateRequest)));
    assert_eq!(preflight.calls(), 0);
}

#[tokio::test]
async fn verify_provenance_prepares_unsigned_anchor_tx_targeting_deployed_program() {
    let blockhash = Hash::new_from_array([0x33; 32]);
    let bh_str = blockhash.to_string();
    let app = Router::new().route(
        "/",
        post(move |Json(req): Json<Value>| {
            let bh = bh_str.clone();
            async move {
                assert_eq!(req["method"], "getLatestBlockhash");
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": req["id"],
                    "result": {
                        "context": { "slot": 298_001_555 },
                        "value": {
                            "blockhash": bh,
                            "lastValidBlockHeight": 298_001_705
                        }
                    }
                }))
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let signing_key = SigningKey::from_bytes(&[42u8; 32]);
    let creator_pubkey = Pubkey::new_from_array(signing_key.verifying_key().to_bytes());
    let voucher_authority = Arc::new(SigningKey::from_bytes(&[19u8; 32]));
    let voucher_authority_pubkey =
        Pubkey::new_from_array(voucher_authority.verifying_key().to_bytes());

    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let settlement = RpcSolanaSettlement::with_signers(
        format!("http://{addr}"),
        DEFAULT_SOLANA_PROGRAM_ID,
        None,
        Some(voucher_authority),
    )
    .unwrap();

    let service = ProvenanceService::with_settlement(
        Arc::new(ledger.clone()),
        Arc::new(preflight),
        Arc::new(settlement),
    );
    let response = service
        .verify(&auth_tenant(), request(Some(creator_pubkey.to_string())))
        .await
        .unwrap();

    assert!(!response.onchain_write);
    assert!(response.solana_tx_signature.is_none());

    let prepared = response
        .unsigned_anchor_tx
        .expect("expected unsigned anchor transaction");
    assert_eq!(prepared.program_id, DEFAULT_SOLANA_PROGRAM_ID);
    assert_eq!(prepared.authority, creator_pubkey.to_string());

    let raw_tx = base64::engine::general_purpose::STANDARD
        .decode(&prepared.unsigned_tx_base64)
        .unwrap();
    let (signatures, message) = deserialize_legacy_transaction(&raw_tx).unwrap();
    assert_eq!(signatures.len(), 1);
    assert_eq!(signatures[0], [0u8; 64]);
    assert_eq!(message.account_keys[0], creator_pubkey);

    assert_eq!(message.instructions.len(), 2);

    let ed25519_compiled = &message.instructions[0];
    let ed25519_ix = Instruction {
        program_id: message.account_keys[usize::from(ed25519_compiled.program_id_index)],
        accounts: vec![],
        data: ed25519_compiled.data.clone(),
    };
    assert_eq!(ed25519_ix.data.len(), 112 + ANCHOR_AUTH_MESSAGE_LEN);

    let ix = &message.instructions[1];
    let program_id = message.account_keys[usize::from(ix.program_id_index)];
    assert_eq!(
        program_id,
        Pubkey::from_str("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY").unwrap()
    );
    assert_eq!(
        &ix.data[..8],
        &anchor_instruction_discriminator("anchor_record")
    );

    let record_hash = [0xaa; 32];
    let expected_auth_msg = build_anchor_authorization_message(
        &program_id,
        &record_hash,
        &creator_pubkey,
        298_001_555 + 150,
    );
    verify_ed25519_voucher_instruction(&ed25519_ix, &voucher_authority_pubkey, &expected_auth_msg)
        .expect("Ed25519 pre-authorization instruction must verify against ARKHE-ANCHOR-V1");

    let (expected_checkpoint, _) = derive_checkpoint_pda(&program_id);
    let (expected_pda, _) = derive_work_pda(&program_id, &record_hash);
    let instructions_sysvar =
        Pubkey::from_str("Sysvar1nstructions1111111111111111111111111").unwrap();
    assert_eq!(ix.accounts.len(), 5);
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[0])],
        expected_checkpoint
    );
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[1])],
        expected_pda
    );
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[2])],
        creator_pubkey
    );
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[3])],
        instructions_sysvar
    );
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[4])],
        system_program::ID
    );

    // Creator signs the unsigned message externally
    let msg_bytes = message.serialize();
    let sig = signing_key.sign(&msg_bytes);
    signing_key
        .verifying_key()
        .verify(&msg_bytes, &sig)
        .unwrap();

    let state = ledger.state.lock().unwrap();
    assert_eq!(state.appended.len(), 1);
    let meta = &state.appended[0].metadata;
    assert_eq!(meta["onchain_write"], serde_json::json!(false));
    assert_eq!(meta["solana_tx_count"], serde_json::json!(0));
    assert_eq!(meta["anchor_tx_prepared"], serde_json::json!(true));
    assert_eq!(
        meta["solana_program_id"],
        serde_json::json!(DEFAULT_SOLANA_PROGRAM_ID)
    );
    assert!(meta.get("solana_tx_signature").is_none());

    server.abort();
}

#[tokio::test]
async fn verify_provenance_rejects_bridge_dispatch_fail_closed() {
    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let dispatcher = Arc::new(NoopSettlementAnchor);
    let service = ProvenanceService::with_bridge_settlement(
        Arc::new(ledger.clone()),
        Arc::new(preflight.clone()),
        dispatcher,
        "phase-b-settlement-v1",
        None,
    );

    let mut req = request(None);
    req.report = serde_json::json!({
        "content_hash": "a".repeat(64),
        "bridge_settlement": {
            "protocol": "wormhole_ntt",
            "work_id": "work-ntt-1",
            "amount_minor_units": 500_000,
            "currency": "ARKHE",
            "source_chain_id": 1,
            "destination_chain_id": 2,
            "recipient": "So11111111111111111111111111111111111111112",
            "bridge_nonce": 1
        }
    });

    let err = service.verify(&auth_tenant(), req).await.unwrap_err();
    assert!(matches!(
        err,
        ProvenanceError::Settlement(SettlementError::BridgeDispatchUnsupported(_))
    ));
    assert_eq!(ledger.appended_count(), 0);
    assert_eq!(preflight.calls(), 1);
}

#[derive(Clone)]
struct FakeSolanaSettlement {
    enabled: bool,
    prepared_tx: Option<PreparedSolanaAnchorTx>,
    royalty_account: Option<OnChainRoyaltyAccount>,
}

#[async_trait]
impl SolanaSettlementPort for FakeSolanaSettlement {
    fn is_enabled(&self) -> bool {
        self.enabled
    }

    async fn prepare_anchor_transaction(
        &self,
        _request: SolanaAnchorRequest,
    ) -> Result<Option<PreparedSolanaAnchorTx>, SettlementError> {
        Ok(self.prepared_tx.clone())
    }

    async fn verify_anchor_transaction(
        &self,
        _tx_signature: &str,
        _record_hash: &str,
    ) -> Result<VerifiedSolanaAnchor, SettlementError> {
        Err(SettlementError::Rpc("unused in fake".into()))
    }

    async fn get_royalty_settlement(
        &self,
        _work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        Ok(self.royalty_account.clone())
    }
}

fn sample_db_royalty(state: &str, currency: &str) -> RoyaltyStatus {
    RoyaltyStatus {
        found: true,
        work_uuid: Some(Uuid::new_v4()),
        blake3_hash: Some("a".repeat(64)),
        state: Some(state.into()),
        split: Some(serde_json::json!({"creator": 100})),
        currency: Some(currency.into()),
        source: Some("postgres".into()),
        updated_at: Some("2026-12-12T00:00:00Z".into()),
        reconciliation: ReconciliationState::Unanchored,
        onchain_settlement: None,
        drift_reasons: Vec::new(),
        reconciled_state: None,
        reconciled_total_minor_units: 0,
        discrepancy_detected: false,
        solana_receipts: Vec::new(),
        bridge_receipts: Vec::new(),
    }
}

#[tokio::test]
async fn royalty_reconciliation_reports_matched_state() {
    let settlement = FakeSolanaSettlement {
        enabled: true,
        prepared_tx: None,
        royalty_account: Some(OnChainRoyaltyAccount {
            account_address: "So1anaRoyaltyAccount111111111111111111111111".into(),
            work_key: "a".repeat(64),
            state: "anchored".into(),
            currency: None,
            authority: Some("4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA".into()),
            metadata_uri: Some("https://arkhe.example/c2pa/work-1".into()),
            anchored_at_slot: Some(312_440_120),
            tx_signature: None,
            slot: 312_440_120,
        }),
    };

    let reconciled =
        reconcile_with_settlement_port(sample_db_royalty("anchored", "SOL"), &settlement).await;
    assert_eq!(reconciled.reconciliation, ReconciliationState::Matched);
    assert!(reconciled.drift_reasons.is_empty());
    assert!(reconciled
        .onchain_settlement
        .as_ref()
        .and_then(|s| s.tx_signature.as_ref())
        .is_none());
}

#[tokio::test]
async fn royalty_reconciliation_reports_drifted_state() {
    let settlement = FakeSolanaSettlement {
        enabled: true,
        prepared_tx: None,
        royalty_account: Some(OnChainRoyaltyAccount {
            account_address: "So1anaRoyaltyAccount111111111111111111111111".into(),
            work_key: "a".repeat(64),
            state: "anchored".into(),
            currency: Some("USDC".into()),
            authority: Some("4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA".into()),
            metadata_uri: Some("https://arkhe.example/c2pa/work-1".into()),
            anchored_at_slot: Some(312_440_121),
            tx_signature: None,
            slot: 312_440_121,
        }),
    };

    let reconciled =
        reconcile_with_settlement_port(sample_db_royalty("pending", "SOL"), &settlement).await;
    assert_eq!(reconciled.reconciliation, ReconciliationState::Drifted);
    assert_eq!(reconciled.drift_reasons.len(), 2);
    assert!(reconciled.onchain_settlement.is_some());
}

#[tokio::test]
async fn royalty_reconciliation_reports_unanchored_when_missing_onchain() {
    let settlement = FakeSolanaSettlement {
        enabled: true,
        prepared_tx: None,
        royalty_account: None,
    };

    let reconciled =
        reconcile_with_settlement_port(sample_db_royalty("pending", "SOL"), &settlement).await;
    assert_eq!(reconciled.reconciliation, ReconciliationState::Unanchored);
    assert!(reconciled.onchain_settlement.is_none());
}

#[tokio::test]
async fn mcp_royalty_status_overlaps_rpc_and_batches_sql() {
    use chrono::Utc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    struct DelayedSolanaSettlement {
        delay: Duration,
    }

    #[async_trait]
    impl SolanaSettlementPort for DelayedSolanaSettlement {
        fn is_enabled(&self) -> bool {
            true
        }

        async fn prepare_anchor_transaction(
            &self,
            _req: SolanaAnchorRequest,
        ) -> Result<Option<PreparedSolanaAnchorTx>, SettlementError> {
            Ok(None)
        }

        async fn verify_anchor_transaction(
            &self,
            _tx_signature: &str,
            _record_hash_hex: &str,
        ) -> Result<VerifiedSolanaAnchor, SettlementError> {
            Err(SettlementError::Rpc("unused in test".into()))
        }

        async fn get_royalty_settlement(
            &self,
            work_key: &str,
        ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
            tokio::time::sleep(self.delay).await;
            Ok(Some(OnChainRoyaltyAccount {
                account_address: "So1anaRoyaltyAccount111111111111111111111111".into(),
                work_key: work_key.to_owned(),
                state: "anchored".into(),
                currency: Some("USDC".into()),
                authority: Some("4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA".into()),
                metadata_uri: Some("https://arkhe.example/c2pa/work-parallel".into()),
                anchored_at_slot: Some(312_440_200),
                tx_signature: None,
                slot: 312_440_200,
            }))
        }
    }

    struct CountingDelayedReceiptSource {
        delay: Duration,
        batch_calls: Arc<AtomicUsize>,
        single_calls: Arc<AtomicUsize>,
        last_batch_len: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl RoyaltyReceiptSource for CountingDelayedReceiptSource {
        async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
            self.single_calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            vec![CrossChainReceipt {
                receipt_id: format!("single-{work_id}"),
                work_id: work_id.to_owned(),
                protocol: SettlementProtocol::CircleCctp,
                status: "settled".into(),
                amount_minor_units: 100_000,
                currency: "USDC".into(),
                solana_tx_signature: format!("sig-{work_id}"),
                source_tx_hash: Some("0xsingle".into()),
                recorded_at: Utc::now(),
            }]
        }

        async fn receipts_for_work_keys(&self, work_keys: &[String]) -> Vec<CrossChainReceipt> {
            self.batch_calls.fetch_add(1, Ordering::SeqCst);
            self.last_batch_len.store(work_keys.len(), Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            work_keys
                .iter()
                .map(|key| CrossChainReceipt {
                    receipt_id: format!("batch-{key}"),
                    work_id: key.clone(),
                    protocol: SettlementProtocol::CircleCctp,
                    status: "settled".into(),
                    amount_minor_units: 100_000,
                    currency: "USDC".into(),
                    solana_tx_signature: format!("sig-{key}"),
                    source_tx_hash: Some("0xbatch".into()),
                    recorded_at: Utc::now(),
                })
                .collect()
        }
    }

    let delay = Duration::from_millis(50);
    let settlement = DelayedSolanaSettlement { delay };
    let batch_calls = Arc::new(AtomicUsize::new(0));
    let single_calls = Arc::new(AtomicUsize::new(0));
    let last_batch_len = Arc::new(AtomicUsize::new(0));
    let receipt_source = CountingDelayedReceiptSource {
        delay,
        batch_calls: Arc::clone(&batch_calls),
        single_calls: Arc::clone(&single_calls),
        last_batch_len: Arc::clone(&last_batch_len),
    };

    let work_keys: Vec<String> = (0..10).map(|i| format!("work-key-{i}")).collect();
    let started = Instant::now();
    let reconciled = reconcile_royalty_with_sources(
        sample_db_royalty("pending", "USDC"),
        &work_keys,
        &settlement,
        Some(&receipt_source),
    )
    .await;
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(90),
        "expected concurrent RPC + batched SQL to complete in <90ms, took {elapsed:?}"
    );
    assert_eq!(
        batch_calls.load(Ordering::SeqCst),
        1,
        "expected receipts_for_work_keys to be called exactly once"
    );
    assert_eq!(
        single_calls.load(Ordering::SeqCst),
        0,
        "expected receipts_for_work not to be called in a sequential loop"
    );
    assert_eq!(last_batch_len.load(Ordering::SeqCst), 10);
    assert!(reconciled.onchain_settlement.is_some());
    assert_eq!(reconciled.bridge_receipts.len(), 10);
    assert_eq!(reconciled.reconciled_total_minor_units, 1_000_000);
    assert_eq!(reconciled.reconciled_state.as_deref(), Some("settled"));
}

/// Optional live validator test: set `SOLANA_TEST_VALIDATOR_RPC_URL` (e.g. `http://127.0.0.1:8899`)
/// with `arkhe_verify` deployed at `85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY` and run:
/// `cargo test -p arkhe-provenance-mcp --test integration_invariants live_solana_test_validator -- --ignored`
#[tokio::test]
#[ignore = "requires running solana-test-validator with arkhe_verify deployed"]
async fn live_solana_test_validator_signs_submits_and_verifies_prepared_anchor_tx() {
    let rpc_url = std::env::var("SOLANA_TEST_VALIDATOR_RPC_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8899".into());
    let settlement = RpcSolanaSettlement::new(&rpc_url, DEFAULT_SOLANA_PROGRAM_ID).unwrap();

    let signing_key = SigningKey::from_bytes(&[99u8; 32]);
    let creator_pubkey = Pubkey::new_from_array(signing_key.verifying_key().to_bytes());
    let client = reqwest::Client::new();

    // Airdrop SOL to creator wallet on localnet
    let airdrop_resp: Value = client
        .post(&rpc_url)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "requestAirdrop",
            "params": [creator_pubkey.to_string(), 1_000_000_000u64]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        airdrop_resp.get("result").is_some(),
        "airdrop failed: {airdrop_resp}"
    );
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::with_settlement(
        Arc::new(ledger),
        Arc::new(preflight),
        Arc::new(settlement.clone()),
    );
    let response = service
        .verify(&auth_tenant(), request(Some(creator_pubkey.to_string())))
        .await
        .unwrap();
    assert!(!response.onchain_write);
    assert!(response.solana_tx_signature.is_none());

    let prepared = response.unsigned_anchor_tx.unwrap();
    let mut tx_bytes = base64::engine::general_purpose::STANDARD
        .decode(&prepared.unsigned_tx_base64)
        .unwrap();
    let (_, message) = deserialize_legacy_transaction(&tx_bytes).unwrap();
    let sig = signing_key.sign(&message.serialize());
    // Replace the 64-byte zeroed signature slot right after the 1-byte short_vec length prefix
    tx_bytes[1..65].copy_from_slice(&sig.to_bytes());
    let signed_b64 = base64::engine::general_purpose::STANDARD.encode(&tx_bytes);

    let send_resp: Value = client
        .post(&rpc_url)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "sendTransaction",
            "params": [signed_b64, {"encoding": "base64", "preflightCommitment": "confirmed"}]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tx_sig = send_resp["result"]
        .as_str()
        .expect("sendTransaction failed");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let verified = settlement
        .verify_anchor_transaction(tx_sig, &prepared.record_hash)
        .await
        .unwrap();
    assert_eq!(verified.authority, creator_pubkey.to_string());
    assert_eq!(verified.work_pda, prepared.work_pda);

    let onchain = settlement
        .get_royalty_settlement(&prepared.record_hash)
        .await
        .unwrap()
        .expect("expected anchored Work PDA");
    assert_eq!(onchain.state, "anchored");
    assert_eq!(
        onchain.authority.as_deref(),
        Some(creator_pubkey.to_string().as_str())
    );
}

#[derive(BorshSerialize)]
struct TestRawWorkAccount {
    authority: [u8; 32],
    record_hash: [u8; 32],
    metadata_uri: String,
    anchored_at_slot: u64,
    bump: u8,
}

#[tokio::test]
async fn arkhe_mcp_uses_canonical_program_id_and_rejects_placeholder() {
    let canonical_program_id =
        Pubkey::from_str("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY").unwrap();
    assert_eq!(canonical_program_id.to_string(), DEFAULT_SOLANA_PROGRAM_ID);

    let blockhash = Hash::new_from_array([0x55; 32]);
    let bh_str = blockhash.to_string();
    let creator_pubkey = Pubkey::new_from_array([7u8; 32]);
    let record_hash = [0xcd; 32];
    let record_hash_hex = hex::encode(record_hash);
    let metadata_uri = "https://arkhe.example/c2pa/canonical-mcp";
    let (expected_pda, bump) = derive_work_pda(&canonical_program_id, &record_hash);
    let expected_pda_str = expected_pda.to_string();

    let mut pda_bytes = Vec::with_capacity(285);
    pda_bytes.extend_from_slice(&anchor_account_discriminator("Work"));
    let raw_work = TestRawWorkAccount {
        authority: creator_pubkey.to_bytes(),
        record_hash,
        metadata_uri: metadata_uri.to_owned(),
        anchored_at_slot: 612_345,
        bump,
    };
    pda_bytes.extend_from_slice(&borsh::to_vec(&raw_work).unwrap());
    pda_bytes.resize(285, 0u8);
    let pda_b64 = base64::engine::general_purpose::STANDARD.encode(&pda_bytes);
    let tx_sig = bs58::encode([0x77u8; 64]).into_string();

    let app = Router::new().route(
        "/",
        post(move |Json(req): Json<Value>| {
            let bh = bh_str.clone();
            let expected_pda_str = expected_pda_str.clone();
            let pda_b64 = pda_b64.clone();
            async move {
                match req["method"].as_str().unwrap_or("") {
                    "getLatestBlockhash" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "context": { "slot": 612_340 },
                            "value": {
                                "blockhash": bh,
                                "lastValidBlockHeight": 612_490
                            }
                        }
                    })),
                    "getSignatureStatuses" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "context": { "slot": 612_350 },
                            "value": [{
                                "slot": 612_345,
                                "confirmations": null,
                                "err": null,
                                "confirmationStatus": "finalized"
                            }]
                        }
                    })),
                    "getAccountInfo" => {
                        assert_eq!(req["params"][0], expected_pda_str);
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "context": { "slot": 612_350 },
                                "value": {
                                    "data": [pda_b64, "base64"],
                                    "executable": false,
                                    "lamports": 2_000_000,
                                    "owner": DEFAULT_SOLANA_PROGRAM_ID,
                                    "rentEpoch": 0
                                }
                            }
                        }))
                    }
                    other => panic!("unexpected RPC method: {other}"),
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_lazy("postgres://arkhe:arkhe@127.0.0.1:5432/arkhe_unused")
        .expect("connect_lazy must succeed without opening a socket");

    let rpc_url = format!("http://{addr}");

    // 1. Default fallback (solana_program_id: None) must resolve the canonical Program ID.
    let voucher_authority_b58 = bs58::encode([0x41u8; 32]).into_string();
    let mcp = ArkheMcp::new(
        pool.clone(),
        "http://127.0.0.1:8081",
        "phase-b-settlement-v1",
        ArkheMcpConfig {
            solana_rpc_url: Some(rpc_url.clone()),
            solana_program_id: None,
            solana_voucher_authority_keypair: Some(voucher_authority_b58),
            ..Default::default()
        },
    )
    .expect("ArkheMcp::new must succeed with canonical DEFAULT_SOLANA_PROGRAM_ID fallback");

    let prepared = mcp
        .solana_settlement()
        .prepare_anchor_transaction(SolanaAnchorRequest {
            request_id: Uuid::new_v4(),
            tenant_id: "tenant-integration".into(),
            evidence_hash: record_hash_hex.clone(),
            content_hash: record_hash_hex.clone(),
            envelope_hash: None,
            creator_wallet: creator_pubkey.to_string(),
            metadata_uri: metadata_uri.into(),
        })
        .await
        .unwrap()
        .expect("expected prepared anchor transaction");

    assert_eq!(prepared.program_id, DEFAULT_SOLANA_PROGRAM_ID);
    assert_eq!(prepared.work_pda, expected_pda.to_string());

    let raw_tx = base64::engine::general_purpose::STANDARD
        .decode(&prepared.unsigned_tx_base64)
        .unwrap();
    let (_, message) = deserialize_legacy_transaction(&raw_tx).unwrap();
    assert_eq!(message.instructions.len(), 2);
    let ed25519_program_id =
        Pubkey::from_str("Ed25519SigVerify111111111111111111111111111").unwrap();
    assert_eq!(
        message.account_keys[usize::from(message.instructions[0].program_id_index)],
        ed25519_program_id
    );
    let ix_program_id = message.account_keys[usize::from(message.instructions[1].program_id_index)];
    assert_eq!(ix_program_id, canonical_program_id);

    let verified = mcp
        .solana_settlement()
        .verify_anchor_transaction(&tx_sig, &record_hash_hex)
        .await
        .unwrap();
    assert_eq!(verified.work_pda, expected_pda.to_string());
    assert_eq!(verified.authority, creator_pubkey.to_string());
    assert_eq!(verified.confirmation_status, "finalized");

    // 2. Whitespace-only solana_program_id also falls back to canonical DEFAULT_SOLANA_PROGRAM_ID.
    let mcp_whitespace = ArkheMcp::new(
        pool.clone(),
        "http://127.0.0.1:8081",
        "phase-b-settlement-v1",
        ArkheMcpConfig {
            solana_rpc_url: Some(rpc_url.clone()),
            solana_program_id: Some("   ".into()),
            ..Default::default()
        },
    )
    .expect("whitespace-only solana_program_id should fall back to canonical program ID");
    let verified_ws = mcp_whitespace
        .solana_settlement()
        .verify_anchor_transaction(&tx_sig, &record_hash_hex)
        .await
        .unwrap();
    assert_eq!(verified_ws.work_pda, expected_pda.to_string());

    // 3. Synthetic placeholder Program IDs must be rejected fail-closed at startup.
    for placeholder in [
        "ArkheVerify11111111111111111111111111111111",
        "11111111111111111111111111111111",
        "FakeAnchor111111111111111111111111111111111",
    ] {
        assert!(
            Pubkey::from_str(placeholder).is_ok(),
            "test fixture {placeholder} must be valid Base58 so rejection proves placeholder check"
        );
        let err = ArkheMcp::new(
            pool.clone(),
            "http://127.0.0.1:8081",
            "phase-b-settlement-v1",
            ArkheMcpConfig {
                solana_rpc_url: Some(rpc_url.clone()),
                solana_program_id: Some(placeholder.into()),
                ..Default::default()
            },
        )
        .err()
        .unwrap_or_else(|| {
            panic!("ArkheMcp::new must reject placeholder program ID {placeholder}")
        });
        assert!(
            err.to_string().contains("ARKHE_SOLANA_PROGRAM_ID"),
            "unexpected error for {placeholder}: {err}"
        );
    }

    // 4. Real non-placeholder custom Program IDs (e.g. localnet/devnet solana-keygen) remain accepted.
    let custom_program_id = Pubkey::new_from_array([0x42; 32]).to_string();
    assert!(ArkheMcp::new(
        pool,
        "http://127.0.0.1:8081",
        "phase-b-settlement-v1",
        ArkheMcpConfig {
            solana_rpc_url: Some(rpc_url),
            solana_program_id: Some(custom_program_id),
            ..Default::default()
        },
    )
    .is_ok());

    server.abort();
}

#[derive(Clone, Default)]
struct CountingRuntimeEvidence {
    evidence_calls: Arc<std::sync::atomic::AtomicUsize>,
    object_calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl CountingRuntimeEvidence {
    fn evidence_calls(&self) -> usize {
        self.evidence_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn object_calls(&self) -> usize {
        self.object_calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait]
impl RuntimeEvidencePort for CountingRuntimeEvidence {
    fn is_enabled(&self) -> bool {
        true
    }

    async fn get_evidence(
        &self,
        _tenant_id: &str,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        self.evidence_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(RuntimeEvidenceEnvelope {
            record_hash: digest.to_owned(),
            kind: "EvidenceEnvelope".into(),
            subject: None,
            payload_digest: None,
            policy_digest: None,
            causal_parents: vec![],
            raw: json!({ "record_hash": digest }),
        })
    }

    async fn get_object(
        &self,
        _tenant_id: &str,
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError> {
        self.object_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(RuntimeObjectRecord {
            kind: kind.to_owned(),
            digest: digest.to_owned(),
            canonical_bytes: br#"{"ok":true}"#.to_vec(),
            payload: json!({ "ok": true }),
        })
    }
}

#[tokio::test]
async fn verify_provenance_denies_runtime_evidence_lookup_without_scope_or_ownership() {
    let foreign_digest = "f".repeat(64);
    let owned_digest = "e".repeat(64);
    let derived_envelope_digest = "b".repeat(64);

    let ledger = FakeUsageLedger::default();
    ledger.seed_owned_digest("tenant-victim", &foreign_digest);
    ledger.seed_owned_digest("tenant-attacker", &owned_digest);

    let preflight = FakePreflight::default();
    let runtime = CountingRuntimeEvidence::default();
    let settlement = Arc::new(arkhe_provenance_mcp::settlement::NoopSolanaSettlement);
    let service = ProvenanceService::with_settlement_and_runtime(
        Arc::new(ledger.clone()),
        Arc::new(preflight),
        settlement,
        Arc::new(runtime.clone()),
    );

    // 1. Bearer JWT WITHOUT SCOPE_RUNTIME_EVIDENCE_READ is denied even for an owned digest,
    //    never queries arkhe-runtime, and never persists usage_events / runtime_evidence_digest.
    let no_scope_auth = AuthenticatedTenant::new("tenant-attacker", ["provenance:verify"]);
    let mut no_scope_req = request(None);
    no_scope_req.tenant_id = "tenant-attacker".into();
    no_scope_req.idempotency_key = "idem-no-scope".into();
    no_scope_req.runtime_evidence_digest = Some(owned_digest.clone());

    let err = service
        .verify(&no_scope_auth, no_scope_req)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ProvenanceError::Unauthorized(_)),
        "expected Unauthorized without runtime:evidence:read scope, got: {err:?}"
    );
    assert_eq!(runtime.evidence_calls(), 0);
    assert_eq!(runtime.object_calls(), 0);
    assert_eq!(ledger.appended_count(), 0);

    // 2. Bearer JWT WITH SCOPE_RUNTIME_EVIDENCE_READ requesting another tenant's digest is denied,
    //    never queries arkhe-runtime, and never claims the foreign digest in usage_events.metadata.
    let scoped_auth = AuthenticatedTenant::new("tenant-attacker", [SCOPE_RUNTIME_EVIDENCE_READ]);
    let mut foreign_req = request(None);
    foreign_req.tenant_id = "tenant-attacker".into();
    foreign_req.idempotency_key = "idem-foreign-digest".into();
    foreign_req.runtime_evidence_digest = Some(foreign_digest.clone());
    foreign_req.runtime_object_kind = Some("WorkIntent".into());

    let err = service.verify(&scoped_auth, foreign_req).await.unwrap_err();
    assert!(
        matches!(err, ProvenanceError::Unauthorized(_)),
        "expected Unauthorized for unowned foreign digest, got: {err:?}"
    );
    assert_eq!(runtime.evidence_calls(), 0);
    assert_eq!(runtime.object_calls(), 0);
    assert_eq!(ledger.appended_count(), 0);
    assert!(
        !ledger
            .tenant_owns_evidence("tenant-attacker", &foreign_digest)
            .await
            .unwrap(),
        "attacker must not gain ownership of foreign digest via usage_events.metadata"
    );

    // 3. GatewayAssertion (no Bearer JWT scopes) is still denied for an unowned foreign digest.
    let mut gateway_auth = AuthenticatedTenant::new("tenant-attacker", Vec::<String>::new());
    gateway_auth.auth_source = AuthSource::GatewayAssertion;
    let mut gw_foreign_req = request(None);
    gw_foreign_req.tenant_id = "tenant-attacker".into();
    gw_foreign_req.idempotency_key = "idem-gw-foreign".into();
    gw_foreign_req.runtime_evidence_digest = Some(foreign_digest.clone());

    let err = service
        .verify(&gateway_auth, gw_foreign_req)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ProvenanceError::Unauthorized(_)),
        "expected Unauthorized for GatewayAssertion with unowned foreign digest, got: {err:?}"
    );
    assert_eq!(runtime.evidence_calls(), 0);
    assert_eq!(ledger.appended_count(), 0);

    // 4. Bearer JWT WITH SCOPE_RUNTIME_EVIDENCE_READ succeeds for a tenant-owned digest.
    let mut owned_req = request(None);
    owned_req.tenant_id = "tenant-attacker".into();
    owned_req.idempotency_key = "idem-owned-digest".into();
    owned_req.runtime_evidence_digest = Some(owned_digest.clone());

    let owned_resp = service.verify(&scoped_auth, owned_req).await.unwrap();
    assert_eq!(
        owned_resp.runtime_evidence_digest.as_deref(),
        Some(owned_digest.as_str())
    );
    assert_eq!(runtime.evidence_calls(), 1);
    assert_eq!(ledger.appended_count(), 1);

    // 5. Bearer JWT WITH SCOPE_RUNTIME_EVIDENCE_READ succeeds when digest is derived from
    //    verified.evidence.envelope_hash (PASS), without requiring prior ownership.
    let mut derived_req = request(None);
    derived_req.tenant_id = "tenant-attacker".into();
    derived_req.idempotency_key = "idem-derived-digest".into();
    derived_req.runtime_evidence_digest = None;

    let derived_resp = service.verify(&scoped_auth, derived_req).await.unwrap();
    assert_eq!(
        derived_resp.runtime_evidence_digest.as_deref(),
        Some(derived_envelope_digest.as_str())
    );
    assert_eq!(runtime.evidence_calls(), 2);
    assert_eq!(ledger.appended_count(), 2);
}
