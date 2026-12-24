//! Solana settlement Borsh/Anchor codecs, discriminators, PDA derivations,
//! instruction builders, keypair parsing, and legacy transaction serialization.

use crate::settlement::SettlementError;
use borsh::{BorshDeserialize, BorshSerialize};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use std::path::Path;
use std::str::FromStr;
use zeroize::Zeroize;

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

/// Separador de domínio para vouchers canônicos Ed25519 de liquidação de royalties (v2).
pub const ROYALTY_VOUCHER_DOMAIN_V2: &[u8; 16] = b"ARKHE-ROYALTY-V2";

/// Modo fechado de liquidação de royalties codificado no byte 160 do voucher v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum RoyaltySettlementMode {
    /// Liquidação direta (`settle_royalty`, sem prova MMR inline).
    Direct = 0x00,
    /// Liquidação com prova de inclusão MMR obrigatória (`settle_royalty_with_mmr_proof`).
    MmrProof = 0x01,
}

impl RoyaltySettlementMode {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Comprimento exato em bytes da mensagem canônica v2 do voucher de liquidação de royalties:
/// 16 (domain) + 32 (program_id) + 32 (record_hash) + 32 (recipient) + 8 (amount)
/// + 32 (settlement_id) + 8 (expiry_slot) + 1 (settlement_mode) = 161 bytes.
pub const ROYALTY_VOUCHER_MESSAGE_LEN: usize = 161;

/// Separador de domínio de 16 bytes (`"ARKHE-ANCHOR-V1\0"`) para pré-autorização Ed25519 de `anchor_record`.
pub const ANCHOR_AUTH_DOMAIN: &[u8; 16] = b"ARKHE-ANCHOR-V1\0";

/// Comprimento exato em bytes da mensagem canônica de pré-autorização de ancoragem:
/// 16 (domain) + 32 (program_id) + 32 (record_hash) + 32 (authority) + 8 (expiry_slot) = 120 bytes.
pub const ANCHOR_AUTH_MESSAGE_LEN: usize = 120;

/// Comprimento do cabeçalho de uma instrução inline `Ed25519SigVerify` (2 B + 14 B de offsets).
const ED25519_HEADER_LEN: usize = 16;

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

/// Derives the deterministic `RoyaltyReceipt` PDA (`[b"receipt", settlement_id]`).
pub fn derive_receipt_pda(program_id: &Pubkey, settlement_id: &[u8; 32]) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[RECEIPT_SEED, settlement_id.as_ref()], program_id)
}

/// Derives the singleton `MmrRootCheckpoint` PDA (`[b"mmr_root"]`).
pub fn derive_checkpoint_pda(program_id: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[MMR_ROOT_SEED], program_id)
}

#[derive(Debug, Clone, BorshSerialize, BorshDeserialize)]
pub(crate) struct AnchorRecordArgs {
    pub(crate) record_hash: [u8; 32],
    pub(crate) metadata_uri: String,
    pub(crate) expiry_slot: u64,
}

#[derive(Debug, Clone, BorshSerialize, BorshDeserialize)]
pub(crate) struct RawWorkAccount {
    pub(crate) authority: [u8; 32],
    pub(crate) record_hash: [u8; 32],
    pub(crate) metadata_uri: String,
    pub(crate) anchored_at_slot: u64,
    pub(crate) bump: u8,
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

/// Constrói a instrução Anchor `anchor_record` com 5 contas (`checkpoint`, `work`, `authority`,
/// `instructions_sysvar`, `system_program`) e `expiry_slot: u64`, alinhada a `programs/arkhe-verify/src/lib.rs`.
pub fn build_anchor_record_instruction(
    program_id: &Pubkey,
    authority: &Pubkey,
    record_hash: [u8; 32],
    metadata_uri: &str,
    expiry_slot: u64,
) -> Result<(Instruction, Pubkey, u8), SettlementError> {
    if record_hash == [0u8; 32] {
        return Err(SettlementError::InvalidWorkKey(
            "record_hash must not be all zeroes".into(),
        ));
    }
    let normalized_uri = validate_metadata_uri(metadata_uri)?;
    let instructions_sysvar_id = Pubkey::from_str(INSTRUCTIONS_SYSVAR_ID_STR)
        .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
    let (checkpoint_pda, _) = derive_checkpoint_pda(program_id);
    let (work_pda, bump) = derive_work_pda(program_id, &record_hash);

    let mut data = Vec::with_capacity(8 + 32 + 4 + normalized_uri.len() + 8);
    data.extend_from_slice(&anchor_instruction_discriminator("anchor_record"));
    let args = AnchorRecordArgs {
        record_hash,
        metadata_uri: normalized_uri,
        expiry_slot,
    };
    let encoded_args = borsh::to_vec(&args).map_err(|e| {
        SettlementError::InvalidAnchorInput(format!("failed to borsh-encode anchor_record: {e}"))
    })?;
    data.extend_from_slice(&encoded_args);

    let ix = Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new_readonly(checkpoint_pda, false),
            AccountMeta::new(work_pda, false),
            AccountMeta::new(*authority, true),
            AccountMeta::new_readonly(instructions_sysvar_id, false),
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

/// Constrói a mensagem canônica v2 de 161 bytes assinada por `checkpoint.authority` para
/// liquidação de royalties com byte explícito de modo (`Direct = 0x00` ou `MmrProof = 0x01`).
pub fn build_settlement_voucher_message(
    program_id: &Pubkey,
    record_hash: &[u8; 32],
    recipient: &Pubkey,
    amount: u64,
    settlement_id: &[u8; 32],
    expiry_slot: u64,
    settlement_mode: RoyaltySettlementMode,
) -> [u8; ROYALTY_VOUCHER_MESSAGE_LEN] {
    let mut message = [0u8; ROYALTY_VOUCHER_MESSAGE_LEN];
    message[0..16].copy_from_slice(ROYALTY_VOUCHER_DOMAIN_V2);
    message[16..48].copy_from_slice(program_id.as_ref());
    message[48..80].copy_from_slice(record_hash);
    message[80..112].copy_from_slice(recipient.as_ref());
    message[112..120].copy_from_slice(&amount.to_le_bytes());
    message[120..152].copy_from_slice(settlement_id);
    message[152..160].copy_from_slice(&expiry_slot.to_le_bytes());
    message[160] = settlement_mode.as_u8();
    message
}

/// Constrói a mensagem canônica de 120 bytes assinada por `checkpoint.authority` para
/// pré-autorizar a ancoragem de um PDA global `Work` vinculando `(record_hash, authority, expiry_slot)`.
pub fn build_anchor_authorization_message(
    program_id: &Pubkey,
    record_hash: &[u8; 32],
    authority: &Pubkey,
    expiry_slot: u64,
) -> [u8; ANCHOR_AUTH_MESSAGE_LEN] {
    let mut message = [0u8; ANCHOR_AUTH_MESSAGE_LEN];
    message[0..16].copy_from_slice(ANCHOR_AUTH_DOMAIN);
    message[16..48].copy_from_slice(program_id.as_ref());
    message[48..80].copy_from_slice(record_hash);
    message[80..112].copy_from_slice(authority.as_ref());
    message[112..120].copy_from_slice(&expiry_slot.to_le_bytes());
    message
}

fn read_u16_le(data: &[u8], offset: usize) -> Result<u16, SettlementError> {
    let bytes: [u8; 2] = data
        .get(offset..offset + 2)
        .ok_or_else(|| {
            SettlementError::InvalidAnchorInput("truncated Ed25519 precompile header".into())
        })?
        .try_into()
        .map_err(|_| {
            SettlementError::InvalidAnchorInput("invalid Ed25519 precompile header slice".into())
        })?;
    Ok(u16::from_le_bytes(bytes))
}

/// Verifica de forma fail-closed uma instrução inline `Ed25519SigVerify` contra o contrato de
/// `programs/arkhe-verify/src/lib.rs` (programa, ausência de contas, assinatura única inline sem
/// indireção entre instruções, chave pública, mensagem exata e assinatura criptográfica Ed25519).
pub fn verify_ed25519_voucher_instruction(
    ix: &Instruction,
    expected_authority: &Pubkey,
    expected_message: &[u8],
) -> Result<(), SettlementError> {
    let ed25519_program_id = Pubkey::from_str(ED25519_PROGRAM_ID_STR)
        .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
    if ix.program_id != ed25519_program_id {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile instruction program_id mismatch".into(),
        ));
    }
    if !ix.accounts.is_empty() {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile instruction must not declare accounts".into(),
        ));
    }
    if ix.data.len() < ED25519_HEADER_LEN {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile instruction shorter than 16-byte header".into(),
        ));
    }
    if ix.data[0] != 1 || ix.data[1] != 0 {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile instruction must carry exactly 1 signature with zero padding"
                .into(),
        ));
    }

    let signature_offset = usize::from(read_u16_le(&ix.data, 2)?);
    let signature_ix_index = read_u16_le(&ix.data, 4)?;
    let public_key_offset = usize::from(read_u16_le(&ix.data, 6)?);
    let public_key_ix_index = read_u16_le(&ix.data, 8)?;
    let message_data_offset = usize::from(read_u16_le(&ix.data, 10)?);
    let message_data_size = usize::from(read_u16_le(&ix.data, 12)?);
    let message_ix_index = read_u16_le(&ix.data, 14)?;

    if signature_ix_index != u16::MAX
        || public_key_ix_index != u16::MAX
        || message_ix_index != u16::MAX
    {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile instruction forbids cross-instruction offset indirection".into(),
        ));
    }
    if signature_offset < ED25519_HEADER_LEN
        || public_key_offset < ED25519_HEADER_LEN
        || message_data_offset < ED25519_HEADER_LEN
    {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile offsets overlap 16-byte header".into(),
        ));
    }

    let sig_end = signature_offset
        .checked_add(64)
        .ok_or_else(|| SettlementError::InvalidAnchorInput("signature offset overflow".into()))?;
    let pk_end = public_key_offset
        .checked_add(32)
        .ok_or_else(|| SettlementError::InvalidAnchorInput("public key offset overflow".into()))?;
    let msg_end = message_data_offset
        .checked_add(message_data_size)
        .ok_or_else(|| SettlementError::InvalidAnchorInput("message offset overflow".into()))?;

    if sig_end > ix.data.len() || pk_end > ix.data.len() || msg_end > ix.data.len() {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile instruction payload truncated".into(),
        ));
    }

    let pubkey_bytes = &ix.data[public_key_offset..pk_end];
    if pubkey_bytes != expected_authority.as_ref() {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile public key does not match expected authority".into(),
        ));
    }
    if message_data_size != expected_message.len() {
        return Err(SettlementError::InvalidAnchorInput(format!(
            "Ed25519 precompile message length ({message_data_size}) does not match expected length ({})",
            expected_message.len()
        )));
    }
    let message_bytes = &ix.data[message_data_offset..msg_end];
    if message_bytes != expected_message {
        return Err(SettlementError::InvalidAnchorInput(
            "Ed25519 precompile message bytes do not match expected canonical payload".into(),
        ));
    }

    let verifying_key = VerifyingKey::from_bytes(&expected_authority.to_bytes()).map_err(|e| {
        SettlementError::InvalidAnchorInput(format!("invalid Ed25519 authority pubkey: {e}"))
    })?;
    let signature = Signature::from_slice(&ix.data[signature_offset..sig_end]).map_err(|e| {
        SettlementError::InvalidAnchorInput(format!("invalid Ed25519 signature bytes: {e}"))
    })?;
    verifying_key
        .verify_strict(message_bytes, &signature)
        .map_err(|e| {
            SettlementError::InvalidAnchorInput(format!(
                "Ed25519 precompile signature verification failed: {e}"
            ))
        })?;

    Ok(())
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
    debug_assert_eq!(reference_ed25519_ix.data.len(), 273);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settlement_rpc::DEFAULT_SOLANA_PROGRAM_ID;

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

        // settle_royalty_with_mmr_proof (distinct payer & recipient = 9 accounts, 273 B Ed25519 ix):
        // 13 hashes fits in 1210 bytes (<= 1232); 14 hashes (1242 bytes) and 15 hashes (1274 bytes)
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
        assert_eq!(ed25519_ix.data.len(), 273);
        let settle_13_len = validate_solana_tx_packet_size(
            &[ed25519_ix.clone(), settle_13],
            &payer,
            "settle_royalty_with_mmr_proof",
            None,
        )
        .unwrap();
        assert_eq!(settle_13_len, 1210);

        for (hashes, expected_bytes) in [(14usize, "1242 bytes"), (15usize, "1274 bytes")] {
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

        // When payer == recipient (8 accounts), 14 hashes fits (1210 bytes) and 15 hashes (1242 bytes) fails.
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
        .expect("14-hash settle with payer == recipient must fit in 1210 bytes");
        assert_eq!(
            validate_solana_tx_packet_size(
                &[ed25519_ix, settle_same_acct_14],
                &payer,
                "settle_royalty_with_mmr_proof",
                None,
            )
            .unwrap(),
            1210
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
            "arkhe-verify MmrRootCheckpoint::INIT_SPACE diverged from settlement_codec.rs (739 bytes)"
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

    #[test]
    fn build_verify_mmr_inclusion_and_settle_with_recent_root_history() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let payer = Pubkey::new_from_array([0x11u8; 32]);
        let recipient = Pubkey::new_from_array([0x22u8; 32]);
        let authority = Pubkey::new_from_array([0x33u8; 32]);
        let record_hash = [0x44u8; 32];
        let settlement_id = [0x55u8; 32];
        let amount = 500_000_000u64;
        let expiry_slot = 950_000u64;

        // Simula um checkpoint com 16 raízes no ring buffer (leaf_count avançou para 32),
        // enquanto a prova em voo referencia uma raiz histórica anterior (total_leaves = 13 < 32).
        let mut root_history = [[0u8; 32]; MMR_ROOT_HISTORY_LEN];
        for (i, slot) in root_history.iter_mut().enumerate() {
            *slot = [(i as u8) + 1; 32];
        }
        let checkpoint_layout = MmrRootCheckpointAccountLayout {
            authority,
            pending_authority: Pubkey::default(),
            root: root_history[MMR_ROOT_HISTORY_LEN - 1],
            leaf_count: 32,
            updated_at_slot: 900_000,
            root_history,
            root_history_index: 0,
            root_history_len: MMR_ROOT_HISTORY_LEN as u8,
            slh_dsa_root_commitment: [0xabu8; 32],
            bump: 254,
            emergency_rotation_epoch: 0,
            emergency_verifier_program: Pubkey::default(),
            pending_verifier_program: Pubkey::default(),
            verifier_activation_slot: 0,
        };

        // Mantém compatibilidade estrita com o layout de 739 bytes do PDA MmrRootCheckpoint.
        let encoded_checkpoint =
            borsh::to_vec(&checkpoint_layout).expect("serialize MmrRootCheckpointAccountLayout");
        assert_eq!(encoded_checkpoint.len(), 739);
        assert_eq!(encoded_checkpoint.len(), MMR_ROOT_CHECKPOINT_INIT_SPACE);
        assert_eq!(
            8 + encoded_checkpoint.len(),
            MMR_ROOT_CHECKPOINT_ACCOUNT_LEN
        );

        // Prova histórica válida com total_leaves = 13 (< checkpoint.leaf_count = 32)
        // e 5 hashes (3 siblings + 2 right_peaks) — muito abaixo de 1232 B.
        let historical_proof = MmrInclusionProofArgs {
            leaf_index: 2,
            total_leaves: 13,
            siblings: vec![[0x61u8; 32], [0x62u8; 32], [0x63u8; 32]],
            left_peaks: vec![],
            right_peaks: vec![[0x71u8; 32], [0x72u8; 32]],
        };
        assert!(historical_proof.total_leaves > 0);
        assert!(historical_proof.total_leaves < checkpoint_layout.leaf_count);

        let verify_ix =
            build_verify_mmr_inclusion_instruction(&program_id, record_hash, &historical_proof)
                .expect("build verify_mmr_inclusion for historical root proof");
        let verify_tx_len = validate_solana_tx_packet_size(
            std::slice::from_ref(&verify_ix),
            &payer,
            "verify_mmr_inclusion",
            None,
        )
        .expect("verify_mmr_inclusion historical tx must fit within 1232 bytes");
        assert!(verify_tx_len <= SOLANA_TX_PACKET_LIMIT_BYTES);
        let decoded_verify_proof = MmrInclusionProofArgs::try_from_slice(&verify_ix.data[40..])
            .expect("decode verify_mmr_inclusion proof");
        assert_eq!(decoded_verify_proof, historical_proof);

        let settle_ix = build_settle_royalty_with_mmr_proof_instruction(
            &program_id,
            &payer,
            &recipient,
            record_hash,
            amount,
            settlement_id,
            expiry_slot,
            &historical_proof,
        )
        .expect("build settle_royalty_with_mmr_proof for historical root proof");
        let ed25519_ix = build_ed25519_voucher_instruction(
            &authority,
            &[0x99u8; 64],
            &[0x01u8; ROYALTY_VOUCHER_MESSAGE_LEN],
        )
        .expect("build ed25519 voucher ix");
        let settle_tx_len = validate_solana_tx_packet_size(
            &[ed25519_ix, settle_ix.clone()],
            &payer,
            "settle_royalty_with_mmr_proof",
            None,
        )
        .expect("settle_royalty_with_mmr_proof historical tx must fit within 1232 bytes");
        assert!(settle_tx_len <= SOLANA_TX_PACKET_LIMIT_BYTES);
        let decoded_settle_proof = MmrInclusionProofArgs::try_from_slice(&settle_ix.data[88..])
            .expect("decode settle_royalty_with_mmr_proof proof");
        assert_eq!(decoded_settle_proof, historical_proof);

        // Verifica contrato no programa on-chain: validação contra root_history com emissão de computed_root.
        let program_src_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs/arkhe-verify/src/lib.rs");
        let program_src = std::fs::read_to_string(&program_src_path)
            .expect("read programs/arkhe-verify/src/lib.rs");
        for required in [
            "pub fn compute_akg_mmr_v2_root(",
            "pub fn verify_akg_mmr_v2_against_checkpoint(",
            "checkpoint.contains_root(&computed_root)",
            "root: computed_root,",
        ] {
            assert!(
                program_src.contains(required),
                "arkhe-verify missing expected recent root history contract symbol: {required}"
            );
        }
    }

    #[test]
    fn voucher_v2_and_anchor_v1_constants_and_rejections_match_arkhe_verify() {
        let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
        let authority_key = SigningKey::from_bytes(&[0x33u8; 32]);
        let authority_pubkey = Pubkey::new_from_array(authority_key.verifying_key().to_bytes());
        let creator = Pubkey::new_from_array([0x44u8; 32]);
        let recipient = Pubkey::new_from_array([0x55u8; 32]);
        let record_hash = [0x66u8; 32];
        let settlement_id = [0x77u8; 32];
        let amount = 1_000_000u64;
        let expiry_slot = 888_888u64;

        // 1. Paridade de constantes com programs/arkhe-verify/src/lib.rs.
        assert_eq!(ROYALTY_VOUCHER_DOMAIN_V2, b"ARKHE-ROYALTY-V2");
        assert_eq!(ROYALTY_VOUCHER_MESSAGE_LEN, 161);
        assert_eq!(RoyaltySettlementMode::Direct.as_u8(), 0x00);
        assert_eq!(RoyaltySettlementMode::MmrProof.as_u8(), 0x01);
        assert_eq!(ANCHOR_AUTH_DOMAIN, b"ARKHE-ANCHOR-V1\0");
        assert_eq!(ANCHOR_AUTH_MESSAGE_LEN, 120);

        let program_src_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../programs/arkhe-verify/src/lib.rs");
        let program_src = std::fs::read_to_string(&program_src_path)
            .expect("read programs/arkhe-verify/src/lib.rs");
        for required in [
            "pub const ROYALTY_VOUCHER_DOMAIN_V2: &[u8; 16] = b\"ARKHE-ROYALTY-V2\";",
            "pub const ROYALTY_SETTLEMENT_MODE_DIRECT: u8 = 0x00;",
            "pub const ROYALTY_SETTLEMENT_MODE_MMR: u8 = 0x01;",
            "pub const ROYALTY_VOUCHER_MESSAGE_LEN: usize = 161;",
            "pub const ANCHOR_AUTH_DOMAIN: &[u8; 16] = b\"ARKHE-ANCHOR-V1\\0\";",
            "pub const ANCHOR_AUTH_MESSAGE_LEN: usize = 120;",
        ] {
            assert!(
                program_src.contains(required),
                "arkhe-verify contract constant mismatch: {required}"
            );
        }

        // 2. Voucher V2 Direct (0x00) vs MmrProof (0x01) + rejeição de modo cruzado e V1 legado (160 B).
        let direct_msg = build_settlement_voucher_message(
            &program_id,
            &record_hash,
            &recipient,
            amount,
            &settlement_id,
            expiry_slot,
            RoyaltySettlementMode::Direct,
        );
        let mmr_msg = build_settlement_voucher_message(
            &program_id,
            &record_hash,
            &recipient,
            amount,
            &settlement_id,
            expiry_slot,
            RoyaltySettlementMode::MmrProof,
        );
        assert_eq!(direct_msg.len(), 161);
        assert_eq!(direct_msg[160], 0x00);
        assert_eq!(mmr_msg[160], 0x01);

        let direct_sig = authority_key.sign(&direct_msg).to_bytes();
        let direct_ix =
            build_ed25519_voucher_instruction(&authority_pubkey, &direct_sig, &direct_msg).unwrap();
        assert_eq!(direct_ix.data.len(), 273);
        verify_ed25519_voucher_instruction(&direct_ix, &authority_pubkey, &direct_msg).unwrap();
        assert!(
            verify_ed25519_voucher_instruction(&direct_ix, &authority_pubkey, &mmr_msg).is_err(),
            "Direct voucher must be rejected for MmrProof mode"
        );

        let mmr_sig = authority_key.sign(&mmr_msg).to_bytes();
        let mmr_ix =
            build_ed25519_voucher_instruction(&authority_pubkey, &mmr_sig, &mmr_msg).unwrap();
        assert_eq!(mmr_ix.data.len(), 273);
        verify_ed25519_voucher_instruction(&mmr_ix, &authority_pubkey, &mmr_msg).unwrap();
        assert!(
            verify_ed25519_voucher_instruction(&mmr_ix, &authority_pubkey, &direct_msg).is_err(),
            "MmrProof voucher must be rejected for Direct mode"
        );

        let mut legacy_v1_msg = [0u8; 160];
        legacy_v1_msg[0..16].copy_from_slice(b"ARKHE-ROYALTY-V1");
        legacy_v1_msg[16..160].copy_from_slice(&direct_msg[16..160]);
        let legacy_sig = authority_key.sign(&legacy_v1_msg).to_bytes();
        let legacy_ix =
            build_ed25519_voucher_instruction(&authority_pubkey, &legacy_sig, &legacy_v1_msg)
                .unwrap();
        assert_eq!(legacy_ix.data.len(), 272);
        assert!(
            verify_ed25519_voucher_instruction(&legacy_ix, &authority_pubkey, &direct_msg).is_err(),
            "legacy 160-byte V1 voucher must be rejected against V2 Direct contract"
        );
        assert!(
            verify_ed25519_voucher_instruction(&legacy_ix, &authority_pubkey, &mmr_msg).is_err(),
            "legacy 160-byte V1 voucher must be rejected against V2 MmrProof contract"
        );

        // 3. Pré-autorização ARKHE-ANCHOR-V1\0 (120 B -> 232 B Ed25519 ix) e anchor_record (5 contas + expiry_slot).
        let anchor_auth_msg =
            build_anchor_authorization_message(&program_id, &record_hash, &creator, expiry_slot);
        assert_eq!(anchor_auth_msg.len(), 120);
        assert_eq!(&anchor_auth_msg[0..16], b"ARKHE-ANCHOR-V1\0");
        assert_eq!(&anchor_auth_msg[16..48], program_id.as_ref());
        assert_eq!(&anchor_auth_msg[48..80], &record_hash);
        assert_eq!(&anchor_auth_msg[80..112], creator.as_ref());
        assert_eq!(&anchor_auth_msg[112..120], &expiry_slot.to_le_bytes());

        let anchor_sig = authority_key.sign(&anchor_auth_msg).to_bytes();
        let anchor_ed25519_ix =
            build_ed25519_voucher_instruction(&authority_pubkey, &anchor_sig, &anchor_auth_msg)
                .unwrap();
        assert_eq!(anchor_ed25519_ix.data.len(), 232);
        verify_ed25519_voucher_instruction(&anchor_ed25519_ix, &authority_pubkey, &anchor_auth_msg)
            .unwrap();

        let (anchor_ix, work_pda, _) = build_anchor_record_instruction(
            &program_id,
            &creator,
            record_hash,
            "arkhe://evidence/test",
            expiry_slot,
        )
        .unwrap();
        let (checkpoint_pda, _) = derive_checkpoint_pda(&program_id);
        let instructions_sysvar = Pubkey::from_str(INSTRUCTIONS_SYSVAR_ID_STR).unwrap();
        assert_eq!(
            anchor_ix.accounts,
            vec![
                AccountMeta::new_readonly(checkpoint_pda, false),
                AccountMeta::new(work_pda, false),
                AccountMeta::new(creator, true),
                AccountMeta::new_readonly(instructions_sysvar, false),
                AccountMeta::new_readonly(system_program::ID, false),
            ]
        );
        let decoded_args = AnchorRecordArgs::try_from_slice(&anchor_ix.data[8..]).unwrap();
        assert_eq!(decoded_args.record_hash, record_hash);
        assert_eq!(decoded_args.metadata_uri, "arkhe://evidence/test");
        assert_eq!(decoded_args.expiry_slot, expiry_slot);

        let anchor_tx_len = validate_solana_tx_packet_size(
            &[anchor_ed25519_ix, anchor_ix],
            &creator,
            "anchor_record",
            None,
        )
        .unwrap();
        assert!(anchor_tx_len <= SOLANA_TX_PACKET_LIMIT_BYTES);
    }
}
