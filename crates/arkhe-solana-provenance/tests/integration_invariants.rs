use arkhe_solana_provenance::auth::AuthenticatedTenant;
use arkhe_solana_provenance::metering::{ExistingUsage, MeteringError, UsageEvent, UsageLedgerPort};
use arkhe_solana_provenance::preflight::{
    PreflightCheck, PreflightError, PreflightEvidence, PreflightPort, PreflightRequest,
    VerifiedPreflight,
};
use arkhe_solana_provenance::royalty::{
    reconcile_with_settlement_port, ReconciliationState, RoyaltyStatus,
};
use arkhe_solana_provenance::settlement::{
    anchor_instruction_discriminator, derive_work_pda, deserialize_legacy_transaction,
    BridgeSettlementDispatcher, OnChainRoyaltyAccount, PreparedSolanaAnchorTx, RpcSolanaSettlement,
    SettlementError, SolanaAnchorRequest, SolanaSettlementPort, VerifiedSolanaAnchor,
    DEFAULT_SOLANA_PROGRAM_ID,
};
use arkhe_solana_provenance::tools::provenance::{
    ProvenanceError, ProvenanceService, VerifyProvenanceRequest,
};
use async_trait::async_trait;
use axum::{routing::post, Json, Router};
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey, Verifier};
use serde_json::{json, Value};
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(Default)]
struct FakeLedgerState {
    existing: Option<ExistingUsage>,
    appended: Vec<UsageEvent>,
    append_error: Option<String>,
    find_calls: usize,
}

#[derive(Clone, Default)]
struct FakeUsageLedger {
    state: Arc<Mutex<FakeLedgerState>>,
}

impl FakeUsageLedger {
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

    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let settlement =
        RpcSolanaSettlement::new(format!("http://{addr}"), DEFAULT_SOLANA_PROGRAM_ID).unwrap();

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

    let ix = &message.instructions[0];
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
    let (expected_pda, _) = derive_work_pda(&program_id, &record_hash);
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[0])],
        expected_pda
    );
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[1])],
        creator_pubkey
    );
    assert_eq!(
        message.account_keys[usize::from(ix.accounts[2])],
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
    let dispatcher = Arc::new(BridgeSettlementDispatcher::new());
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
    assert_eq!(preflight.calls(), 0);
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
