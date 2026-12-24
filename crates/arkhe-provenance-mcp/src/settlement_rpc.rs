//! Solana JSON-RPC settlement adapter (`RpcSolanaSettlement`), program ID validation,
//! and `SolanaSettlementPort` implementation.

use crate::settlement::{
    OnChainRoyaltyAccount, OnChainRoyaltyReceiptAccount, PreparedSolanaAnchorTx, SettlementError,
    SolanaAnchorReceipt, SolanaAnchorRequest, SolanaRoyaltySettlementRequest, SolanaSettlementPort,
    VerifiedSolanaAnchor,
};
use crate::settlement_codec::{
    build_anchor_authorization_message, build_anchor_record_instruction,
    build_ed25519_voucher_instruction, build_settle_royalty_instruction,
    build_settlement_voucher_message, decode_anchor_account, decode_work_account_data,
    derive_receipt_pda, derive_record_hash, derive_work_pda, parse_record_hash_hex,
    serialize_unsigned_legacy_transaction, sign_and_serialize_legacy_transaction,
    validate_creator_wallet, validate_metadata_uri, validate_solana_tx_packet_size,
    OnChainWorkAccount, RoyaltySettlementMode,
};
use async_trait::async_trait;
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

/// Deployed `arkhe-verify` Anchor program ID matching `programs/arkhe-verify/src/lib.rs`
/// and `Anchor.toml`.
pub const DEFAULT_SOLANA_PROGRAM_ID: &str = "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY";

/// Default slot validity window for royalty settlement vouchers (~60 seconds at 400ms/slot).
const DEFAULT_VOUCHER_EXPIRY_SLOTS: u64 = 150;

/// Maximum confirmation polling attempts for submitted Solana transactions.
const CONFIRM_MAX_ATTEMPTS: usize = 30;

/// Delay between `getSignatureStatuses` confirmation polls.
const CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Read-only JSON-RPC Solana settlement client.
///
/// Holds zero private keys by default: prepares unsigned `anchor_record` transactions for caller
/// signing and verifies on-chain `Work` PDAs via strict program ownership and Borsh decoding.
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
            RoyaltySettlementMode::Direct,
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

    /// Submits a signed `anchor_record` transaction with the mandatory preceding
    /// `Ed25519SigVerify` `ARKHE-ANCHOR-V1\0` pre-authorization signed by `checkpoint.authority`.
    pub async fn anchor_evidence(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError> {
        let payer = self.signer.as_deref().ok_or_else(|| {
            SettlementError::InvalidConfig(
                "ARKHE_SOLANA_SIGNER_KEYPAIR is required for live Solana anchoring".into(),
            )
        })?;
        let voucher_authority = self.voucher_authority.as_deref().unwrap_or(payer);
        let payer_pubkey = Pubkey::new_from_array(payer.verifying_key().to_bytes());
        let voucher_authority_pubkey =
            Pubkey::new_from_array(voucher_authority.verifying_key().to_bytes());
        let record_hash = derive_record_hash(&request.content_hash)?;
        let metadata_uri = if request.metadata_uri.trim().is_empty() {
            format!("arkhe://evidence/{}", request.evidence_hash.trim())
        } else {
            request.metadata_uri.trim().to_owned()
        };

        let current_slot = self.fetch_current_slot().await?;
        let expiry_slot = current_slot.saturating_add(DEFAULT_VOUCHER_EXPIRY_SLOTS);
        let auth_message = build_anchor_authorization_message(
            &self.program_id,
            &record_hash,
            &payer_pubkey,
            expiry_slot,
        );
        let auth_sig = voucher_authority.sign(&auth_message).to_bytes();
        let ed25519_ix =
            build_ed25519_voucher_instruction(&voucher_authority_pubkey, &auth_sig, &auth_message)?;
        let (anchor_ix, _, _) = build_anchor_record_instruction(
            &self.program_id,
            &payer_pubkey,
            record_hash,
            &metadata_uri,
            expiry_slot,
        )?;

        let receipt = self
            .submit_and_confirm_transaction(&[ed25519_ix, anchor_ix], payer)
            .await?;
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
        let voucher_authority = self.voucher_authority.as_deref().ok_or_else(|| {
            SettlementError::InvalidConfig(
                "ARKHE_SOLANA_VOUCHER_AUTHORITY_KEYPAIR is required to prepare pre-authorized anchor_record transactions".into(),
            )
        })?;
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

        let voucher_authority_pubkey =
            Pubkey::new_from_array(voucher_authority.verifying_key().to_bytes());
        let expiry_slot = slot.saturating_add(DEFAULT_VOUCHER_EXPIRY_SLOTS);
        let auth_message = build_anchor_authorization_message(
            &self.program_id,
            &record_hash,
            &authority,
            expiry_slot,
        );
        let auth_sig = voucher_authority.sign(&auth_message).to_bytes();
        let ed25519_ix =
            build_ed25519_voucher_instruction(&voucher_authority_pubkey, &auth_sig, &auth_message)?;
        let (anchor_ix, work_pda, work_bump) = build_anchor_record_instruction(
            &self.program_id,
            &authority,
            record_hash,
            &normalized_uri,
            expiry_slot,
        )?;
        let instructions = [ed25519_ix, anchor_ix];
        validate_solana_tx_packet_size(&instructions, &authority, "anchor_record", None)?;
        let message =
            Message::new_with_blockhash(&instructions, Some(&authority), &recent_blockhash);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settlement_codec::{
        anchor_account_discriminator, anchor_instruction_discriminator, derive_checkpoint_pda,
        deserialize_legacy_transaction, verify_ed25519_voucher_instruction, AnchorRecordArgs,
        RawWorkAccount, ANCHOR_AUTH_MESSAGE_LEN,
    };
    use axum::{routing::post, Json, Router};
    use borsh::BorshDeserialize;
    use ed25519_dalek::{Signer, SigningKey, Verifier};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;
    use uuid::Uuid;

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

    #[test]
    fn rpc_solana_settlement_debug_redacts_signing_keys() {
        let signer_seed = [0x4du8; 32];
        let voucher_seed = [0x9au8; 32];
        let signer = Arc::new(SigningKey::from_bytes(&signer_seed));
        let voucher = Arc::new(SigningKey::from_bytes(&voucher_seed));
        let rpc = RpcSolanaSettlement::with_signers(
            "http://127.0.0.1:8899",
            DEFAULT_SOLANA_PROGRAM_ID,
            Some(signer),
            Some(voucher),
        )
        .unwrap();

        let rendered = format!("{rpc:?}");
        assert!(rendered.contains("signer_configured: true"));
        assert!(rendered.contains("voucher_authority_configured: true"));
        assert!(!rendered.contains(&hex::encode(signer_seed)));
        assert!(!rendered.contains(&hex::encode(voucher_seed)));
        assert!(!rendered.contains("77, 77, 77"));
        assert!(!rendered.contains("154, 154, 154"));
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
        let voucher_authority = Arc::new(SigningKey::from_bytes(&[19u8; 32]));
        let voucher_authority_pubkey =
            Pubkey::new_from_array(voucher_authority.verifying_key().to_bytes());
        let record_hash = sample_record_hash();
        let record_hash_hex = hex::encode(record_hash);

        let settlement = RpcSolanaSettlement::with_signers(
            format!("http://{addr}"),
            DEFAULT_SOLANA_PROGRAM_ID,
            None,
            Some(Arc::clone(&voucher_authority)),
        )
        .unwrap();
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
        assert_eq!(message.instructions.len(), 2);

        // Instruction 0: Ed25519SigVerify pre-authorization (`ARKHE-ANCHOR-V1\0`, 120 B -> 232 B).
        let ed25519_compiled = &message.instructions[0];
        let ed25519_program_key =
            message.account_keys[usize::from(ed25519_compiled.program_id_index)];
        let ed25519_ix = Instruction {
            program_id: ed25519_program_key,
            accounts: vec![],
            data: ed25519_compiled.data.clone(),
        };
        assert_eq!(ed25519_ix.data.len(), 112 + ANCHOR_AUTH_MESSAGE_LEN);
        let program_key =
            message.account_keys[usize::from(message.instructions[1].program_id_index)];
        assert_eq!(program_key.to_string(), DEFAULT_SOLANA_PROGRAM_ID);
        let expected_expiry_slot = 420_000 + DEFAULT_VOUCHER_EXPIRY_SLOTS;
        let expected_auth_msg = build_anchor_authorization_message(
            &program_key,
            &record_hash,
            &creator_pubkey,
            expected_expiry_slot,
        );
        verify_ed25519_voucher_instruction(
            &ed25519_ix,
            &voucher_authority_pubkey,
            &expected_auth_msg,
        )
        .expect("Ed25519 pre-authorization instruction must verify against ARKHE-ANCHOR-V1");

        // Instruction 1: arkhe_verify::anchor_record (5 accounts + expiry_slot).
        let compiled = &message.instructions[1];
        let (expected_checkpoint, _) = derive_checkpoint_pda(&program_key);
        let (expected_pda, expected_bump) = derive_work_pda(&program_key, &record_hash);
        let instructions_sysvar =
            Pubkey::from_str("Sysvar1nstructions1111111111111111111111111").unwrap();
        assert_eq!(prepared.work_pda, expected_pda.to_string());
        assert_eq!(prepared.work_bump, expected_bump);

        assert_eq!(compiled.accounts.len(), 5);
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[0])],
            expected_checkpoint
        );
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[1])],
            expected_pda
        );
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[2])],
            creator_pubkey
        );
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[3])],
            instructions_sysvar
        );
        assert_eq!(
            message.account_keys[usize::from(compiled.accounts[4])],
            system_program::ID
        );

        // Verify Anchor discriminator + Borsh arguments (including expiry_slot)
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
        assert_eq!(decoded_args.expiry_slot, expected_expiry_slot);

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
    async fn prepare_anchor_transaction_fails_closed_without_voucher_authority() {
        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let creator_pubkey = Pubkey::new_from_array(signing_key.verifying_key().to_bytes());
        let settlement =
            RpcSolanaSettlement::new("http://127.0.0.1:8899", DEFAULT_SOLANA_PROGRAM_ID).unwrap();

        let err = settlement
            .prepare_anchor_transaction(SolanaAnchorRequest {
                request_id: Uuid::new_v4(),
                tenant_id: "tenant-creator".into(),
                evidence_hash: "e".repeat(64),
                content_hash: hex::encode(sample_record_hash()),
                envelope_hash: None,
                creator_wallet: creator_pubkey.to_string(),
                metadata_uri: "arkhe://evidence/test".into(),
            })
            .await
            .expect_err("prepare_anchor_transaction must fail closed without voucher_authority");
        assert!(matches!(err, SettlementError::InvalidConfig(_)));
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
}
