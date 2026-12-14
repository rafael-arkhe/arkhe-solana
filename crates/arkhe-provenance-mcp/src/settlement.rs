use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use borsh::{BorshDeserialize, BorshSerialize};
use chrono::{DateTime, Utc};
use circle_gateway::RoyaltySplit;
use ed25519_dalek::{Signer as Ed25519Signer, SigningKey};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solana_program::hash::Hash;
use solana_program::instruction::{AccountMeta, Instruction};
use solana_program::message::Message;
use solana_program::pubkey::Pubkey;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;
use uuid::Uuid;
use wormhole_ntt::NttMode;
use zeroize::Zeroize;

/// PDA seed prefix for deterministic `Work` provenance accounts (`[b"work", record_hash]`).
pub const WORK_SEED: &[u8] = b"work";

/// PDA seed prefix for single-use `RoyaltyReceipt` replay-protection accounts (`[b"receipt", settlement_id]`).
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Maximum UTF-8 byte length for a `Work.metadata_uri` string (matches `programs/arkhe-verify`).
pub const MAX_METADATA_URI_LEN: usize = 200;

const DEFAULT_CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(500);
const DEFAULT_CONFIRM_MAX_ATTEMPTS: usize = 60;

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
pub struct OnChainRoyaltyAccount {
    pub account_address: String,
    pub work_key: String,
    pub state: String,
    pub currency: Option<String>,
    pub tx_signature: String,
    pub slot: u64,
}

/// Borsh layout of `arkhe_verify::Work` (without the 8-byte Anchor discriminator).
#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct WorkAccount {
    pub authority: [u8; 32],
    pub record_hash: [u8; 32],
    pub metadata_uri: String,
    pub anchored_at_slot: u64,
    pub bump: u8,
}

/// Borsh layout of `arkhe_verify::RoyaltyReceipt` (without the 8-byte Anchor discriminator).
#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct RoyaltyReceiptAccount {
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

/// Server-side Ed25519 Solana signer loaded strictly from environment or mounted secret file.
/// Never logs or exposes private key material in `Debug` output.
#[derive(Clone)]
pub struct SolanaSigner {
    signing_key: Arc<SigningKey>,
}

impl fmt::Debug for SolanaSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SolanaSigner")
            .field("pubkey", &self.pubkey().to_string())
            .finish()
    }
}

impl SolanaSigner {
    /// Constructs a signer from either a 32-byte Ed25519 seed or a 64-byte Solana keypair.
    pub fn from_secret_key_bytes(bytes: &[u8]) -> Result<Self, SettlementError> {
        let mut seed = [0u8; 32];
        match bytes.len() {
            32 => {
                seed.copy_from_slice(bytes);
                let signing_key = SigningKey::from_bytes(&seed);
                seed.zeroize();
                Ok(Self {
                    signing_key: Arc::new(signing_key),
                })
            }
            64 => {
                seed.copy_from_slice(&bytes[..32]);
                let signing_key = SigningKey::from_bytes(&seed);
                seed.zeroize();
                let expected_pubkey = signing_key.verifying_key().to_bytes();
                if expected_pubkey != bytes[32..64] {
                    return Err(SettlementError::InvalidConfig(
                        "solana signer keypair public key bytes do not match secret seed".into(),
                    ));
                }
                Ok(Self {
                    signing_key: Arc::new(signing_key),
                })
            }
            other => Err(SettlementError::InvalidConfig(format!(
                "invalid solana signer keypair length: expected 32 or 64 bytes, got {other}"
            ))),
        }
    }

    /// Parses a Solana CLI JSON byte-array keypair (e.g. `[12, 34, ...]`).
    pub fn from_json_str(raw: &str) -> Result<Self, SettlementError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(SettlementError::InvalidConfig(
                "solana signer keypair JSON must not be empty".into(),
            ));
        }
        let mut bytes: Vec<u8> = serde_json::from_str(trimmed).map_err(|_| {
            SettlementError::InvalidConfig(
                "solana signer keypair must be a valid JSON array of 32 or 64 bytes".into(),
            )
        })?;
        let signer = Self::from_secret_key_bytes(&bytes);
        bytes.zeroize();
        signer
    }

    /// Loads a Solana CLI JSON keypair from a mounted secret file path.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, SettlementError> {
        let path_ref = path.as_ref();
        let mut raw = std::fs::read_to_string(path_ref).map_err(|e| {
            SettlementError::InvalidConfig(format!(
                "failed to read solana signer keypair file '{}': {e}",
                path_ref.display()
            ))
        })?;
        let signer = Self::from_json_str(&raw);
        raw.zeroize();
        signer
    }

    pub fn pubkey(&self) -> Pubkey {
        Pubkey::new_from_array(self.signing_key.verifying_key().to_bytes())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }
}

/// Computes Anchor's 8-byte instruction discriminator `SHA256("global:<name>")[..8]`.
pub fn anchor_instruction_discriminator(instruction_name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"global:");
    hasher.update(instruction_name.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Computes Anchor's 8-byte account discriminator `SHA256("account:<name>")[..8]`.
pub fn anchor_account_discriminator(account_name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"account:");
    hasher.update(account_name.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Derives the deterministic `Work` PDA from `[b"work", record_hash]`.
pub fn derive_work_pda(program_id: &Pubkey, record_hash: &[u8; 32]) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[WORK_SEED, record_hash.as_ref()], program_id)
}

/// Derives the deterministic `RoyaltyReceipt` PDA from `[b"receipt", settlement_id]`.
pub fn derive_royalty_receipt_pda(program_id: &Pubkey, settlement_id: &[u8; 32]) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[RECEIPT_SEED, settlement_id.as_ref()], program_id)
}

/// Strictly decodes an Anchor Borsh account after verifying its 8-byte discriminator
/// and ensuring any fixed-space trailing padding bytes are zero.
pub fn decode_anchor_account<T: BorshDeserialize>(
    data: &[u8],
    account_name: &str,
) -> Result<T, SettlementError> {
    if data.len() < 8 {
        return Err(SettlementError::Rpc(format!(
            "account data too short for {account_name} discriminator ({} bytes)",
            data.len()
        )));
    }
    let expected = anchor_account_discriminator(account_name);
    if data[..8] != expected {
        return Err(SettlementError::Rpc(format!(
            "invalid Anchor account discriminator for {account_name}"
        )));
    }
    let mut cursor = &data[8..];
    let decoded = T::deserialize(&mut cursor).map_err(|e| {
        SettlementError::Rpc(format!(
            "failed to Borsh-deserialize {account_name} account: {e}"
        ))
    })?;
    if !cursor.iter().all(|&b| b == 0) {
        return Err(SettlementError::Rpc(format!(
            "unexpected non-zero trailing bytes in {account_name} account data"
        )));
    }
    Ok(decoded)
}

/// Encodes an Anchor `anchor_record(record_hash: [u8; 32], metadata_uri: String)` instruction.
pub fn build_anchor_record_instruction(
    program_id: Pubkey,
    authority: Pubkey,
    record_hash: [u8; 32],
    metadata_uri: &str,
) -> Result<(Instruction, Pubkey), SettlementError> {
    if record_hash == [0u8; 32] {
        return Err(SettlementError::DispatchFailed(
            "record_hash must not be all zeros".into(),
        ));
    }
    let trimmed_uri = metadata_uri.trim();
    if trimmed_uri.is_empty()
        || trimmed_uri.len() > MAX_METADATA_URI_LEN
        || trimmed_uri.chars().any(|c| c.is_control())
    {
        return Err(SettlementError::DispatchFailed(
            "metadata_uri violates arkhe_verify constraints".into(),
        ));
    }

    let (work_pda, _bump) = derive_work_pda(&program_id, &record_hash);
    let mut data = Vec::with_capacity(8 + 32 + 4 + trimmed_uri.len());
    data.extend_from_slice(&anchor_instruction_discriminator("anchor_record"));
    data.extend_from_slice(&record_hash);
    BorshSerialize::serialize(&trimmed_uri.to_string(), &mut data)
        .map_err(|e| SettlementError::DispatchFailed(format!("borsh serialize error: {e}")))?;

    let ix = Instruction {
        program_id,
        accounts: vec![
            AccountMeta::new(work_pda, false),
            AccountMeta::new(authority, true),
            AccountMeta::new_readonly(solana_program::system_program::ID, false),
        ],
        data,
    };
    Ok((ix, work_pda))
}

/// Builds and signs a legacy Solana wire transaction containing a single fee-payer signature.
pub fn build_signed_legacy_transaction(
    signer: &SolanaSigner,
    instructions: &[Instruction],
    recent_blockhash: Hash,
) -> (Vec<u8>, String) {
    let payer = signer.pubkey();
    let message = Message::new_with_blockhash(instructions, Some(&payer), &recent_blockhash);
    let message_bytes = message.serialize();
    let signature = signer.sign(&message_bytes);

    let mut tx_bytes = Vec::with_capacity(1 + 64 + message_bytes.len());
    tx_bytes.push(1u8); // short_vec signature count = 1
    tx_bytes.extend_from_slice(&signature);
    tx_bytes.extend_from_slice(&message_bytes);

    let tx_signature = bs58::encode(signature).into_string();
    (tx_bytes, tx_signature)
}

fn parse_record_hash_hex(hex_str: &str) -> Result<[u8; 32], SettlementError> {
    let trimmed = hex_str.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SettlementError::Rpc(
            "invalid work_key: expected 64-character hexadecimal BLAKE3 record_hash".into(),
        ));
    }
    let decoded = hex::decode(trimmed)
        .map_err(|e| SettlementError::Rpc(format!("invalid hex record_hash: {e}")))?;
    let hash: [u8; 32] = decoded
        .try_into()
        .map_err(|_| SettlementError::Rpc("record_hash must be 32 bytes".into()))?;
    if hash == [0u8; 32] {
        return Err(SettlementError::Rpc(
            "record_hash must not be all zeros".into(),
        ));
    }
    Ok(hash)
}

fn derive_anchor_record_hash(request: &SolanaAnchorRequest) -> Result<[u8; 32], SettlementError> {
    let trimmed = request.content_hash.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return parse_record_hash_hex(trimmed);
    }
    if trimmed.is_empty() {
        return Err(SettlementError::DispatchFailed(
            "content_hash must not be empty".into(),
        ));
    }
    let hash = *blake3::hash(trimmed.as_bytes()).as_bytes();
    if hash == [0u8; 32] {
        return Err(SettlementError::DispatchFailed(
            "derived record_hash must not be all zeros".into(),
        ));
    }
    Ok(hash)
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

/// JSON-RPC Solana settlement client that submits signed Anchor `anchor_record` transactions
/// and performs strict Borsh PDA reads against `arkhe_verify`.
#[derive(Clone)]
pub struct RpcSolanaSettlement {
    rpc_url: String,
    program_id: Pubkey,
    signer: SolanaSigner,
    client: Client,
    confirm_poll_interval: Duration,
    confirm_max_attempts: usize,
}

impl fmt::Debug for RpcSolanaSettlement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RpcSolanaSettlement")
            .field("rpc_url", &self.rpc_url)
            .field("program_id", &self.program_id.to_string())
            .field("signer", &self.signer)
            .finish()
    }
}

impl RpcSolanaSettlement {
    pub fn new(
        rpc_url: impl Into<String>,
        program_id: impl Into<String>,
        signer: SolanaSigner,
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
            signer,
            client,
            confirm_poll_interval: DEFAULT_CONFIRM_POLL_INTERVAL,
            confirm_max_attempts: DEFAULT_CONFIRM_MAX_ATTEMPTS,
        })
    }

    pub fn with_confirm_polling(mut self, interval: Duration, max_attempts: usize) -> Self {
        self.confirm_poll_interval = interval;
        self.confirm_max_attempts = max_attempts.max(1);
        self
    }

    pub fn program_id(&self) -> Pubkey {
        self.program_id
    }

    pub fn signer_pubkey(&self) -> Pubkey {
        self.signer.pubkey()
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

    async fn fetch_account_bytes(&self, pda: &Pubkey) -> Result<Option<Vec<u8>>, SettlementError> {
        let result = self
            .rpc_call(
                "getAccountInfo",
                serde_json::json!([pda.to_string(), {"encoding": "base64", "commitment": "finalized"}]),
            )
            .await?;

        let Some(value) = result.get("value").filter(|v| !v.is_null()) else {
            return Ok(None);
        };

        let owner = value
            .get("owner")
            .and_then(|v| v.as_str())
            .ok_or_else(|| SettlementError::Rpc("missing owner in getAccountInfo value".into()))?;
        if owner != self.program_id.to_string() {
            return Err(SettlementError::Rpc(format!(
                "unexpected account owner: expected {}, got {owner}",
                self.program_id
            )));
        }

        let data_arr = value
            .get("data")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() >= 2)
            .ok_or_else(|| {
                SettlementError::Rpc("missing base64 data tuple in getAccountInfo value".into())
            })?;
        let encoding = data_arr[1].as_str().unwrap_or_default();
        if encoding != "base64" {
            return Err(SettlementError::Rpc(format!(
                "unexpected getAccountInfo encoding: expected base64, got {encoding}"
            )));
        }
        let b64 = data_arr[0].as_str().ok_or_else(|| {
            SettlementError::Rpc("missing base64 payload in getAccountInfo".into())
        })?;
        let bytes = BASE64_STANDARD
            .decode(b64)
            .map_err(|e| SettlementError::Rpc(format!("invalid base64 account data: {e}")))?;

        Ok(Some(bytes))
    }

    async fn fetch_latest_signature(&self, pda: &Pubkey) -> Result<String, SettlementError> {
        let result = self
            .rpc_call(
                "getSignaturesForAddress",
                serde_json::json!([pda.to_string(), {"limit": 1, "commitment": "finalized"}]),
            )
            .await?;
        let sig = result
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|entry| entry.get("signature"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        Ok(sig)
    }

    /// Reads and strictly decodes a `RoyaltyReceipt` PDA derived from `[b"receipt", settlement_id]`.
    pub async fn get_royalty_receipt(
        &self,
        settlement_id: &[u8; 32],
    ) -> Result<Option<RoyaltyReceiptAccount>, SettlementError> {
        if *settlement_id == [0u8; 32] {
            return Err(SettlementError::Rpc(
                "settlement_id must not be all zeros".into(),
            ));
        }
        let (receipt_pda, expected_bump) =
            derive_royalty_receipt_pda(&self.program_id, settlement_id);
        let Some(bytes) = self.fetch_account_bytes(&receipt_pda).await? else {
            return Ok(None);
        };
        let receipt: RoyaltyReceiptAccount = decode_anchor_account(&bytes, "RoyaltyReceipt")?;
        if receipt.settlement_id != *settlement_id {
            return Err(SettlementError::Rpc(
                "decoded RoyaltyReceipt settlement_id does not match requested PDA seed".into(),
            ));
        }
        if receipt.bump != expected_bump {
            return Err(SettlementError::Rpc(
                "decoded RoyaltyReceipt bump does not match derived PDA bump".into(),
            ));
        }
        Ok(Some(receipt))
    }

    async fn confirm_signature(&self, tx_signature: &str) -> Result<u64, SettlementError> {
        for attempt in 0..self.confirm_max_attempts {
            let result = self
                .rpc_call(
                    "getSignatureStatuses",
                    serde_json::json!([[tx_signature], {"searchTransactionHistory": true}]),
                )
                .await?;

            if let Some(status) = result
                .get("value")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .filter(|v| !v.is_null())
            {
                if let Some(err) = status.get("err").filter(|e| !e.is_null()) {
                    return Err(SettlementError::DispatchFailed(format!(
                        "solana transaction {tx_signature} failed on-chain: {err}"
                    )));
                }
                let commitment = status
                    .get("confirmationStatus")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if commitment == "finalized" {
                    let slot = status.get("slot").and_then(|v| v.as_u64()).ok_or_else(|| {
                        SettlementError::Rpc(
                            "missing slot in finalized getSignatureStatuses response".into(),
                        )
                    })?;
                    return Ok(slot);
                }
            }

            if attempt + 1 < self.confirm_max_attempts {
                tokio::time::sleep(self.confirm_poll_interval).await;
            }
        }

        Err(SettlementError::DispatchFailed(format!(
            "timed out waiting for finalized confirmation of transaction {tx_signature}"
        )))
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
        let record_hash = derive_anchor_record_hash(&request)?;
        let metadata_uri = format!("arkhe://evidence/{}", request.evidence_hash.trim());
        let (ix, _work_pda) = build_anchor_record_instruction(
            self.program_id,
            self.signer.pubkey(),
            record_hash,
            &metadata_uri,
        )?;

        let blockhash_result = self
            .rpc_call(
                "getLatestBlockhash",
                serde_json::json!([{"commitment": "finalized"}]),
            )
            .await?;
        let blockhash_str = blockhash_result
            .pointer("/value/blockhash")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                SettlementError::Rpc("missing value.blockhash in getLatestBlockhash".into())
            })?;
        let recent_blockhash = Hash::from_str(blockhash_str)
            .map_err(|e| SettlementError::Rpc(format!("invalid blockhash from RPC: {e}")))?;

        let (tx_bytes, expected_sig) =
            build_signed_legacy_transaction(&self.signer, &[ix], recent_blockhash);
        let encoded_tx = BASE64_STANDARD.encode(&tx_bytes);

        let rpc_sig = self
            .rpc_call(
                "sendTransaction",
                serde_json::json!([
                    encoded_tx,
                    {
                        "encoding": "base64",
                        "skipPreflight": false,
                        "preflightCommitment": "confirmed"
                    }
                ]),
            )
            .await?
            .as_str()
            .ok_or_else(|| {
                SettlementError::Rpc("invalid signature returned by sendTransaction".into())
            })?
            .to_owned();

        if rpc_sig != expected_sig {
            return Err(SettlementError::DispatchFailed(format!(
                "sendTransaction returned mismatched signature: expected {expected_sig}, got {rpc_sig}"
            )));
        }

        let slot = self.confirm_signature(&rpc_sig).await?;

        Ok(Some(SolanaAnchorReceipt {
            tx_signature: rpc_sig,
            slot,
            program_id: self.program_id.to_string(),
            commitment: "finalized".into(),
        }))
    }

    async fn get_royalty_settlement(
        &self,
        work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        let record_hash = parse_record_hash_hex(work_key)?;
        let (work_pda, expected_bump) = derive_work_pda(&self.program_id, &record_hash);
        let Some(bytes) = self.fetch_account_bytes(&work_pda).await? else {
            return Ok(None);
        };

        let work: WorkAccount = decode_anchor_account(&bytes, "Work")?;
        if work.record_hash != record_hash {
            return Err(SettlementError::Rpc(
                "decoded Work record_hash does not match requested PDA seed".into(),
            ));
        }
        if work.bump != expected_bump {
            return Err(SettlementError::Rpc(
                "decoded Work bump does not match derived PDA bump".into(),
            ));
        }
        if work.metadata_uri.trim().is_empty() || work.metadata_uri.len() > MAX_METADATA_URI_LEN {
            return Err(SettlementError::Rpc(
                "decoded Work metadata_uri violates arkhe_verify bounds".into(),
            ));
        }

        let tx_signature = self.fetch_latest_signature(&work_pda).await?;

        Ok(Some(OnChainRoyaltyAccount {
            account_address: work_pda.to_string(),
            work_key: work_key.to_owned(),
            state: "anchored".to_owned(),
            currency: None,
            tx_signature,
            slot: work.anchored_at_slot,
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

/// Fail-closed cross-chain bridge dispatcher + externally-recorded receipt registry.
/// Rejects bridge dispatch requests when no live relayer is configured rather than
/// fabricating signatures or synthetic settled receipts.
#[derive(Clone, Default)]
pub struct BridgeSettlementDispatcher {
    receipts: Arc<RwLock<HashMap<String, Vec<CrossChainReceipt>>>>,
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
}

#[async_trait]
impl SettlementAnchorPort for BridgeSettlementDispatcher {
    async fn anchor_and_dispatch(
        &self,
        input: AnchorSettlementInput,
    ) -> Result<AnchorSettlementOutcome, SettlementError> {
        if let Some(spec) = input.bridge {
            return Err(SettlementError::DispatchFailed(format!(
                "cross-chain bridge settlement for protocol {:?} is not configured: no live relayer is enabled",
                spec.protocol
            )));
        }

        Ok(AnchorSettlementOutcome::none())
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

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature as DalekSignature, Verifier, VerifyingKey};

    fn test_signer() -> SolanaSigner {
        let seed = [7u8; 32];
        SolanaSigner::from_secret_key_bytes(&seed).unwrap()
    }

    fn test_program_id() -> Pubkey {
        Pubkey::from_str("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY").unwrap()
    }

    #[test]
    fn signer_loads_64_byte_solana_keypair_and_redacts_debug() {
        let seed = [42u8; 32];
        let sk = SigningKey::from_bytes(&seed);
        let pk = sk.verifying_key().to_bytes();
        let mut full = Vec::with_capacity(64);
        full.extend_from_slice(&seed);
        full.extend_from_slice(&pk);

        let json = serde_json::to_string(&full).unwrap();
        let signer = SolanaSigner::from_json_str(&json).unwrap();
        assert_eq!(signer.pubkey(), Pubkey::new_from_array(pk));

        let debug_str = format!("{signer:?}");
        assert!(debug_str.contains(&signer.pubkey().to_string()));
        assert!(!debug_str.contains("42, 42"));
    }

    #[test]
    fn signer_rejects_mismatched_pubkey_or_invalid_length() {
        let mut bad = vec![9u8; 64];
        bad[32] ^= 0xff;
        assert!(matches!(
            SolanaSigner::from_secret_key_bytes(&bad),
            Err(SettlementError::InvalidConfig(_))
        ));
        assert!(matches!(
            SolanaSigner::from_secret_key_bytes(&[1u8; 16]),
            Err(SettlementError::InvalidConfig(_))
        ));
        assert!(matches!(
            SolanaSigner::from_json_str("not-json"),
            Err(SettlementError::InvalidConfig(_))
        ));
    }

    #[test]
    fn anchor_record_instruction_and_signed_tx_are_cryptographically_valid() {
        let signer = test_signer();
        let program_id = test_program_id();
        let record_hash = [0xab; 32];
        let metadata_uri =
            "arkhe://evidence/1111111111111111111111111111111111111111111111111111111111111111";

        let (ix, work_pda) =
            build_anchor_record_instruction(program_id, signer.pubkey(), record_hash, metadata_uri)
                .unwrap();

        let (expected_pda, _) = derive_work_pda(&program_id, &record_hash);
        assert_eq!(work_pda, expected_pda);
        assert_eq!(ix.program_id, program_id);
        assert_eq!(ix.accounts.len(), 3);
        assert_eq!(ix.accounts[0], AccountMeta::new(work_pda, false));
        assert_eq!(ix.accounts[1], AccountMeta::new(signer.pubkey(), true));
        assert_eq!(
            ix.accounts[2],
            AccountMeta::new_readonly(solana_program::system_program::ID, false)
        );
        assert_eq!(
            &ix.data[..8],
            &anchor_instruction_discriminator("anchor_record")
        );
        assert_eq!(&ix.data[8..40], &record_hash);
        let decoded_uri = String::try_from_slice(&ix.data[40..]).unwrap();
        assert_eq!(decoded_uri, metadata_uri);

        let blockhash = Hash::new_from_array([0x33; 32]);
        let (tx_bytes, tx_sig_b58) = build_signed_legacy_transaction(&signer, &[ix], blockhash);
        assert_eq!(tx_bytes[0], 1);
        let sig_bytes: [u8; 64] = tx_bytes[1..65].try_into().unwrap();
        assert_eq!(bs58::encode(sig_bytes).into_string(), tx_sig_b58);

        let vk = VerifyingKey::from_bytes(&signer.pubkey().to_bytes()).unwrap();
        let sig = DalekSignature::from_bytes(&sig_bytes);
        vk.verify(&tx_bytes[65..], &sig)
            .expect("Ed25519 signature must verify over serialized Solana Message");
    }

    #[test]
    fn decode_anchor_account_validates_discriminator_borsh_and_zero_padding() {
        let program_id = test_program_id();
        let record_hash = [0xcd; 32];
        let (_pda, bump) = derive_work_pda(&program_id, &record_hash);

        let work = WorkAccount {
            authority: test_signer().pubkey().to_bytes(),
            record_hash,
            metadata_uri: "arkhe://evidence/test".into(),
            anchored_at_slot: 123_456,
            bump,
        };
        let mut raw = Vec::new();
        raw.extend_from_slice(&anchor_account_discriminator("Work"));
        work.serialize(&mut raw).unwrap();
        // Anchor fixed-space accounts are zero-padded to 8 + Work::INIT_SPACE.
        raw.resize(8 + 32 + 32 + 4 + MAX_METADATA_URI_LEN + 8 + 1, 0);

        let decoded: WorkAccount = decode_anchor_account(&raw, "Work").unwrap();
        assert_eq!(decoded, work);

        // Wrong discriminator fails closed.
        let mut bad_disc = raw.clone();
        bad_disc[0] ^= 0xff;
        assert!(matches!(
            decode_anchor_account::<WorkAccount>(&bad_disc, "Work"),
            Err(SettlementError::Rpc(_))
        ));

        // Non-zero trailing garbage fails closed.
        let mut bad_pad = raw.clone();
        *bad_pad.last_mut().unwrap() = 1;
        assert!(matches!(
            decode_anchor_account::<WorkAccount>(&bad_pad, "Work"),
            Err(SettlementError::Rpc(_))
        ));

        // Truncated data fails closed.
        assert!(matches!(
            decode_anchor_account::<WorkAccount>(&raw[..20], "Work"),
            Err(SettlementError::Rpc(_))
        ));
    }

    #[tokio::test]
    async fn bridge_dispatcher_fails_closed_for_bridge_requests_and_noops_without_bridge() {
        let dispatcher = BridgeSettlementDispatcher::new();

        let no_bridge = dispatcher
            .anchor_and_dispatch(AnchorSettlementInput {
                work_id: "w-1".into(),
                content_hash: "aa".repeat(32),
                evidence_hash: "bb".repeat(32),
                idempotency_key: "idem-1".into(),
                bridge: None,
            })
            .await
            .unwrap();
        assert!(!no_bridge.onchain_write);
        assert_eq!(no_bridge.solana_tx_count, 0);
        assert!(no_bridge.solana_tx_signatures.is_empty());

        let err = dispatcher
            .anchor_and_dispatch(AnchorSettlementInput {
                work_id: "w-2".into(),
                content_hash: "aa".repeat(32),
                evidence_hash: "bb".repeat(32),
                idempotency_key: "idem-2".into(),
                bridge: Some(BridgeDispatchSpec {
                    protocol: SettlementProtocol::WormholeNtt,
                    work_id: "w-2".into(),
                    amount_minor_units: 1_000,
                    currency: "ARKHE".into(),
                    source_chain_id: 1,
                    destination_chain_id: 2,
                    recipient: "dest-addr".into(),
                    source_tx_hash: None,
                    bridge_nonce: 1,
                    splits: vec![],
                    ntt_mode: None,
                }),
            })
            .await
            .unwrap_err();
        assert!(matches!(err, SettlementError::DispatchFailed(_)));
        assert!(dispatcher.receipts_for_work("w-2").await.is_empty());
    }
}
