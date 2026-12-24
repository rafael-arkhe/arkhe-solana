use async_trait::async_trait;
use base64::Engine as _;
use borsh::BorshDeserialize;
use chrono::{DateTime, Utc};
use circle_gateway::{
    CctpError, CctpRelayer, CctpSettlementReceipt, CircleIrisClient, ManagedCctpSolanaConfig,
    ManagedCctpSolanaPort, RoyaltySplit, SettlementNonceStore,
};
use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;
use wormhole_ntt::{
    GuardianSetProvider, ManagedWormholeExecutorConfig, ManagedWormholeExecutorPort, NttMode,
    NttSettlementReceipt, VaaReplayStore, WormholeNttError, WormholeNttRelayer,
};

pub use crate::settlement_codec::{
    anchor_account_discriminator, anchor_discriminator, anchor_instruction_discriminator,
    build_anchor_authorization_message, build_anchor_record_instruction,
    build_ed25519_voucher_instruction, build_settle_royalty_instruction,
    build_settle_royalty_with_mmr_proof_instruction, build_settlement_voucher_message,
    build_verify_mmr_inclusion_instruction, decode_anchor_account, decode_work_account_data,
    derive_checkpoint_pda, derive_receipt_pda, derive_record_hash, derive_work_pda,
    deserialize_legacy_transaction, parse_record_hash_hex, parse_signer_keypair,
    serialize_unsigned_legacy_transaction, sign_and_serialize_legacy_transaction,
    validate_creator_wallet, validate_metadata_uri, validate_solana_tx_packet_size,
    verify_ed25519_voucher_instruction, MmrInclusionProofArgs, MmrRootCheckpointAccountLayout,
    OnChainWorkAccount, RoyaltySettlementMode, ANCHOR_AUTH_DOMAIN, ANCHOR_AUTH_MESSAGE_LEN,
    MAX_METADATA_URI_LEN, MAX_MMR_PEAKS, MAX_MMR_PROOF_DEPTH, MAX_MMR_SINGLE_TX_HASHES,
    MMR_ROOT_CHECKPOINT_ACCOUNT_LEN, MMR_ROOT_CHECKPOINT_INIT_SPACE, MMR_ROOT_HISTORY_LEN,
    MMR_ROOT_SEED, RECEIPT_SEED, ROYALTY_VOUCHER_DOMAIN_V2, ROYALTY_VOUCHER_MESSAGE_LEN,
    SOLANA_TX_PACKET_LIMIT_BYTES, SYSTEM_PROGRAM_ID, WORK_SEED,
};
pub use crate::settlement_rpc::{
    validate_solana_program_id, RpcSolanaSettlement, DEFAULT_SOLANA_PROGRAM_ID,
};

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
    use circle_gateway::CctpBurnEvent;
    use std::time::Duration;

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
}
