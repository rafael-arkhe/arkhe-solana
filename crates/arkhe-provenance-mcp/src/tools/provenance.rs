use crate::metering::{MeteringError, UsageEvent, UsageLedgerPort};
use crate::preflight::{PreflightError, PreflightPort, PreflightRequest, VerifiedPreflight};
use crate::settlement::{
    AnchorSettlementInput, AnchorSettlementOutcome, BridgeDispatchSpec, NoopSettlementAnchor,
    SettlementAnchorPort, SettlementError,
};
use chrono::Utc;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;
use uuid::Uuid;

const TOOL_NAME: &str = "verify_provenance";
const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_PRICE_BOOK_VERSION: &str = "phase-a-free-v1";
const PRICING_RULE_ID: &str = "phase-a-free-verify";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, schemars::JsonSchema)]
pub struct VerifyProvenanceRequest {
    pub tenant_id: String,
    pub idempotency_key: String,
    pub report: serde_json::Value,
    pub mode: String,
    pub online: bool,
    pub c2pa_a: Option<String>,
    pub c2pa_b: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifyProvenanceResponse {
    pub request_id: Uuid,
    pub result: String,
    pub verification_level: String,
    pub evidence_hash: String,
    pub content_hash: String,
    pub envelope_hash: Option<String>,
    pub onchain_write: bool,
    pub solana_tx_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub solana_tx_signatures: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_receipt_id: Option<String>,
}

#[derive(Debug, Error)]
pub enum ProvenanceError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("duplicate idempotency key")]
    DuplicateRequest,
    #[error(transparent)]
    Preflight(#[from] PreflightError),
    #[error(transparent)]
    Settlement(#[from] SettlementError),
    #[error(transparent)]
    Metering(#[from] MeteringError),
}

#[derive(Clone)]
pub struct ProvenanceService {
    ledger: Arc<dyn UsageLedgerPort>,
    preflight: Arc<dyn PreflightPort>,
    settlement: Arc<dyn SettlementAnchorPort>,
    price_book_version: String,
    estimated_cost_usd: Option<Decimal>,
}

impl ProvenanceService {
    pub fn new(ledger: Arc<dyn UsageLedgerPort>, preflight: Arc<dyn PreflightPort>) -> Self {
        Self::with_settlement(
            ledger,
            preflight,
            Arc::new(NoopSettlementAnchor),
            DEFAULT_PRICE_BOOK_VERSION,
            None,
        )
    }

    pub fn with_settlement(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        settlement: Arc<dyn SettlementAnchorPort>,
        price_book_version: impl Into<String>,
        estimated_cost_usd: Option<Decimal>,
    ) -> Self {
        Self {
            ledger,
            preflight,
            settlement,
            price_book_version: price_book_version.into(),
            estimated_cost_usd,
        }
    }

    pub async fn verify(
        &self,
        request: VerifyProvenanceRequest,
    ) -> Result<VerifyProvenanceResponse, ProvenanceError> {
        validate_request(&request)?;

        let bridge_spec = parse_optional_bridge_spec(&request.report)?;
        let request_digest = request_digest(&request)?;

        if self
            .ledger
            .find_idempotency(&request.tenant_id, &request.idempotency_key)
            .await?
            .is_some()
        {
            return Err(ProvenanceError::DuplicateRequest);
        }

        let request_id = Uuid::new_v4();
        let started_at = Utc::now();
        let started = Instant::now();
        let bytes_in = serde_json::to_vec(&request)
            .map_err(|e| ProvenanceError::InvalidRequest(e.to_string()))?
            .len() as i64;

        let verified = self
            .preflight
            .verify(PreflightRequest {
                report: request.report.clone(),
                mode: request.mode.clone(),
                online: request.online,
                c2pa_a: request.c2pa_a.clone(),
                c2pa_b: request.c2pa_b.clone(),
            })
            .await?;

        let evidence_hash = sha256_hex(&verified.raw_response);

        let settlement_outcome = if verified.evidence.result == "PASS" {
            let work_id = bridge_spec
                .as_ref()
                .map(|b| b.work_id.clone())
                .or_else(|| {
                    request
                        .report
                        .get("work_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| verified.evidence.content_hash.clone());

            self.settlement
                .anchor_and_dispatch(AnchorSettlementInput {
                    work_id,
                    content_hash: verified.evidence.content_hash.clone(),
                    evidence_hash: evidence_hash.clone(),
                    idempotency_key: request.idempotency_key.clone(),
                    bridge: bridge_spec,
                })
                .await?
        } else {
            AnchorSettlementOutcome::none()
        };

        let response = response_from_verified(
            request_id,
            evidence_hash.clone(),
            &verified,
            &settlement_outcome,
        );
        let bytes_out = serde_json::to_vec(&response)
            .map_err(|e| ProvenanceError::InvalidRequest(e.to_string()))?
            .len() as i64;

        let event = UsageEvent {
            request_id,
            idempotency_key: request.idempotency_key,
            request_digest,
            tenant_id: request.tenant_id,
            tool: TOOL_NAME.to_owned(),
            tool_version: TOOL_VERSION.to_owned(),
            price_book_version: self.price_book_version.clone(),
            pricing_rule_id: PRICING_RULE_ID.to_owned(),
            started_at,
            duration_ms: started.elapsed().as_millis().try_into().unwrap_or(i64::MAX),
            bytes_in,
            bytes_out,
            execution_status: "completed".to_owned(),
            domain_outcome: verified.evidence.result.clone(),
            verification_level: Some(request.mode),
            estimated_cost_usd: self.estimated_cost_usd,
            billable_units: 1,
            billable_amount_usd: Decimal::ZERO,
            evidence_hash: Some(evidence_hash),
            metadata: serde_json::json!({
                "phase": if settlement_outcome.onchain_write { "B" } else { "A" },
                "onchain_write": settlement_outcome.onchain_write,
                "solana_tx_count": settlement_outcome.solana_tx_count,
                "solana_tx_signatures": settlement_outcome.solana_tx_signatures,
                "bridge_protocol": settlement_outcome.bridge_protocol,
                "bridge_tx_count": settlement_outcome.bridge_tx_count,
                "bridge_receipt_id": settlement_outcome.bridge_receipt_id,
            }),
        };

        // A1/A7 enforcement point: no successful domain response is released
        // until the append-only usage event has committed successfully.
        self.ledger.append(event).await?;

        Ok(response)
    }
}

fn parse_optional_bridge_spec(
    report: &serde_json::Value,
) -> Result<Option<BridgeDispatchSpec>, ProvenanceError> {
    let Some(raw) = report.get("bridge_settlement") else {
        return Ok(None);
    };
    let spec: BridgeDispatchSpec = serde_json::from_value(raw.clone())
        .map_err(|e| ProvenanceError::InvalidRequest(format!("invalid bridge_settlement: {e}")))?;
    Ok(Some(spec))
}

fn validate_request(request: &VerifyProvenanceRequest) -> Result<(), ProvenanceError> {
    if request.tenant_id.trim().is_empty() {
        return Err(ProvenanceError::InvalidRequest("empty tenant_id".into()));
    }
    if request.idempotency_key.trim().is_empty() {
        return Err(ProvenanceError::InvalidRequest(
            "empty idempotency_key".into(),
        ));
    }
    if request.mode != "sanity" && request.mode != "release" {
        return Err(ProvenanceError::InvalidRequest("invalid mode".into()));
    }
    if request.mode == "release"
        && (!request.online || request.c2pa_a.is_none() || request.c2pa_b.is_none())
    {
        return Err(ProvenanceError::InvalidRequest(
            "release requires online=true and c2pa_a/c2pa_b".into(),
        ));
    }
    Ok(())
}

fn request_digest(request: &VerifyProvenanceRequest) -> Result<String, ProvenanceError> {
    // This digest binds the typed Phase-A request fields. Do not reuse it as a
    // canonical cross-language signature format; that requires an RFC 8785 contract.
    let bytes =
        serde_json::to_vec(request).map_err(|e| ProvenanceError::InvalidRequest(e.to_string()))?;
    Ok(sha256_hex(&bytes))
}

fn response_from_verified(
    request_id: Uuid,
    evidence_hash: String,
    verified: &VerifiedPreflight,
    settlement: &AnchorSettlementOutcome,
) -> VerifyProvenanceResponse {
    VerifyProvenanceResponse {
        request_id,
        result: verified.evidence.result.clone(),
        verification_level: verified.evidence.mode.clone(),
        evidence_hash,
        content_hash: verified.evidence.content_hash.clone(),
        envelope_hash: verified.evidence.envelope_hash.clone(),
        onchain_write: settlement.onchain_write,
        solana_tx_count: settlement.solana_tx_count,
        solana_tx_signatures: settlement.solana_tx_signatures.clone(),
        bridge_receipt_id: settlement.bridge_receipt_id.clone(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("{digest:x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metering::{MockUsageLedgerPort, UsageEvent};
    use crate::preflight::{MockPreflightPort, PreflightCheck, PreflightEvidence};
    use crate::settlement::{BridgeSettlementDispatcher, SettlementProtocol};
    use mockall::predicate;

    fn request() -> VerifyProvenanceRequest {
        VerifyProvenanceRequest {
            tenant_id: "tenant-test".into(),
            idempotency_key: "idem-1".into(),
            report: serde_json::json!({"content_hash": "abc"}),
            mode: "release".into(),
            online: true,
            c2pa_a: Some("asset-a".into()),
            c2pa_b: Some("asset-b".into()),
        }
    }

    fn verified_pass() -> VerifiedPreflight {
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

    #[tokio::test]
    async fn a1_success_is_released_only_after_usage_commit() {
        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger
            .expect_append()
            .withf(|event: &UsageEvent| {
                event.tool == TOOL_NAME
                    && event.billable_amount_usd == Decimal::ZERO
                    && event.domain_outcome == "PASS"
            })
            .times(1)
            .returning(|_| Ok(()));

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));
        let response = service.verify(request()).await.unwrap();
        assert_eq!(response.result, "PASS");
    }

    #[tokio::test]
    async fn a2_duplicate_idempotency_prevents_preflight_execution() {
        let mut ledger = MockUsageLedgerPort::new();
        ledger.expect_find_idempotency().times(1).returning(|_, _| {
            Ok(Some(crate::metering::ExistingUsage {
                request_id: Uuid::new_v4(),
                request_digest: "deadbeef".into(),
            }))
        });
        ledger.expect_append().times(0);

        let mut preflight = MockPreflightPort::new();
        preflight.expect_verify().times(0);

        let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));
        let error = service.verify(request()).await.unwrap_err();
        assert!(matches!(error, ProvenanceError::DuplicateRequest));
    }

    #[tokio::test]
    async fn a7_metering_failure_withholds_successful_verification() {
        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger
            .expect_append()
            .times(1)
            .returning(|_| Err(MeteringError::Unavailable("db down".into())));

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));
        let error = service.verify(request()).await.unwrap_err();
        assert!(matches!(error, ProvenanceError::Metering(_)));
    }

    #[tokio::test]
    async fn invalid_release_request_fails_before_side_effects() {
        let mut req = request();
        req.online = false;

        let mut ledger = MockUsageLedgerPort::new();
        ledger.expect_find_idempotency().times(0);
        ledger.expect_append().times(0);

        let mut preflight = MockPreflightPort::new();
        preflight.expect_verify().times(0);

        let service = ProvenanceService::new(Arc::new(ledger), Arc::new(preflight));
        let error = service.verify(req).await.unwrap_err();
        assert!(matches!(error, ProvenanceError::InvalidRequest(_)));
    }

    #[tokio::test]
    async fn records_real_solana_and_cctp_bridge_tx_counts_and_signatures_in_usage_events() {
        let mut req = request();
        req.report = serde_json::json!({
            "content_hash": "abc",
            "work_id": "work-cctp-001",
            "bridge_settlement": {
                "protocol": "circle_cctp",
                "work_id": "work-cctp-001",
                "amount_minor_units": 2500000,
                "currency": "USDC",
                "source_chain_id": 0,
                "destination_chain_id": 5,
                "recipient": "So11111111111111111111111111111111111111112",
                "bridge_nonce": 9,
                "splits": [
                    { "recipient": "creator-1", "bps": 10000 }
                ]
            }
        });

        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger
            .expect_append()
            .withf(|event: &UsageEvent| {
                event.metadata["onchain_write"] == true
                    && event.metadata["solana_tx_count"] == 2
                    && event.metadata["bridge_tx_count"] == 1
                    && event.metadata["bridge_protocol"] == "circle_cctp"
                    && event.metadata["solana_tx_signatures"]
                        .as_array()
                        .is_some_and(|a| a.len() == 2)
            })
            .times(1)
            .returning(|_| Ok(()));

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let dispatcher = Arc::new(BridgeSettlementDispatcher::new());
        let service = ProvenanceService::with_settlement(
            Arc::new(ledger),
            Arc::new(preflight),
            dispatcher.clone(),
            "phase-b-settlement-v1",
            None,
        );

        let response = service.verify(req).await.unwrap();
        assert!(response.onchain_write);
        assert_eq!(response.solana_tx_count, 2);
        assert_eq!(response.solana_tx_signatures.len(), 2);
        assert!(response.bridge_receipt_id.is_some());

        let receipts = crate::settlement::RoyaltyReceiptSource::receipts_for_work(
            dispatcher.as_ref(),
            "work-cctp-001",
        )
        .await;
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].protocol, SettlementProtocol::CircleCctp);
    }

    #[test]
    fn evidence_hash_is_sha256_of_exact_raw_preflight_bytes() {
        let verified = verified_pass();
        let expected = sha256_hex(&verified.raw_response);
        let response = response_from_verified(
            Uuid::new_v4(),
            expected.clone(),
            &verified,
            &AnchorSettlementOutcome::none(),
        );
        assert_eq!(response.evidence_hash, expected);
    }

    #[test]
    fn mockall_is_test_only() {
        let _ = predicate::always();
    }
}
