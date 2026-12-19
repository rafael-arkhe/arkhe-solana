use crate::auth::{AuthSource, AuthenticatedTenant, SCOPE_RUNTIME_EVIDENCE_READ};
use crate::metering::{MeteringError, UsageEvent, UsageLedgerPort};
use crate::preflight::{PreflightError, PreflightPort, PreflightRequest, VerifiedPreflight};
use crate::runtime_client::{
    normalize_digest_hex, NoopRuntimeEvidenceClient, RuntimeEvidenceEnvelope, RuntimeEvidenceError,
    RuntimeEvidencePort,
};
use crate::settlement::{
    AnchorSettlementInput, AnchorSettlementOutcome, BridgeDispatchSpec, NoopSettlementAnchor,
    NoopSolanaSettlement, PreparedSolanaAnchorTx, SettlementAnchorPort, SettlementError,
    SolanaAnchorRequest, SolanaSettlementPort,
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
    #[serde(default)]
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
    /// `true` only when a live on-chain bridge settlement completed and returned a confirmed signature.
    pub onchain_write: bool,
    /// Solana transaction signature from a completed on-chain bridge settlement, or `None` during non-custodial preparation.
    pub solana_tx_signature: Option<String>,
    /// Prepared unsigned Solana `anchor_record` transaction payload for caller signing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsigned_anchor_tx: Option<PreparedSolanaAnchorTx>,
    /// Cross-chain bridge settlement outcome (queued outbox handle or reconciled receipt) when a `bridge_settlement` spec was dispatched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_settlement: Option<AnchorSettlementOutcome>,
    #[serde(default)]
    pub runtime_evidence_digest: Option<String>,
    #[serde(default)]
    pub runtime_evidence_kind: Option<String>,
}

#[derive(Debug, Error)]
pub enum ProvenanceError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),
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
    settlement: Arc<dyn SolanaSettlementPort>,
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
        Self::with_all(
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
        settlement: Arc<dyn SolanaSettlementPort>,
        runtime_evidence: Arc<dyn RuntimeEvidencePort>,
    ) -> Self {
        Self::with_all(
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
        settlement: Arc<dyn SolanaSettlementPort>,
        bridge_settlement: Arc<dyn SettlementAnchorPort>,
        runtime_evidence: Arc<dyn RuntimeEvidencePort>,
        price_book_version: impl Into<String>,
        estimated_cost_usd: Option<Decimal>,
    ) -> Self {
        Self::with_all(
            ledger,
            preflight,
            settlement,
            bridge_settlement,
            runtime_evidence,
            price_book_version,
            estimated_cost_usd,
        )
    }

    pub fn with_all(
        ledger: Arc<dyn UsageLedgerPort>,
        preflight: Arc<dyn PreflightPort>,
        settlement: Arc<dyn SolanaSettlementPort>,
        bridge_settlement: Arc<dyn SettlementAnchorPort>,
        runtime_evidence: Arc<dyn RuntimeEvidencePort>,
        price_book_version: impl Into<String>,
        estimated_cost_usd: Option<Decimal>,
    ) -> Self {
        Self {
            ledger,
            preflight,
            settlement,
            bridge_settlement,
            runtime_evidence,
            price_book_version: price_book_version.into(),
            estimated_cost_usd,
        }
    }

    pub async fn verify(
        &self,
        auth: &AuthenticatedTenant,
        request: VerifyProvenanceRequest,
    ) -> Result<VerifyProvenanceResponse, ProvenanceError> {
        let verified_tenant_id = auth.tenant_id.trim();
        if verified_tenant_id.is_empty() {
            return Err(ProvenanceError::Unauthorized(
                "missing authenticated tenant_id".into(),
            ));
        }
        let supplied = request.tenant_id.trim();
        if !supplied.is_empty() && supplied != verified_tenant_id {
            return Err(ProvenanceError::Unauthorized(
                "caller-supplied tenant_id does not match authenticated tenant".into(),
            ));
        }

        validate_request(&request)?;

        let bridge_spec = parse_optional_bridge_spec(&request.report)?;

        let request_digest = request_digest(&request)?;

        if self
            .ledger
            .find_idempotency(verified_tenant_id, &request.idempotency_key)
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
            let requested_digest = request
                .runtime_evidence_digest
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let verified_envelope_digest = verified
                .evidence
                .envelope_hash
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let candidate_digest = requested_digest.or(verified_envelope_digest);

            if let Some(digest) = candidate_digest {
                if auth.auth_source == AuthSource::BearerJwt
                    && !auth.has_scope(SCOPE_RUNTIME_EVIDENCE_READ)
                {
                    return Err(ProvenanceError::Unauthorized(format!(
                        "authorization denied: missing required scope {SCOPE_RUNTIME_EVIDENCE_READ}"
                    )));
                }

                let normalized_digest = normalize_digest_hex(digest)?;
                let derived_from_verified_artifact = verified.evidence.result == "PASS"
                    && verified_envelope_digest
                        .is_some_and(|value| value.eq_ignore_ascii_case(&normalized_digest));

                if !derived_from_verified_artifact {
                    let owns_evidence = self
                        .ledger
                        .tenant_owns_evidence(verified_tenant_id, &normalized_digest)
                        .await?;
                    if !owns_evidence {
                        return Err(ProvenanceError::Unauthorized(
                            "authorization denied: runtime evidence digest not owned by authenticated tenant".into(),
                        ));
                    }
                }

                let mut envelope = self
                    .runtime_evidence
                    .get_evidence(verified_tenant_id, &normalized_digest)
                    .await?;
                if !envelope
                    .record_hash
                    .trim()
                    .eq_ignore_ascii_case(&normalized_digest)
                {
                    return Err(ProvenanceError::RuntimeEvidence(
                        RuntimeEvidenceError::InvalidResponse(
                            "runtime evidence record_hash mismatch".into(),
                        ),
                    ));
                }
                envelope.record_hash = normalized_digest.clone();

                let object_verified = if let Some(kind) = request
                    .runtime_object_kind
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    let _ = self
                        .runtime_evidence
                        .get_object(verified_tenant_id, kind, &normalized_digest)
                        .await?;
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

        let creator_wallet = resolve_creator_wallet(&request);
        let prepared_anchor = if verified.evidence.result == "PASS" && self.settlement.is_enabled()
        {
            if let Some(creator_wallet) = creator_wallet {
                let metadata_uri = resolve_metadata_uri(&request, &evidence_hash);
                self.settlement
                    .prepare_anchor_transaction(SolanaAnchorRequest {
                        request_id,
                        tenant_id: verified_tenant_id.to_owned(),
                        evidence_hash: evidence_hash.clone(),
                        content_hash: verified.evidence.content_hash.clone(),
                        envelope_hash: verified.evidence.envelope_hash.clone(),
                        creator_wallet,
                        metadata_uri,
                    })
                    .await?
            } else {
                None
            }
        } else {
            None
        };

        let bridge_outcome = if verified.evidence.result == "PASS" {
            if let Some(spec) = bridge_spec {
                let outcome = self
                    .bridge_settlement
                    .anchor_and_dispatch(AnchorSettlementInput {
                        work_id: spec.work_id.clone(),
                        content_hash: verified.evidence.content_hash.clone(),
                        evidence_hash: evidence_hash.clone(),
                        idempotency_key: request.idempotency_key.clone(),
                        bridge: Some(spec),
                    })
                    .await?;
                Some(outcome)
            } else {
                None
            }
        } else {
            None
        };

        let response = response_from_verified(
            request_id,
            evidence_hash.clone(),
            &verified,
            prepared_anchor.clone(),
            bridge_outcome.clone(),
            runtime_evidence_verified
                .as_ref()
                .map(|(envelope, _)| envelope),
        );
        let bytes_out = serde_json::to_vec(&response)
            .map_err(|e| ProvenanceError::InvalidRequest(e.to_string()))?
            .len() as i64;

        let mut metadata = match &prepared_anchor {
            Some(prepared) => serde_json::json!({
                "phase": "B",
                "onchain_write": false,
                "solana_tx_count": 0,
                "anchor_tx_prepared": true,
                "solana_program_id": prepared.program_id,
                "work_pda": prepared.work_pda,
                "creator_wallet": prepared.authority,
                "recent_blockhash": prepared.recent_blockhash,
                "solana_slot": prepared.slot,
            }),
            None => serde_json::json!({
                "phase": "A",
                "onchain_write": false,
                "solana_tx_count": 0,
                "anchor_tx_prepared": false,
            }),
        };

        if let Some(outcome) = &bridge_outcome {
            if let Some(obj) = metadata.as_object_mut() {
                if outcome.onchain_write {
                    obj.insert("phase".into(), serde_json::json!("B"));
                }
                obj.insert(
                    "onchain_write".into(),
                    serde_json::json!(outcome.onchain_write),
                );
                obj.insert(
                    "solana_tx_count".into(),
                    serde_json::json!(outcome.solana_tx_count),
                );
                if let Some(protocol) = outcome.bridge_protocol {
                    obj.insert(
                        "bridge_protocol".into(),
                        serde_json::json!(protocol.as_db_str()),
                    );
                }
                if let Some(status) = &outcome.bridge_status {
                    obj.insert("bridge_status".into(), serde_json::json!(status));
                }
                obj.insert(
                    "bridge_tx_count".into(),
                    serde_json::json!(outcome.bridge_tx_count),
                );
                if let Some(receipt_id) = &outcome.bridge_receipt_id {
                    obj.insert("bridge_receipt_id".into(), serde_json::json!(receipt_id));
                }
                if !outcome.solana_tx_signatures.is_empty() {
                    obj.insert(
                        "solana_tx_signatures".into(),
                        serde_json::json!(outcome.solana_tx_signatures),
                    );
                }
            }
        }

        if let Some((envelope, object_verified)) = &runtime_evidence_verified {
            if let Some(obj) = metadata.as_object_mut() {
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
            tenant_id: verified_tenant_id.to_owned(),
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
    unsigned_anchor_tx: Option<PreparedSolanaAnchorTx>,
    bridge_settlement: Option<AnchorSettlementOutcome>,
    runtime_evidence: Option<&RuntimeEvidenceEnvelope>,
) -> VerifyProvenanceResponse {
    let onchain_write = bridge_settlement
        .as_ref()
        .map(|outcome| outcome.onchain_write)
        .unwrap_or(false);
    let solana_tx_signature = bridge_settlement
        .as_ref()
        .and_then(|outcome| outcome.solana_tx_signatures.first().cloned());

    VerifyProvenanceResponse {
        request_id,
        result: verified.evidence.result.clone(),
        verification_level: verified.evidence.mode.clone(),
        evidence_hash,
        content_hash: verified.evidence.content_hash.clone(),
        envelope_hash: verified.evidence.envelope_hash.clone(),
        onchain_write,
        solana_tx_signature,
        unsigned_anchor_tx,
        bridge_settlement,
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
        BridgeSettlementDispatcher, MockSettlementAnchorPort, MockSolanaSettlementPort,
        RoyaltyReceiptSource, SettlementProtocol, DEFAULT_SOLANA_PROGRAM_ID,
    };
    use mockall::predicate;

    const SAMPLE_CREATOR_WALLET: &str = "4fYNw3dojWmQ4dXtSGE9epjRGy9pFSx62YypT7avPYvA";

    fn auth_tenant() -> AuthenticatedTenant {
        AuthenticatedTenant::new("tenant-test", [crate::auth::SCOPE_RUNTIME_EVIDENCE_READ])
    }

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
        let response = service.verify(&auth_tenant(), request()).await.unwrap();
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
        let response = service.verify(&auth_tenant(), request()).await.unwrap();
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
        let error = service.verify(&auth_tenant(), request()).await.unwrap_err();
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
        let error = service.verify(&auth_tenant(), request()).await.unwrap_err();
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
        let error = service.verify(&auth_tenant(), req).await.unwrap_err();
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

        let dispatcher = Arc::new(BridgeSettlementDispatcher::new());
        let service = ProvenanceService::with_bridge_settlement(
            Arc::new(ledger),
            Arc::new(preflight),
            dispatcher.clone(),
            "phase-b-settlement-v1",
            None,
        );

        let err = service.verify(&auth_tenant(), req).await.unwrap_err();
        assert!(matches!(
            err,
            ProvenanceError::Settlement(SettlementError::BridgeDispatchUnsupported(_))
        ));
        assert!(dispatcher
            .receipts_for_work("work-cctp-001")
            .await
            .is_empty());
    }

    #[tokio::test]
    async fn verify_enqueues_bridge_job_only_after_preflight_pass_and_returns_queued_handle() {
        let mut req = request();
        req.report = serde_json::json!({
            "content_hash": "a".repeat(64),
            "bridge_settlement": {
                "protocol": "circle_cctp",
                "work_id": "work-cctp-queued-1",
                "amount_minor_units": 1_000_000,
                "currency": "USDC",
                "source_chain_id": 0,
                "destination_chain_id": 5,
                "recipient": "So11111111111111111111111111111111111111112",
                "source_tx_hash": "0xabc123",
                "message_hash": "0xdeadbeef",
                "bridge_nonce": 9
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
                event.metadata["bridge_status"] == serde_json::json!("queued")
                    && event.metadata["bridge_protocol"] == serde_json::json!("circle_cctp")
                    && event.metadata["bridge_receipt_id"]
                        == serde_json::json!("outbox:circle_cctp:idem-1")
            })
            .times(1)
            .returning(|_| Ok(()));

        let mut preflight = MockPreflightPort::new();
        preflight
            .expect_verify()
            .times(1)
            .returning(|_| Ok(verified_pass()));

        let mut bridge = crate::settlement::MockSettlementAnchorPort::new();
        bridge
            .expect_anchor_and_dispatch()
            .withf(|input: &AnchorSettlementInput| {
                input.work_id == "work-cctp-queued-1"
                    && input.idempotency_key == "idem-1"
                    && !input.content_hash.is_empty()
                    && !input.evidence_hash.is_empty()
            })
            .times(1)
            .returning(|_| {
                Ok(AnchorSettlementOutcome::queued(
                    crate::settlement::SettlementProtocol::CircleCctp,
                    "outbox:circle_cctp:idem-1",
                ))
            });

        let service = ProvenanceService::with_bridge_settlement(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(bridge),
            "phase-b-outbox-v1",
            None,
        );

        let resp = service.verify(&auth_tenant(), req).await.unwrap();
        assert_eq!(resp.result, "PASS");
        let queued = resp
            .bridge_settlement
            .expect("queued bridge settlement handle must be returned");
        assert_eq!(queued.bridge_status.as_deref(), Some("queued"));
        assert_eq!(
            queued.bridge_receipt_id.as_deref(),
            Some("outbox:circle_cctp:idem-1")
        );
    }

    #[tokio::test]
    async fn verify_never_enqueues_bridge_job_when_preflight_does_not_pass() {
        let mut req = request();
        req.report = serde_json::json!({
            "content_hash": "a".repeat(64),
            "bridge_settlement": {
                "protocol": "circle_cctp",
                "work_id": "work-cctp-unverified",
                "amount_minor_units": 1_000_000,
                "currency": "USDC",
                "source_chain_id": 0,
                "destination_chain_id": 5,
                "recipient": "So11111111111111111111111111111111111111112",
                "source_tx_hash": "0xabc123",
                "message_hash": "0xdeadbeef",
                "bridge_nonce": 9
            }
        });

        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger.expect_append().times(1).returning(|_| Ok(()));

        let mut preflight = MockPreflightPort::new();
        let mut failed_preflight = verified_pass();
        failed_preflight.evidence.result = "FAIL".into();
        preflight
            .expect_verify()
            .times(1)
            .returning(move |_| Ok(failed_preflight.clone()));

        let mut bridge = crate::settlement::MockSettlementAnchorPort::new();
        bridge.expect_anchor_and_dispatch().times(0);

        let service = ProvenanceService::with_bridge_settlement(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(bridge),
            "phase-b-outbox-v1",
            None,
        );

        let resp = service.verify(&auth_tenant(), req).await.unwrap();
        assert_eq!(resp.result, "FAIL");
        assert!(resp.bridge_settlement.is_none());
    }

    #[tokio::test]
    async fn bridge_settlement_dispatches_after_preflight_pass_and_returns_persisted_receipt() {
        for (protocol_str, expected_protocol, expected_receipt_id, expected_sig) in [
            (
                "circle_cctp",
                SettlementProtocol::CircleCctp,
                "cctp-receipt-001",
                "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d",
            ),
            (
                "wormhole_ntt",
                SettlementProtocol::WormholeNtt,
                "ntt-receipt-001",
                "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi",
            ),
        ] {
            let mut req = request();
            req.report = serde_json::json!({
                "content_hash": "a".repeat(64),
                "work_id": "work-bridge-live",
                "bridge_settlement": {
                    "protocol": protocol_str,
                    "work_id": "work-bridge-live",
                    "amount_minor_units": 2500000,
                    "currency": "USDC",
                    "source_chain_id": 0,
                    "destination_chain_id": 5,
                    "recipient": "So11111111111111111111111111111111111111112",
                    "bridge_nonce": 9,
                    "source_tx_hash": "0xabc123",
                    "message_hash": "0x1111111111111111111111111111111111111111111111111111111111111111",
                    "splits": [
                        { "recipient": "creator-1", "bps": 10000 }
                    ]
                }
            });

            let receipt_id_for_ledger = expected_receipt_id.to_owned();
            let mut ledger = MockUsageLedgerPort::new();
            ledger
                .expect_find_idempotency()
                .times(1)
                .returning(|_, _| Ok(None));
            ledger
                .expect_append()
                .withf(move |event: &UsageEvent| {
                    event.metadata["onchain_write"] == serde_json::json!(true)
                        && event.metadata["solana_tx_count"] == serde_json::json!(1)
                        && event.metadata["bridge_tx_count"] == serde_json::json!(1)
                        && event.metadata["bridge_receipt_id"]
                            == serde_json::json!(receipt_id_for_ledger)
                })
                .times(1)
                .returning(|_| Ok(()));

            let mut preflight = MockPreflightPort::new();
            preflight
                .expect_verify()
                .times(1)
                .returning(|_| Ok(verified_pass()));

            let expected_outcome = AnchorSettlementOutcome {
                onchain_write: true,
                solana_tx_count: 1,
                solana_tx_signatures: vec![expected_sig.to_owned()],
                bridge_protocol: Some(expected_protocol),
                bridge_tx_count: 1,
                bridge_receipt_id: Some(expected_receipt_id.to_owned()),
                bridge_status: None,
            };
            let outcome_clone = expected_outcome.clone();
            let mut dispatcher = MockSettlementAnchorPort::new();
            dispatcher
                .expect_anchor_and_dispatch()
                .withf(|input: &AnchorSettlementInput| {
                    input.work_id == "work-bridge-live"
                        && input.content_hash == "a".repeat(64)
                        && !input.evidence_hash.is_empty()
                        && input.bridge.is_some()
                })
                .times(1)
                .returning(move |_| Ok(outcome_clone.clone()));

            let service = ProvenanceService::with_bridge_settlement(
                Arc::new(ledger),
                Arc::new(preflight),
                Arc::new(dispatcher),
                "phase-b-settlement-v1",
                None,
            );

            let response = service.verify(&auth_tenant(), req).await.unwrap();
            assert_eq!(response.result, "PASS");
            assert!(response.onchain_write);
            assert_eq!(response.solana_tx_signature.as_deref(), Some(expected_sig));
            assert_eq!(response.bridge_settlement, Some(expected_outcome));
        }
    }

    #[test]
    fn evidence_hash_is_sha256_of_exact_raw_preflight_bytes() {
        let verified = verified_pass();
        let expected = sha256_hex(&verified.raw_response);
        let response = response_from_verified(
            Uuid::new_v4(),
            expected.clone(),
            &verified,
            None,
            None,
            None,
        );
        assert_eq!(response.evidence_hash, expected);
    }

    #[tokio::test]
    async fn runtime_evidence_verified_before_unsigned_tx_preparation_and_linked_in_usage_event() {
        let digest = "c".repeat(64);
        let digest_for_ownership = digest.clone();
        let digest_for_ledger = digest.clone();
        let mut ledger = MockUsageLedgerPort::new();
        ledger
            .expect_find_idempotency()
            .times(1)
            .returning(|_, _| Ok(None));
        ledger
            .expect_tenant_owns_evidence()
            .with(
                predicate::eq("tenant-test".to_string()),
                predicate::eq(digest_for_ownership),
            )
            .times(1)
            .returning(|_, _| Ok(true));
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
            .with(
                predicate::eq("tenant-test".to_string()),
                predicate::eq(digest.clone()),
            )
            .times(1)
            .returning(move |_, _| {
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
                predicate::eq("tenant-test".to_string()),
                predicate::eq("receipt".to_string()),
                predicate::eq(digest.clone()),
            )
            .times(1)
            .returning(move |_, _, _| {
                Ok(RuntimeObjectRecord {
                    kind: "WorkIntent".into(),
                    digest: digest_for_obj.clone(),
                    canonical_bytes: br#"{"ok":true}"#.to_vec(),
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
        let response = service.verify(&auth_tenant(), req).await.unwrap();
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
            .returning(|_, digest| Err(RuntimeEvidenceError::NotFound(digest.to_string())));

        let service = ProvenanceService::with_settlement_and_runtime(
            Arc::new(ledger),
            Arc::new(preflight),
            Arc::new(settlement),
            Arc::new(runtime),
        );
        let err = service.verify(&auth_tenant(), request()).await.unwrap_err();
        assert!(matches!(err, ProvenanceError::RuntimeEvidence(_)));
    }
}
