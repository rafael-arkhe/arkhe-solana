use async_trait::async_trait;
use base64::Engine as _;
use borsh::BorshDeserialize;
use chrono::{DateTime, Utc};
use circle_gateway::{
    validate_splits, CctpBurnEvent, CctpError, CctpRelayer, CctpSettlementReceipt,
    CircleIrisClient, RoyaltySplit, SettlementNonceStore,
    SolanaSettlementPort as CctpSolanaSettlementPort,
};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::Message;
use solana_pubkey::Pubkey;
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;
use wormhole_ntt::{
    GuardianSet, NttMode, NttSettlementReceipt, SolanaNttPort, StaticGuardianSetProvider,
    VaaReplayStore, VerifiedVaa, WormholeNttError, WormholeNttRelayer,
};

/// Deployed `arkhe_verify` Anchor program ID (matches `programs/arkhe-verify/src/lib.rs` and `Anchor.toml`).
pub const DEFAULT_SOLANA_PROGRAM_ID: &str = "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY";

/// Native Solana System Program ID.
pub const SYSTEM_PROGRAM_ID: Pubkey = Pubkey::new_from_array([0u8; 32]);

/// Native Solana Ed25519SigVerify precompile program ID.
const ED25519_PROGRAM_ID_STR: &str = "Ed25519SigVerify111111111111111111111111111";

/// Native Solana Instructions sysvar ID.
const INSTRUCTIONS_SYSVAR_ID_STR: &str = "Sysvar1nstructions1111111111111111111111111";

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// PDA seed prefix for deterministic `Work` provenance accounts (`[b"work", record_hash]`).
pub const WORK_SEED: &[u8] = b"work";

/// PDA seed prefix for single-use `RoyaltyReceipt` replay-protection accounts (`[b"receipt", settlement_id]`).
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Domain separator for canonical Ed25519 royalty settlement vouchers.
pub const ROYALTY_VOUCHER_DOMAIN: &[u8; 16] = b"ARKHE-ROYALTY-V1";

/// Exact byte length of a canonical royalty settlement voucher message (160 bytes).
pub const ROYALTY_VOUCHER_MESSAGE_LEN: usize = 160;

/// Maximum UTF-8 byte length for a `Work.metadata_uri` string.
pub const MAX_METADATA_URI_LEN: usize = 200;

/// Default slot validity window for royalty settlement vouchers (~60 seconds at 400ms/slot).
const DEFAULT_VOUCHER_EXPIRY_SLOTS: u64 = 150;

/// Maximum confirmation polling attempts for submitted Solana transactions.
const CONFIRM_MAX_ATTEMPTS: usize = 30;

/// Delay between `getSignatureStatuses` confirmation polls.
const CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SolanaAnchorRequest {
    pub request_id: Uuid,
    pub tenant_id: String,
    pub evidence_hash: String,
    pub content_hash: String,
    pub envelope_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SolanaAnchorReceipt {
    pub tx_signature: String,
    pub slot: u64,
    pub program_id: String,
    pub commitment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SolanaRoyaltySettlementRequest {
    pub record_hash: [u8; 32],
    pub amount_lamports: u64,
    pub recipient: Pubkey,
    pub settlement_id: [u8; 32],
    pub expiry_slot_window: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnChainRoyaltyAccount {
    pub account_address: String,
    pub work_key: String,
    pub state: String,
    pub currency: Option<String>,
    pub tx_signature: String,
    pub slot: u64,
}

/// Decoded on-chain `Work` Anchor account (`programs/arkhe-verify/src/lib.rs`).
#[derive(Debug, Clone, PartialEq, Eq, BorshDeserialize)]
pub struct OnChainWorkAccount {
    pub authority: [u8; 32],
    pub record_hash: [u8; 32],
    pub metadata_uri: String,
    pub anchored_at_slot: u64,
    pub bump: u8,
}

/// Decoded on-chain `RoyaltyReceipt` Anchor account (`programs/arkhe-verify/src/lib.rs`).
#[derive(Debug, Clone, PartialEq, Eq, BorshDeserialize)]
pub struct OnChainRoyaltyReceiptAccount {
    pub settlement_id: [u8; 32],
    pub record_hash: [u8; 32],
    pub payer: [u8; 32],
    pub recipient: [u8; 32],
    pub amount: u64,
    pub settled_at_slot: u64,
    pub bump: u8,
}

/// Cross-chain or native settlement transport protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementProtocol {
    SolanaNative,
    CircleCctp,
    WormholeNtt,
}

impl SettlementProtocol {
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::SolanaNative => "solana_native",
            Self::CircleCctp => "circle_cctp",
            Self::WormholeNtt => "wormhole_ntt",
        }
    }

    pub fn from_db_str(value: &str) -> Option<Self> {
        match value {
            "solana_native" => Some(Self::SolanaNative),
            "circle_cctp" => Some(Self::CircleCctp),
            "wormhole_ntt" => Some(Self::WormholeNtt),
            _ => None,
        }
    }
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
    /// Circle CCTP message hash (required for live Circle Iris attestation lookup).
    #[serde(default)]
    pub message_hash: Option<String>,
    /// Optional hex-encoded Circle CCTP message bytes.
    #[serde(default)]
    pub message_bytes_hex: Option<String>,
    /// Base64-encoded binary Wormhole VAA (required for live Wormhole NTT relay).
    #[serde(default)]
    pub raw_vaa_base64: Option<String>,
    /// Optional explicit provenance hash bound inside the CCTP event or Wormhole VAA.
    #[serde(default)]
    pub provenance_hash: Option<String>,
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
    #[error("solana rpc configuration error: {0}")]
    InvalidConfig(String),
    #[error("solana rpc transport error: {0}")]
    Transport(String),
    #[error("solana rpc error: {0}")]
    Rpc(String),
    #[error("invalid bridge dispatch parameters: {0}")]
    InvalidBridgeSpec(String),
    #[error("duplicate settlement receipt {0}")]
    DuplicateReceipt(String),
    #[error("on-chain anchor or bridge dispatch failed: {0}")]
    DispatchFailed(String),
}

/// Computes an 8-byte Anchor discriminator `sha256("<namespace>:<name>")[0..8]`.
pub fn anchor_discriminator(namespace: &str, name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(namespace.as_bytes());
    hasher.update(b":");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Converts a 64-character hex digest directly to `[u8; 32]`, or deterministically hashes a
/// non-empty identifier with BLAKE3 into a non-zero 32-byte `record_hash`.
pub fn derive_record_hash(input: &str) -> Result<[u8; 32], SettlementError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SettlementError::InvalidBridgeSpec(
            "record hash input must not be empty".into(),
        ));
    }
    let hex_candidate = trimmed.strip_prefix("0x").unwrap_or(trimmed);
    let out: [u8; 32] = if hex_candidate.len() == 64
        && hex_candidate.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let bytes = hex::decode(hex_candidate)
            .map_err(|e| SettlementError::InvalidBridgeSpec(format!("invalid hex digest: {e}")))?;
        bytes
            .try_into()
            .map_err(|_| SettlementError::InvalidBridgeSpec("expected 32-byte hex digest".into()))?
    } else {
        *blake3::hash(trimmed.as_bytes()).as_bytes()
    };

    if out == [0u8; 32] {
        return Err(SettlementError::InvalidBridgeSpec(
            "record_hash must not be all zeros".into(),
        ));
    }
    Ok(out)
}

/// Derives the deterministic `Work` PDA (`[b"work", record_hash]`).
pub fn derive_work_pda(program_id: &Pubkey, record_hash: &[u8; 32]) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[WORK_SEED, record_hash.as_ref()], program_id)
}

/// Derives the deterministic `RoyaltyReceipt` PDA (`[b"receipt", settlement_id]`).
pub fn derive_receipt_pda(program_id: &Pubkey, settlement_id: &[u8; 32]) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[RECEIPT_SEED, settlement_id.as_ref()], program_id)
}

/// Derives the singleton `MmrRootCheckpoint` PDA (`[b"mmr_root"]`).
pub fn derive_checkpoint_pda(program_id: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[MMR_ROOT_SEED], program_id)
}

/// Builds the canonical 160-byte message signed by `checkpoint.authority` for `settle_royalty`.
pub fn build_settlement_voucher_message(
    program_id: &Pubkey,
    record_hash: &[u8; 32],
    recipient: &Pubkey,
    amount: u64,
    settlement_id: &[u8; 32],
    expiry_slot: u64,
) -> [u8; ROYALTY_VOUCHER_MESSAGE_LEN] {
    let mut message = [0u8; ROYALTY_VOUCHER_MESSAGE_LEN];
    message[0..16].copy_from_slice(ROYALTY_VOUCHER_DOMAIN);
    message[16..48].copy_from_slice(program_id.as_ref());
    message[48..80].copy_from_slice(record_hash);
    message[80..112].copy_from_slice(recipient.as_ref());
    message[112..120].copy_from_slice(&amount.to_le_bytes());
    message[120..152].copy_from_slice(settlement_id);
    message[152..160].copy_from_slice(&expiry_slot.to_le_bytes());
    message
}

/// Builds the inline `Ed25519SigVerify` precompile instruction required immediately prior to
/// `arkhe_verify::settle_royalty` (zero cross-instruction offset indirection).
pub fn build_ed25519_voucher_instruction(
    authority_pubkey: &Pubkey,
    signature: &[u8; 64],
    message: &[u8],
) -> Result<Instruction, SettlementError> {
    let ed25519_program_id = Pubkey::from_str(ED25519_PROGRAM_ID_STR)
        .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;

    let public_key_offset: u16 = 16;
    let signature_offset: u16 = 48;
    let message_data_offset: u16 = 112;
    let message_data_size = u16::try_from(message.len())
        .map_err(|_| SettlementError::InvalidBridgeSpec("voucher message too large".into()))?;

    let mut data = Vec::with_capacity(112 + message.len());
    data.push(1u8); // num_signatures
    data.push(0u8); // padding
    data.extend_from_slice(&signature_offset.to_le_bytes());
    data.extend_from_slice(&u16::MAX.to_le_bytes());
    data.extend_from_slice(&public_key_offset.to_le_bytes());
    data.extend_from_slice(&u16::MAX.to_le_bytes());
    data.extend_from_slice(&message_data_offset.to_le_bytes());
    data.extend_from_slice(&message_data_size.to_le_bytes());
    data.extend_from_slice(&u16::MAX.to_le_bytes());
    data.extend_from_slice(authority_pubkey.as_ref());
    data.extend_from_slice(signature);
    data.extend_from_slice(message);

    Ok(Instruction {
        program_id: ed25519_program_id,
        accounts: Vec::new(),
        data,
    })
}

/// Builds an `arkhe_verify::anchor_record` Anchor instruction.
pub fn build_anchor_record_instruction(
    program_id: &Pubkey,
    authority: &Pubkey,
    record_hash: [u8; 32],
    metadata_uri: &str,
) -> Result<Instruction, SettlementError> {
    if record_hash == [0u8; 32] {
        return Err(SettlementError::InvalidBridgeSpec(
            "record_hash must not be zero".into(),
        ));
    }
    let trimmed = metadata_uri.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_METADATA_URI_LEN {
        return Err(SettlementError::InvalidBridgeSpec(format!(
            "metadata_uri must be 1..={MAX_METADATA_URI_LEN} UTF-8 bytes"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(SettlementError::InvalidBridgeSpec(
            "metadata_uri must not contain control characters".into(),
        ));
    }

    let (work_pda, _) = derive_work_pda(program_id, &record_hash);
    let discriminator = anchor_discriminator("global", "anchor_record");
    let uri_bytes = trimmed.as_bytes();
    let uri_len = u32::try_from(uri_bytes.len())
        .map_err(|_| SettlementError::InvalidBridgeSpec("metadata_uri length overflow".into()))?;

    let mut data = Vec::with_capacity(8 + 32 + 4 + uri_bytes.len());
    data.extend_from_slice(&discriminator);
    data.extend_from_slice(&record_hash);
    data.extend_from_slice(&uri_len.to_le_bytes());
    data.extend_from_slice(uri_bytes);

    Ok(Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new(work_pda, false),
            AccountMeta::new(*authority, true),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        ],
        data,
    })
}

/// Builds an `arkhe_verify::settle_royalty` Anchor instruction.
pub fn build_settle_royalty_instruction(
    program_id: &Pubkey,
    payer: &Pubkey,
    recipient: &Pubkey,
    record_hash: [u8; 32],
    amount: u64,
    settlement_id: [u8; 32],
    expiry_slot: u64,
) -> Result<Instruction, SettlementError> {
    if amount == 0 {
        return Err(SettlementError::InvalidBridgeSpec(
            "royalty amount must be positive".into(),
        ));
    }
    if record_hash == [0u8; 32] || settlement_id == [0u8; 32] {
        return Err(SettlementError::InvalidBridgeSpec(
            "record_hash and settlement_id must be non-zero".into(),
        ));
    }

    let instructions_sysvar_id = Pubkey::from_str(INSTRUCTIONS_SYSVAR_ID_STR)
        .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
    let (checkpoint_pda, _) = derive_checkpoint_pda(program_id);
    let (work_pda, _) = derive_work_pda(program_id, &record_hash);
    let (receipt_pda, _) = derive_receipt_pda(program_id, &settlement_id);

    let discriminator = anchor_discriminator("global", "settle_royalty");
    let mut data = Vec::with_capacity(8 + 32 + 8 + 32 + 8);
    data.extend_from_slice(&discriminator);
    data.extend_from_slice(&record_hash);
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&settlement_id);
    data.extend_from_slice(&expiry_slot.to_le_bytes());

    Ok(Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new_readonly(checkpoint_pda, false),
            AccountMeta::new_readonly(work_pda, false),
            AccountMeta::new(receipt_pda, false),
            AccountMeta::new(*payer, true),
            AccountMeta::new(*recipient, false),
            AccountMeta::new_readonly(instructions_sysvar_id, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        ],
        data,
    })
}

/// Strictly verifies an 8-byte Anchor account discriminator and Borsh-deserializes the account data.
pub fn decode_anchor_account<T: BorshDeserialize>(
    data: &[u8],
    account_name: &str,
) -> Result<T, SettlementError> {
    if data.len() < 8 {
        return Err(SettlementError::Rpc(format!(
            "account {account_name} data shorter than 8-byte Anchor discriminator"
        )));
    }
    let expected = anchor_discriminator("account", account_name);
    if data[..8] != expected {
        return Err(SettlementError::Rpc(format!(
            "account {account_name} discriminator mismatch"
        )));
    }
    let mut slice = &data[8..];
    T::deserialize(&mut slice).map_err(|e| {
        SettlementError::Rpc(format!(
            "failed to Borsh-deserialize Anchor account {account_name}: {e}"
        ))
    })
}

/// Parses an Ed25519 Solana keypair from a JSON byte array, base58 keypair, or file path.
/// Never echoes key material in error messages.
pub fn parse_signer_keypair(raw: &str) -> Result<SigningKey, SettlementError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SettlementError::InvalidConfig(
            "Solana signer keypair must not be empty".into(),
        ));
    }

    let content = if !trimmed.starts_with('[') && Path::new(trimmed).exists() {
        std::fs::read_to_string(trimmed).map_err(|_| {
            SettlementError::InvalidConfig("failed to read Solana signer keypair file".into())
        })?
    } else {
        trimmed.to_owned()
    };

    let content = content.trim();
    let bytes: Vec<u8> = if content.starts_with('[') {
        serde_json::from_str(content).map_err(|_| {
            SettlementError::InvalidConfig(
                "invalid JSON byte array for Solana signer keypair".into(),
            )
        })?
    } else {
        bs58::decode(content).into_vec().map_err(|_| {
            SettlementError::InvalidConfig("invalid base58 Solana signer keypair".into())
        })?
    };

    match bytes.len() {
        32 => {
            let secret: [u8; 32] = bytes.try_into().map_err(|_| {
                SettlementError::InvalidConfig("invalid 32-byte Ed25519 seed".into())
            })?;
            Ok(SigningKey::from_bytes(&secret))
        }
        64 => {
            let secret: [u8; 32] = bytes[..32].try_into().map_err(|_| {
                SettlementError::InvalidConfig("invalid 64-byte Ed25519 keypair".into())
            })?;
            let signing_key = SigningKey::from_bytes(&secret);
            if signing_key.verifying_key().as_bytes() != &bytes[32..64] {
                return Err(SettlementError::InvalidConfig(
                    "Solana keypair public key does not match secret seed".into(),
                ));
            }
            Ok(signing_key)
        }
        _ => Err(SettlementError::InvalidConfig(
            "Solana signer keypair must be 32 or 64 bytes".into(),
        )),
    }
}

/// Compiles, signs, and serializes a single-signer legacy Solana transaction.
/// Returns `(base58_tx_signature, serialized_tx_bytes)`.
pub fn sign_and_serialize_legacy_transaction(
    instructions: &[Instruction],
    payer: &SigningKey,
    recent_blockhash: Hash,
) -> Result<(String, Vec<u8>), SettlementError> {
    let payer_pubkey = Pubkey::new_from_array(payer.verifying_key().to_bytes());
    let mut message = Message::new(instructions, Some(&payer_pubkey));
    message.recent_blockhash = recent_blockhash;

    if message.header.num_required_signatures != 1 {
        return Err(SettlementError::InvalidConfig(format!(
            "expected exactly 1 transaction signer, got {}",
            message.header.num_required_signatures
        )));
    }

    let message_bytes = message.serialize();
    let signature = payer.sign(&message_bytes);
    let sig_bytes = signature.to_bytes();

    // Legacy wire format: compact-u16 signature count (1) + 64-byte signature + serialized message.
    let mut tx_bytes = Vec::with_capacity(1 + 64 + message_bytes.len());
    tx_bytes.push(1u8);
    tx_bytes.extend_from_slice(&sig_bytes);
    tx_bytes.extend_from_slice(&message_bytes);

    let sig_base58 = bs58::encode(&sig_bytes).into_string();
    Ok((sig_base58, tx_bytes))
}

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait SolanaSettlementPort: Send + Sync {
    fn is_enabled(&self) -> bool;

    async fn anchor_evidence(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError>;

    async fn get_royalty_settlement(
        &self,
        work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError>;
}

/// Default adapter used when `ARKHE_SOLANA_RPC_URL` is not configured.
#[derive(Debug, Clone, Default)]
pub struct NoopSolanaSettlement;

#[async_trait]
impl SolanaSettlementPort for NoopSolanaSettlement {
    fn is_enabled(&self) -> bool {
        false
    }

    async fn anchor_evidence(
        &self,
        _request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError> {
        Ok(None)
    }

    async fn get_royalty_settlement(
        &self,
        _work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        Ok(None)
    }
}

/// JSON-RPC Solana settlement client for submitting signed `arkhe_verify` transactions
/// (`anchor_record`, `settle_royalty`) and decoding deterministic Anchor PDAs via Borsh.
#[derive(Clone)]
pub struct RpcSolanaSettlement {
    rpc_url: String,
    program_id: Pubkey,
    client: Client,
    signer: Option<Arc<SigningKey>>,
    voucher_authority: Option<Arc<SigningKey>>,
}

impl std::fmt::Debug for RpcSolanaSettlement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RpcSolanaSettlement")
            .field("rpc_url", &self.rpc_url)
            .field("program_id", &self.program_id)
            .field("signer_configured", &self.signer.is_some())
            .field(
                "voucher_authority_configured",
                &self.voucher_authority.is_some(),
            )
            .finish()
    }
}

impl RpcSolanaSettlement {
    pub fn new(
        rpc_url: impl Into<String>,
        program_id: impl Into<String>,
    ) -> Result<Self, SettlementError> {
        Self::with_signers(rpc_url, program_id, None, None)
    }

    pub fn with_signers(
        rpc_url: impl Into<String>,
        program_id: impl Into<String>,
        signer: Option<Arc<SigningKey>>,
        voucher_authority: Option<Arc<SigningKey>>,
    ) -> Result<Self, SettlementError> {
        let rpc_url = rpc_url.into();
        let program_id_str = program_id.into();
        if rpc_url.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_RPC_URL must not be empty".into(),
            ));
        }
        if program_id_str.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_PROGRAM_ID must not be empty".into(),
            ));
        }
        let program_id = Pubkey::from_str(program_id_str.trim()).map_err(|e| {
            SettlementError::InvalidConfig(format!("invalid ARKHE_SOLANA_PROGRAM_ID: {e}"))
        })?;
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
        Ok(Self {
            rpc_url,
            program_id,
            client,
            signer,
            voucher_authority,
        })
    }

    pub fn program_id(&self) -> Pubkey {
        self.program_id
    }

    pub fn has_signer(&self) -> bool {
        self.signer.is_some()
    }

    async fn rpc_call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SettlementError> {
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });

        let response = self
            .client
            .post(&self.rpc_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| SettlementError::Transport(e.to_string()))?;

        let status = response.status();
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| SettlementError::Transport(e.to_string()))?;

        if !status.is_success() {
            return Err(SettlementError::Rpc(format!(
                "HTTP {status} from Solana RPC"
            )));
        }

        if let Some(err) = body.get("error") {
            return Err(SettlementError::Rpc(err.to_string()));
        }

        body.get("result").cloned().ok_or_else(|| {
            SettlementError::Rpc("missing result field in Solana RPC response".into())
        })
    }

    async fn fetch_latest_blockhash(&self) -> Result<(Hash, u64), SettlementError> {
        let result = self
            .rpc_call(
                "getLatestBlockhash",
                serde_json::json!([{"commitment": "finalized"}]),
            )
            .await?;

        let blockhash_str = result
            .pointer("/value/blockhash")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                SettlementError::Rpc("missing blockhash in getLatestBlockhash response".into())
            })?;
        let slot = result
            .pointer("/context/slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let hash = Hash::from_str(blockhash_str)
            .map_err(|e| SettlementError::Rpc(format!("invalid blockhash from Solana RPC: {e}")))?;
        Ok((hash, slot))
    }

    async fn fetch_current_slot(&self) -> Result<u64, SettlementError> {
        self.rpc_call("getSlot", serde_json::json!([{"commitment": "confirmed"}]))
            .await?
            .as_u64()
            .ok_or_else(|| SettlementError::Rpc("invalid slot returned by getSlot".into()))
    }

    async fn submit_and_confirm_transaction(
        &self,
        instructions: &[Instruction],
        payer: &SigningKey,
    ) -> Result<SolanaAnchorReceipt, SettlementError> {
        let (recent_blockhash, _) = self.fetch_latest_blockhash().await?;
        let (expected_sig, tx_bytes) =
            sign_and_serialize_legacy_transaction(instructions, payer, recent_blockhash)?;
        let tx_base64 = base64::engine::general_purpose::STANDARD.encode(&tx_bytes);

        let submitted_sig = self
            .rpc_call(
                "sendTransaction",
                serde_json::json!([
                    tx_base64,
                    {
                        "encoding": "base64",
                        "preflightCommitment": "confirmed",
                        "maxRetries": 3
                    }
                ]),
            )
            .await?
            .as_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                SettlementError::Rpc("sendTransaction did not return a signature string".into())
            })?;

        if submitted_sig != expected_sig {
            return Err(SettlementError::Rpc(format!(
                "Solana RPC returned mismatched signature: expected {expected_sig}, got {submitted_sig}"
            )));
        }

        for attempt in 0..CONFIRM_MAX_ATTEMPTS {
            let status_result = self
                .rpc_call(
                    "getSignatureStatuses",
                    serde_json::json!([[submitted_sig], {"searchTransactionHistory": true}]),
                )
                .await?;

            if let Some(status) = status_result
                .pointer("/value/0")
                .filter(|value| !value.is_null())
            {
                if let Some(err) = status.get("err").filter(|value| !value.is_null()) {
                    return Err(SettlementError::Rpc(format!(
                        "Solana transaction {submitted_sig} failed on-chain: {err}"
                    )));
                }
                let commitment = status
                    .get("confirmationStatus")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if commitment == "confirmed" || commitment == "finalized" {
                    let slot = status.get("slot").and_then(|v| v.as_u64()).unwrap_or(0);
                    return Ok(SolanaAnchorReceipt {
                        tx_signature: submitted_sig,
                        slot,
                        program_id: self.program_id.to_string(),
                        commitment: commitment.to_owned(),
                    });
                }
            }

            if attempt + 1 < CONFIRM_MAX_ATTEMPTS {
                tokio::time::sleep(CONFIRM_POLL_INTERVAL).await;
            }
        }

        Err(SettlementError::Rpc(format!(
            "timed out waiting for confirmation of Solana transaction {submitted_sig}"
        )))
    }

    async fn fetch_latest_signature_for_address(
        &self,
        address: &Pubkey,
    ) -> Result<Option<String>, SettlementError> {
        let result = self
            .rpc_call(
                "getSignaturesForAddress",
                serde_json::json!([
                    address.to_string(),
                    {"limit": 1, "commitment": "finalized"}
                ]),
            )
            .await?;

        Ok(result
            .as_array()
            .and_then(|entries| entries.first())
            .and_then(|entry| entry.get("signature"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned))
    }

    /// Submits a signed `settle_royalty` transaction with the mandatory preceding
    /// `Ed25519SigVerify` voucher instruction signed by `checkpoint.authority`.
    pub async fn settle_royalty(
        &self,
        request: SolanaRoyaltySettlementRequest,
    ) -> Result<SolanaAnchorReceipt, SettlementError> {
        let payer = self.signer.as_deref().ok_or_else(|| {
            SettlementError::InvalidConfig(
                "ARKHE_SOLANA_SIGNER_KEYPAIR is required for live settle_royalty".into(),
            )
        })?;
        let voucher_authority = self.voucher_authority.as_deref().unwrap_or(payer);
        let payer_pubkey = Pubkey::new_from_array(payer.verifying_key().to_bytes());
        let voucher_authority_pubkey =
            Pubkey::new_from_array(voucher_authority.verifying_key().to_bytes());

        let current_slot = self.fetch_current_slot().await?;
        let expiry_slot = current_slot.saturating_add(
            request
                .expiry_slot_window
                .unwrap_or(DEFAULT_VOUCHER_EXPIRY_SLOTS),
        );

        let voucher_message = build_settlement_voucher_message(
            &self.program_id,
            &request.record_hash,
            &request.recipient,
            request.amount_lamports,
            &request.settlement_id,
            expiry_slot,
        );
        let voucher_sig = voucher_authority.sign(&voucher_message).to_bytes();
        let ed25519_ix = build_ed25519_voucher_instruction(
            &voucher_authority_pubkey,
            &voucher_sig,
            &voucher_message,
        )?;
        let settle_ix = build_settle_royalty_instruction(
            &self.program_id,
            &payer_pubkey,
            &request.recipient,
            request.record_hash,
            request.amount_lamports,
            request.settlement_id,
            expiry_slot,
        )?;

        self.submit_and_confirm_transaction(&[ed25519_ix, settle_ix], payer)
            .await
    }

    /// Fetches and strictly Borsh-deserializes a `Work` PDA (`[b"work", record_hash]`).
    pub async fn get_work_account(
        &self,
        record_hash: &[u8; 32],
    ) -> Result<Option<(Pubkey, OnChainWorkAccount, u64)>, SettlementError> {
        let (work_pda, expected_bump) = derive_work_pda(&self.program_id, record_hash);
        let result = self
            .rpc_call(
                "getAccountInfo",
                serde_json::json!([
                    work_pda.to_string(),
                    {"encoding": "base64", "commitment": "finalized"}
                ]),
            )
            .await?;

        let rpc_slot = result
            .pointer("/context/slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let Some(value) = result.get("value").filter(|v| !v.is_null()) else {
            return Ok(None);
        };

        let owner = value
            .get("owner")
            .and_then(|v| v.as_str())
            .ok_or_else(|| SettlementError::Rpc("Work account missing owner field".into()))?;
        if owner != self.program_id.to_string() {
            return Err(SettlementError::Rpc(format!(
                "Work PDA {work_pda} owned by unexpected program {owner}"
            )));
        }

        let encoded = value
            .pointer("/data/0")
            .and_then(|v| v.as_str())
            .ok_or_else(|| SettlementError::Rpc("Work account missing base64 data".into()))?;
        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| SettlementError::Rpc(format!("invalid base64 Work account data: {e}")))?;

        let work: OnChainWorkAccount = decode_anchor_account(&raw_bytes, "Work")?;
        if work.record_hash != *record_hash {
            return Err(SettlementError::Rpc(
                "decoded Work.record_hash does not match requested record_hash".into(),
            ));
        }
        if work.bump != expected_bump {
            return Err(SettlementError::Rpc(format!(
                "decoded Work.bump {} does not match expected PDA bump {expected_bump}",
                work.bump
            )));
        }

        Ok(Some((work_pda, work, rpc_slot)))
    }

    /// Fetches and strictly Borsh-deserializes a `RoyaltyReceipt` PDA (`[b"receipt", settlement_id]`).
    pub async fn get_royalty_receipt(
        &self,
        settlement_id: &[u8; 32],
    ) -> Result<Option<(Pubkey, OnChainRoyaltyReceiptAccount, u64)>, SettlementError> {
        let (receipt_pda, expected_bump) = derive_receipt_pda(&self.program_id, settlement_id);
        let result = self
            .rpc_call(
                "getAccountInfo",
                serde_json::json!([
                    receipt_pda.to_string(),
                    {"encoding": "base64", "commitment": "finalized"}
                ]),
            )
            .await?;

        let rpc_slot = result
            .pointer("/context/slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let Some(value) = result.get("value").filter(|v| !v.is_null()) else {
            return Ok(None);
        };

        let owner = value.get("owner").and_then(|v| v.as_str()).ok_or_else(|| {
            SettlementError::Rpc("RoyaltyReceipt account missing owner field".into())
        })?;
        if owner != self.program_id.to_string() {
            return Err(SettlementError::Rpc(format!(
                "RoyaltyReceipt PDA {receipt_pda} owned by unexpected program {owner}"
            )));
        }

        let encoded = value
            .pointer("/data/0")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                SettlementError::Rpc("RoyaltyReceipt account missing base64 data".into())
            })?;
        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| {
                SettlementError::Rpc(format!("invalid base64 RoyaltyReceipt account data: {e}"))
            })?;

        let receipt: OnChainRoyaltyReceiptAccount =
            decode_anchor_account(&raw_bytes, "RoyaltyReceipt")?;
        if receipt.settlement_id != *settlement_id {
            return Err(SettlementError::Rpc(
                "decoded RoyaltyReceipt.settlement_id does not match requested settlement_id"
                    .into(),
            ));
        }
        if receipt.bump != expected_bump {
            return Err(SettlementError::Rpc(format!(
                "decoded RoyaltyReceipt.bump {} does not match expected PDA bump {expected_bump}",
                receipt.bump
            )));
        }

        Ok(Some((receipt_pda, receipt, rpc_slot)))
    }
}

#[async_trait]
impl SolanaSettlementPort for RpcSolanaSettlement {
    fn is_enabled(&self) -> bool {
        true
    }

    async fn anchor_evidence(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError> {
        let payer = self.signer.as_deref().ok_or_else(|| {
            SettlementError::InvalidConfig(
                "ARKHE_SOLANA_SIGNER_KEYPAIR is required for live Solana anchoring".into(),
            )
        })?;
        let payer_pubkey = Pubkey::new_from_array(payer.verifying_key().to_bytes());
        let record_hash = derive_record_hash(&request.content_hash)?;
        let metadata_uri = format!("arkhe://evidence/{}", request.evidence_hash.trim());
        let ix = build_anchor_record_instruction(
            &self.program_id,
            &payer_pubkey,
            record_hash,
            &metadata_uri,
        )?;

        let receipt = self.submit_and_confirm_transaction(&[ix], payer).await?;
        Ok(Some(receipt))
    }

    async fn get_royalty_settlement(
        &self,
        work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        if work_key.trim().is_empty() {
            return Ok(None);
        }
        let record_hash = derive_record_hash(work_key)?;
        let Some((work_pda, work, rpc_slot)) = self.get_work_account(&record_hash).await? else {
            return Ok(None);
        };

        let tx_signature = self
            .fetch_latest_signature_for_address(&work_pda)
            .await?
            .unwrap_or_default();

        Ok(Some(OnChainRoyaltyAccount {
            account_address: work_pda.to_string(),
            work_key: work_key.to_owned(),
            state: "anchored".to_owned(),
            currency: None,
            tx_signature,
            slot: if work.anchored_at_slot > 0 {
                work.anchored_at_slot
            } else {
                rpc_slot
            },
        }))
    }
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

/// No-op anchor port used when cross-chain bridge anchoring is disabled.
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

/// PostgreSQL-backed durable store for reconciled cross-chain receipts (`cross_chain_receipts`).
#[derive(Clone)]
pub struct PgCrossChainReceiptStore {
    pool: PgPool,
}

impl PgCrossChainReceiptStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn insert_receipt(&self, receipt: &CrossChainReceipt) -> Result<(), SettlementError> {
        let amount = i64::try_from(receipt.amount_minor_units).map_err(|_| {
            SettlementError::InvalidBridgeSpec("amount_minor_units exceeds i64::MAX".into())
        })?;
        let inserted = sqlx::query(
            r#"
            INSERT INTO cross_chain_receipts (
                receipt_id, work_id, protocol, status, amount_minor_units,
                currency, solana_tx_signature, source_tx_hash, recorded_at
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (receipt_id) DO NOTHING
            RETURNING receipt_id
            "#,
        )
        .bind(&receipt.receipt_id)
        .bind(&receipt.work_id)
        .bind(receipt.protocol.as_db_str())
        .bind(&receipt.status)
        .bind(amount)
        .bind(&receipt.currency)
        .bind(&receipt.solana_tx_signature)
        .bind(&receipt.source_tx_hash)
        .bind(receipt.recorded_at)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            SettlementError::DispatchFailed(format!("postgres receipt insert failed: {e}"))
        })?;

        if inserted.is_none() {
            return Err(SettlementError::DuplicateReceipt(
                receipt.receipt_id.clone(),
            ));
        }
        Ok(())
    }

    pub async fn list_for_work(
        &self,
        work_id: &str,
    ) -> Result<Vec<CrossChainReceipt>, SettlementError> {
        let rows = sqlx::query(
            r#"
            SELECT receipt_id, work_id, protocol, status, amount_minor_units,
                   currency, solana_tx_signature, source_tx_hash, recorded_at
            FROM cross_chain_receipts
            WHERE work_id = $1
            ORDER BY recorded_at ASC
            "#,
        )
        .bind(work_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| {
            SettlementError::DispatchFailed(format!("postgres receipt query failed: {e}"))
        })?;

        let mut receipts = Vec::with_capacity(rows.len());
        for row in rows {
            let protocol_str: String = row.get("protocol");
            let Some(protocol) = SettlementProtocol::from_db_str(&protocol_str) else {
                continue;
            };
            let amount_i64: i64 = row.get("amount_minor_units");
            let amount_minor_units = u64::try_from(amount_i64).unwrap_or(0);
            receipts.push(CrossChainReceipt {
                receipt_id: row.get("receipt_id"),
                work_id: row.get("work_id"),
                protocol,
                status: row.get("status"),
                amount_minor_units,
                currency: row.get("currency"),
                solana_tx_signature: row.get("solana_tx_signature"),
                source_tx_hash: row.get("source_tx_hash"),
                recorded_at: row.get("recorded_at"),
            });
        }
        Ok(receipts)
    }
}

#[async_trait]
impl RoyaltyReceiptSource for PgCrossChainReceiptStore {
    async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
        match self.list_for_work(work_id).await {
            Ok(receipts) => receipts,
            Err(err) => {
                tracing::error!(work_id, error = %err, "Failed to query cross_chain_receipts");
                Vec::new()
            }
        }
    }
}

/// PostgreSQL-backed durable CCTP settlement nonce store (`cctp_settlement_nonces`).
#[derive(Clone)]
pub struct PgSettlementNonceStore {
    pool: PgPool,
}

impl PgSettlementNonceStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SettlementNonceStore for PgSettlementNonceStore {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt> {
        let row = sqlx::query(
            r#"
            SELECT deterministic_nonce, work_id, provenance_hash, source_domain,
                   destination_domain, cctp_nonce, source_tx_hash, message_hash,
                   attestation_hex, solana_tx_signature, amount_minor_units, settled_at
            FROM cctp_settlement_nonces
            WHERE deterministic_nonce = $1 AND status = 'settled'
            "#,
        )
        .bind(nonce)
        .fetch_optional(&self.pool)
        .await
        .ok()??;

        Some(CctpSettlementReceipt {
            deterministic_nonce: row.get("deterministic_nonce"),
            work_id: row.try_get::<Option<String>, _>("work_id").ok()??,
            provenance_hash: row.try_get::<Option<String>, _>("provenance_hash").ok()??,
            source_domain: u32::try_from(row.try_get::<Option<i32>, _>("source_domain").ok()??)
                .ok()?,
            destination_domain: u32::try_from(
                row.try_get::<Option<i32>, _>("destination_domain").ok()??,
            )
            .ok()?,
            cctp_nonce: u64::try_from(row.try_get::<Option<i64>, _>("cctp_nonce").ok()??).ok()?,
            source_tx_hash: row.try_get::<Option<String>, _>("source_tx_hash").ok()??,
            message_hash: row.try_get::<Option<String>, _>("message_hash").ok()??,
            attestation_hex: row.try_get::<Option<String>, _>("attestation_hex").ok()??,
            solana_tx_signature: row
                .try_get::<Option<String>, _>("solana_tx_signature")
                .ok()??,
            amount_minor_units: u64::try_from(
                row.try_get::<Option<i64>, _>("amount_minor_units").ok()??,
            )
            .ok()?,
            settled_at: row
                .try_get::<Option<DateTime<Utc>>, _>("settled_at")
                .ok()??,
        })
    }

    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CctpError::Transport(format!("postgres begin failed: {e}")))?;

        let reserved = sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (deterministic_nonce, status, lease_expires_at)
            VALUES ($1, 'in_flight', NOW() + INTERVAL '5 minutes')
            ON CONFLICT (deterministic_nonce) DO UPDATE
                SET status = 'in_flight',
                    lease_expires_at = NOW() + INTERVAL '5 minutes'
                WHERE cctp_settlement_nonces.status = 'in_flight'
                  AND cctp_settlement_nonces.lease_expires_at < NOW()
            RETURNING deterministic_nonce
            "#,
        )
        .bind(nonce)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| CctpError::Transport(format!("postgres reserve nonce failed: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| CctpError::Transport(format!("postgres commit failed: {e}")))?;

        if reserved.is_none() {
            return Err(CctpError::DuplicateNonce {
                nonce: nonce.to_owned(),
            });
        }
        Ok(())
    }

    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError> {
        let amount = i64::try_from(receipt.amount_minor_units)
            .map_err(|_| CctpError::InvalidRequest("amount_minor_units exceeds i64::MAX".into()))?;
        let cctp_nonce = i64::try_from(receipt.cctp_nonce)
            .map_err(|_| CctpError::InvalidRequest("cctp_nonce exceeds i64::MAX".into()))?;

        let source_domain = i32::try_from(receipt.source_domain)
            .map_err(|_| CctpError::InvalidRequest("source_domain exceeds i32::MAX".into()))?;
        let destination_domain = i32::try_from(receipt.destination_domain)
            .map_err(|_| CctpError::InvalidRequest("destination_domain exceeds i32::MAX".into()))?;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CctpError::Transport(format!("postgres begin failed: {e}")))?;

        sqlx::query(
            r#"
            UPDATE cctp_settlement_nonces
            SET status = 'settled',
                work_id = $2,
                provenance_hash = $3,
                source_domain = $4,
                destination_domain = $5,
                cctp_nonce = $6,
                source_tx_hash = $7,
                message_hash = $8,
                attestation_hex = $9,
                solana_tx_signature = $10,
                amount_minor_units = $11,
                settled_at = $12
            WHERE deterministic_nonce = $1
            "#,
        )
        .bind(&receipt.deterministic_nonce)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(source_domain)
        .bind(destination_domain)
        .bind(cctp_nonce)
        .bind(&receipt.source_tx_hash)
        .bind(&receipt.message_hash)
        .bind(&receipt.attestation_hex)
        .bind(&receipt.solana_tx_signature)
        .bind(amount)
        .bind(receipt.settled_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| CctpError::Transport(format!("postgres record nonce failed: {e}")))?;

        sqlx::query(
            r#"
            INSERT INTO cross_chain_receipts (
                receipt_id, work_id, protocol, status, amount_minor_units,
                currency, solana_tx_signature, source_tx_hash, recorded_at
            ) VALUES ($1, $2, 'circle_cctp', 'settled', $3, 'USDC', $4, $5, $6)
            ON CONFLICT (receipt_id) DO NOTHING
            "#,
        )
        .bind(&receipt.deterministic_nonce)
        .bind(&receipt.work_id)
        .bind(amount)
        .bind(&receipt.solana_tx_signature)
        .bind(&receipt.source_tx_hash)
        .bind(receipt.settled_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| CctpError::Transport(format!("postgres insert cctp receipt failed: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| CctpError::Transport(format!("postgres commit failed: {e}")))?;

        Ok(())
    }

    async fn release(&self, nonce: &str) {
        let _ = sqlx::query(
            "DELETE FROM cctp_settlement_nonces WHERE deterministic_nonce = $1 AND status = 'in_flight'",
        )
        .bind(nonce)
        .execute(&self.pool)
        .await;
    }
}

/// PostgreSQL-backed durable Wormhole VAA replay guard store (`wormhole_ntt_vaas`).
#[derive(Clone)]
pub struct PgVaaReplayStore {
    pool: PgPool,
}

impl PgVaaReplayStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn ntt_mode_to_db(mode: NttMode) -> &'static str {
    match mode {
        NttMode::Locking => "locking",
        NttMode::Burning => "burning",
    }
}

fn ntt_mode_from_db(raw: &str) -> Option<NttMode> {
    match raw {
        "locking" => Some(NttMode::Locking),
        "burning" => Some(NttMode::Burning),
        _ => None,
    }
}

#[async_trait]
impl VaaReplayStore for PgVaaReplayStore {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        let row = sqlx::query(
            r#"
            SELECT deterministic_nonce, vaa_hash, work_id, provenance_hash,
                   emitter_chain, emitter_address, sequence, amount_minor_units,
                   recipient, ntt_mode, solana_tx_signature, settled_at
            FROM wormhole_ntt_vaas
            WHERE vaa_hash = $1 AND status = 'settled'
            "#,
        )
        .bind(vaa_hash)
        .fetch_optional(&self.pool)
        .await
        .ok()??;

        let mode_str = row.try_get::<Option<String>, _>("ntt_mode").ok()??;
        Some(NttSettlementReceipt {
            deterministic_nonce: row
                .try_get::<Option<String>, _>("deterministic_nonce")
                .ok()??,
            vaa_hash: row.get("vaa_hash"),
            work_id: row.try_get::<Option<String>, _>("work_id").ok()??,
            provenance_hash: row.try_get::<Option<String>, _>("provenance_hash").ok()??,
            emitter_chain: u16::try_from(row.try_get::<Option<i32>, _>("emitter_chain").ok()??)
                .ok()?,
            emitter_address: row.try_get::<Option<String>, _>("emitter_address").ok()??,
            sequence: u64::try_from(row.try_get::<Option<i64>, _>("sequence").ok()??).ok()?,
            amount_minor_units: u64::try_from(
                row.try_get::<Option<i64>, _>("amount_minor_units").ok()??,
            )
            .ok()?,
            recipient: row.try_get::<Option<String>, _>("recipient").ok()??,
            mode: ntt_mode_from_db(&mode_str)?,
            solana_tx_signature: row
                .try_get::<Option<String>, _>("solana_tx_signature")
                .ok()??,
            settled_at: row
                .try_get::<Option<DateTime<Utc>>, _>("settled_at")
                .ok()??,
        })
    }

    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| WormholeNttError::Transport(format!("postgres begin failed: {e}")))?;

        let reserved = sqlx::query(
            r#"
            INSERT INTO wormhole_ntt_vaas (vaa_hash, status, lease_expires_at)
            VALUES ($1, 'in_flight', NOW() + INTERVAL '5 minutes')
            ON CONFLICT (vaa_hash) DO UPDATE
                SET status = 'in_flight',
                    lease_expires_at = NOW() + INTERVAL '5 minutes'
                WHERE wormhole_ntt_vaas.status = 'in_flight'
                  AND wormhole_ntt_vaas.lease_expires_at < NOW()
            RETURNING vaa_hash
            "#,
        )
        .bind(vaa_hash)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| WormholeNttError::Transport(format!("postgres reserve vaa failed: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| WormholeNttError::Transport(format!("postgres commit failed: {e}")))?;

        if reserved.is_none() {
            return Err(WormholeNttError::VaaAlreadyConsumed {
                vaa_hash: vaa_hash.to_owned(),
            });
        }
        Ok(())
    }

    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError> {
        let amount = i64::try_from(receipt.amount_minor_units).map_err(|_| {
            WormholeNttError::InvalidRequest("amount_minor_units exceeds i64::MAX".into())
        })?;
        let sequence = i64::try_from(receipt.sequence)
            .map_err(|_| WormholeNttError::InvalidRequest("sequence exceeds i64::MAX".into()))?;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| WormholeNttError::Transport(format!("postgres begin failed: {e}")))?;

        sqlx::query(
            r#"
            UPDATE wormhole_ntt_vaas
            SET status = 'settled',
                deterministic_nonce = $2,
                work_id = $3,
                provenance_hash = $4,
                emitter_chain = $5,
                emitter_address = $6,
                sequence = $7,
                amount_minor_units = $8,
                recipient = $9,
                ntt_mode = $10,
                solana_tx_signature = $11,
                settled_at = $12
            WHERE vaa_hash = $1
            "#,
        )
        .bind(&receipt.vaa_hash)
        .bind(&receipt.deterministic_nonce)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(i32::from(receipt.emitter_chain))
        .bind(&receipt.emitter_address)
        .bind(sequence)
        .bind(amount)
        .bind(&receipt.recipient)
        .bind(ntt_mode_to_db(receipt.mode))
        .bind(&receipt.solana_tx_signature)
        .bind(receipt.settled_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| WormholeNttError::Transport(format!("postgres record vaa failed: {e}")))?;

        sqlx::query(
            r#"
            INSERT INTO cross_chain_receipts (
                receipt_id, work_id, protocol, status, amount_minor_units,
                currency, solana_tx_signature, source_tx_hash, recorded_at
            ) VALUES ($1, $2, 'wormhole_ntt', 'settled', $3, 'ARKHE', $4, $5, $6)
            ON CONFLICT (receipt_id) DO NOTHING
            "#,
        )
        .bind(&receipt.deterministic_nonce)
        .bind(&receipt.work_id)
        .bind(amount)
        .bind(&receipt.solana_tx_signature)
        .bind(&receipt.vaa_hash)
        .bind(receipt.settled_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            WormholeNttError::Transport(format!("postgres insert ntt receipt failed: {e}"))
        })?;

        tx.commit()
            .await
            .map_err(|e| WormholeNttError::Transport(format!("postgres commit failed: {e}")))?;

        Ok(())
    }

    async fn release(&self, vaa_hash: &str) {
        let _ = sqlx::query(
            "DELETE FROM wormhole_ntt_vaas WHERE vaa_hash = $1 AND status = 'in_flight'",
        )
        .bind(vaa_hash)
        .execute(&self.pool)
        .await;
    }
}

/// Adapter wiring `circle_gateway::SolanaSettlementPort` to real `RpcSolanaSettlement::settle_royalty`.
#[derive(Clone)]
pub struct RpcCctpSolanaPort {
    rpc: Arc<RpcSolanaSettlement>,
}

impl RpcCctpSolanaPort {
    pub fn new(rpc: Arc<RpcSolanaSettlement>) -> Self {
        Self { rpc }
    }
}

#[async_trait]
impl CctpSolanaSettlementPort for RpcCctpSolanaPort {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        _attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        let record_hash = derive_record_hash(&event.provenance_hash)
            .map_err(|e| CctpError::InvalidRequest(e.to_string()))?;
        let settlement_id = derive_record_hash(deterministic_nonce)
            .map_err(|e| CctpError::InvalidRequest(e.to_string()))?;
        let recipient = Pubkey::from_str(event.mint_recipient.trim()).map_err(|e| {
            CctpError::InvalidRequest(format!("invalid Solana mint_recipient: {e}"))
        })?;

        let receipt = self
            .rpc
            .settle_royalty(SolanaRoyaltySettlementRequest {
                record_hash,
                amount_lamports: event.amount_minor_units,
                recipient,
                settlement_id,
                expiry_slot_window: None,
            })
            .await
            .map_err(|e| CctpError::SolanaDispatch(e.to_string()))?;

        Ok(receipt.tx_signature)
    }
}

/// Adapter wiring `wormhole_ntt::SolanaNttPort` to real `RpcSolanaSettlement::settle_royalty`.
#[derive(Clone)]
pub struct RpcWormholeSolanaPort {
    rpc: Arc<RpcSolanaSettlement>,
}

impl RpcWormholeSolanaPort {
    pub fn new(rpc: Arc<RpcSolanaSettlement>) -> Self {
        Self { rpc }
    }
}

#[async_trait]
impl SolanaNttPort for RpcWormholeSolanaPort {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        let record_hash = derive_record_hash(&vaa.payload.provenance_hash)
            .map_err(|e| WormholeNttError::InvalidRequest(e.to_string()))?;
        let settlement_id = derive_record_hash(deterministic_nonce)
            .map_err(|e| WormholeNttError::InvalidRequest(e.to_string()))?;
        let recipient = Pubkey::from_str(vaa.payload.recipient.trim()).map_err(|e| {
            WormholeNttError::InvalidRequest(format!("invalid Solana recipient: {e}"))
        })?;

        let receipt = self
            .rpc
            .settle_royalty(SolanaRoyaltySettlementRequest {
                record_hash,
                amount_lamports: vaa.payload.amount_minor_units,
                recipient,
                settlement_id,
                expiry_slot_window: None,
            })
            .await
            .map_err(|e| WormholeNttError::SolanaDispatch(e.to_string()))?;

        Ok(receipt.tx_signature)
    }
}

/// Configuration for live bridge relayers. Unconfigured protocols fail closed.
#[derive(Debug, Clone, Default)]
pub struct BridgeRelayerConfig {
    pub circle_iris_base_url: Option<String>,
    pub wormhole_trusted_emitters: HashMap<u16, String>,
    pub wormhole_guardian_sets: Vec<GuardianSet>,
    pub wormhole_min_guardian_quorum: Option<usize>,
}

/// Durable PostgreSQL + Solana RPC dispatcher wiring live `CctpRelayer` and `WormholeNttRelayer`.
/// Fails closed if an unconfigured bridge protocol is requested.
#[derive(Clone)]
pub struct DurableBridgeSettlementDispatcher {
    solana_rpc: Option<Arc<RpcSolanaSettlement>>,
    cctp_relayer: Option<CctpRelayer>,
    ntt_relayer: Option<WormholeNttRelayer>,
    receipt_store: PgCrossChainReceiptStore,
}

impl DurableBridgeSettlementDispatcher {
    pub fn from_config(
        pool: PgPool,
        solana_rpc: Option<Arc<RpcSolanaSettlement>>,
        config: &BridgeRelayerConfig,
    ) -> Result<Self, SettlementError> {
        let receipt_store = PgCrossChainReceiptStore::new(pool.clone());
        let live_rpc = solana_rpc.filter(|rpc| rpc.has_signer());

        let cctp_relayer = match (
            config
                .circle_iris_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            &live_rpc,
        ) {
            (Some(iris_url), Some(rpc)) => {
                let iris = CircleIrisClient::new(iris_url)
                    .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
                let solana_port = RpcCctpSolanaPort::new(Arc::clone(rpc));
                let nonce_store = PgSettlementNonceStore::new(pool.clone());
                Some(CctpRelayer::new(
                    Arc::new(iris),
                    Arc::new(solana_port),
                    Arc::new(nonce_store),
                ))
            }
            _ => None,
        };

        let ntt_relayer = match (
            !config.wormhole_trusted_emitters.is_empty(),
            !config.wormhole_guardian_sets.is_empty(),
            config.wormhole_min_guardian_quorum.filter(|&q| q > 0),
            &live_rpc,
        ) {
            (true, true, Some(quorum), Some(rpc)) => {
                let solana_port = RpcWormholeSolanaPort::new(Arc::clone(rpc));
                let vaa_store = PgVaaReplayStore::new(pool);
                let guardian_sets = Arc::new(StaticGuardianSetProvider::new(
                    config.wormhole_guardian_sets.clone(),
                ));
                Some(WormholeNttRelayer::new(
                    Arc::new(solana_port),
                    Arc::new(vaa_store),
                    guardian_sets,
                    config.wormhole_trusted_emitters.clone(),
                    quorum,
                ))
            }
            _ => None,
        };

        Ok(Self {
            solana_rpc: live_rpc,
            cctp_relayer,
            ntt_relayer,
            receipt_store,
        })
    }

    pub fn from_parts(
        solana_rpc: Option<Arc<RpcSolanaSettlement>>,
        cctp_relayer: Option<CctpRelayer>,
        ntt_relayer: Option<WormholeNttRelayer>,
        receipt_store: PgCrossChainReceiptStore,
    ) -> Self {
        Self {
            solana_rpc,
            cctp_relayer,
            ntt_relayer,
            receipt_store,
        }
    }

    pub fn receipt_store(&self) -> &PgCrossChainReceiptStore {
        &self.receipt_store
    }

    pub fn cctp_enabled(&self) -> bool {
        self.cctp_relayer.is_some()
    }

    pub fn wormhole_ntt_enabled(&self) -> bool {
        self.ntt_relayer.is_some()
    }
}

#[async_trait]
impl SettlementAnchorPort for DurableBridgeSettlementDispatcher {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        let Some(spec) = input.bridge else {
            return Ok(AnchorSettlementOutcome::none());
        };

        if spec.work_id.trim().is_empty() {
            return Err(SettlementError::InvalidBridgeSpec(
                "work_id must not be empty".into(),
            ));
        }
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

        let provenance_hash = spec
            .provenance_hash
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&input.content_hash)
            .to_owned();

        match spec.protocol {
            SettlementProtocol::CircleCctp => {
                let relayer = self.cctp_relayer.as_ref().ok_or_else(|| {
                    SettlementError::InvalidConfig(
                        "Circle CCTP relayer is not configured; set ARKHE_CIRCLE_IRIS_URL, ARKHE_SOLANA_RPC_URL, and ARKHE_SOLANA_SIGNER_KEYPAIR".into(),
                    )
                })?;

                if !spec.splits.is_empty() {
                    validate_splits(&spec.splits)
                        .map_err(|e| SettlementError::InvalidBridgeSpec(e.to_string()))?;
                }

                let message_hash = spec
                    .message_hash
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        SettlementError::InvalidBridgeSpec(
                            "circle_cctp bridge_settlement requires message_hash".into(),
                        )
                    })?
                    .to_owned();
                let source_tx_hash = spec
                    .source_tx_hash
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        SettlementError::InvalidBridgeSpec(
                            "circle_cctp bridge_settlement requires source_tx_hash".into(),
                        )
                    })?
                    .to_owned();
                let message_bytes = match spec.message_bytes_hex.as_deref() {
                    Some(raw_hex) if !raw_hex.trim().is_empty() => {
                        let stripped = raw_hex.trim().strip_prefix("0x").unwrap_or(raw_hex.trim());
                        hex::decode(stripped).map_err(|e| {
                            SettlementError::InvalidBridgeSpec(format!(
                                "invalid message_bytes_hex: {e}"
                            ))
                        })?
                    }
                    _ => Vec::new(),
                };

                let event = CctpBurnEvent {
                    work_id: spec.work_id.clone(),
                    provenance_hash,
                    source_domain: spec.source_chain_id,
                    destination_domain: spec.destination_chain_id,
                    cctp_nonce: spec.bridge_nonce,
                    source_tx_hash,
                    amount_minor_units: spec.amount_minor_units,
                    mint_recipient: spec.recipient.clone(),
                    message_bytes,
                    message_hash,
                };

                let receipt = relayer
                    .relay_burn_event(&event)
                    .await
                    .map_err(|err| match err {
                        CctpError::DuplicateNonce { nonce } => {
                            SettlementError::DuplicateReceipt(nonce)
                        }
                        CctpError::InvalidRequest(msg) | CctpError::InvalidSplits(msg) => {
                            SettlementError::InvalidBridgeSpec(msg)
                        }
                        other => SettlementError::DispatchFailed(other.to_string()),
                    })?;

                Ok(AnchorSettlementOutcome {
                    onchain_write: true,
                    solana_tx_count: 1,
                    solana_tx_signatures: vec![receipt.solana_tx_signature],
                    bridge_protocol: Some(SettlementProtocol::CircleCctp),
                    bridge_tx_count: 1,
                    bridge_receipt_id: Some(receipt.deterministic_nonce),
                })
            }
            SettlementProtocol::WormholeNtt => {
                let relayer = self.ntt_relayer.as_ref().ok_or_else(|| {
                    SettlementError::InvalidConfig(
                        "Wormhole NTT relayer is not configured; set ARKHE_WORMHOLE_TRUSTED_EMITTERS, ARKHE_WORMHOLE_MIN_GUARDIAN_QUORUM, ARKHE_SOLANA_RPC_URL, and ARKHE_SOLANA_SIGNER_KEYPAIR".into(),
                    )
                })?;

                let raw_vaa_b64 = spec
                    .raw_vaa_base64
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        SettlementError::InvalidBridgeSpec(
                            "wormhole_ntt bridge_settlement requires raw_vaa_base64".into(),
                        )
                    })?;
                let raw_vaa = base64::engine::general_purpose::STANDARD
                    .decode(raw_vaa_b64)
                    .map_err(|e| {
                        SettlementError::InvalidBridgeSpec(format!(
                            "invalid raw_vaa_base64 payload: {e}"
                        ))
                    })?;

                let receipt = relayer
                    .relay_vaa(&raw_vaa, &spec.work_id, &provenance_hash)
                    .await
                    .map_err(|err| match err {
                        WormholeNttError::VaaAlreadyConsumed { vaa_hash } => {
                            SettlementError::DuplicateReceipt(vaa_hash)
                        }
                        WormholeNttError::InvalidRequest(msg)
                        | WormholeNttError::MalformedVaa(msg) => {
                            SettlementError::InvalidBridgeSpec(msg)
                        }
                        other => SettlementError::DispatchFailed(other.to_string()),
                    })?;

                Ok(AnchorSettlementOutcome {
                    onchain_write: true,
                    solana_tx_count: 1,
                    solana_tx_signatures: vec![receipt.solana_tx_signature],
                    bridge_protocol: Some(SettlementProtocol::WormholeNtt),
                    bridge_tx_count: 1,
                    bridge_receipt_id: Some(receipt.deterministic_nonce),
                })
            }
            SettlementProtocol::SolanaNative => {
                let rpc = self.solana_rpc.as_ref().ok_or_else(|| {
                    SettlementError::InvalidConfig(
                        "Solana native royalty settlement requires ARKHE_SOLANA_RPC_URL and ARKHE_SOLANA_SIGNER_KEYPAIR".into(),
                    )
                })?;
                let record_hash = derive_record_hash(&provenance_hash)?;
                let recipient = Pubkey::from_str(spec.recipient.trim()).map_err(|e| {
                    SettlementError::InvalidBridgeSpec(format!("invalid Solana recipient: {e}"))
                })?;

                let mut id_hasher = Sha256::new();
                id_hasher.update(b"ARKHE_SOLANA_NATIVE_SETTLEMENT_V1");
                id_hasher.update(spec.work_id.as_bytes());
                id_hasher.update(input.idempotency_key.as_bytes());
                id_hasher.update(spec.bridge_nonce.to_be_bytes());
                let settlement_id: [u8; 32] = id_hasher.finalize().into();
                let receipt_id = hex::encode(settlement_id);

                let anchor_receipt = rpc
                    .settle_royalty(SolanaRoyaltySettlementRequest {
                        record_hash,
                        amount_lamports: spec.amount_minor_units,
                        recipient,
                        settlement_id,
                        expiry_slot_window: None,
                    })
                    .await?;

                let cross_chain = CrossChainReceipt {
                    receipt_id: receipt_id.clone(),
                    work_id: spec.work_id.clone(),
                    protocol: SettlementProtocol::SolanaNative,
                    status: "settled".to_owned(),
                    amount_minor_units: spec.amount_minor_units,
                    currency: spec.currency.clone(),
                    solana_tx_signature: anchor_receipt.tx_signature.clone(),
                    source_tx_hash: spec.source_tx_hash.clone(),
                    recorded_at: Utc::now(),
                };
                self.receipt_store.insert_receipt(&cross_chain).await?;

                Ok(AnchorSettlementOutcome {
                    onchain_write: true,
                    solana_tx_count: 1,
                    solana_tx_signatures: vec![anchor_receipt.tx_signature],
                    bridge_protocol: Some(SettlementProtocol::SolanaNative),
                    bridge_tx_count: 0,
                    bridge_receipt_id: Some(receipt_id),
                })
            }
        }
    }
}

#[async_trait]
impl RoyaltyReceiptSource for DurableBridgeSettlementDispatcher {
    async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
        self.receipt_store.receipts_for_work(work_id).await
    }
}
