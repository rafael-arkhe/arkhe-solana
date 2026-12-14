use async_trait::async_trait;
use base64::Engine as _;
use borsh::{BorshDeserialize, BorshSerialize};
use chrono::{DateTime, Utc};
use circle_gateway::RoyaltySplit;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use std::str::FromStr;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;
use wormhole_ntt::NttMode;

/// Deployed `arkhe-verify` Anchor program ID matching `programs/arkhe-verify/src/lib.rs`
/// and `Anchor.toml`.
pub const DEFAULT_SOLANA_PROGRAM_ID: &str = "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY";

/// PDA seed prefix for deterministic `Work` provenance accounts (`[b"work", record_hash]`).
pub const WORK_SEED: &[u8] = b"work";

/// Maximum UTF-8 byte length for a `Work.metadata_uri` string (mirrors `arkhe-verify`).
pub const MAX_METADATA_URI_LEN: usize = 200;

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
}

impl RpcSolanaSettlement {
    pub fn new(
        rpc_url: impl Into<String>,
        program_id: impl Into<String>,
    ) -> Result<Self, SettlementError> {
        let rpc_url = rpc_url.into();
        let program_id_raw = program_id.into();
        if rpc_url.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_RPC_URL must not be empty".into(),
            ));
        }
        if program_id_raw.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_PROGRAM_ID must not be empty".into(),
            ));
        }
        let program_id = Pubkey::from_str(program_id_raw.trim()).map_err(|e| {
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

/// Fail-closed bridge dispatcher stub with zero in-memory receipt synthesis.
///
/// Server-side cross-chain bridge execution (Circle CCTP / Wormhole NTT) is out of scope
/// for the non-custodial MCP server and always fails closed.
#[derive(Clone, Default)]
pub struct BridgeSettlementDispatcher;

impl BridgeSettlementDispatcher {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl SettlementAnchorPort for BridgeSettlementDispatcher {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        let protocol = input
            .bridge
            .as_ref()
            .map(|spec| format!("{:?}", spec.protocol))
            .unwrap_or_else(|| "none".to_owned());
        Err(SettlementError::BridgeDispatchUnsupported(format!(
            "server-side cross-chain bridge dispatch (protocol={protocol}) is not supported in non-custodial mode"
        )))
    }
}

#[async_trait]
impl RoyaltyReceiptSource for BridgeSettlementDispatcher {
    async fn receipts_for_work(&self, _work_id: &str) -> Vec<CrossChainReceipt> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};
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
        assert!(Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).is_ok());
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
}
