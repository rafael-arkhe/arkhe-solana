use async_trait::async_trait;
use chrono::{DateTime, Utc};
use circle_gateway::{deterministic_settlement_nonce, validate_splits, RoyaltySplit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::RwLock;
use wormhole_ntt::{deterministic_ntt_nonce, NttMode};

/// Cross-chain or native settlement transport protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementProtocol {
    SolanaNative,
    CircleCctp,
    WormholeNtt,
}

/// Optional cross-chain bridge dispatch parameters embedded in a provenance report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeDispatchSpec {
    pub protocol: SettlementProtocol,
    pub work_id: String,
    pub amount_minor_units: u64,
    pub currency: String,
    pub source_chain_id: u32,
    pub destination_chain_id: u32,
    pub recipient: String,
    #[serde(default)]
    pub source_tx_hash: Option<String>,
    #[serde(default)]
    pub bridge_nonce: u64,
    #[serde(default)]
    pub splits: Vec<RoyaltySplit>,
    #[serde(default)]
    pub ntt_mode: Option<NttMode>,
}

/// Request passed to `SettlementAnchorPort` after a PASS preflight verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorSettlementInput {
    pub work_id: String,
    pub content_hash: String,
    pub evidence_hash: String,
    pub idempotency_key: String,
    pub bridge: Option<BridgeDispatchSpec>,
}

/// Recorded on-chain and cross-chain settlement outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorSettlementOutcome {
    pub onchain_write: bool,
    pub solana_tx_count: u64,
    pub solana_tx_signatures: Vec<String>,
    pub bridge_protocol: Option<SettlementProtocol>,
    pub bridge_tx_count: u64,
    pub bridge_receipt_id: Option<String>,
}

impl AnchorSettlementOutcome {
    pub fn none() -> Self {
        Self {
            onchain_write: false,
            solana_tx_count: 0,
            solana_tx_signatures: Vec::new(),
            bridge_protocol: None,
            bridge_tx_count: 0,
            bridge_receipt_id: None,
        }
    }
}

/// Receipt tracked for reconciling PostgreSQL royalty state with Solana and cross-chain bridges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossChainReceipt {
    pub receipt_id: String,
    pub work_id: String,
    pub protocol: SettlementProtocol,
    pub status: String,
    pub amount_minor_units: u64,
    pub currency: String,
    pub solana_tx_signature: String,
    pub source_tx_hash: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Error)]
pub enum SettlementError {
    #[error("invalid bridge dispatch parameters: {0}")]
    InvalidBridgeSpec(String),

    #[error("duplicate settlement receipt {0}")]
    DuplicateReceipt(String),

    #[error("on-chain anchor or bridge dispatch failed: {0}")]
    DispatchFailed(String),
}

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait SettlementAnchorPort: Send + Sync {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError>;
}

/// Read port used by `RoyaltyStore` to reconcile PostgreSQL state with Solana & bridge receipts.
#[async_trait]
pub trait RoyaltyReceiptSource: Send + Sync {
    async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt>;
}

/// No-op anchor port used when on-chain anchoring is disabled (e.g., Phase-A dry-run tests).
#[derive(Clone, Default)]
pub struct NoopSettlementAnchor;

#[async_trait]
impl SettlementAnchorPort for NoopSettlementAnchor {
    async fn anchor_and_dispatch(
        &self,
        _input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        Ok(AnchorSettlementOutcome::none())
    }
}

/// Shared receipt registry + deterministic on-chain & bridge dispatcher implementing both
/// `SettlementAnchorPort` and `RoyaltyReceiptSource`.
#[derive(Clone, Default)]
pub struct BridgeSettlementDispatcher {
    receipts: Arc<RwLock<HashMap<String, Vec<CrossChainReceipt>>>>,
    seen_nonces: Arc<RwLock<std::collections::HashSet<String>>>,
}

impl BridgeSettlementDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn record_external_receipt(&self, receipt: CrossChainReceipt) {
        let mut guard = self.receipts.write().await;
        guard
            .entry(receipt.work_id.clone())
            .or_default()
            .push(receipt);
    }

    fn deterministic_solana_sig(tag: &str, key: &str, evidence_hash: &str) -> String {
        let mut h = Sha256::new();
        h.update(b"ARKHE_SOLANA_SETTLEMENT_SIG_V1");
        h.update(tag.as_bytes());
        h.update(key.as_bytes());
        h.update(evidence_hash.as_bytes());
        format!("sol_{}", hex::encode(h.finalize()))
    }
}

#[async_trait]
impl SettlementAnchorPort for BridgeSettlementDispatcher {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        let mut signatures = Vec::new();
        let anchor_sig =
            Self::deterministic_solana_sig("anchor", &input.idempotency_key, &input.evidence_hash);
        signatures.push(anchor_sig.clone());

        let mut bridge_protocol = None;
        let mut bridge_tx_count = 0u64;
        let mut bridge_receipt_id = None;

        if let Some(spec) = input.bridge {
            if spec.amount_minor_units == 0 {
                return Err(SettlementError::InvalidBridgeSpec(
                    "amount_minor_units must be positive".into(),
                ));
            }
            if spec.recipient.trim().is_empty() {
                return Err(SettlementError::InvalidBridgeSpec(
                    "recipient must not be empty".into(),
                ));
            }

            let receipt_id = match spec.protocol {
                SettlementProtocol::CircleCctp => {
                    if !spec.splits.is_empty() {
                        validate_splits(&spec.splits)
                            .map_err(|e| SettlementError::InvalidBridgeSpec(e.to_string()))?;
                    }
                    deterministic_settlement_nonce(
                        spec.source_chain_id,
                        spec.destination_chain_id,
                        spec.bridge_nonce,
                        &input.evidence_hash,
                    )
                }
                SettlementProtocol::WormholeNtt => {
                    let emitter = spec
                        .source_tx_hash
                        .as_deref()
                        .unwrap_or(&input.content_hash);
                    deterministic_ntt_nonce(
                        u16::try_from(spec.source_chain_id).unwrap_or(u16::MAX),
                        emitter,
                        spec.bridge_nonce,
                        &input.evidence_hash,
                    )
                }
                SettlementProtocol::SolanaNative => {
                    Self::deterministic_solana_sig("native", &spec.work_id, &input.evidence_hash)
                }
            };

            {
                let mut seen = self.seen_nonces.write().await;
                if !seen.insert(receipt_id.clone()) {
                    return Err(SettlementError::DuplicateReceipt(receipt_id));
                }
            }

            let bridge_sig =
                Self::deterministic_solana_sig("bridge", &receipt_id, &input.evidence_hash);
            signatures.push(bridge_sig.clone());

            let receipt = CrossChainReceipt {
                receipt_id: receipt_id.clone(),
                work_id: spec.work_id.clone(),
                protocol: spec.protocol,
                status: "settled".to_owned(),
                amount_minor_units: spec.amount_minor_units,
                currency: spec.currency.clone(),
                solana_tx_signature: bridge_sig,
                source_tx_hash: spec.source_tx_hash.clone(),
                recorded_at: Utc::now(),
            };
            self.record_external_receipt(receipt).await;

            bridge_protocol = Some(spec.protocol);
            bridge_tx_count = 1;
            bridge_receipt_id = Some(receipt_id);
        }

        Ok(AnchorSettlementOutcome {
            onchain_write: true,
            solana_tx_count: signatures.len() as u64,
            solana_tx_signatures: signatures,
            bridge_protocol,
            bridge_tx_count,
            bridge_receipt_id,
        })
    }
}

#[async_trait]
impl RoyaltyReceiptSource for BridgeSettlementDispatcher {
    async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
        self.receipts
            .read()
            .await
            .get(work_id)
            .cloned()
            .unwrap_or_default()
    }
}
