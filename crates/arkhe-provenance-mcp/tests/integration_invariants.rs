use arkhe_provenance_mcp::metering::{ExistingUsage, MeteringError, UsageEvent, UsageLedgerPort};
use arkhe_provenance_mcp::preflight::{
    PreflightCheck, PreflightError, PreflightEvidence, PreflightPort, PreflightRequest,
    VerifiedPreflight,
};
use arkhe_provenance_mcp::royalty::{
    reconcile_with_settlement_port, ReconciliationState, RoyaltyStatus,
};
use arkhe_provenance_mcp::settlement::{
    OnChainRoyaltyAccount, SettlementError, SolanaAnchorReceipt, SolanaAnchorRequest,
    SolanaSettlementPort,
};
use arkhe_provenance_mcp::tools::provenance::{
    ProvenanceError, ProvenanceService, VerifyProvenanceRequest,
};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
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
            content_hash: "abc".into(),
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

fn request() -> VerifyProvenanceRequest {
    VerifyProvenanceRequest {
        tenant_id: "integration-tenant".into(),
        idempotency_key: "integration-idem".into(),
        report: serde_json::json!({"content_hash": "abc"}),
        mode: "release".into(),
        online: true,
        c2pa_a: Some("a".into()),
        c2pa_b: Some("b".into()),
        runtime_evidence_digest: None,
        runtime_object_kind: None,
    }
}

#[tokio::test]
async fn public_behavior_success_commits_usage_event() {
    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger.clone()), Arc::new(preflight.clone()));

    let response = service.verify(request()).await.unwrap();

    assert_eq!(response.result, "PASS");
    assert_eq!(ledger.appended_count(), 1);
    assert_eq!(preflight.calls(), 1);
}

#[tokio::test]
async fn public_behavior_metering_failure_is_fail_closed() {
    let ledger = FakeUsageLedger::with_append_failure("ledger unavailable");
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));

    let result = service.verify(request()).await;

    assert!(matches!(result, Err(ProvenanceError::Metering(_))));
}

#[tokio::test]
async fn public_behavior_duplicate_idempotency_does_not_execute_preflight() {
    let ledger = FakeUsageLedger::with_existing();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight.clone()));

    let result = service.verify(request()).await;

    assert!(matches!(result, Err(ProvenanceError::DuplicateRequest)));
    assert_eq!(preflight.calls(), 0);
}

#[derive(Clone)]
struct FakeSolanaSettlement {
    enabled: bool,
    anchor_receipt: Option<SolanaAnchorReceipt>,
    royalty_account: Option<OnChainRoyaltyAccount>,
}

#[async_trait]
impl SolanaSettlementPort for FakeSolanaSettlement {
    fn is_enabled(&self) -> bool {
        self.enabled
    }

    async fn anchor_evidence(
        &self,
        _request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError> {
        Ok(self.anchor_receipt.clone())
    }

    async fn get_royalty_settlement(
        &self,
        _work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        Ok(self.royalty_account.clone())
    }
}

#[tokio::test]
async fn verify_provenance_records_solana_signature_and_tx_count_when_anchoring_enabled() {
    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let settlement = FakeSolanaSettlement {
        enabled: true,
        anchor_receipt: Some(SolanaAnchorReceipt {
            tx_signature: "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi".into(),
            slot: 298_001_555,
            program_id: "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY".into(),
            commitment: "finalized".into(),
        }),
        royalty_account: None,
    };

    let service = ProvenanceService::with_settlement(
        Arc::new(ledger.clone()),
        Arc::new(preflight),
        Arc::new(settlement),
    );
    let response = service.verify(request()).await.unwrap();

    assert!(response.onchain_write);
    assert_eq!(
        response.solana_tx_signature.as_deref(),
        Some("4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi")
    );

    let state = ledger.state.lock().unwrap();
    assert_eq!(state.appended.len(), 1);
    let meta = &state.appended[0].metadata;
    assert_eq!(meta["onchain_write"], serde_json::json!(true));
    assert_eq!(meta["solana_tx_count"], serde_json::json!(1));
    assert_eq!(
        meta["solana_tx_signature"],
        serde_json::json!("4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi")
    );
    assert_eq!(meta["solana_slot"], serde_json::json!(298_001_555));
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
        anchor_receipt: None,
        royalty_account: Some(OnChainRoyaltyAccount {
            account_address: "So1anaRoyaltyAccount111111111111111111111111".into(),
            work_key: "a".repeat(64),
            state: "settled".into(),
            currency: Some("SOL".into()),
            tx_signature: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
            slot: 312_440_120,
        }),
    };

    let reconciled =
        reconcile_with_settlement_port(sample_db_royalty("settled", "SOL"), &settlement).await;
    assert_eq!(reconciled.reconciliation, ReconciliationState::Matched);
    assert!(reconciled.drift_reasons.is_empty());
    assert_eq!(
        reconciled
            .onchain_settlement
            .as_ref()
            .map(|s| s.tx_signature.as_str()),
        Some("5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d")
    );
}

#[tokio::test]
async fn royalty_reconciliation_reports_drifted_state() {
    let settlement = FakeSolanaSettlement {
        enabled: true,
        anchor_receipt: None,
        royalty_account: Some(OnChainRoyaltyAccount {
            account_address: "So1anaRoyaltyAccount111111111111111111111111".into(),
            work_key: "a".repeat(64),
            state: "settled".into(),
            currency: Some("USDC".into()),
            tx_signature: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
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
        anchor_receipt: None,
        royalty_account: None,
    };

    let reconciled =
        reconcile_with_settlement_port(sample_db_royalty("pending", "SOL"), &settlement).await;
    assert_eq!(reconciled.reconciliation, ReconciliationState::Unanchored);
    assert!(reconciled.onchain_settlement.is_none());
}

#[tokio::test]
async fn rpc_settlement_signs_anchor_record_and_reconciles_borsh_pdas_fail_closed() {
    use arkhe_provenance_mcp::server::DEFAULT_SOLANA_PROGRAM_ID;
    use arkhe_provenance_mcp::settlement::{
        anchor_account_discriminator, anchor_instruction_discriminator, derive_royalty_receipt_pda,
        derive_work_pda, RoyaltyReceiptAccount, RpcSolanaSettlement, SolanaSigner, WorkAccount,
    };
    use axum::{routing::post, Json, Router};
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use base64::Engine;
    use borsh::BorshSerialize;
    use ed25519_dalek::{Signature as DalekSignature, Verifier, VerifyingKey};
    use serde_json::{json, Value};
    use solana_program::hash::Hash;
    use solana_program::pubkey::Pubkey;
    use std::collections::HashMap;
    use std::str::FromStr;
    use std::time::Duration;
    use tokio::net::TcpListener;

    let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
    let signer = SolanaSigner::from_secret_key_bytes(&[0x55; 32]).unwrap();
    let signer_pubkey = signer.pubkey();
    let blockhash = Hash::new_from_array([0x11; 32]).to_string();

    #[derive(Default)]
    struct MockRpcState {
        accounts: HashMap<String, (String, Vec<u8>)>,
        signatures: HashMap<String, Vec<String>>,
        verified_txs: Vec<String>,
    }

    let rpc_state = Arc::new(Mutex::new(MockRpcState::default()));
    let state_for_server = Arc::clone(&rpc_state);
    let blockhash_for_server = blockhash.clone();

    let app = Router::new().route(
        "/",
        post(move |Json(payload): Json<Value>| {
            let state = Arc::clone(&state_for_server);
            let recent_blockhash = blockhash_for_server.clone();
            async move {
                let method = payload["method"].as_str().unwrap_or_default();
                let params = &payload["params"];
                match method {
                    "getLatestBlockhash" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "context": { "slot": 420_000 },
                            "value": {
                                "blockhash": recent_blockhash,
                                "lastValidBlockHeight": 420_150
                            }
                        }
                    })),
                    "sendTransaction" => {
                        let b64 = params[0].as_str().unwrap();
                        let raw_tx = BASE64_STANDARD.decode(b64).unwrap();
                        assert_eq!(raw_tx[0], 1, "expected 1 signature");
                        let sig_bytes: [u8; 64] = raw_tx[1..65].try_into().unwrap();
                        let msg_bytes = &raw_tx[65..];

                        // Verify Ed25519 signature against the server signer pubkey.
                        let vk = VerifyingKey::from_bytes(&signer_pubkey.to_bytes()).unwrap();
                        let sig = DalekSignature::from_bytes(&sig_bytes);
                        vk.verify(msg_bytes, &sig)
                            .expect("RPC received invalid Ed25519 transaction signature");

                        // Ensure the serialized message contains the exact Anchor anchor_record discriminator.
                        let disc = anchor_instruction_discriminator("anchor_record");
                        assert!(
                            msg_bytes.windows(8).any(|w| w == disc),
                            "transaction missing anchor_record discriminator"
                        );

                        let sig_b58 = bs58::encode(sig_bytes).into_string();
                        state.lock().unwrap().verified_txs.push(sig_b58.clone());

                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": sig_b58
                        }))
                    }
                    "getSignatureStatuses" => {
                        let sig = params[0][0].as_str().unwrap().to_string();
                        let known = state.lock().unwrap().verified_txs.contains(&sig);
                        if known {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "context": { "slot": 420_005 },
                                    "value": [{
                                        "slot": 420_005,
                                        "confirmations": null,
                                        "err": null,
                                        "confirmationStatus": "finalized"
                                    }]
                                }
                            }))
                        } else {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "context": { "slot": 420_005 },
                                    "value": [null]
                                }
                            }))
                        }
                    }
                    "getAccountInfo" => {
                        let pubkey = params[0].as_str().unwrap();
                        assert_eq!(params[1]["encoding"], json!("base64"));
                        let guard = state.lock().unwrap();
                        if let Some((owner, data)) = guard.accounts.get(pubkey) {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "context": { "slot": 420_010 },
                                    "value": {
                                        "data": [BASE64_STANDARD.encode(data), "base64"],
                                        "executable": false,
                                        "lamports": 1_000_000,
                                        "owner": owner,
                                        "rentEpoch": 0
                                    }
                                }
                            }))
                        } else {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "context": { "slot": 420_010 },
                                    "value": null
                                }
                            }))
                        }
                    }
                    "getSignaturesForAddress" => {
                        let pubkey = params[0].as_str().unwrap();
                        let sigs = state
                            .lock()
                            .unwrap()
                            .signatures
                            .get(pubkey)
                            .cloned()
                            .unwrap_or_default();
                        let entries: Vec<Value> = sigs
                            .into_iter()
                            .map(|s| json!({ "signature": s, "slot": 420_005, "err": null }))
                            .collect();
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": entries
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

    let rpc_settlement =
        RpcSolanaSettlement::new(format!("http://{addr}"), DEFAULT_SOLANA_PROGRAM_ID, signer)
            .unwrap()
            .with_confirm_polling(Duration::from_millis(5), 5);

    // 1. verify_provenance signs & submits anchor_record and returns confirmed signature + slot.
    let ledger = FakeUsageLedger::default();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::with_settlement(
        Arc::new(ledger.clone()),
        Arc::new(preflight),
        Arc::new(rpc_settlement.clone()),
    );
    let response = service.verify(request()).await.unwrap();
    assert!(response.onchain_write);
    assert_eq!(response.solana_slot, Some(420_005));
    assert_eq!(response.solana_tx_count, 1);
    let confirmed_sig = response.solana_tx_signature.clone().unwrap();
    assert!(!confirmed_sig.starts_with("sol_"));

    // 2. Absent Work PDA reconciles as Unanchored.
    let work_hash_hex = "a".repeat(64);
    let unanchored =
        reconcile_with_settlement_port(sample_db_royalty("anchored", "SOL"), &rpc_settlement).await;
    assert_eq!(unanchored.reconciliation, ReconciliationState::Unanchored);

    // 3. Valid Borsh Work PDA reconciles accurately with real anchored_at_slot & tx_signature.
    let record_hash: [u8; 32] = hex::decode(&work_hash_hex).unwrap().try_into().unwrap();
    let (work_pda, work_bump) = derive_work_pda(&program_id, &record_hash);
    let work_account = WorkAccount {
        authority: signer_pubkey.to_bytes(),
        record_hash,
        metadata_uri: "arkhe://evidence/test-uri".into(),
        anchored_at_slot: 420_005,
        bump: work_bump,
    };
    let mut work_bytes = Vec::new();
    work_bytes.extend_from_slice(&anchor_account_discriminator("Work"));
    work_account.serialize(&mut work_bytes).unwrap();
    work_bytes.resize(8 + 32 + 32 + 4 + 200 + 8 + 1, 0);

    {
        let mut guard = rpc_state.lock().unwrap();
        guard
            .accounts
            .insert(work_pda.to_string(), (program_id.to_string(), work_bytes));
        guard
            .signatures
            .insert(work_pda.to_string(), vec![confirmed_sig.clone()]);
    }

    let matched =
        reconcile_with_settlement_port(sample_db_royalty("anchored", "SOL"), &rpc_settlement).await;
    assert_eq!(matched.reconciliation, ReconciliationState::Matched);
    let view = matched.onchain_settlement.unwrap();
    assert_eq!(view.account_address, work_pda.to_string());
    assert_eq!(view.state, "anchored");
    assert_eq!(view.slot, 420_005);
    assert_eq!(view.tx_signature, confirmed_sig);

    // 4. Corrupted discriminator returns ReconciliationState::Unavailable (fail-closed).
    {
        let mut guard = rpc_state.lock().unwrap();
        guard.accounts.insert(
            work_pda.to_string(),
            (
                program_id.to_string(),
                vec![0xde, 0xad, 0xbe, 0xef, 0, 0, 0, 0, 1],
            ),
        );
    }
    let unavailable_disc =
        reconcile_with_settlement_port(sample_db_royalty("anchored", "SOL"), &rpc_settlement).await;
    assert_eq!(
        unavailable_disc.reconciliation,
        ReconciliationState::Unavailable
    );

    // 5. Wrong account owner returns ReconciliationState::Unavailable (fail-closed).
    {
        let mut guard = rpc_state.lock().unwrap();
        let mut valid_bytes = Vec::new();
        valid_bytes.extend_from_slice(&anchor_account_discriminator("Work"));
        work_account.serialize(&mut valid_bytes).unwrap();
        guard.accounts.insert(
            work_pda.to_string(),
            (solana_program::system_program::ID.to_string(), valid_bytes),
        );
    }
    let unavailable_owner =
        reconcile_with_settlement_port(sample_db_royalty("anchored", "SOL"), &rpc_settlement).await;
    assert_eq!(
        unavailable_owner.reconciliation,
        ReconciliationState::Unavailable
    );

    // 6. RoyaltyReceipt PDA derivation and strict Borsh decoding.
    let settlement_id = [0x99; 32];
    let (receipt_pda, receipt_bump) = derive_royalty_receipt_pda(&program_id, &settlement_id);
    assert!(rpc_settlement
        .get_royalty_receipt(&settlement_id)
        .await
        .unwrap()
        .is_none());

    let receipt = RoyaltyReceiptAccount {
        settlement_id,
        record_hash,
        payer: signer_pubkey.to_bytes(),
        recipient: signer_pubkey.to_bytes(),
        amount: 500_000,
        settled_at_slot: 420_009,
        bump: receipt_bump,
    };
    let mut receipt_bytes = Vec::new();
    receipt_bytes.extend_from_slice(&anchor_account_discriminator("RoyaltyReceipt"));
    receipt.serialize(&mut receipt_bytes).unwrap();
    rpc_state.lock().unwrap().accounts.insert(
        receipt_pda.to_string(),
        (program_id.to_string(), receipt_bytes),
    );

    let decoded_receipt = rpc_settlement
        .get_royalty_receipt(&settlement_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(decoded_receipt, receipt);

    server.abort();
}

#[test]
fn config_rejects_missing_solana_signer_and_redacts_secrets_in_debug() {
    use arkhe_provenance_mcp::ArkheMcpConfig;

    let cfg = ArkheMcpConfig {
        sol_price_usd: None,
        verify_cost_usd: None,
        royalty_lookup_cost_usd: None,
        price_book_version: "test".into(),
        solana_rpc_url: Some("http://127.0.0.1:8899".into()),
        solana_program_id: None,
        solana_signer_keypair_path: None,
        solana_signer_keypair_json: None,
        runtime_url: None,
        runtime_token: Some("super-secret-runtime-token".into()),
    };

    assert!(cfg.load_solana_signer().is_err());

    let mut cfg_with_secret = cfg.clone();
    cfg_with_secret.solana_signer_keypair_json = Some("[1,2,3,4]".into());
    let debug = format!("{cfg_with_secret:?}");
    assert!(!debug.contains("[1,2,3,4]"));
    assert!(!debug.contains("super-secret-runtime-token"));
    assert!(debug.contains("[REDACTED]"));
}
