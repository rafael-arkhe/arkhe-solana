use async_trait::async_trait;
use base64::Engine as _;
use borsh::{BorshDeserialize, BorshSerialize};
use chrono::{DateTime, Utc};
use circle_gateway::{
    CctpError, CctpRelayer, CctpSettlementReceipt, CircleIrisClient, ManagedCctpSolanaConfig,
    ManagedCctpSolanaPort, RoyaltySplit, SettlementNonceStore,
};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;
use wormhole_ntt::{
    GuardianSetProvider, ManagedWormholeExecutorConfig, ManagedWormholeExecutorPort, NttMode,
    NttSettlementReceipt, VaaReplayStore, WormholeNttError, WormholeNttRelayer,
};
use zeroize::Zeroize;

/// Deployed `arkhe-verify` Anchor program ID matching `programs/arkhe-verify/src/lib.rs`
/// and `Anchor.toml`.
pub const DEFAULT_SOLANA_PROGRAM_ID: &str = "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY";

/// Native Solana System Program ID.
pub const SYSTEM_PROGRAM_ID: Pubkey = Pubkey::new_from_array([0u8; 32]);

/// Native Solana Ed25519SigVerify precompile program ID.
const ED25519_PROGRAM_ID_STR: &str = "Ed25519SigVerify111111111111111111111111111";

/// Native Solana Instructions sysvar ID.
const INSTRUCTIONS_SYSVAR_ID_STR: &str = "Sysvar1nstructions1111111111111111111111111";

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// Number of recent authorized MMR roots retained in `MmrRootCheckpoint.root_history`.
pub const MMR_ROOT_HISTORY_LEN: usize = 16;

/// Serialized Borsh body size (`INIT_SPACE`) of `MmrRootCheckpoint` in `arkhe-verify` (fail-closed CPI verifier layout).
/// 32 (authority) + 32 (pending_authority) + 32 (root) + 8 (leaf_count) + 8 (updated_at_slot)
/// + 16*32 (root_history) + 1 (root_history_index) + 1 (root_history_len)
/// + 32 (slh_dsa_root_commitment) + 1 (bump) + 8 (emergency_rotation_epoch)
/// + 32 (emergency_verifier_program) + 32 (pending_verifier_program) + 8 (verifier_activation_slot) = 739 bytes.
pub const MMR_ROOT_CHECKPOINT_INIT_SPACE: usize = 739;

/// Total on-chain byte length of `MmrRootCheckpoint` including the 8-byte Anchor discriminator.
pub const MMR_ROOT_CHECKPOINT_ACCOUNT_LEN: usize = 8 + MMR_ROOT_CHECKPOINT_INIT_SPACE;

/// Borsh layout mirror of `arkhe_verify::MmrRootCheckpoint` (fail-closed CPI verifier contract).
#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MmrRootCheckpointAccountLayout {
    pub authority: Pubkey,
    pub pending_authority: Pubkey,
    pub root: [u8; 32],
    pub leaf_count: u64,
    pub updated_at_slot: u64,
    pub root_history: [[u8; 32]; MMR_ROOT_HISTORY_LEN],
    pub root_history_index: u8,
    pub root_history_len: u8,
    pub slh_dsa_root_commitment: [u8; 32],
    pub bump: u8,
    pub emergency_rotation_epoch: u64,
    pub emergency_verifier_program: Pubkey,
    pub pending_verifier_program: Pubkey,
    pub verifier_activation_slot: u64,
}

/// PDA seed prefix for deterministic `Work` provenance accounts (`[b"work", record_hash]`).
pub const WORK_SEED: &[u8] = b"work";

/// PDA seed prefix for single-use `RoyaltyReceipt` replay-protection accounts (`[b"receipt", settlement_id]`).
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Domain separator for canonical Ed25519 royalty settlement vouchers.
pub const ROYALTY_VOUCHER_DOMAIN: &[u8; 16] = b"ARKHE-ROYALTY-V1";

/// Exact byte length of a canonical royalty settlement voucher message (160 bytes).
pub const ROYALTY_VOUCHER_MESSAGE_LEN: usize = 160;

/// Maximum UTF-8 byte length for a `Work.metadata_uri` string (mirrors `arkhe-verify`).
pub const MAX_METADATA_URI_LEN: usize = 200;

/// Maximum Solana legacy transaction packet size (IPv6 MTU 1280 - 48 bytes header).
pub const SOLANA_TX_PACKET_LIMIT_BYTES: usize = 1232;

/// Maximum `AKG-MMR-v2` proof depth accepted on-chain by `arkhe-verify`.
pub const MAX_MMR_PROOF_DEPTH: usize = 32;

/// Maximum auxiliary peaks accepted on-chain by `arkhe-verify`.
pub const MAX_MMR_PEAKS: usize = 32;

/// Maximum combined `AKG-MMR-v2` proof hashes (`siblings + left_peaks + right_peaks`)
/// that fit within a single 1232-byte Solana legacy transaction (`verify_mmr_inclusion`).
pub const MAX_MMR_SINGLE_TX_HASHES: usize = 30;

/// `AKG-MMR-v2` inclusion proof arguments matching `programs/arkhe-verify/src/lib.rs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct MmrInclusionProofArgs {
    pub leaf_index: u64,
    pub total_leaves: u64,
    pub siblings: Vec<[u8; 32]>,
    pub left_peaks: Vec<[u8; 32]>,
    pub right_peaks: Vec<[u8; 32]>,
}

impl MmrInclusionProofArgs {
    pub fn validate(&self) -> Result<(), SettlementError> {
        if self.total_leaves == 0 {
            return Err(SettlementError::InvalidBridgeSpec(
                "total_leaves must be greater than zero".into(),
            ));
        }
        if self.leaf_index >= self.total_leaves {
            return Err(SettlementError::InvalidBridgeSpec(
                "leaf_index must be less than total_leaves".into(),
            ));
        }
        if self.siblings.len() > MAX_MMR_PROOF_DEPTH {
            return Err(SettlementError::InvalidBridgeSpec(format!(
                "MMR proof depth {} exceeds MAX_MMR_PROOF_DEPTH ({MAX_MMR_PROOF_DEPTH})",
                self.siblings.len()
            )));
        }
        let aux_peaks = self.left_peaks.len().saturating_add(self.right_peaks.len());
        if aux_peaks > MAX_MMR_PEAKS {
            return Err(SettlementError::InvalidBridgeSpec(format!(
                "MMR auxiliary peaks exceed MAX_MMR_PEAKS ({MAX_MMR_PEAKS})"
            )));
        }
        let total_hashes = self.siblings.len().saturating_add(aux_peaks);
        if total_hashes > MAX_MMR_SINGLE_TX_HASHES {
            return Err(SettlementError::InvalidBridgeSpec(format!(
                "MMR proof contains {total_hashes} hashes, exceeding MAX_MMR_SINGLE_TX_HASHES ({MAX_MMR_SINGLE_TX_HASHES}) for a single {SOLANA_TX_PACKET_LIMIT_BYTES}-byte Solana transaction"
            )));
        }
        Ok(())
    }
}

/// Default slot validity window for royalty settlement vouchers (~60 seconds at 400ms/slot).
const DEFAULT_VOUCHER_EXPIRY_SLOTS: u64 = 150;

/// Maximum confirmation polling attempts for submitted Solana transactions.
const CONFIRM_MAX_ATTEMPTS: usize = 30;

/// Delay between `getSignatureStatuses` confirmation polls.
const CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Computes an 8-byte Anchor instruction discriminator (`sha256("global:<name>")[0..8]`).
pub fn anchor_instruction_discriminator(name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"global:");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Computes an 8-byte Anchor account discriminator (`sha256("account:<name>")[0..8]`).
pub fn anchor_account_discriminator(name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"account:");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Validates and parses a 64-character hexadecimal 32-byte work `record_hash`.
pub fn parse_record_hash_hex(raw: &str) -> Result<[u8; 32], SettlementError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SettlementError::InvalidWorkKey(
            "expected 64-character hexadecimal 32-byte record_hash".into(),
        ));
    }
    let bytes = hex::decode(trimmed)
        .map_err(|e| SettlementError::InvalidWorkKey(format!("invalid hex record_hash: {e}")))?;
    let record_hash: [u8; 32] = bytes
        .try_into()
        .map_err(|_| SettlementError::InvalidWorkKey("record_hash must be 32 bytes".into()))?;
    if record_hash == [0u8; 32] {
        return Err(SettlementError::InvalidWorkKey(
            "record_hash must not be all zeroes".into(),
        ));
    }
    Ok(record_hash)
}

/// Validates a `metadata_uri` against `arkhe-verify`'s on-chain constraints.
pub fn validate_metadata_uri(raw: &str) -> Result<String, SettlementError> {
    if raw.len() > MAX_METADATA_URI_LEN {
        return Err(SettlementError::InvalidAnchorInput(format!(
            "metadata_uri exceeds maximum length of {MAX_METADATA_URI_LEN} bytes"
        )));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SettlementError::InvalidAnchorInput(
            "metadata_uri must not be empty".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(SettlementError::InvalidAnchorInput(
            "metadata_uri must not contain control characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a creator wallet public key intended to sign `anchor_record`.
pub fn validate_creator_wallet(raw: &str, program_id: &Pubkey) -> Result<Pubkey, SettlementError> {
    let pubkey = Pubkey::from_str(raw.trim()).map_err(|e| {
        SettlementError::InvalidAnchorInput(format!("invalid creator_wallet pubkey: {e}"))
    })?;
    if pubkey == Pubkey::default() || pubkey == system_program::ID || pubkey == *program_id {
        return Err(SettlementError::InvalidAnchorInput(
            "creator_wallet cannot be default, system program, or arkhe-verify program ID".into(),
        ));
    }
    Ok(pubkey)
}

/// Derives the deterministic `[b"work", record_hash]` PDA for `arkhe-verify`.
pub fn derive_work_pda(program_id: &Pubkey, record_hash: &[u8; 32]) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[WORK_SEED, record_hash.as_ref()], program_id)
}

#[derive(Debug, Clone, BorshSerialize, BorshDeserialize)]
struct AnchorRecordArgs {
    record_hash: [u8; 32],
    metadata_uri: String,
}

#[derive(Debug, Clone, BorshSerialize, BorshDeserialize)]
struct RawWorkAccount {
    authority: [u8; 32],
    record_hash: [u8; 32],
    metadata_uri: String,
    anchored_at_slot: u64,
    bump: u8,
}

/// Decoded on-chain `Work` PDA state from `arkhe-verify`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnChainWorkAccount {
    pub authority: Pubkey,
    pub record_hash: [u8; 32],
    pub metadata_uri: String,
    pub anchored_at_slot: u64,
    pub bump: u8,
}

impl BorshDeserialize for OnChainWorkAccount {
    fn deserialize_reader<R: std::io::Read>(reader: &mut R) -> std::io::Result<Self> {
        let raw = RawWorkAccount::deserialize_reader(reader)?;
        Ok(Self {
            authority: Pubkey::new_from_array(raw.authority),
            record_hash: raw.record_hash,
            metadata_uri: raw.metadata_uri,
            anchored_at_slot: raw.anchored_at_slot,
            bump: raw.bump,
        })
    }
}

/// Builds the Anchor `anchor_record` instruction targeting `[b"work", record_hash]`.
pub fn build_anchor_record_instruction(
    program_id: &Pubkey,
    authority: &Pubkey,
    record_hash: [u8; 32],
    metadata_uri: &str,
) -> Result<(Instruction, Pubkey, u8), SettlementError> {
    if record_hash == [0u8; 32] {
        return Err(SettlementError::InvalidWorkKey(
            "record_hash must not be all zeroes".into(),
        ));
    }
    let normalized_uri = validate_metadata_uri(metadata_uri)?;
    let (work_pda, bump) = derive_work_pda(program_id, &record_hash);

    let mut data = Vec::with_capacity(8 + 32 + 4 + normalized_uri.len());
    data.extend_from_slice(&anchor_instruction_discriminator("anchor_record"));
    let args = AnchorRecordArgs {
        record_hash,
        metadata_uri: normalized_uri,
    };
    let encoded_args = borsh::to_vec(&args).map_err(|e| {
        SettlementError::InvalidAnchorInput(format!("failed to borsh-encode anchor_record: {e}"))
    })?;
    data.extend_from_slice(&encoded_args);

    let ix = Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new(work_pda, false),
            AccountMeta::new(*authority, true),
            AccountMeta::new_readonly(system_program::ID, false),
        ],
        data,
    };

    Ok((ix, work_pda, bump))
}

fn encode_short_u16(out: &mut Vec<u8>, mut val: u16) {
    loop {
        let mut elem = (val & 0x7f) as u8;
        val >>= 7;
        if val == 0 {
            out.push(elem);
            break;
        }
        elem |= 0x80;
        out.push(elem);
    }
}

/// Serializes an unsigned Solana legacy transaction in canonical wire format
/// (`short_vec` signature count + zeroed 64-byte signature slots + `Message` bytes).
pub fn serialize_unsigned_legacy_transaction(message: &Message) -> Vec<u8> {
    let num_sigs = usize::from(message.header.num_required_signatures);
    let message_bytes = message.serialize();
    let mut out = Vec::with_capacity(3 + num_sigs * 64 + message_bytes.len());
    encode_short_u16(&mut out, u16::from(message.header.num_required_signatures));
    out.resize(out.len() + num_sigs * 64, 0u8);
    out.extend_from_slice(&message_bytes);
    out
}

/// Validates that a compiled legacy Solana transaction fits within
/// [`SOLANA_TX_PACKET_LIMIT_BYTES`] (1232 bytes), returning its serialized byte length.
pub fn validate_solana_tx_packet_size(
    instructions: &[Instruction],
    payer: &Pubkey,
    context: &str,
    split_guidance: Option<&str>,
) -> Result<usize, SettlementError> {
    let message = Message::new(instructions, Some(payer));
    let serialized = serialize_unsigned_legacy_transaction(&message);
    let tx_len = serialized.len();
    if tx_len > SOLANA_TX_PACKET_LIMIT_BYTES {
        let guidance = split_guidance
            .map(|hint| format!(" {hint}"))
            .unwrap_or_default();
        return Err(SettlementError::InvalidBridgeSpec(format!(
            "{context} serialized transaction size ({tx_len} bytes) exceeds Solana packet limit of {SOLANA_TX_PACKET_LIMIT_BYTES} bytes.{guidance}"
        )));
    }
    Ok(tx_len)
}

/// Deserializes a canonical Solana legacy transaction wire buffer into
/// `(signatures, Message)`.
pub fn deserialize_legacy_transaction(
    bytes: &[u8],
) -> Result<(Vec<[u8; 64]>, Message), SettlementError> {
    let (sig_count, prefix_len) = solana_short_vec::decode_shortu16_len(bytes).map_err(|()| {
        SettlementError::InvalidAnchorInput("invalid transaction signature header".into())
    })?;
    let sigs_end = prefix_len
        .checked_add(sig_count.saturating_mul(64))
        .ok_or_else(|| SettlementError::InvalidAnchorInput("signature length overflow".into()))?;
    if bytes.len() < sigs_end {
        return Err(SettlementError::InvalidAnchorInput(
            "truncated transaction signatures".into(),
        ));
    }
    let mut signatures = Vec::with_capacity(sig_count);
    for idx in 0..sig_count {
        let start = prefix_len + idx * 64;
        let mut sig = [0u8; 64];
        sig.copy_from_slice(&bytes[start..start + 64]);
        signatures.push(sig);
    }
    let message: Message = bincode::deserialize(&bytes[sigs_end..]).map_err(|e| {
        SettlementError::InvalidAnchorInput(format!("invalid legacy transaction message: {e}"))
    })?;
    Ok((signatures, message))
}

/// Decodes and validates a `Work` PDA's raw account data against the Anchor
/// discriminator, Borsh layout, expected `record_hash`, and canonical `bump`.
pub fn decode_work_account_data(
    data: &[u8],
    expected_record_hash: &[u8; 32],
    expected_bump: u8,
) -> Result<OnChainWorkAccount, SettlementError> {
    let expected_disc = anchor_account_discriminator("Work");
    if data.len() < 8 || data[..8] != expected_disc {
        return Err(SettlementError::InvalidAccount(
            "Work PDA account discriminator mismatch".into(),
        ));
    }

    // Anchor allocates `8 + Work::INIT_SPACE` bytes, so trailing zero padding
    // follows variable-length strings; `BorshDeserialize::deserialize` reads
    // the exact Borsh fields from the prefix slice.
    let mut cursor = &data[8..];
    let raw = RawWorkAccount::deserialize(&mut cursor)
        .map_err(|e| SettlementError::InvalidAccount(format!("Borsh decode failed: {e}")))?;

    if raw.record_hash != *expected_record_hash {
        return Err(SettlementError::InvalidAccount(
            "decoded Work.record_hash does not match requested record_hash".into(),
        ));
    }
    if raw.bump != expected_bump {
        return Err(SettlementError::InvalidAccount(format!(
            "decoded Work.bump ({}) does not match expected PDA bump ({expected_bump})",
            raw.bump
        )));
    }
    let normalized_uri = validate_metadata_uri(&raw.metadata_uri).map_err(|e| {
        SettlementError::InvalidAccount(format!("decoded Work.metadata_uri invalid: {e}"))
    })?;

    Ok(OnChainWorkAccount {
        authority: Pubkey::new_from_array(raw.authority),
        record_hash: raw.record_hash,
        metadata_uri: normalized_uri,
        anchored_at_slot: raw.anchored_at_slot,
        bump: raw.bump,
    })
}

/// Request to prepare an unsigned Solana `anchor_record` transaction.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SolanaAnchorRequest {
    pub request_id: Uuid,
    pub tenant_id: String,
    pub evidence_hash: String,
    pub content_hash: String,
    pub envelope_hash: Option<String>,
    /// Creator wallet public key (base58) that will sign `anchor_record` and own `Work.authority`.
    pub creator_wallet: String,
    /// Metadata URI to store in `Work.metadata_uri` (<= 200 UTF-8 bytes).
    pub metadata_uri: String,
}

/// Unsigned Solana `anchor_record` transaction payload prepared for client-side signing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreparedSolanaAnchorTx {
    /// Base64-encoded unsigned legacy Solana transaction ready for wallet signing.
    pub unsigned_tx_base64: String,
    /// Recent finalized blockhash embedded in the transaction message.
    pub recent_blockhash: String,
    /// Last valid block height for the embedded blockhash.
    pub last_valid_block_height: u64,
    /// RPC context slot at which the blockhash was fetched.
    pub slot: u64,
    /// Target `arkhe-verify` program ID.
    pub program_id: String,
    /// Derived `[b"work", record_hash]` PDA address.
    pub work_pda: String,
    /// Canonical PDA bump seed.
    pub work_bump: u8,
    /// Creator wallet public key bound as `Work.authority` and transaction fee payer.
    pub authority: String,
    /// 64-character hex `record_hash` encoded into the instruction.
    pub record_hash: String,
    /// Normalized `metadata_uri` encoded into the instruction.
    pub metadata_uri: String,
}

/// Read-only on-chain confirmation result returned after verifying a broadcast transaction
/// and decoding the resulting `Work` PDA via Borsh.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedSolanaAnchor {
    pub tx_signature: String,
    pub confirmation_status: String,
    pub slot: u64,
    pub program_id: String,
    pub work_pda: String,
    pub authority: String,
    pub record_hash: String,
    pub metadata_uri: String,
    pub anchored_at_slot: u64,
    pub bump: u8,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored_at_slot: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_signature: Option<String>,
    pub slot: u64,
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

/// Request passed to `SettlementAnchorPort`.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_status: Option<String>,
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
            bridge_status: None,
        }
    }

    pub fn queued(protocol: SettlementProtocol, outbox_id: impl Into<String>) -> Self {
        Self {
            onchain_write: false,
            solana_tx_count: 0,
            solana_tx_signatures: Vec::new(),
            bridge_protocol: Some(protocol),
            bridge_tx_count: 0,
            bridge_receipt_id: Some(outbox_id.into()),
            bridge_status: Some("queued".to_owned()),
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
    #[error("invalid work key / record_hash: {0}")]
    InvalidWorkKey(String),
    #[error("invalid anchor transaction input: {0}")]
    InvalidAnchorInput(String),
    #[error("solana rpc transport error: {0}")]
    Transport(String),
    #[error("solana rpc error: {0}")]
    Rpc(String),
    #[error("invalid on-chain account state: {0}")]
    InvalidAccount(String),
    #[error("transaction not confirmed or failed on-chain: {0}")]
    TransactionFailed(String),
    #[error("server-side cross-chain bridge dispatch is unsupported: {0}")]
    BridgeDispatchUnsupported(String),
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

/// Builds an `arkhe_verify::verify_mmr_inclusion` Anchor instruction.
pub fn build_verify_mmr_inclusion_instruction(
    program_id: &Pubkey,
    leaf: [u8; 32],
    proof: &MmrInclusionProofArgs,
) -> Result<Instruction, SettlementError> {
    if leaf == [0u8; 32] {
        return Err(SettlementError::InvalidBridgeSpec(
            "MMR leaf hash must be non-zero".into(),
        ));
    }
    proof.validate()?;

    let (checkpoint_pda, _) = derive_checkpoint_pda(program_id);
    let discriminator = anchor_discriminator("global", "verify_mmr_inclusion");
    let proof_bytes = borsh::to_vec(proof).map_err(|e| {
        SettlementError::InvalidBridgeSpec(format!(
            "failed to borsh-encode MmrInclusionProofArgs: {e}"
        ))
    })?;

    let mut data = Vec::with_capacity(8 + 32 + proof_bytes.len());
    data.extend_from_slice(&discriminator);
    data.extend_from_slice(&leaf);
    data.extend_from_slice(&proof_bytes);

    let ix = Instruction {
        program_id: *program_id,
        accounts: vec![AccountMeta::new_readonly(checkpoint_pda, false)],
        data,
    };

    let primary_ref_payer = Pubkey::new_from_array([0xffu8; 32]);
    let reference_payer = if *program_id != primary_ref_payer && checkpoint_pda != primary_ref_payer
    {
        primary_ref_payer
    } else {
        Pubkey::new_from_array([0xfeu8; 32])
    };
    validate_solana_tx_packet_size(
        std::slice::from_ref(&ix),
        &reference_payer,
        "verify_mmr_inclusion",
        None,
    )?;

    Ok(ix)
}

/// Builds an `arkhe_verify::settle_royalty_with_mmr_proof` Anchor instruction.
#[allow(clippy::too_many_arguments)]
pub fn build_settle_royalty_with_mmr_proof_instruction(
    program_id: &Pubkey,
    payer: &Pubkey,
    recipient: &Pubkey,
    record_hash: [u8; 32],
    amount: u64,
    settlement_id: [u8; 32],
    expiry_slot: u64,
    proof: &MmrInclusionProofArgs,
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
    proof.validate()?;

    let instructions_sysvar_id = Pubkey::from_str(INSTRUCTIONS_SYSVAR_ID_STR)
        .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
    let (checkpoint_pda, _) = derive_checkpoint_pda(program_id);
    let (work_pda, _) = derive_work_pda(program_id, &record_hash);
    let (receipt_pda, _) = derive_receipt_pda(program_id, &settlement_id);

    let discriminator = anchor_discriminator("global", "settle_royalty_with_mmr_proof");
    let proof_bytes = borsh::to_vec(proof).map_err(|e| {
        SettlementError::InvalidBridgeSpec(format!(
            "failed to borsh-encode MmrInclusionProofArgs: {e}"
        ))
    })?;

    let mut data = Vec::with_capacity(8 + 32 + 8 + 32 + 8 + proof_bytes.len());
    data.extend_from_slice(&discriminator);
    data.extend_from_slice(&record_hash);
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&settlement_id);
    data.extend_from_slice(&expiry_slot.to_le_bytes());
    data.extend_from_slice(&proof_bytes);

    let settle_ix = Instruction {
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
    };

    let reference_ed25519_ix = build_ed25519_voucher_instruction(
        &Pubkey::new_from_array([0xeeu8; 32]),
        &[0u8; 64],
        &[0u8; ROYALTY_VOUCHER_MESSAGE_LEN],
    )?;
    debug_assert_eq!(reference_ed25519_ix.data.len(), 272);
    validate_solana_tx_packet_size(
        &[reference_ed25519_ix, settle_ix.clone()],
        payer,
        "settle_royalty_with_mmr_proof",
        Some("Split into 2 transactions: submit verify_mmr_inclusion first, then settle_royalty."),
    )?;

    Ok(settle_ix)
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
    let decoded = T::deserialize(&mut slice).map_err(|e| {
        SettlementError::Rpc(format!(
            "failed to Borsh-deserialize Anchor account {account_name}: {e}"
        ))
    })?;
    if !slice.iter().all(|byte| *byte == 0) {
        return Err(SettlementError::Rpc(format!(
            "Anchor account {account_name} contains unexpected non-zero trailing bytes"
        )));
    }
    Ok(decoded)
}

/// Parses an Ed25519 Solana keypair from a JSON byte array, base58 keypair, or file path.
/// Never echoes key material in error messages and zeroizes intermediate secret buffers.
pub fn parse_signer_keypair(raw: &str) -> Result<SigningKey, SettlementError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SettlementError::InvalidConfig(
            "Solana signer keypair must not be empty".into(),
        ));
    }

    let mut content = if !trimmed.starts_with('[') && Path::new(trimmed).exists() {
        std::fs::read_to_string(trimmed).map_err(|_| {
            SettlementError::InvalidConfig("failed to read Solana signer keypair file".into())
        })?
    } else {
        trimmed.to_owned()
    };

    let parse_result: Result<Vec<u8>, SettlementError> = {
        let content_trimmed = content.trim();
        if content_trimmed.starts_with('[') {
            serde_json::from_str(content_trimmed).map_err(|_| {
                SettlementError::InvalidConfig(
                    "invalid JSON byte array for Solana signer keypair".into(),
                )
            })
        } else {
            bs58::decode(content_trimmed).into_vec().map_err(|_| {
                SettlementError::InvalidConfig("invalid base58 Solana signer keypair".into())
            })
        }
    };
    content.zeroize();
    let mut bytes = parse_result?;

    let result = match bytes.len() {
        32 => {
            let mut secret = [0u8; 32];
            secret.copy_from_slice(&bytes);
            let signing_key = SigningKey::from_bytes(&secret);
            secret.zeroize();
            Ok(signing_key)
        }
        64 => {
            let mut secret = [0u8; 32];
            secret.copy_from_slice(&bytes[..32]);
            let signing_key = SigningKey::from_bytes(&secret);
            secret.zeroize();
            if signing_key.verifying_key().as_bytes() != &bytes[32..64] {
                Err(SettlementError::InvalidConfig(
                    "Solana keypair public key does not match secret seed".into(),
                ))
            } else {
                Ok(signing_key)
            }
        }
        _ => Err(SettlementError::InvalidConfig(
            "Solana signer keypair must be 32 or 64 bytes".into(),
        )),
    };
    bytes.zeroize();
    result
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

    if tx_bytes.len() > SOLANA_TX_PACKET_LIMIT_BYTES {
        return Err(SettlementError::InvalidBridgeSpec(format!(
            "serialized Solana legacy transaction ({} bytes) exceeds SOLANA_TX_PACKET_LIMIT_BYTES ({SOLANA_TX_PACKET_LIMIT_BYTES} bytes)",
            tx_bytes.len()
        )));
    }

    let sig_base58 = bs58::encode(&sig_bytes).into_string();
    Ok((sig_base58, tx_bytes))
}

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait SolanaSettlementPort: Send + Sync {
    fn is_enabled(&self) -> bool;

    async fn prepare_anchor_transaction(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<PreparedSolanaAnchorTx>, SettlementError>;

    async fn verify_anchor_transaction(
        &self,
        tx_signature: &str,
        record_hash: &str,
    ) -> Result<VerifiedSolanaAnchor, SettlementError>;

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

    async fn prepare_anchor_transaction(
        &self,
        _request: SolanaAnchorRequest,
    ) -> Result<Option<PreparedSolanaAnchorTx>, SettlementError> {
        Ok(None)
    }

    async fn verify_anchor_transaction(
        &self,
        _tx_signature: &str,
        _record_hash: &str,
    ) -> Result<VerifiedSolanaAnchor, SettlementError> {
        Err(SettlementError::InvalidConfig(
            "ARKHE_SOLANA_RPC_URL is not configured".into(),
        ))
    }

    async fn get_royalty_settlement(
        &self,
        _work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        Ok(None)
    }
}

/// Read-only JSON-RPC Solana settlement client.
///
/// Holds zero private keys: prepares unsigned `anchor_record` transactions for caller signing
/// and verifies on-chain `Work` PDAs via strict program ownership and Borsh decoding.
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

/// Validates an `ARKHE_SOLANA_PROGRAM_ID` value fail-closed.
///
/// Rejects empty strings, invalid Base58 public keys, the native System Program
/// (`11111111111111111111111111111111`), and synthetic placeholder addresses
/// containing long repetitive `1` sequences (such as
/// `ArkheVerify11111111111111111111111111111111`).
pub fn validate_solana_program_id(raw: &str) -> Result<Pubkey, SettlementError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SettlementError::InvalidConfig(
            "ARKHE_SOLANA_PROGRAM_ID must not be empty".into(),
        ));
    }
    let pubkey = Pubkey::from_str(trimmed).map_err(|e| {
        SettlementError::InvalidConfig(format!("invalid ARKHE_SOLANA_PROGRAM_ID: {e}"))
    })?;
    if pubkey == system_program::ID || trimmed.contains("11111111") {
        return Err(SettlementError::InvalidConfig(format!(
            "ARKHE_SOLANA_PROGRAM_ID must not be a placeholder or system program address: {trimmed}"
        )));
    }
    Ok(pubkey)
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
        let program_id_raw = program_id.into();
        if rpc_url.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_RPC_URL must not be empty".into(),
            ));
        }
        let program_id = validate_solana_program_id(&program_id_raw)?;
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

    async fn fetch_and_decode_work_pda(
        &self,
        record_hash: &[u8; 32],
        commitment: &str,
    ) -> Result<Option<(Pubkey, OnChainWorkAccount, u64)>, SettlementError> {
        let (work_pda, expected_bump) = derive_work_pda(&self.program_id, record_hash);
        let result = self
            .rpc_call(
                "getAccountInfo",
                serde_json::json!([
                    work_pda.to_string(),
                    {"encoding": "base64", "commitment": commitment}
                ]),
            )
            .await?;

        let slot = result
            .pointer("/context/slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let Some(value) = result.get("value").filter(|v| !v.is_null()) else {
            return Ok(None);
        };

        let owner_str = value.get("owner").and_then(|v| v.as_str()).ok_or_else(|| {
            SettlementError::InvalidAccount("missing owner field in getAccountInfo".into())
        })?;
        let owner = Pubkey::from_str(owner_str).map_err(|e| {
            SettlementError::InvalidAccount(format!("invalid owner pubkey in getAccountInfo: {e}"))
        })?;
        if owner != self.program_id {
            return Err(SettlementError::InvalidAccount(format!(
                "unexpected account owner {owner}; expected {}",
                self.program_id
            )));
        }

        let data_arr = value
            .get("data")
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                SettlementError::InvalidAccount(
                    "missing base64 data array in getAccountInfo".into(),
                )
            })?;
        let encoded = data_arr.first().and_then(|v| v.as_str()).ok_or_else(|| {
            SettlementError::InvalidAccount("missing base64 data payload in getAccountInfo".into())
        })?;
        let encoding = data_arr.get(1).and_then(|v| v.as_str()).unwrap_or_default();
        if encoding != "base64" {
            return Err(SettlementError::InvalidAccount(format!(
                "unexpected account data encoding '{encoding}'; expected 'base64'"
            )));
        }

        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| {
                SettlementError::InvalidAccount(format!("invalid base64 account data: {e}"))
            })?;
        let decoded = decode_work_account_data(&raw_bytes, record_hash, expected_bump)?;

        Ok(Some((work_pda, decoded, slot)))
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

    pub fn has_signer(&self) -> bool {
        self.signer.is_some()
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

    /// Submits a signed `anchor_record` transaction using the configured payer keypair.
    pub async fn anchor_evidence(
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
        let metadata_uri = if request.metadata_uri.trim().is_empty() {
            format!("arkhe://evidence/{}", request.evidence_hash.trim())
        } else {
            request.metadata_uri.trim().to_owned()
        };
        let (ix, _, _) = build_anchor_record_instruction(
            &self.program_id,
            &payer_pubkey,
            record_hash,
            &metadata_uri,
        )?;

        let receipt = self.submit_and_confirm_transaction(&[ix], payer).await?;
        Ok(Some(receipt))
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

    async fn prepare_anchor_transaction(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<PreparedSolanaAnchorTx>, SettlementError> {
        let record_hash = parse_record_hash_hex(&request.content_hash)?;
        let authority = validate_creator_wallet(&request.creator_wallet, &self.program_id)?;
        let normalized_uri = validate_metadata_uri(&request.metadata_uri)?;

        let blockhash_result = self
            .rpc_call(
                "getLatestBlockhash",
                serde_json::json!([{"commitment": "finalized"}]),
            )
            .await?;

        let slot = blockhash_result
            .pointer("/context/slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let blockhash_str = blockhash_result
            .pointer("/value/blockhash")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                SettlementError::Rpc("missing value.blockhash in getLatestBlockhash".into())
            })?;
        let last_valid_block_height = blockhash_result
            .pointer("/value/lastValidBlockHeight")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                SettlementError::Rpc(
                    "missing value.lastValidBlockHeight in getLatestBlockhash".into(),
                )
            })?;

        let recent_blockhash = Hash::from_str(blockhash_str)
            .map_err(|e| SettlementError::Rpc(format!("invalid blockhash returned by RPC: {e}")))?;

        let (ix, work_pda, work_bump) = build_anchor_record_instruction(
            &self.program_id,
            &authority,
            record_hash,
            &normalized_uri,
        )?;
        let message = Message::new_with_blockhash(&[ix], Some(&authority), &recent_blockhash);
        let tx_bytes = serialize_unsigned_legacy_transaction(&message);
        let unsigned_tx_base64 = base64::engine::general_purpose::STANDARD.encode(&tx_bytes);

        Ok(Some(PreparedSolanaAnchorTx {
            unsigned_tx_base64,
            recent_blockhash: blockhash_str.to_owned(),
            last_valid_block_height,
            slot,
            program_id: self.program_id.to_string(),
            work_pda: work_pda.to_string(),
            work_bump,
            authority: authority.to_string(),
            record_hash: hex::encode(record_hash),
            metadata_uri: normalized_uri,
        }))
    }

    async fn verify_anchor_transaction(
        &self,
        tx_signature: &str,
        record_hash_hex: &str,
    ) -> Result<VerifiedSolanaAnchor, SettlementError> {
        let sig_trimmed = tx_signature.trim();
        let sig_bytes = bs58::decode(sig_trimmed).into_vec().map_err(|e| {
            SettlementError::InvalidAnchorInput(format!("invalid base58 tx_signature: {e}"))
        })?;
        if sig_bytes.len() != 64 {
            return Err(SettlementError::InvalidAnchorInput(
                "tx_signature must decode to 64 bytes".into(),
            ));
        }
        let record_hash = parse_record_hash_hex(record_hash_hex)?;

        let status_result = self
            .rpc_call(
                "getSignatureStatuses",
                serde_json::json!([[sig_trimmed], {"searchTransactionHistory": true}]),
            )
            .await?;

        let Some(status_entry) = status_result.pointer("/value/0").filter(|v| !v.is_null()) else {
            return Err(SettlementError::TransactionFailed(format!(
                "signature {sig_trimmed} not found on Solana RPC"
            )));
        };

        if let Some(err) = status_entry.get("err").filter(|v| !v.is_null()) {
            return Err(SettlementError::TransactionFailed(format!(
                "transaction {sig_trimmed} failed on-chain: {err}"
            )));
        }

        let confirmation_status = status_entry
            .get("confirmationStatus")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                SettlementError::TransactionFailed(
                    "missing confirmationStatus in getSignatureStatuses".into(),
                )
            })?;
        if confirmation_status != "confirmed" && confirmation_status != "finalized" {
            return Err(SettlementError::TransactionFailed(format!(
                "transaction {sig_trimmed} has insufficient confirmationStatus '{confirmation_status}'"
            )));
        }

        let tx_slot = status_entry
            .get("slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        let Some((work_pda, work, account_slot)) = self
            .fetch_and_decode_work_pda(&record_hash, confirmation_status)
            .await?
        else {
            return Err(SettlementError::InvalidAccount(format!(
                "Work PDA not found on-chain for record_hash {}",
                hex::encode(record_hash)
            )));
        };

        Ok(VerifiedSolanaAnchor {
            tx_signature: sig_trimmed.to_owned(),
            confirmation_status: confirmation_status.to_owned(),
            slot: if tx_slot > 0 { tx_slot } else { account_slot },
            program_id: self.program_id.to_string(),
            work_pda: work_pda.to_string(),
            authority: work.authority.to_string(),
            record_hash: hex::encode(work.record_hash),
            metadata_uri: work.metadata_uri,
            anchored_at_slot: work.anchored_at_slot,
            bump: work.bump,
        })
    }

    async fn get_royalty_settlement(
        &self,
        work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        let record_hash = parse_record_hash_hex(work_key)?;
        let Some((work_pda, work, slot)) = self
            .fetch_and_decode_work_pda(&record_hash, "finalized")
            .await?
        else {
            return Ok(None);
        };

        Ok(Some(OnChainRoyaltyAccount {
            account_address: work_pda.to_string(),
            work_key: hex::encode(record_hash),
            state: "anchored".to_owned(),
            currency: None,
            authority: Some(work.authority.to_string()),
            metadata_uri: Some(work.metadata_uri),
            anchored_at_slot: Some(work.anchored_at_slot),
            tx_signature: None,
            slot,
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

    /// Batched receipt lookup for all candidate work keys (e.g., requested `work_id`,
    /// canonical `work_uuid`, and `blake3_hash`) in a single round-trip.
    async fn receipts_for_work_keys(&self, work_keys: &[String]) -> Vec<CrossChainReceipt> {
        use futures_util::stream::{self, StreamExt};

        let mut receipts = Vec::new();
        let lookups: Vec<_> = work_keys
            .iter()
            .map(|key| self.receipts_for_work(key))
            .collect();
        let mut stream = stream::iter(lookups).buffer_unordered(4);
        while let Some(batch) = stream.next().await {
            receipts.extend(batch);
        }
        receipts
    }
}

/// No-op anchor port used when cross-chain bridge anchoring is disabled.
#[derive(Clone, Default)]
pub struct NoopSettlementAnchor;

#[async_trait]
impl SettlementAnchorPort for NoopSettlementAnchor {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        if input.bridge.is_some() {
            return Err(SettlementError::BridgeDispatchUnsupported(
                "server-side cross-chain bridge dispatch is disabled in non-custodial mode".into(),
            ));
        }
        Ok(AnchorSettlementOutcome::none())
    }
}

/// Test-only fail-closed bridge dispatcher stub with zero in-memory receipt synthesis.
#[cfg(test)]
#[derive(Clone, Default)]
pub struct BridgeSettlementDispatcher;

#[cfg(test)]
impl BridgeSettlementDispatcher {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(test)]
#[async_trait]
impl SettlementAnchorPort for BridgeSettlementDispatcher {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        if input.bridge.is_some() {
            return Err(SettlementError::BridgeDispatchUnsupported(
                "server-side cross-chain bridge dispatch is disabled in non-custodial mode".into(),
            ));
        }
        Ok(AnchorSettlementOutcome::none())
    }
}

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
        self.list_for_work_keys(&[work_id.to_owned()]).await
    }

    pub async fn list_for_work_keys(
        &self,
        work_keys: &[String],
    ) -> Result<Vec<CrossChainReceipt>, SettlementError> {
        if work_keys.is_empty() {
            return Ok(Vec::new());
        }

        let rows = sqlx::query(
            r#"
            SELECT receipt_id, work_id, protocol, status, amount_minor_units,
                   currency, solana_tx_signature, source_tx_hash, recorded_at
            FROM cross_chain_receipts
            WHERE work_id = ANY($1)
            ORDER BY recorded_at ASC
            "#,
        )
        .bind(work_keys)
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

    async fn receipts_for_work_keys(&self, work_keys: &[String]) -> Vec<CrossChainReceipt> {
        match self.list_for_work_keys(work_keys).await {
            Ok(receipts) => receipts,
            Err(err) => {
                tracing::error!(
                    work_keys = ?work_keys,
                    error = %err,
                    "Failed to batch query cross_chain_receipts"
                );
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
            cctp_nonce: row.try_get::<Option<String>, _>("cctp_nonce").ok()??,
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
            INSERT INTO cctp_settlement_nonces (deterministic_nonce, status)
            VALUES ($1, 'reserved')
            ON CONFLICT (deterministic_nonce) DO NOTHING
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
            let existing = sqlx::query(
                "SELECT status, solana_tx_signature FROM cctp_settlement_nonces WHERE deterministic_nonce = $1",
            )
            .bind(nonce)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| CctpError::Transport(format!("postgres inspect nonce failed: {e}")))?;
            if let Some(row) = existing {
                let status: String = row.try_get("status").unwrap_or_default();
                if status == "reconciliation_required" {
                    let sig: Option<String> = row.try_get("solana_tx_signature").ok().flatten();
                    return Err(CctpError::ReconciliationRequired {
                        solana_tx_signature: sig,
                        reason: format!(
                            "CCTP nonce {nonce} is locked in reconciliation_required; reconcile on-chain status before retry"
                        ),
                    });
                }
            }
            return Err(CctpError::DuplicateNonce {
                nonce: nonce.to_owned(),
            });
        }
        Ok(())
    }

    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError> {
        let source_domain = i32::try_from(receipt.source_domain)
            .map_err(|_| CctpError::InvalidRequest("source_domain exceeds i32::MAX".into()))?;
        let destination_domain = i32::try_from(receipt.destination_domain)
            .map_err(|_| CctpError::InvalidRequest("destination_domain exceeds i32::MAX".into()))?;
        let amount = i64::try_from(receipt.amount_minor_units)
            .map_err(|_| CctpError::InvalidRequest("amount_minor_units exceeds i64::MAX".into()))?;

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
        .bind(&receipt.cctp_nonce)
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
            "DELETE FROM cctp_settlement_nonces WHERE deterministic_nonce = $1 AND status = 'reserved'",
        )
        .bind(nonce)
        .execute(&self.pool)
        .await;
    }

    async fn mark_reconciliation_required(
        &self,
        nonce: &str,
        solana_tx_signature: Option<&str>,
        _reason: &str,
    ) -> Result<(), CctpError> {
        sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (deterministic_nonce, status, solana_tx_signature)
            VALUES ($1, 'reconciliation_required', $2)
            ON CONFLICT (deterministic_nonce) DO UPDATE
            SET status = 'reconciliation_required',
                solana_tx_signature = COALESCE(EXCLUDED.solana_tx_signature, cctp_settlement_nonces.solana_tx_signature)
            WHERE cctp_settlement_nonces.status <> 'settled'
            "#,
        )
        .bind(nonce)
        .bind(solana_tx_signature)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            CctpError::Storage(format!(
                "postgres mark reconciliation_required failed for nonce {nonce}: {e}"
            ))
        })?;
        Ok(())
    }
}

/// PostgreSQL-backed durable Wormhole VAA replay guard store (`wormhole_consumed_vaas`).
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
            FROM wormhole_consumed_vaas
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
            INSERT INTO wormhole_consumed_vaas (vaa_hash, status)
            VALUES ($1, 'reserved')
            ON CONFLICT (vaa_hash) DO NOTHING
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
            let existing = sqlx::query(
                "SELECT status, solana_tx_signature FROM wormhole_consumed_vaas WHERE vaa_hash = $1",
            )
            .bind(vaa_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| WormholeNttError::Transport(format!("postgres inspect vaa failed: {e}")))?;
            if let Some(row) = existing {
                let status: String = row.try_get("status").unwrap_or_default();
                if status == "reconciliation_required" {
                    let sig: Option<String> = row.try_get("solana_tx_signature").ok().flatten();
                    return Err(WormholeNttError::ReconciliationRequired {
                        solana_tx_signature: sig,
                        reason: format!(
                            "VAA {vaa_hash} is locked in reconciliation_required; reconcile on-chain status before retry"
                        ),
                    });
                }
            }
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
            UPDATE wormhole_consumed_vaas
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
            "DELETE FROM wormhole_consumed_vaas WHERE vaa_hash = $1 AND status = 'reserved'",
        )
        .bind(vaa_hash)
        .execute(&self.pool)
        .await;
    }

    async fn mark_reconciliation_required(
        &self,
        vaa_hash: &str,
        solana_tx_signature: Option<&str>,
        _reason: &str,
    ) -> Result<(), WormholeNttError> {
        sqlx::query(
            r#"
            INSERT INTO wormhole_consumed_vaas (vaa_hash, status, solana_tx_signature)
            VALUES ($1, 'reconciliation_required', $2)
            ON CONFLICT (vaa_hash) DO UPDATE
            SET status = 'reconciliation_required',
                solana_tx_signature = COALESCE(EXCLUDED.solana_tx_signature, wormhole_consumed_vaas.solana_tx_signature)
            WHERE wormhole_consumed_vaas.status <> 'settled'
            "#,
        )
        .bind(vaa_hash)
        .bind(solana_tx_signature)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            WormholeNttError::Storage(format!(
                "postgres mark reconciliation_required failed for vaa {vaa_hash}: {e}"
            ))
        })?;
        Ok(())
    }
}

/// Configuration for live bridge relayers. Unconfigured protocols fail closed.
#[derive(Clone, Default)]
pub struct BridgeRelayerConfig {
    pub circle_iris_base_url: Option<String>,
    pub circle_executor_base_url: Option<String>,
    pub solana_rpc_url: Option<String>,
    pub wormhole_executor_base_url: Option<String>,
    pub wormhole_ntt_manager_program_id: Option<String>,
    pub wormhole_trusted_emitters: HashMap<u16, String>,
    pub wormhole_min_guardian_quorum: Option<usize>,
    pub wormhole_guardian_set_provider: Option<Arc<dyn GuardianSetProvider>>,
}

impl std::fmt::Debug for BridgeRelayerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgeRelayerConfig")
            .field("circle_iris_base_url", &self.circle_iris_base_url)
            .field("circle_executor_base_url", &self.circle_executor_base_url)
            .field("solana_rpc_url", &self.solana_rpc_url)
            .field(
                "wormhole_executor_base_url",
                &self.wormhole_executor_base_url,
            )
            .field(
                "wormhole_ntt_manager_program_id",
                &self.wormhole_ntt_manager_program_id,
            )
            .field(
                "wormhole_trusted_emitters_count",
                &self.wormhole_trusted_emitters.len(),
            )
            .field(
                "wormhole_min_guardian_quorum",
                &self.wormhole_min_guardian_quorum,
            )
            .field(
                "wormhole_guardian_set_provider_configured",
                &self.wormhole_guardian_set_provider.is_some(),
            )
            .finish()
    }
}

/// Durable PostgreSQL outbox dispatcher for non-custodial cross-chain bridge settlement.
///
/// Validates incoming `BridgeDispatchSpec` requests and enqueues idempotent rows into
/// `bridge_settlement_outbox` without holding Solana bridge signing keys. The standalone
/// `arkhe-bridge-relayer` daemon claims and settles queued rows asynchronously.
#[derive(Clone)]
pub struct DurableBridgeSettlementDispatcher {
    pool: PgPool,
    #[allow(dead_code)]
    solana_rpc: Option<Arc<RpcSolanaSettlement>>,
    cctp_relayer: Option<CctpRelayer>,
    ntt_relayer: Option<WormholeNttRelayer>,
    receipt_store: PgCrossChainReceiptStore,
}

impl DurableBridgeSettlementDispatcher {
    /// Creates a strictly non-custodial outbox dispatcher backed only by PostgreSQL.
    pub fn new_outbox(pool: PgPool) -> Self {
        let receipt_store = PgCrossChainReceiptStore::new(pool.clone());
        Self {
            pool,
            solana_rpc: None,
            cctp_relayer: None,
            ntt_relayer: None,
            receipt_store,
        }
    }

    pub fn from_config(
        pool: PgPool,
        solana_rpc: Option<Arc<RpcSolanaSettlement>>,
        config: &BridgeRelayerConfig,
    ) -> Result<Self, SettlementError> {
        let receipt_store = PgCrossChainReceiptStore::new(pool.clone());
        let live_rpc = solana_rpc.filter(|rpc| rpc.has_signer());

        let solana_rpc_url = config
            .solana_rpc_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let cctp_relayer = match (
            config
                .circle_iris_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            config
                .circle_executor_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            solana_rpc_url,
        ) {
            (Some(iris_url), Some(executor_url), Some(rpc_url)) => {
                let iris = CircleIrisClient::new(iris_url)
                    .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
                let solana_port =
                    ManagedCctpSolanaPort::new(ManagedCctpSolanaConfig::new(executor_url, rpc_url))
                        .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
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
            config.wormhole_min_guardian_quorum.filter(|&q| q > 0),
            config
                .wormhole_executor_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            solana_rpc_url,
            config
                .wormhole_ntt_manager_program_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            config.wormhole_guardian_set_provider.as_ref(),
        ) {
            (
                true,
                Some(quorum),
                Some(executor_url),
                Some(rpc_url),
                Some(ntt_program_id),
                Some(guardian_provider),
            ) => {
                let solana_port = ManagedWormholeExecutorPort::new(
                    ManagedWormholeExecutorConfig::new(executor_url, rpc_url, ntt_program_id),
                )
                .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
                let vaa_store = PgVaaReplayStore::new(pool.clone());
                Some(
                    WormholeNttRelayer::new(
                        Arc::new(solana_port),
                        Arc::new(vaa_store),
                        Arc::clone(guardian_provider),
                        config.wormhole_trusted_emitters.clone(),
                        quorum,
                    )
                    .with_settlement_enabled(true),
                )
            }
            _ => None,
        };

        Ok(Self {
            pool,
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
        let pool = receipt_store.pool.clone();
        Self {
            pool,
            solana_rpc,
            cctp_relayer,
            ntt_relayer,
            receipt_store,
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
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

/// Validates a cross-chain `BridgeDispatchSpec` before enqueuing into `bridge_settlement_outbox`.
pub fn validate_bridge_dispatch_spec(spec: &BridgeDispatchSpec) -> Result<(), SettlementError> {
    if spec.work_id.trim().is_empty() {
        return Err(SettlementError::InvalidBridgeSpec(
            "bridge work_id must not be empty".into(),
        ));
    }
    if spec.amount_minor_units == 0 {
        return Err(SettlementError::InvalidBridgeSpec(
            "bridge amount_minor_units must be positive".into(),
        ));
    }
    if spec.currency.trim().is_empty() {
        return Err(SettlementError::InvalidBridgeSpec(
            "bridge currency must not be empty".into(),
        ));
    }
    Pubkey::from_str(spec.recipient.trim()).map_err(|e| {
        SettlementError::InvalidBridgeSpec(format!("invalid Solana recipient pubkey: {e}"))
    })?;

    match spec.protocol {
        SettlementProtocol::SolanaNative => Err(SettlementError::InvalidBridgeSpec(
            "solana_native is not a cross-chain bridge outbox protocol".into(),
        )),
        SettlementProtocol::CircleCctp => {
            if spec
                .message_hash
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err(SettlementError::InvalidBridgeSpec(
                    "circle_cctp requires non-empty message_hash".into(),
                ));
            }
            if spec
                .source_tx_hash
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err(SettlementError::InvalidBridgeSpec(
                    "circle_cctp requires non-empty source_tx_hash".into(),
                ));
            }
            Ok(())
        }
        SettlementProtocol::WormholeNtt => {
            let raw_b64 = spec
                .raw_vaa_base64
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    SettlementError::InvalidBridgeSpec(
                        "wormhole_ntt requires non-empty raw_vaa_base64".into(),
                    )
                })?;
            base64::engine::general_purpose::STANDARD
                .decode(raw_b64)
                .map_err(|e| {
                    SettlementError::InvalidBridgeSpec(format!("invalid raw_vaa_base64: {e}"))
                })?;
            Ok(())
        }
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

        let idempotency_key = input.idempotency_key.trim();
        if idempotency_key.is_empty() {
            return Err(SettlementError::InvalidBridgeSpec(
                "bridge outbox requires non-empty idempotency_key".into(),
            ));
        }

        validate_bridge_dispatch_spec(&spec)?;

        let provenance_hash = spec
            .provenance_hash
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let c = input.content_hash.trim();
                (!c.is_empty()).then_some(c)
            })
            .or_else(|| {
                let e = input.evidence_hash.trim();
                (!e.is_empty()).then_some(e)
            })
            .ok_or_else(|| {
                SettlementError::InvalidBridgeSpec(
                    "bridge outbox requires non-empty provenance_hash, content_hash, or evidence_hash"
                        .into(),
                )
            })?;

        let payload = serde_json::to_value(&spec).map_err(|e| {
            SettlementError::InvalidBridgeSpec(format!("failed to serialize bridge spec: {e}"))
        })?;
        let protocol_str = spec.protocol.as_db_str();

        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_outbox (
                idempotency_key,
                protocol,
                status,
                work_id,
                content_hash,
                evidence_hash,
                provenance_hash,
                payload
            )
            VALUES ($1, $2, 'queued', $3, $4, $5, $6, $7)
            ON CONFLICT (idempotency_key, protocol) DO NOTHING
            "#,
        )
        .bind(idempotency_key)
        .bind(protocol_str)
        .bind(spec.work_id.trim())
        .bind(input.content_hash.trim())
        .bind(input.evidence_hash.trim())
        .bind(provenance_hash)
        .bind(payload)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            SettlementError::DispatchFailed(format!(
                "failed to enqueue bridge settlement outbox: {e}"
            ))
        })?;

        let outbox_id = format!("outbox:{protocol_str}:{idempotency_key}");
        Ok(AnchorSettlementOutcome::queued(spec.protocol, outbox_id))
    }
}

#[cfg(test)]
#[async_trait]
impl RoyaltyReceiptSource for DurableBridgeSettlementDispatcher {
    async fn receipts_for_work(&self, work_id: &str) -> Vec<CrossChainReceipt> {
        self.receipt_store.receipts_for_work(work_id).await
    }

    async fn receipts_for_work_keys(&self, work_keys: &[String]) -> Vec<CrossChainReceipt> {
        self.receipt_store.receipts_for_work_keys(work_keys).await
    }
}

#[cfg(test)]
#[async_trait]
impl RoyaltyReceiptSource for BridgeSettlementDispatcher {
    async fn receipts_for_work(&self, _work_id: &str) -> Vec<CrossChainReceipt> {
        Vec::new()
    }

    async fn receipts_for_work_keys(&self, _work_keys: &[String]) -> Vec<CrossChainReceipt> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};
    use circle_gateway::CctpBurnEvent;
    use ed25519_dalek::{Signer, SigningKey, Verifier};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    fn sample_record_hash() -> [u8; 32] {
        [0xab; 32]
    }

    fn encode_work_pda_bytes(
        authority: Pubkey,
        record_hash: [u8; 32],
        metadata_uri: &str,
        anchored_at_slot: u64,
        bump: u8,
    ) -> Vec<u8> {
        // Mirror Anchor's `8 + Work::INIT_SPACE` allocation (8 + 32 + 32 + 4 + 200 + 8 + 1 = 285).
        let mut buf = Vec::with_capacity(285);
        buf.extend_from_slice(&anchor_account_discriminator("Work"));
        let raw = RawWorkAccount {
            authority: authority.to_bytes(),
            record_hash,
            metadata_uri: metadata_uri.to_owned(),
            anchored_at_slot,
            bump,
        };
        buf.extend_from_slice(&borsh::to_vec(&raw).unwrap());
        buf.resize(285, 0u8);
        buf
    }

    #[test]
    fn default_program_id_matches_deployed_anchor_program() {
        assert_eq!(
            DEFAULT_SOLANA_PROGRAM_ID,
            "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY"
        );
        assert!(validate_solana_program_id(DEFAULT_SOLANA_PROGRAM_ID).is_ok());
    }

    #[test]
    fn validate_solana_program_id_rejects_placeholders_and_accepts_real_keys() {
        assert_eq!(
            validate_solana_program_id(DEFAULT_SOLANA_PROGRAM_ID).unwrap(),
            Pubkey::from_str("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY").unwrap()
        );

        let custom_key = Pubkey::new_from_array([0x42; 32]).to_string();
        assert!(validate_solana_program_id(&custom_key).is_ok());

        for invalid in [
            "",
            "   ",
            "not-base58-!!!",
            "ArkheVerify11111111111111111111111111111111",
            "11111111111111111111111111111111",
            "FakeAnchor111111111111111111111111111111111",
        ] {
            let err = validate_solana_program_id(invalid).unwrap_err();
            assert!(
                matches!(err, SettlementError::InvalidConfig(_)),
                "expected InvalidConfig for {invalid:?}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn prepare_anchor_transaction_builds_valid_unsigned_anchor_tx() {
        let blockhash = Hash::new_from_array([0x11; 32]);
        let blockhash_str = blockhash.to_string();
        let bh_for_rpc = blockhash_str.clone();

        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| {
                let bh = bh_for_rpc.clone();
                async move {
                    assert_eq!(req["method"], "getLatestBlockhash");
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "context": { "slot": 420_000 },
                            "value": {
                                "blockhash": bh,
                                "lastValidBlockHeight": 420_150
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

        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let creator_pubkey = Pubkey::new_from_array(signing_key.verifying_key().to_bytes());
        let record_hash = sample_record_hash();
        let record_hash_hex = hex::encode(record_hash);

        let settlement =
            RpcSolanaSettlement::new(format!("http://{addr}"), DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let prepared = settlement
            .prepare_anchor_transaction(SolanaAnchorRequest {
                request_id: Uuid::new_v4(),
                tenant_id: "tenant-creator".into(),
                evidence_hash: "e".repeat(64),
                content_hash: record_hash_hex.clone(),
                envelope_hash: None,
                creator_wallet: creator_pubkey.to_string(),
                metadata_uri: "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi"
                    .into(),
            })
            .await
            .unwrap()
            .expect("expected prepared unsigned transaction");

        assert_eq!(prepared.program_id, DEFAULT_SOLANA_PROGRAM_ID);
        assert_eq!(prepared.authority, creator_pubkey.to_string());
        assert_eq!(prepared.recent_blockhash, blockhash_str);
        assert_eq!(prepared.last_valid_block_height, 420_150);
        assert_eq!(prepared.slot, 420_000);

        let tx_bytes = base64::engine::general_purpose::STANDARD
            .decode(&prepared.unsigned_tx_base64)
            .unwrap();
        let (signatures, message) = deserialize_legacy_transaction(&tx_bytes).unwrap();
        assert_eq!(signatures.len(), 1);
        assert_eq!(signatures[0], [0u8; 64], "transaction must be unsigned");
        assert_eq!(message.header.num_required_signatures, 1);
        assert_eq!(message.recent_blockhash, blockhash);
        assert_eq!(message.account_keys[0], creator_pubkey);
        assert_eq!(message.instructions.len(), 1);

        let compiled = &message.instructions[0];
        let program_key = message.account_keys[usize::from(compiled.program_id_index)];
        assert_eq!(program_key.to_string(), DEFAULT_SOLANA_PROGRAM_ID);

        let (expected_pda, expected_bump) = derive_work_pda(&program_key, &record_hash);
        assert_eq!(prepared.work_pda, expected_pda.to_string());
        assert_eq!(prepared.work_bump, expected_bump);

        assert_eq!(compiled.accounts.len(), 3);
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[0])],
            expected_pda
        );
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[1])],
            creator_pubkey
        );
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[2])],
            system_program::ID
        );

        // Verify Anchor discriminator + Borsh arguments
        assert_eq!(
            &compiled.data[..8],
            &anchor_instruction_discriminator("anchor_record")
        );
        let decoded_args = AnchorRecordArgs::try_from_slice(&compiled.data[8..]).unwrap();
        assert_eq!(decoded_args.record_hash, record_hash);
        assert_eq!(
            decoded_args.metadata_uri,
            "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi"
        );

        // Verify creator wallet can sign the message bytes cleanly
        let message_bytes = message.serialize();
        let signature = signing_key.sign(&message_bytes);
        signing_key
            .verifying_key()
            .verify(&message_bytes, &signature)
            .unwrap();

        server.abort();
    }

    #[tokio::test]
    async fn verify_anchor_transaction_checks_signature_status_and_decodes_work_pda() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let authority = Pubkey::new_from_array([9u8; 32]);
        let record_hash = sample_record_hash();
        let (work_pda, bump) = derive_work_pda(&program_id, &record_hash);
        let pda_bytes = encode_work_pda_bytes(
            authority,
            record_hash,
            "arkhe://evidence/test",
            555_001,
            bump,
        );
        let pda_b64 = base64::engine::general_purpose::STANDARD.encode(&pda_bytes);
        let expected_pda_str = work_pda.to_string();
        let tx_sig = bs58::encode([0x42u8; 64]).into_string();

        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| {
                let pda_b64 = pda_b64.clone();
                let expected_pda_str = expected_pda_str.clone();
                async move {
                    match req["method"].as_str().unwrap_or("") {
                        "getSignatureStatuses" => Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "context": { "slot": 555_010 },
                                "value": [{
                                    "slot": 555_001,
                                    "confirmations": null,
                                    "err": null,
                                    "confirmationStatus": "finalized"
                                }]
                            }
                        })),
                        "getAccountInfo" => {
                            assert_eq!(req["params"][0], expected_pda_str);
                            assert_eq!(req["params"][1]["encoding"], "base64");
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": req["id"],
                                "result": {
                                    "context": { "slot": 555_010 },
                                    "value": {
                                        "data": [pda_b64, "base64"],
                                        "executable": false,
                                        "lamports": 2_000_000,
                                        "owner": DEFAULT_SOLANA_PROGRAM_ID,
                                        "rentEpoch": 0
                                    }
                                }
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

        let settlement =
            RpcSolanaSettlement::new(format!("http://{addr}"), DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let verified = settlement
            .verify_anchor_transaction(&tx_sig, &hex::encode(record_hash))
            .await
            .unwrap();

        assert_eq!(verified.tx_signature, tx_sig);
        assert_eq!(verified.confirmation_status, "finalized");
        assert_eq!(verified.work_pda, work_pda.to_string());
        assert_eq!(verified.authority, authority.to_string());
        assert_eq!(verified.metadata_uri, "arkhe://evidence/test");
        assert_eq!(verified.anchored_at_slot, 555_001);
        assert_eq!(verified.bump, bump);

        server.abort();
    }

    #[tokio::test]
    async fn get_royalty_settlement_derives_pda_decodes_borsh_and_returns_none_when_absent() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let authority = Pubkey::new_from_array([3u8; 32]);
        let present_hash = [0xaa; 32];
        let absent_hash = [0xbb; 32];
        let (present_pda, bump) = derive_work_pda(&program_id, &present_hash);
        let present_pda_str = present_pda.to_string();
        let pda_b64 = base64::engine::general_purpose::STANDARD.encode(encode_work_pda_bytes(
            authority,
            present_hash,
            "https://arkhe.example/c2pa/1",
            700_001,
            bump,
        ));

        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| {
                let present_pda_str = present_pda_str.clone();
                let pda_b64 = pda_b64.clone();
                async move {
                    assert_eq!(req["method"], "getAccountInfo");
                    assert_eq!(req["params"][1]["encoding"], "base64");
                    let requested = req["params"][0].as_str().unwrap();
                    if requested == present_pda_str {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "context": { "slot": 700_005 },
                                "value": {
                                    "data": [pda_b64, "base64"],
                                    "executable": false,
                                    "lamports": 2_000_000,
                                    "owner": DEFAULT_SOLANA_PROGRAM_ID,
                                    "rentEpoch": 0
                                }
                            }
                        }))
                    } else {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "context": { "slot": 700_005 },
                                "value": null
                            }
                        }))
                    }
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let settlement =
            RpcSolanaSettlement::new(format!("http://{addr}"), DEFAULT_SOLANA_PROGRAM_ID).unwrap();

        let found = settlement
            .get_royalty_settlement(&hex::encode(present_hash))
            .await
            .unwrap()
            .expect("expected decoded Work PDA");
        assert_eq!(found.account_address, present_pda.to_string());
        assert_eq!(found.state, "anchored");
        assert!(found.tx_signature.is_none());
        assert_eq!(
            found.authority.as_deref(),
            Some(authority.to_string().as_str())
        );
        assert_eq!(
            found.metadata_uri.as_deref(),
            Some("https://arkhe.example/c2pa/1")
        );
        assert_eq!(found.anchored_at_slot, Some(700_001));

        let missing = settlement
            .get_royalty_settlement(&hex::encode(absent_hash))
            .await
            .unwrap();
        assert!(missing.is_none());

        server.abort();
    }

    #[tokio::test]
    async fn get_royalty_settlement_fails_closed_on_wrong_owner_or_bad_discriminator() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let hash_wrong_owner = [0x11; 32];
        let hash_bad_disc = [0x22; 32];
        let (pda_wrong_owner, bump_a) = derive_work_pda(&program_id, &hash_wrong_owner);
        let pda_wrong_owner_str = pda_wrong_owner.to_string();

        let valid_b64 = base64::engine::general_purpose::STANDARD.encode(encode_work_pda_bytes(
            Pubkey::new_from_array([5u8; 32]),
            hash_wrong_owner,
            "arkhe://evidence/a",
            10,
            bump_a,
        ));
        let bad_disc_b64 = base64::engine::general_purpose::STANDARD.encode(vec![0xffu8; 285]);

        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| {
                let pda_wrong_owner_str = pda_wrong_owner_str.clone();
                let valid_b64 = valid_b64.clone();
                let bad_disc_b64 = bad_disc_b64.clone();
                async move {
                    let requested = req["params"][0].as_str().unwrap();
                    if requested == pda_wrong_owner_str {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "context": { "slot": 100 },
                                "value": {
                                    "data": [valid_b64, "base64"],
                                    "owner": system_program::ID.to_string()
                                }
                            }
                        }))
                    } else {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "context": { "slot": 100 },
                                "value": {
                                    "data": [bad_disc_b64, "base64"],
                                    "owner": DEFAULT_SOLANA_PROGRAM_ID
                                }
                            }
                        }))
                    }
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let settlement =
            RpcSolanaSettlement::new(format!("http://{addr}"), DEFAULT_SOLANA_PROGRAM_ID).unwrap();

        assert!(matches!(
            settlement
                .get_royalty_settlement(&hex::encode(hash_wrong_owner))
                .await,
            Err(SettlementError::InvalidAccount(_))
        ));
        assert!(matches!(
            settlement
                .get_royalty_settlement(&hex::encode(hash_bad_disc))
                .await,
            Err(SettlementError::InvalidAccount(_))
        ));

        server.abort();
    }

    #[tokio::test]
    async fn bridge_dispatcher_fails_closed_without_synthesizing_receipts() {
        let dispatcher = BridgeSettlementDispatcher::new();
        let err = dispatcher
            .anchor_and_dispatch(AnchorSettlementInput {
                work_id: "work-bridge-1".into(),
                content_hash: "a".repeat(64),
                evidence_hash: "b".repeat(64),
                idempotency_key: "idem-bridge-1".into(),
                bridge: Some(BridgeDispatchSpec {
                    protocol: SettlementProtocol::CircleCctp,
                    work_id: "work-bridge-1".into(),
                    amount_minor_units: 1_000_000,
                    currency: "USDC".into(),
                    source_chain_id: 0,
                    destination_chain_id: 5,
                    recipient: "So11111111111111111111111111111111111111112".into(),
                    source_tx_hash: None,
                    bridge_nonce: 1,
                    splits: vec![],
                    ntt_mode: None,
                    message_hash: None,
                    message_bytes_hex: None,
                    raw_vaa_base64: None,
                    provenance_hash: None,
                }),
            })
            .await
            .unwrap_err();

        assert!(matches!(err, SettlementError::BridgeDispatchUnsupported(_)));
        assert!(dispatcher
            .receipts_for_work("work-bridge-1")
            .await
            .is_empty());
    }

    #[test]
    fn mmr_inclusion_and_settle_with_mmr_proof_instructions_match_anchor_layout() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let payer = Pubkey::new_from_array([1u8; 32]);
        let recipient = Pubkey::new_from_array([2u8; 32]);
        let record_hash = [0x55u8; 32];
        let settlement_id = [0x88u8; 32];
        let amount = 250_000_000u64;
        let expiry_slot = 750_000u64;
        let proof = MmrInclusionProofArgs {
            leaf_index: 2,
            total_leaves: 7,
            siblings: vec![[0x11u8; 32]],
            left_peaks: vec![[0x22u8; 32]],
            right_peaks: vec![[0x33u8; 32]],
        };

        let (expected_checkpoint, _) = derive_checkpoint_pda(&program_id);
        let (expected_work, _) = derive_work_pda(&program_id, &record_hash);
        let (expected_receipt, _) = derive_receipt_pda(&program_id, &settlement_id);
        let instructions_sysvar = Pubkey::from_str(INSTRUCTIONS_SYSVAR_ID_STR).unwrap();

        let verify_ix =
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &proof).unwrap();
        assert_eq!(verify_ix.program_id, program_id);
        assert_eq!(
            verify_ix.accounts,
            vec![AccountMeta::new_readonly(expected_checkpoint, false)]
        );
        assert_eq!(
            &verify_ix.data[..8],
            &anchor_discriminator("global", "verify_mmr_inclusion")
        );
        assert_eq!(&verify_ix.data[8..40], &record_hash);
        let decoded_verify_proof = MmrInclusionProofArgs::try_from_slice(&verify_ix.data[40..])
            .expect("verify_mmr_inclusion proof must Borsh-deserialize");
        assert_eq!(decoded_verify_proof, proof);

        let settle_ix = build_settle_royalty_with_mmr_proof_instruction(
            &program_id,
            &payer,
            &recipient,
            record_hash,
            amount,
            settlement_id,
            expiry_slot,
            &proof,
        )
        .unwrap();
        assert_eq!(settle_ix.program_id, program_id);
        assert_eq!(
            settle_ix.accounts,
            vec![
                AccountMeta::new_readonly(expected_checkpoint, false),
                AccountMeta::new_readonly(expected_work, false),
                AccountMeta::new(expected_receipt, false),
                AccountMeta::new(payer, true),
                AccountMeta::new(recipient, false),
                AccountMeta::new_readonly(instructions_sysvar, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            ]
        );
        assert_eq!(
            &settle_ix.data[..8],
            &anchor_discriminator("global", "settle_royalty_with_mmr_proof")
        );
        assert_eq!(&settle_ix.data[8..40], &record_hash);
        assert_eq!(&settle_ix.data[40..48], &amount.to_le_bytes());
        assert_eq!(&settle_ix.data[48..80], &settlement_id);
        assert_eq!(&settle_ix.data[80..88], &expiry_slot.to_le_bytes());
        let decoded_settle_proof = MmrInclusionProofArgs::try_from_slice(&settle_ix.data[88..])
            .expect("settle_royalty_with_mmr_proof proof must Borsh-deserialize");
        assert_eq!(decoded_settle_proof, proof);

        // Bounds check: out-of-bounds leaf_index rejected
        let oob = MmrInclusionProofArgs {
            leaf_index: 7,
            total_leaves: 7,
            siblings: vec![],
            left_peaks: vec![],
            right_peaks: vec![],
        };
        assert!(matches!(
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &oob),
            Err(SettlementError::InvalidBridgeSpec(_))
        ));

        // Bounds check: depth > MAX_MMR_PROOF_DEPTH rejected
        let oversized = MmrInclusionProofArgs {
            siblings: vec![[0x11u8; 32]; MAX_MMR_PROOF_DEPTH + 1],
            ..proof.clone()
        };
        assert!(matches!(
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &oversized),
            Err(SettlementError::InvalidBridgeSpec(_))
        ));

        // Bounds check: combined hashes > MAX_MMR_SINGLE_TX_HASHES rejected
        let combined_oversized = MmrInclusionProofArgs {
            siblings: vec![[0x11u8; 32]; 16],
            left_peaks: vec![[0x22u8; 32]; MAX_MMR_SINGLE_TX_HASHES - 15],
            right_peaks: vec![],
            ..proof
        };
        assert!(matches!(
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &combined_oversized),
            Err(SettlementError::InvalidBridgeSpec(_))
        ));
    }

    #[test]
    fn mmr_builders_and_legacy_serializer_enforce_1232_byte_packet_limit() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let payer = Pubkey::new_from_array([1u8; 32]);
        let recipient = Pubkey::new_from_array([2u8; 32]);
        let record_hash = [0x55u8; 32];
        let settlement_id = [0x88u8; 32];
        let amount = 250_000_000u64;
        let expiry_slot = 750_000u64;

        let make_proof = |hash_count: usize| MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: 1u64 << 31,
            siblings: vec![[0x11u8; 32]; hash_count],
            left_peaks: vec![],
            right_peaks: vec![],
        };

        // verify_mmr_inclusion: 30 hashes fits in 1231 bytes (<= 1232); 31 hashes is rejected.
        let verify_30 =
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &make_proof(30))
                .expect("30-hash verify_mmr_inclusion must fit within 1232 bytes");
        let verify_30_len = validate_solana_tx_packet_size(
            std::slice::from_ref(&verify_30),
            &payer,
            "verify_mmr_inclusion",
            None,
        )
        .unwrap();
        assert_eq!(verify_30_len, 1231);
        assert!(verify_30_len <= SOLANA_TX_PACKET_LIMIT_BYTES);

        let verify_31_err =
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &make_proof(31))
                .expect_err("31-hash verify_mmr_inclusion must be rejected");
        assert!(matches!(
            verify_31_err,
            SettlementError::InvalidBridgeSpec(_)
        ));

        // settle_royalty_with_mmr_proof (distinct payer & recipient = 9 accounts):
        // 13 hashes fits in 1209 bytes (<= 1232); 14 hashes (1241 bytes) and 15 hashes (1273 bytes)
        // must fail closed with the serialized size and 2-transaction split guidance.
        let settle_13 = build_settle_royalty_with_mmr_proof_instruction(
            &program_id,
            &payer,
            &recipient,
            record_hash,
            amount,
            settlement_id,
            expiry_slot,
            &make_proof(13),
        )
        .expect("13-hash settle_royalty_with_mmr_proof must fit within 1232 bytes");
        let ed25519_ix = build_ed25519_voucher_instruction(
            &Pubkey::new_from_array([0xeeu8; 32]),
            &[0u8; 64],
            &[0u8; ROYALTY_VOUCHER_MESSAGE_LEN],
        )
        .unwrap();
        let settle_13_len = validate_solana_tx_packet_size(
            &[ed25519_ix.clone(), settle_13],
            &payer,
            "settle_royalty_with_mmr_proof",
            None,
        )
        .unwrap();
        assert_eq!(settle_13_len, 1209);

        for (hashes, expected_bytes) in [(14usize, "1241 bytes"), (15usize, "1273 bytes")] {
            let err = build_settle_royalty_with_mmr_proof_instruction(
                &program_id,
                &payer,
                &recipient,
                record_hash,
                amount,
                settlement_id,
                expiry_slot,
                &make_proof(hashes),
            )
            .expect_err("oversized settle_royalty_with_mmr_proof must be rejected");
            match err {
                SettlementError::InvalidBridgeSpec(msg) => {
                    assert!(
                        msg.contains(expected_bytes),
                        "expected serialized size {expected_bytes} in error: {msg}"
                    );
                    assert!(msg.contains("1232"), "expected 1232 limit in error: {msg}");
                    assert!(
                        msg.contains("verify_mmr_inclusion") && msg.contains("settle_royalty"),
                        "expected 2-transaction split guidance in error: {msg}"
                    );
                }
                other => panic!("expected InvalidBridgeSpec, got {other:?}"),
            }
        }

        // When payer == recipient (8 accounts), 14 hashes fits (1209 bytes) and 15 hashes (1241 bytes) fails.
        let settle_same_acct_14 = build_settle_royalty_with_mmr_proof_instruction(
            &program_id,
            &payer,
            &payer,
            record_hash,
            amount,
            settlement_id,
            expiry_slot,
            &make_proof(14),
        )
        .expect("14-hash settle with payer == recipient must fit in 1209 bytes");
        assert_eq!(
            validate_solana_tx_packet_size(
                &[ed25519_ix, settle_same_acct_14],
                &payer,
                "settle_royalty_with_mmr_proof",
                None,
            )
            .unwrap(),
            1209
        );
        assert!(matches!(
            build_settle_royalty_with_mmr_proof_instruction(
                &program_id,
                &payer,
                &payer,
                record_hash,
                amount,
                settlement_id,
                expiry_slot,
                &make_proof(15),
            ),
            Err(SettlementError::InvalidBridgeSpec(_))
        ));

        // Defensive check in sign_and_serialize_legacy_transaction rejects > 1232-byte packets.
        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let oversized_ix = Instruction {
            program_id,
            accounts: vec![],
            data: vec![0xabu8; SOLANA_TX_PACKET_LIMIT_BYTES],
        };
        let serialize_err =
            sign_and_serialize_legacy_transaction(&[oversized_ix], &signing_key, Hash::default())
                .expect_err("sign_and_serialize_legacy_transaction must reject > 1232-byte tx");
        assert!(matches!(
            serialize_err,
            SettlementError::InvalidBridgeSpec(msg) if msg.contains("1232")
        ));
    }

    #[tokio::test]
    async fn settlement_anchor_port_seam_dispatches_cctp_ntt_and_fails_closed_when_disabled() {
        let mut mock_port = MockSettlementAnchorPort::new();
        mock_port
            .expect_anchor_and_dispatch()
            .times(1)
            .returning(|input| {
                let protocol = input
                    .bridge
                    .as_ref()
                    .map(|b| b.protocol)
                    .unwrap_or(SettlementProtocol::SolanaNative);
                Ok(AnchorSettlementOutcome::queued(
                    protocol,
                    "outbox:circle_cctp:idem-seam-1",
                ))
            });

        let port: Arc<dyn SettlementAnchorPort> = Arc::new(mock_port);
        let outcome = port
            .anchor_and_dispatch(AnchorSettlementInput {
                work_id: "work-seam-1".into(),
                content_hash: "a".repeat(64),
                evidence_hash: "b".repeat(64),
                idempotency_key: "idem-seam-1".into(),
                bridge: Some(BridgeDispatchSpec {
                    protocol: SettlementProtocol::CircleCctp,
                    work_id: "work-seam-1".into(),
                    amount_minor_units: 1_500_000,
                    currency: "USDC".into(),
                    source_chain_id: 0,
                    destination_chain_id: 5,
                    recipient: "So11111111111111111111111111111111111111112".into(),
                    source_tx_hash: Some("0xaaa".into()),
                    bridge_nonce: 11,
                    splits: vec![],
                    ntt_mode: None,
                    message_hash: Some("0xbbb".into()),
                    message_bytes_hex: None,
                    raw_vaa_base64: None,
                    provenance_hash: None,
                }),
            })
            .await
            .unwrap();
        assert_eq!(outcome.bridge_status.as_deref(), Some("queued"));
        assert_eq!(
            outcome.bridge_protocol,
            Some(SettlementProtocol::CircleCctp)
        );
        assert_eq!(
            outcome.bridge_receipt_id.as_deref(),
            Some("outbox:circle_cctp:idem-seam-1")
        );

        let disabled: Arc<dyn SettlementAnchorPort> = Arc::new(NoopSettlementAnchor);
        let none_outcome = disabled
            .anchor_and_dispatch(AnchorSettlementInput {
                work_id: "work-seam-none".into(),
                content_hash: "a".repeat(64),
                evidence_hash: "b".repeat(64),
                idempotency_key: "idem-seam-none".into(),
                bridge: None,
            })
            .await
            .unwrap();
        assert_eq!(none_outcome, AnchorSettlementOutcome::none());

        for protocol in [
            SettlementProtocol::CircleCctp,
            SettlementProtocol::WormholeNtt,
        ] {
            let err = disabled
                .anchor_and_dispatch(AnchorSettlementInput {
                    work_id: "work-seam-disabled".into(),
                    content_hash: "a".repeat(64),
                    evidence_hash: "b".repeat(64),
                    idempotency_key: "idem-seam-disabled".into(),
                    bridge: Some(BridgeDispatchSpec {
                        protocol,
                        work_id: "work-seam-disabled".into(),
                        amount_minor_units: 100,
                        currency: "USDC".into(),
                        source_chain_id: 0,
                        destination_chain_id: 5,
                        recipient: "So11111111111111111111111111111111111111112".into(),
                        source_tx_hash: Some("0x111".into()),
                        bridge_nonce: 1,
                        splits: vec![],
                        ntt_mode: None,
                        message_hash: Some("0x222".into()),
                        message_bytes_hex: None,
                        raw_vaa_base64: None,
                        provenance_hash: None,
                    }),
                })
                .await
                .unwrap_err();
            assert!(matches!(err, SettlementError::BridgeDispatchUnsupported(_)));
        }
    }

    #[tokio::test]
    async fn managed_bridge_ports_delegate_to_executors_and_confirm_on_solana_rpc() {
        use axum::routing::post;
        use axum::{Json, Router};
        use circle_gateway::{
            ManagedCctpSolanaConfig, ManagedCctpSolanaPort,
            SolanaSettlementPort as CctpSolanaSettlementPort,
        };
        use serde_json::{json, Value};
        use tokio::net::TcpListener;
        use wormhole_ntt::{
            ManagedWormholeExecutorConfig, ManagedWormholeExecutorPort, NttRoyaltyPayload,
            SolanaNttPort, VerifiedVaa,
        };

        let ntt_program_id = bs58::encode([0x4Eu8; 32]).into_string();
        let ntt_program_id_for_rpc = ntt_program_id.clone();

        let app = Router::new()
            .route(
                "/v2/cctp/execute",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body["source_domain"], json!(3));
                    assert_eq!(body["destination_domain"], json!(5));
                    Json::<Value>(json!({
                        "solana_tx_signature": "5managedCctpSig1111111111111111111111111111"
                    }))
                }),
            )
            .route(
                "/v1/ntt/execute",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body["emitter_chain"], json!(23));
                    Json::<Value>(json!({
                        "solana_tx_signature": "5managedNttSig22222222222222222222222222222",
                        "ntt_state_account": "NttState11111111111111111111111111111111111"
                    }))
                }),
            )
            .route(
                "/solana-rpc",
                post(move |Json(req): Json<Value>| {
                    let owner = ntt_program_id_for_rpc.clone();
                    async move {
                        let id = req.get("id").cloned().unwrap_or(json!(1));
                        match req.get("method").and_then(Value::as_str).unwrap_or("") {
                            "getSignatureStatuses" => Json::<Value>(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "context": { "slot": 100 },
                                    "value": [{
                                        "slot": 100,
                                        "confirmations": 1,
                                        "err": null,
                                        "confirmationStatus": "confirmed"
                                    }]
                                }
                            })),
                            "getAccountInfo" => Json::<Value>(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "context": { "slot": 100 },
                                    "value": {
                                        "data": ["", "base64"],
                                        "executable": false,
                                        "lamports": 1_000_000,
                                        "owner": owner,
                                        "rentEpoch": 0
                                    }
                                }
                            })),
                            other => panic!("unexpected Solana RPC method: {other}"),
                        }
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let base = format!("http://{addr}");
        let rpc_url = format!("{base}/solana-rpc");

        let cctp_port = ManagedCctpSolanaPort::new(
            ManagedCctpSolanaConfig::new(&base, &rpc_url).with_polling(Duration::from_millis(5), 3),
        )
        .unwrap();
        let burn_event = CctpBurnEvent {
            work_id: "work-contract-cctp".into(),
            provenance_hash: "aa".repeat(32),
            source_domain: 3,
            destination_domain: 5,
            cctp_nonce: "11".repeat(32),
            source_tx_hash: "0xdeadbeef".into(),
            amount_minor_units: 500_000,
            mint_recipient: "So11111111111111111111111111111111111111112".into(),
            message_bytes: vec![1, 2, 3, 4],
            message_hash: "0x22".into(),
        };
        let cctp_sig = cctp_port
            .mint_and_settle(&burn_event, "0xabcd", "nonce-cctp-1")
            .await
            .expect("managed CCTP port should succeed");
        assert_eq!(cctp_sig, "5managedCctpSig1111111111111111111111111111");

        let ntt_port = ManagedWormholeExecutorPort::new(
            ManagedWormholeExecutorConfig::new(&base, &rpc_url, &ntt_program_id)
                .with_polling(Duration::from_millis(5), 3),
        )
        .unwrap();
        let vaa = VerifiedVaa {
            version: 1,
            guardian_set_index: 4,
            signature_count: 13,
            timestamp: 1_700_000_000,
            nonce: 1,
            emitter_chain: 23,
            emitter_address: "bb".repeat(32),
            sequence: 9,
            consistency_level: 1,
            vaa_hash: "cc".repeat(32),
            payload: NttRoyaltyPayload {
                work_id: "work-contract-ntt".into(),
                provenance_hash: "aa".repeat(32),
                amount_minor_units: 750_000,
                recipient: "So11111111111111111111111111111111111111112".into(),
                mode: NttMode::Locking,
            },
        };
        let ntt_sig = ntt_port
            .complete_ntt_settlement(&vaa, "nonce-ntt-1")
            .await
            .expect("managed NTT port should succeed");
        assert_eq!(ntt_sig, "5managedNttSig22222222222222222222222222222");
    }

    #[tokio::test]
    async fn dispatcher_uses_managed_bridge_ports_and_live_guardian_set() {
        use wormhole_ntt::GuardianSet;

        struct LiveGuardianProvider;

        #[async_trait]
        impl GuardianSetProvider for LiveGuardianProvider {
            async fn get_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
                Ok(GuardianSet::new(index, vec![[0x11u8; 20]]))
            }
        }

        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://postgres:postgres@127.0.0.1:5432/arkhe_seam_managed")
            .unwrap();
        let ntt_program_id = bs58::encode([0x4Eu8; 32]).into_string();
        let mut trusted_emitters = HashMap::new();
        trusted_emitters.insert(23u16, "aa".repeat(32));

        // 1. With managed executor URLs + live GuardianSetProvider and NO SOL signer (`solana_rpc: None`),
        //    both CCTP and Wormhole NTT relayers must be enabled.
        let full_config = BridgeRelayerConfig {
            circle_iris_base_url: Some("https://iris-api.circle.com".into()),
            circle_executor_base_url: Some("https://cctp-executor.arkhe.test".into()),
            solana_rpc_url: Some("https://api.mainnet-beta.solana.com".into()),
            wormhole_executor_base_url: Some("https://wormhole-executor.arkhe.test".into()),
            wormhole_ntt_manager_program_id: Some(ntt_program_id.clone()),
            wormhole_trusted_emitters: trusted_emitters.clone(),
            wormhole_min_guardian_quorum: Some(13),
            wormhole_guardian_set_provider: Some(Arc::new(LiveGuardianProvider)),
        };
        let dispatcher =
            DurableBridgeSettlementDispatcher::from_config(pool.clone(), None, &full_config)
                .expect("managed bridge config should initialize without SOL signer");
        assert!(
            dispatcher.cctp_enabled(),
            "CCTP relayer must be enabled via ManagedCctpSolanaPort without SOL signer"
        );
        assert!(
            dispatcher.wormhole_ntt_enabled(),
            "Wormhole NTT relayer must be enabled via ManagedWormholeExecutorPort + live GuardianSetProvider"
        );

        // 2. Without a live GuardianSetProvider, Wormhole NTT must fail closed (never fall back to StaticGuardianSetProvider::default()).
        let missing_guardian_cfg = BridgeRelayerConfig {
            wormhole_guardian_set_provider: None,
            ..full_config.clone()
        };
        let no_guardian_dispatcher = DurableBridgeSettlementDispatcher::from_config(
            pool.clone(),
            None,
            &missing_guardian_cfg,
        )
        .expect("missing guardian set provider should fail closed cleanly");
        assert!(
            !no_guardian_dispatcher.wormhole_ntt_enabled(),
            "Wormhole NTT must fail closed when wormhole_guardian_set_provider is None"
        );

        // 3. Without a managed CCTP executor URL, CCTP must fail closed.
        let missing_cctp_exec_cfg = BridgeRelayerConfig {
            circle_executor_base_url: None,
            ..full_config
        };
        let no_cctp_dispatcher =
            DurableBridgeSettlementDispatcher::from_config(pool, None, &missing_cctp_exec_cfg)
                .expect("missing CCTP executor URL should fail closed cleanly");
        assert!(
            !no_cctp_dispatcher.cctp_enabled(),
            "CCTP must fail closed when circle_executor_base_url is None"
        );
    }

    #[test]
    fn mmr_checkpoint_layout_matches_arkhe_verify() {
        let authority = Pubkey::new_from_array([0x11u8; 32]);
        let pending_authority = Pubkey::new_from_array([0x22u8; 32]);
        let root = [0x33u8; 32];
        let slh_dsa_root_commitment = [0xabu8; 32];
        let mut root_history = [[0u8; 32]; MMR_ROOT_HISTORY_LEN];
        root_history[0] = root;

        let layout = MmrRootCheckpointAccountLayout {
            authority,
            pending_authority,
            root,
            leaf_count: 7,
            updated_at_slot: 123_456,
            root_history,
            root_history_index: 1,
            root_history_len: 1,
            slh_dsa_root_commitment,
            bump: 254,
            emergency_rotation_epoch: 0,
            emergency_verifier_program: Pubkey::default(),
            pending_verifier_program: Pubkey::default(),
            verifier_activation_slot: 0,
        };

        let encoded = borsh::to_vec(&layout).expect("serialize MmrRootCheckpointAccountLayout");
        assert_eq!(encoded.len(), MMR_ROOT_CHECKPOINT_INIT_SPACE);
        assert_eq!(8 + encoded.len(), MMR_ROOT_CHECKPOINT_ACCOUNT_LEN);
        assert_eq!(MMR_ROOT_CHECKPOINT_ACCOUNT_LEN, 747);

        let decoded: MmrRootCheckpointAccountLayout =
            borsh::from_slice(&encoded).expect("deserialize MmrRootCheckpointAccountLayout");
        assert_eq!(decoded, layout);

        // Cross-check the on-chain program source to catch layout drift or STARK stub reintroduction.
        let program_src_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs/arkhe-verify/src/lib.rs");
        let program_src = std::fs::read_to_string(&program_src_path)
            .expect("read programs/arkhe-verify/src/lib.rs");
        assert!(
            program_src.contains("assert_eq!(MmrRootCheckpoint::INIT_SPACE, 739);"),
            "arkhe-verify MmrRootCheckpoint::INIT_SPACE diverged from settlement.rs (739 bytes)"
        );
        assert!(
            program_src.contains("pub slh_dsa_root_commitment: [u8; 32],"),
            "arkhe-verify MmrRootCheckpoint must retain Phase 1 slh_dsa_root_commitment"
        );
        assert!(
            program_src.contains("pub emergency_verifier_program: Pubkey,"),
            "arkhe-verify MmrRootCheckpoint must retain fail-closed emergency_verifier_program"
        );
        for forbidden in [
            "compute_compact_stark_binding_tag",
            "SLH_DSA_STARK_FRI_BIND_DOMAIN",
            "configure_slh_dsa_emergency_root",
            "stark_emergency_enabled",
        ] {
            assert!(
                !program_src.contains(forbidden),
                "arkhe-verify must not reintroduce forgeable STARK stub symbol: {forbidden}"
            );
        }
    }
}
