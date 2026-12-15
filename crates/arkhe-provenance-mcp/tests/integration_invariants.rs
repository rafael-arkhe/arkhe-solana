use arkhe_provenance_mcp::auth::AuthenticatedTenant;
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

fn auth_tenant() -> AuthenticatedTenant {
    AuthenticatedTenant::new("integration-tenant", Vec::<String>::new())
}

fn request() -> VerifyProvenanceRequest {
    VerifyProvenanceRequest {
        tenant_id: None,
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

    let response = service.verify(&auth_tenant(), request()).await.unwrap();

    assert_eq!(response.result, "PASS");
    assert_eq!(ledger.appended_count(), 1);
    assert_eq!(preflight.calls(), 1);
}

#[tokio::test]
async fn public_behavior_metering_failure_is_fail_closed() {
    let ledger = FakeUsageLedger::with_append_failure("ledger unavailable");
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));

    let result = service.verify(&auth_tenant(), request()).await;

    assert!(matches!(result, Err(ProvenanceError::Metering(_))));
}

#[tokio::test]
async fn public_behavior_duplicate_idempotency_does_not_execute_preflight() {
    let ledger = FakeUsageLedger::with_existing();
    let preflight = FakePreflight::default();
    let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight.clone()));

    let result = service.verify(&auth_tenant(), request()).await;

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
            program_id: "ArkheVerify11111111111111111111111111111111".into(),
            commitment: "finalized".into(),
        }),
        royalty_account: None,
    };

    let service = ProvenanceService::with_settlement(
        Arc::new(ledger.clone()),
        Arc::new(preflight),
        Arc::new(settlement),
    );
    let response = service.verify(&auth_tenant(), request()).await.unwrap();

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
