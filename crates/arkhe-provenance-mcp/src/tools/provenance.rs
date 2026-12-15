use crate::metering::{MeteringError, UsageEvent, UsageLedgerPort};
use crate::preflight::{PreflightError, PreflightPort, PreflightRequest, VerifiedPreflight};
use crate::runtime_client::{
    NoopRuntimeEvidenceClient, RuntimeEvidenceEnvelope, RuntimeEvidenceError, RuntimeEvidencePort,
};
use crate::settlement::{
    BridgeDispatchSpec, NoopSettlementAnchor, NoopSolanaSettlement, PreparedSolanaAnchorTx,
    SettlementAnchorPort, SettlementError, SolanaAnchorRequest, SolanaSettlementPort,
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
    #[serde(default)]
    pub runtime_evidence_digest: Option<String>,
    #[serde(default)]
    pub runtime_object_kind: Option<String>,
    /// Optional creator wallet public key (base58). When provided and Solana RPC is enabled,
    /// `verify_provenance` prepares an unsigned `anchor_record` transaction for caller signing.
    #[serde(default)]
    pub creator_wallet: Option<String>,
    /// Optional C2PA metadata URI (<= 200 bytes) for the unsigned `anchor_record` instruction.
    #[serde(default)]
    pub metadata_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifyProvenanceResponse {
    pub request_id: Uuid,
    pub result: String,
    pub verification_level: String,
    pub evidence_hash: String,
    pub content_hash: String,
    pub envelope_hash: Option<String>,
    /// Always `false` during non-custodial unsigned transaction preparation.
    pub onchain_write: bool,
    /// Always `None` during non-custodial unsigned transaction preparation (no fabricated signatures).
    pub solana_tx_signature: Option<String>,
    pub solana_tx_count: u64,
    pub solana_tx_signatures: Vec<String>,
    pub bridge_receipt_id: Option<String>,
    #[serde(default)]
    pub solana_tx_count: u64,
    #[serde(default)]
    pub solana_tx_signatures: Vec<String>,
    #[serde(default)]
    pub bridge_protocol: Option<SettlementProtocol>,
    #[serde(default)]
    pub bridge_tx_count: u64,
    #[serde(default)]
    pub bridge_receipt_id: Option<String>,
    #[serde(default)]
    pub runtime_evidence_digest: Option<String>,
    #[serde(default)]
    pub runtime_evidence_kind: Option<String>,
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
    RuntimeEvidence(#[from] RuntimeEvidenceError),
    #[error(transparent)]
    Settlement(#[from] SettlementError),
    #[error(transparent)]
    Metering(#[from] MeteringError),
}

#[derive(Clone)]
pub struct ProvenanceService {
    ledger: Arc<dyn UsageLedgerPort>,
    preflight: Arc<dyn PreflightPort>,
    solana_settlement: Arc<dyn SolanaSettlementPort>,
    bridge_settlement: Arc<dyn SettlementAnchorPort>,
    runtime_evidence: Arc<dyn RuntimeEvidencePort>,
    price_book_version: String,
    estimated_cost_usd: Option<Decimal>,
}

impl ProvenanceService {
    pub fn new(ledger: Arc<dyn UsageLedgerPort>, preflight: Arc<dyn PreflightPort>) -> Self {
        Self::with_all(
            ledger,
            preflight,
            Arc::new(NoopSolanaSettlement),
            Arc::new(NoopSettlementAnchor),
            Arc::new(NoopRuntimeEvidenceClient),
            DEFAULT_PRICE_BOOK_VERSION,
            None,
        )
    }

    pub fn with_settlement(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        solana_settlement: Arc<dyn SolanaSettlementPort>,
    ) -> Self {
        Self::with_all(
            ledger,
            preflight,
            solana_settlement,
            Arc::new(NoopSettlementAnchor),
            Arc::new(NoopRuntimeEvidenceClient),
            DEFAULT_PRICE_BOOK_VERSION,
            None,
        )
    }

    pub fn with_bridge_settlement(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        bridge_settlement: Arc<dyn SettlementAnchorPort>,
        price_book_version: impl Into<String>,
        estimated_cost_usd: Option<Decimal>,
    ) -> Self {
        Self::with_all(
            ledger,
            preflight,
            Arc::new(NoopSolanaSettlement),
            bridge_settlement,
            Arc::new(NoopRuntimeEvidenceClient),
            price_book_version,
            estimated_cost_usd,
        )
    }

    pub fn with_full_settlement(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        solana_settlement: Arc<dyn SolanaSettlementPort>,
        bridge_settlement: Arc<dyn SettlementAnchorPort>,
        price_book_version: impl Into<String>,
        estimated_cost_usd: Option<Decimal>,
    ) -> Self {
        Self::with_full_settlement_and_runtime(
            ledger,
            preflight,
            solana_settlement,
            bridge_settlement,
            Arc::new(NoopRuntimeEvidenceClient),
            price_book_version,
            estimated_cost_usd,
        )
    }

    pub fn with_settlement_and_runtime(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        solana_settlement: Arc<dyn SolanaSettlementPort>,
        runtime_evidence: Arc<dyn RuntimeEvidencePort>,
    ) -> Self {
        Self::with_full_settlement_and_runtime(
            ledger,
            preflight,
            settlement,
            Arc::new(NoopSettlementAnchor),
            runtime_evidence,
            DEFAULT_PRICE_BOOK_VERSION,
            None,
        )
    }

    pub fn with_full_settlement_and_runtime(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        solana_settlement: Arc<dyn SolanaSettlementPort>,
        bridge_settlement: Arc<dyn SettlementAnchorPort>,
        runtime_evidence: Arc<dyn RuntimeEvidencePort>,
        price_book_version: impl Into<String>,
        estimated_cost_usd: Option<Decimal>,
    ) -> Self {
        Self {
            ledger,
            preflight,
            solana_settlement,
            bridge_settlement,
            runtime_evidence,
            price_book_version: price_book_version.into(),
            estimated_cost_usd,
        }
    }

    pub async fn verify(
        &self,
        request: VerifyProvenanceRequest,
    ) -> Result<VerifyProvenanceResponse, ProvenanceError> {
        validate_request(&request)?;

        // Fail closed on server-side cross-chain bridge dispatch requests before any
        // external verification, state mutation, or metering.
        if let Some(spec) = parse_optional_bridge_spec(&request.report)? {
            let _ = self
                .bridge_settlement
                .anchor_and_dispatch(crate::settlement::AnchorSettlementInput {
                    work_id: spec.work_id.clone(),
                    content_hash: String::new(),
                    evidence_hash: String::new(),
                    idempotency_key: request.idempotency_key.clone(),
                    bridge: Some(spec),
                })
                .await?;
            return Err(ProvenanceError::Settlement(
                SettlementError::BridgeDispatchUnsupported(
                    "server-side cross-chain bridge dispatch is not supported in non-custodial mode"
                        .into(),
                ),
            ));
        }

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

        let runtime_evidence_verified = if self.runtime_evidence.is_enabled() {
            let candidate_digest = request
                .runtime_evidence_digest
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    verified
                        .evidence
                        .envelope_hash
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                });

            if let Some(digest) = candidate_digest {
                let envelope = self.runtime_evidence.get_evidence(digest).await?;
                let object_verified = if let Some(kind) = request
                    .runtime_object_kind
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    let _ = self.runtime_evidence.get_object(kind, digest).await?;
                    true
                } else {
                    false
                };
                Some((envelope, object_verified))
            } else {
                None
            }
        } else {
            None
        };

        let anchor_receipt =
            if verified.evidence.result == "PASS" && self.solana_settlement.is_enabled() {
                self.solana_settlement
                    .anchor_evidence(SolanaAnchorRequest {
                        request_id,
                        tenant_id: request.tenant_id.clone(),
                        evidence_hash: evidence_hash.clone(),
                        content_hash: verified.evidence.content_hash.clone(),
                        envelope_hash: verified.evidence.envelope_hash.clone(),
                    })
                    .await?
            } else {
                None
            };

        let bridge_outcome = if verified.evidence.result == "PASS" {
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

            self.bridge_settlement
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

        let mut combined_signatures = Vec::new();
        if let Some(receipt) = &anchor_receipt {
            combined_signatures.push(receipt.tx_signature.clone());
        }
        for sig in &bridge_outcome.solana_tx_signatures {
            if !combined_signatures.contains(sig) {
                combined_signatures.push(sig.clone());
            }
        } else {
            None
        };

        let response = response_from_verified(
            request_id,
            evidence_hash.clone(),
            &verified,
            &combined_outcome,
            primary_signature.clone(),
            runtime_evidence_verified
                .as_ref()
                .map(|(envelope, _)| envelope),
        );
        let bytes_out = serde_json::to_vec(&response)
            .map_err(|e| ProvenanceError::InvalidRequest(e.to_string()))?
            .len() as i64;

        let mut meta = serde_json::json!({
            "phase": if combined_outcome.onchain_write { "B" } else { "A" },
            "onchain_write": combined_outcome.onchain_write,
            "solana_tx_count": combined_outcome.solana_tx_count,
            "solana_tx_signatures": combined_outcome.solana_tx_signatures,
            "bridge_protocol": combined_outcome.bridge_protocol,
            "bridge_tx_count": combined_outcome.bridge_tx_count,
            "bridge_receipt_id": combined_outcome.bridge_receipt_id,
        });
        if let Some(obj) = meta.as_object_mut() {
            if let Some(sig) = primary_signature {
                obj.insert("solana_tx_signature".into(), serde_json::json!(sig));
            }
            if let Some(receipt) = &anchor_receipt {
                obj.insert("solana_slot".into(), serde_json::json!(receipt.slot));
                obj.insert(
                    "solana_program_id".into(),
                    serde_json::json!(receipt.program_id),
                );
                obj.insert(
                    "solana_commitment".into(),
                    serde_json::json!(receipt.commitment),
                );
            }
            if let Some((envelope, object_verified)) = &runtime_evidence_verified {
                obj.insert(
                    "runtime_evidence_digest".into(),
                    serde_json::json!(envelope.record_hash),
                );
                obj.insert(
                    "runtime_evidence_kind".into(),
                    serde_json::json!(envelope.kind),
                );
                obj.insert(
                    "runtime_object_verified".into(),
                    serde_json::json!(object_verified),
                );
            }
        }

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
            metadata,
        };

        // A1/A7 enforcement point: no successful domain response is released
        // until the append-only usage event has committed successfully.
        self.ledger.append(event).await?;

        Ok(response)
    }
}

fn resolve_creator_wallet(request: &VerifyProvenanceRequest) -> Option<String> {
    request
        .creator_wallet
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            request
                .report
                .get("creator_wallet")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn resolve_metadata_uri(request: &VerifyProvenanceRequest, evidence_hash: &str) -> String {
    request
        .metadata_uri
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            request
                .report
                .get("metadata_uri")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| format!("arkhe://evidence/{evidence_hash}"))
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
    // This digest binds the typed request fields. Do not reuse it as a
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
    solana_tx_signature: Option<String>,
    runtime_evidence: Option<&RuntimeEvidenceEnvelope>,
) -> VerifyProvenanceResponse {
    VerifyProvenanceResponse {
        request_id,
        result: verified.evidence.result.clone(),
        verification_level: verified.evidence.mode.clone(),
        evidence_hash,
        content_hash: verified.evidence.content_hash.clone(),
        envelope_hash: verified.evidence.envelope_hash.clone(),
        onchain_write: settlement.onchain_write,
        solana_tx_signature,
        solana_tx_count: settlement.solana_tx_count,
        solana_tx_signatures: settlement.solana_tx_signatures.clone(),
        bridge_receipt_id: settlement.bridge_receipt_id.clone(),
        runtime_evidence_digest: runtime_evidence.map(|e| e.record_hash.clone()),
        runtime_evidence_kind: runtime_evidence.map(|e| e.kind.clone()),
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
    use crate::runtime_client::{MockRuntimeEvidencePort, RuntimeObjectRecord};
    use crate::settlement::{
        BridgeSettlementDispatcher, MockSolanaSettlementPort, SettlementProtocol,
        SolanaAnchorReceipt,
    };
    use mockall::predicate;

    const SAMPLE_CREATOR_WALLET: &str = "4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA";

    fn request() -> VerifyProvenanceRequest {
        VerifyProvenanceRequest {
            tenant_id: "tenant-test".into(),
            idempotency_key: "idem-1".into(),
            report: serde_json::json!({"content_hash": "a".repeat(64)}),
            mode: "release".into(),
            online: true,
            c2pa_a: Some("asset-a".into()),
            c2pa_b: Some("asset-b".into()),
            runtime_evidence_digest: None,
            runtime_object_kind: None,
            creator_wallet: Some(SAMPLE_CREATOR_WALLET.into()),
            metadata_uri: Some("https://arkhe.example/c2pa/work-1".into()),
        }
    }

    fn verified_pass() -> VerifiedPreflight {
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

    fn sample_prepared_tx() -> PreparedSolanaAnchorTx {
        PreparedSolanaAnchorTx {
            unsigned_tx_base64: "AQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==".into(),
            recent_blockhash: "11111111111111111111111111111111".into(),
            last_valid_block_height: 312_440_270,
            slot: 312_440_120,
            program_id: DEFAULT_SOLANA_PROGRAM_ID.into(),
            work_pda: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
            work_bump: 254,
            authority: SAMPLE_CREATOR_WALLET.into(),
            record_hash: "a".repeat(64),
            metadata_uri: "https://arkhe.example/c2pa/work-1".into(),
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
                    && event.metadata["onchain_write"] == serde_json::json!(false)
                    && event.metadata["solana_tx_count"] == serde_json::json!(0)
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
        assert!(!response.onchain_write);
        assert!(response.solana_tx_signature.is_none());
        assert!(response.unsigned_anchor_tx.is_none());
    }

    #[tokio::test]
    async fn unsigned_anchor_preparation_never_marks_onchain_write_or_fabricates_signature() {
        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger
            .expect_append()
            .withf(|event: &UsageEvent| {
                event.metadata["onchain_write"] == serde_json::json!(false)
                    && event.metadata["solana_tx_count"] == serde_json::json!(0)
                    && event.metadata["anchor_tx_prepared"] == serde_json::json!(true)
                    && event.metadata["solana_program_id"]
                        == serde_json::json!(DEFAULT_SOLANA_PROGRAM_ID)
                    && event.metadata.get("solana_tx_signature").is_none()
            })
            .times(1)
            .returning(|_| Ok(()));

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let mut settlement = MockSolanaSettlementPort::new();
        settlement.expect_is_enabled().times(1).returning(|| true);
        settlement
            .expect_prepare_anchor_transaction()
            .times(1)
            .returning(|_| Ok(Some(sample_prepared_tx())));

        let service = ProvenanceService::with_settlement(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(settlement),
        );
        let response = service.verify(request()).await.unwrap();
        assert_eq!(response.result, "PASS");
        assert!(!response.onchain_write);
        assert!(response.solana_tx_signature.is_none());
        let prepared = response
            .unsigned_anchor_tx
            .expect("expected prepared unsigned transaction");
        assert_eq!(prepared.program_id, DEFAULT_SOLANA_PROGRAM_ID);
        assert_eq!(prepared.authority, SAMPLE_CREATOR_WALLET);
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
    async fn bridge_settlement_request_fails_closed_without_writing_any_receipts() {
        let mut req = request();
        req.report = serde_json::json!({
            "content_hash": "a".repeat(64),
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
        ledger.expect_find_idempotency().times(0);
        ledger.expect_append().times(0);

        let mut preflight = MockPreflightPort::new();
        preflight.expect_verify().times(0);

        let mut anchor = MockSolanaSettlementPort::new();
        anchor.expect_is_enabled().times(1).returning(|| true);
        anchor.expect_anchor_evidence().times(1).returning(|_| {
            Ok(Some(SolanaAnchorReceipt {
                tx_signature: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
                slot: 312_440_125,
                program_id: crate::settlement::DEFAULT_SOLANA_PROGRAM_ID.into(),
                commitment: "finalized".into(),
            }))
        });

        let mut bridge = crate::settlement::MockSettlementAnchorPort::new();
        bridge.expect_anchor_and_dispatch().times(1).returning(|_| {
            Ok(AnchorSettlementOutcome {
                onchain_write: true,
                solana_tx_count: 1,
                solana_tx_signatures: vec!["3Bxs4h24hYamQz9G1V8S6rW1uN4T2w9c2y7P5x8K9mLq".into()],
                bridge_protocol: Some(SettlementProtocol::CircleCctp),
                bridge_tx_count: 1,
                bridge_receipt_id: Some("cctp-nonce-001".into()),
            })
        });

        let service = ProvenanceService::with_full_settlement(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(anchor),
            Arc::new(bridge),
            "phase-b-settlement-v1",
            None,
        );

        let err = service.verify(req).await.unwrap_err();
        assert!(matches!(
            err,
            ProvenanceError::Settlement(SettlementError::BridgeDispatchUnsupported(_))
        ));
        assert!(dispatcher
            .receipts_for_work("work-cctp-001")
            .await
            .is_empty());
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
            None,
            None,
        );
        assert_eq!(response.evidence_hash, expected);
    }

    #[tokio::test]
    async fn runtime_evidence_verified_before_unsigned_tx_preparation_and_linked_in_usage_event() {
        let digest = "c".repeat(64);
        let digest_for_ledger = digest.clone();
        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger
            .expect_append()
            .withf(move |event: &UsageEvent| {
                event.metadata["runtime_evidence_digest"] == serde_json::json!(digest_for_ledger)
                    && event.metadata["runtime_evidence_kind"]
                        == serde_json::json!("EvidenceEnvelope")
                    && event.metadata["runtime_object_verified"] == serde_json::json!(true)
                    && event.metadata["onchain_write"] == serde_json::json!(false)
                    && event.metadata["solana_tx_count"] == serde_json::json!(0)
                    && event.metadata["anchor_tx_prepared"] == serde_json::json!(true)
            })
            .times(1)
            .returning(|_| Ok(()));

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let mut settlement = MockSolanaSettlementPort::new();
        settlement.expect_is_enabled().times(1).returning(|| true);
        settlement
            .expect_prepare_anchor_transaction()
            .times(1)
            .returning(|_| Ok(Some(sample_prepared_tx())));

        let digest_for_env = digest.clone();
        let digest_for_obj = digest.clone();
        let mut runtime = MockRuntimeEvidencePort::new();
        runtime.expect_is_enabled().times(1).returning(|| true);
        runtime
            .expect_get_evidence()
            .with(predicate::eq(digest.clone()))
            .times(1)
            .returning(move |_| {
                Ok(RuntimeEvidenceEnvelope {
                    record_hash: digest_for_env.clone(),
                    kind: "EvidenceEnvelope".into(),
                    subject: None,
                    payload_digest: None,
                    policy_digest: None,
                    causal_parents: vec![],
                    raw: serde_json::json!({}),
                })
            });
        runtime
            .expect_get_object()
            .with(
                predicate::eq("receipt".to_string()),
                predicate::eq(digest.clone()),
            )
            .times(1)
            .returning(move |_, _| {
                Ok(RuntimeObjectRecord {
                    kind: "receipt".into(),
                    digest: digest_for_obj.clone(),
                    payload: serde_json::json!({"ok": true}),
                })
            });

        let mut req = request();
        req.runtime_evidence_digest = Some(digest.clone());
        req.runtime_object_kind = Some("receipt".into());

        let service = ProvenanceService::with_settlement_and_runtime(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(settlement),
            Arc::new(runtime),
        );
        let response = service.verify(req).await.unwrap();
        assert_eq!(
            response.runtime_evidence_digest.as_deref(),
            Some(digest.as_str())
        );
        assert_eq!(
            response.runtime_evidence_kind.as_deref(),
            Some("EvidenceEnvelope")
        );
        assert!(!response.onchain_write);
        assert!(response.solana_tx_signature.is_none());
        assert!(response.unsigned_anchor_tx.is_some());
    }

    #[tokio::test]
    async fn runtime_evidence_failure_is_fail_closed_before_settlement_and_metering() {
        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger.expect_append().times(0);

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let mut settlement = MockSolanaSettlementPort::new();
        settlement.expect_prepare_anchor_transaction().times(0);

        let mut runtime = MockRuntimeEvidencePort::new();
        runtime.expect_is_enabled().times(1).returning(|| true);
        runtime
            .expect_get_evidence()
            .times(1)
            .returning(|digest| Err(RuntimeEvidenceError::NotFound(digest.to_string())));

        let service = ProvenanceService::with_settlement_and_runtime(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(settlement),
            Arc::new(runtime),
        );
        let err = service.verify(request()).await.unwrap_err();
        assert!(matches!(err, ProvenanceError::RuntimeEvidence(_)));
    }
}
