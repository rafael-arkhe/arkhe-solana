use crate::error::CctpError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Circle CCTP domain identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum CctpDomain {
    Ethereum = 0,
    Avalanche = 1,
    Optimism = 2,
    Arbitrum = 3,
    Solana = 5,
    Base = 6,
    Polygon = 7,
}

impl CctpDomain {
    pub fn id(self) -> u32 {
        self as u32
    }
}

/// Royalty split share denominated in basis points (must sum to 10_000).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoyaltySplit {
    /// 32-byte recipient identifier (Solana Pubkey or left-padded EVM address) as hex.
    pub recipient: String,
    pub bps: u16,
}

/// Outbound EVM-to-Solana USDC burn request bound to an Arkhe work and provenance hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CctpBurnRequest {
    pub work_id: String,
    pub provenance_hash: String,
    pub source_domain: u32,
    pub destination_domain: u32,
    pub amount_minor_units: u64,
    pub mint_recipient: String,
    pub destination_caller: Option<String>,
    pub splits: Vec<RoyaltySplit>,
    pub client_nonce: String,
}

impl CctpBurnRequest {
    pub fn validate(&self) -> Result<(), CctpError> {
        if self.work_id.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "work_id must not be empty".into(),
            ));
        }
        if self.provenance_hash.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "provenance_hash must not be empty".into(),
            ));
        }
        if self.amount_minor_units == 0 {
            return Err(CctpError::InvalidRequest(
                "amount_minor_units must be positive".into(),
            ));
        }
        if self.mint_recipient.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "mint_recipient must not be empty".into(),
            ));
        }
        if self.client_nonce.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "client_nonce must not be empty".into(),
            ));
        }
        validate_splits(&self.splits)?;
        Ok(())
    }
}

/// Validates that splits are non-empty, <= 16 entries, non-zero, and sum to 10,000 bps.
pub fn validate_splits(splits: &[RoyaltySplit]) -> Result<(), CctpError> {
    if splits.is_empty() || splits.len() > 16 {
        return Err(CctpError::InvalidSplits(format!(
            "expected 1..=16 splits, got {}",
            splits.len()
        )));
    }
    let mut total: u32 = 0;
    for (idx, s) in splits.iter().enumerate() {
        if s.recipient.trim().is_empty() {
            return Err(CctpError::InvalidSplits(format!(
                "split[{idx}] has empty recipient"
            )));
        }
        if s.bps == 0 {
            return Err(CctpError::InvalidSplits(format!(
                "split[{idx}] has zero bps"
            )));
        }
        total += u32::from(s.bps);
    }
    if total != 10_000 {
        return Err(CctpError::InvalidSplits(format!(
            "split bps must sum to 10000, got {total}"
        )));
    }
    Ok(())
}

/// Observed EVM burn event emitted by `ArkheRoyaltyGateway.settleRoyaltyViaCCTP`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CctpBurnEvent {
    pub work_id: String,
    pub provenance_hash: String,
    pub source_domain: u32,
    pub destination_domain: u32,
    pub cctp_nonce: u64,
    pub source_tx_hash: String,
    pub amount_minor_units: u64,
    pub mint_recipient: String,
    pub message_bytes: Vec<u8>,
    pub message_hash: String,
}

/// Circle Iris API attestation response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircleAttestation {
    pub status: String,
    pub attestation: Option<String>,
}

/// Completed Solana-side settlement receipt produced by the CCTP relayer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CctpSettlementReceipt {
    pub deterministic_nonce: String,
    pub work_id: String,
    pub provenance_hash: String,
    pub source_domain: u32,
    pub destination_domain: u32,
    pub cctp_nonce: u64,
    pub source_tx_hash: String,
    pub message_hash: String,
    pub attestation_hex: String,
    pub solana_tx_signature: String,
    pub amount_minor_units: u64,
    pub settled_at: DateTime<Utc>,
}

/// Configuration for the Circle CCTP gateway client and relayer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CctpGatewayConfig {
    pub iris_api_base_url: String,
    pub evm_gateway_address: String,
    pub solana_rpc_url: String,
    pub solana_settlement_vault: String,
}

impl Default for CctpGatewayConfig {
    fn default() -> Self {
        Self {
            iris_api_base_url: "https://iris-api-sandbox.circle.com".to_owned(),
            evm_gateway_address: String::new(),
            solana_rpc_url: "https://api.devnet.solana.com".to_owned(),
            solana_settlement_vault: String::new(),
        }
    }
}

/// Computes a deterministic domain-separated idempotency nonce for a Circle CCTP message.
/// Duplicate attestations for the same `(source_domain, destination_domain, cctp_nonce, message_hash)`
/// always map to the exact same nonce so the relayer cannot double-settle royalties.
pub fn deterministic_settlement_nonce(
    source_domain: u32,
    destination_domain: u32,
    cctp_nonce: u64,
    message_hash: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ARKHE_CCTP_RELAYER_NONCE_V1");
    hasher.update(source_domain.to_be_bytes());
    hasher.update(destination_domain.to_be_bytes());
    hasher.update(cctp_nonce.to_be_bytes());
    hasher.update(message_hash.trim().to_ascii_lowercase().as_bytes());
    hex::encode(hasher.finalize())
}
