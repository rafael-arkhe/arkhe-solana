use crate::error::WormholeNttError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Wormhole chain identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u16)]
pub enum WormholeChainId {
    Solana = 1,
    Ethereum = 2,
    Polygon = 5,
    Avalanche = 6,
    Arbitrum = 23,
    Optimism = 24,
    Base = 30,
}

impl WormholeChainId {
    pub fn id(self) -> u16 {
        self as u16
    }
}

/// Wormhole NTT token accounting mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NttMode {
    Locking,
    Burning,
}

/// Outbound NTT royalty token bridge request bound to an Arkhe work and provenance hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NttTransferRequest {
    pub work_id: String,
    pub provenance_hash: String,
    pub source_chain: u16,
    pub destination_chain: u16,
    pub amount_minor_units: u64,
    pub recipient: String,
    pub mode: NttMode,
    pub should_queue: bool,
    pub client_nonce: String,
}

impl NttTransferRequest {
    pub fn validate(&self) -> Result<(), WormholeNttError> {
        if self.work_id.trim().is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "work_id must not be empty".into(),
            ));
        }
        if self.provenance_hash.trim().is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "provenance_hash must not be empty".into(),
            ));
        }
        if self.amount_minor_units == 0 {
            return Err(WormholeNttError::InvalidRequest(
                "amount_minor_units must be positive".into(),
            ));
        }
        if self.recipient.trim().is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "recipient must not be empty".into(),
            ));
        }
        if self.client_nonce.trim().is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "client_nonce must not be empty".into(),
            ));
        }
        Ok(())
    }
}

/// Provenance-bound payload carried inside a Wormhole NTT royalty VAA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NttRoyaltyPayload {
    pub work_id: String,
    pub provenance_hash: String,
    pub amount_minor_units: u64,
    pub recipient: String,
    pub mode: NttMode,
}

/// Verified Wormhole VAA envelope + decoded Arkhe royalty payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedVaa {
    pub version: u8,
    pub guardian_set_index: u32,
    pub signature_count: usize,
    pub timestamp: u32,
    pub nonce: u32,
    pub emitter_chain: u16,
    pub emitter_address: String,
    pub sequence: u64,
    pub consistency_level: u8,
    pub vaa_hash: String,
    pub to_chain: u16,
    pub source_ntt_manager_address: [u8; 32],
    pub recipient_ntt_manager_address: [u8; 32],
    pub message_id: [u8; 32],
    pub source_token: [u8; 32],
    pub ntt_manager_message_digest: [u8; 32],
    pub payload: NttRoyaltyPayload,
}

/// Completed Solana-side NTT royalty settlement receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NttSettlementReceipt {
    pub deterministic_nonce: String,
    pub vaa_hash: String,
    pub work_id: String,
    pub provenance_hash: String,
    pub emitter_chain: u16,
    pub emitter_address: String,
    pub sequence: u64,
    pub amount_minor_units: u64,
    pub recipient: String,
    pub mode: NttMode,
    pub solana_tx_signature: String,
    pub settled_at: DateTime<Utc>,
}

/// Configuration for the Wormhole NTT client and relayer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeNttConfig {
    pub wormholescan_api_base_url: String,
    pub evm_gateway_address: String,
    pub solana_rpc_url: String,
    pub solana_ntt_program_id: String,
    pub min_guardian_quorum: usize,
}

impl Default for WormholeNttConfig {
    fn default() -> Self {
        Self {
            wormholescan_api_base_url: "https://api.testnet.wormholescan.io".to_owned(),
            evm_gateway_address: String::new(),
            solana_rpc_url: "https://api.devnet.solana.com".to_owned(),
            solana_ntt_program_id: String::new(),
            min_guardian_quorum: 13,
        }
    }
}

/// Computes a deterministic domain-separated idempotency nonce for a Wormhole NTT VAA.
pub fn deterministic_ntt_nonce(
    emitter_chain: u16,
    emitter_address: &str,
    sequence: u64,
    vaa_hash: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ARKHE_WORMHOLE_NTT_RELAYER_NONCE_V1");
    hasher.update(emitter_chain.to_be_bytes());
    hasher.update(emitter_address.trim().to_ascii_lowercase().as_bytes());
    hasher.update(sequence.to_be_bytes());
    hasher.update(vaa_hash.trim().to_ascii_lowercase().as_bytes());
    hex::encode(hasher.finalize())
}
