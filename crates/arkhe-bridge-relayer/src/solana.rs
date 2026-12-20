use crate::error::BridgeRelayerError;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Solana Compute Budget Program ID (`ComputeBudget111111111111111111111111111111`).
pub const COMPUTE_BUDGET_PROGRAM_ID: &str = "ComputeBudget111111111111111111111111111111";

/// Maximum serialized Solana legacy transaction packet size (IPv6 MTU minus headers).
pub const SOLANA_TX_PACKET_LIMIT_BYTES: usize = 1232;

/// 32-byte Solana public key wrapper with Base58 parsing and formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SolanaPubkey(pub [u8; 32]);

impl SolanaPubkey {
    pub fn from_base58(input: &str) -> Result<Self, BridgeRelayerError> {
        let bytes = bs58::decode(input.trim()).into_vec().map_err(|e| {
            BridgeRelayerError::SolanaEncoding(format!("invalid base58 pubkey: {e}"))
        })?;
        let arr: [u8; 32] = bytes.try_into().map_err(|v: Vec<u8>| {
            BridgeRelayerError::SolanaEncoding(format!(
                "expected 32-byte Solana pubkey, got {} bytes",
                v.len()
            ))
        })?;
        Ok(Self(arr))
    }

    pub fn to_base58(self) -> String {
        bs58::encode(self.0).into_string()
    }
}

/// Account metadata referenced by a Solana instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolanaAccountMeta {
    pub pubkey: SolanaPubkey,
    pub is_signer: bool,
    pub is_writable: bool,
}

impl SolanaAccountMeta {
    pub fn writable(pubkey: SolanaPubkey, is_signer: bool) -> Self {
        Self {
            pubkey,
            is_signer,
            is_writable: true,
        }
    }

    pub fn readonly(pubkey: SolanaPubkey, is_signer: bool) -> Self {
        Self {
            pubkey,
            is_signer,
            is_writable: false,
        }
    }
}

/// Protocol-agnostic Solana instruction submitted by `SolanaTxSubmitter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolanaInstruction {
    pub program_id: SolanaPubkey,
    pub accounts: Vec<SolanaAccountMeta>,
    pub data: Vec<u8>,
}

/// Configuration for the shared `SolanaTxSubmitter`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SolanaSubmitterConfig {
    pub rpc_url: String,
    pub commitment: String,
    pub compute_unit_limit: u32,
    pub min_priority_fee_microlamports: u64,
    pub max_priority_fee_microlamports: u64,
    pub priority_fee_escalation_step: u64,
    pub max_submit_attempts: u32,
    pub confirmation_poll_interval: Duration,
    pub confirmation_timeout_per_attempt: Duration,
    pub request_timeout: Duration,
    pub skip_preflight: bool,
}

impl Default for SolanaSubmitterConfig {
    fn default() -> Self {
        Self {
            rpc_url: "http://127.0.0.1:8899".to_owned(),
            commitment: "confirmed".to_owned(),
            compute_unit_limit: 300_000,
            min_priority_fee_microlamports: 5_000,
            max_priority_fee_microlamports: 500_000,
            priority_fee_escalation_step: 25_000,
            max_submit_attempts: 4,
            confirmation_poll_interval: Duration::from_millis(200),
            confirmation_timeout_per_attempt: Duration::from_secs(10),
            request_timeout: Duration::from_secs(15),
            skip_preflight: false,
        }
    }
}

/// Confirmation metadata returned after a Solana transaction lands on-chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmittedSolanaTx {
    pub signature: String,
    pub slot: Option<u64>,
    pub attempts: u32,
    pub priority_fee_microlamports: u64,
    pub blockhash: String,
}

/// On-chain reconciliation verdict returned by `SolanaTxSubmitter::check_signature_status`
/// via Solana JSON-RPC `getSignatureStatuses`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureReconciliationStatus {
    /// Transaction reached the configured confirmation commitment without error.
    Confirmed { slot: Option<u64> },
    /// Transaction landed on-chain and definitively failed (`err != null`).
    FailedOnChain { reason: String },
    /// Transaction is still unconfirmed or not yet visible on RPC; unsafe to re-dispatch.
    PendingOrUnknown,
}

/// Shared Solana transaction submission engine handling blockhash refresh, dynamic priority fees,
/// Ed25519 signing, wire encoding, confirmation polling, and congestion retries.
#[derive(Clone)]
pub struct SolanaTxSubmitter {
    config: SolanaSubmitterConfig,
    payer_key: SigningKey,
    payer_pubkey: SolanaPubkey,
    http: Client,
}

impl SolanaTxSubmitter {
    pub fn new(
        config: SolanaSubmitterConfig,
        payer_secret_key: [u8; 32],
    ) -> Result<Self, BridgeRelayerError> {
        if config.rpc_url.trim().is_empty() {
            return Err(BridgeRelayerError::InvalidConfig(
                "solana rpc_url must not be empty".into(),
            ));
        }
        if config.max_submit_attempts == 0 {
            return Err(BridgeRelayerError::InvalidConfig(
                "max_submit_attempts must be >= 1".into(),
            ));
        }
        let payer_key = SigningKey::from_bytes(&payer_secret_key);
        let payer_pubkey = SolanaPubkey(payer_key.verifying_key().to_bytes());
        let http = Client::builder()
            .timeout(config.request_timeout)
            .build()
            .map_err(|e| BridgeRelayerError::InvalidConfig(e.to_string()))?;

        Ok(Self {
            config,
            payer_key,
            payer_pubkey,
            http,
        })
    }

    pub fn payer_pubkey(&self) -> SolanaPubkey {
        self.payer_pubkey
    }

    pub fn rpc_url(&self) -> &str {
        &self.config.rpc_url
    }

    /// Submits `instructions` with ComputeBudget priority fee instructions, refreshing the
    /// blockhash and escalating the priority fee on each retry until confirmed or exhausted.
    pub async fn submit_instructions(
        &self,
        instructions: Vec<SolanaInstruction>,
    ) -> Result<SubmittedSolanaTx, BridgeRelayerError> {
        if instructions.is_empty() {
            return Err(BridgeRelayerError::SolanaEncoding(
                "cannot submit empty instruction list".into(),
            ));
        }

        let base_fee = self.estimate_priority_fee().await;
        let compute_budget_program = SolanaPubkey::from_base58(COMPUTE_BUDGET_PROGRAM_ID)?;
        let mut last_submitted_signature: Option<String> = None;

        for attempt in 1..=self.config.max_submit_attempts {
            let blockhash_str = match self.fetch_latest_blockhash().await {
                Ok(bh) => bh,
                Err(err) => {
                    if let Some(sig) = last_submitted_signature {
                        return Err(BridgeRelayerError::ReconciliationRequired {
                            solana_tx_signature: Some(sig),
                            reason: format!(
                                "failed to refresh blockhash after prior dispatch: {err}"
                            ),
                        });
                    }
                    return Err(err);
                }
            };
            let blockhash_bytes = decode_blockhash(&blockhash_str)?;

            let priority_fee = base_fee
                .saturating_add(
                    u64::from(attempt - 1).saturating_mul(self.config.priority_fee_escalation_step),
                )
                .clamp(
                    self.config.min_priority_fee_microlamports,
                    self.config.max_priority_fee_microlamports,
                );

            let mut full_instructions = Vec::with_capacity(instructions.len() + 2);
            full_instructions.push(set_compute_unit_limit_ix(
                compute_budget_program,
                self.config.compute_unit_limit,
            ));
            full_instructions.push(set_compute_unit_price_ix(
                compute_budget_program,
                priority_fee,
            ));
            full_instructions.extend(instructions.iter().cloned());

            let (wire_tx, expected_sig) =
                self.build_and_sign_legacy_tx(&full_instructions, blockhash_bytes)?;
            let wire_b64 = BASE64_STANDARD.encode(&wire_tx);

            let rpc_sig = match self
                .rpc_call(
                    "sendTransaction",
                    json!([
                        wire_b64,
                        {
                            "encoding": "base64",
                            "skipPreflight": self.config.skip_preflight,
                            "preflightCommitment": self.config.commitment,
                            "maxRetries": 0
                        }
                    ]),
                )
                .await
            {
                Ok(val) => {
                    let sig = val
                        .as_str()
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| expected_sig.clone());
                    last_submitted_signature = Some(sig.clone());
                    sig
                }
                Err(BridgeRelayerError::SolanaTransport(msg)) => {
                    last_submitted_signature = Some(expected_sig.clone());
                    tracing::warn!(
                        attempt,
                        max_attempts = self.config.max_submit_attempts,
                        signature = %expected_sig,
                        error = %msg,
                        "sendTransaction encountered ambiguous transport error"
                    );
                    if attempt == self.config.max_submit_attempts {
                        return Err(BridgeRelayerError::ReconciliationRequired {
                            solana_tx_signature: last_submitted_signature,
                            reason: format!(
                                "ambiguous transport error during sendTransaction: {msg}"
                            ),
                        });
                    }
                    tokio::time::sleep(self.config.confirmation_poll_interval).await;
                    continue;
                }
                Err(err) => {
                    tracing::warn!(
                        attempt,
                        max_attempts = self.config.max_submit_attempts,
                        error = %err,
                        "sendTransaction failed; retrying with fresh blockhash"
                    );
                    if attempt == self.config.max_submit_attempts {
                        if let Some(sig) = last_submitted_signature {
                            return Err(BridgeRelayerError::ReconciliationRequired {
                                solana_tx_signature: Some(sig),
                                reason: format!(
                                    "sendTransaction failed after prior dispatch: {err}"
                                ),
                            });
                        }
                        return Err(err);
                    }
                    tokio::time::sleep(self.config.confirmation_poll_interval).await;
                    continue;
                }
            };

            match self.poll_confirmation(&rpc_sig).await {
                Ok(ConfirmationPollOutcome::Confirmed { slot }) => {
                    return Ok(SubmittedSolanaTx {
                        signature: rpc_sig,
                        slot,
                        attempts: attempt,
                        priority_fee_microlamports: priority_fee,
                        blockhash: blockhash_str,
                    });
                }
                Ok(ConfirmationPollOutcome::NotConfirmed) => {
                    tracing::warn!(
                        attempt,
                        signature = %rpc_sig,
                        priority_fee,
                        "transaction not confirmed before timeout; refreshing blockhash and escalating fee"
                    );
                }
                Err(err @ BridgeRelayerError::SolanaTxFailed { .. }) => {
                    return Err(err);
                }
                Err(err) => {
                    return Err(BridgeRelayerError::ReconciliationRequired {
                        solana_tx_signature: Some(rpc_sig),
                        reason: format!("confirmation polling failed after dispatch: {err}"),
                    });
                }
            }
        }

        Err(BridgeRelayerError::ReconciliationRequired {
            solana_tx_signature: last_submitted_signature,
            reason: format!(
                "solana transaction confirmation exhausted after {} attempts",
                self.config.max_submit_attempts
            ),
        })
    }

    /// Queries Solana JSON-RPC `getSignatureStatuses` once to reconcile a previously dispatched
    /// transaction before allowing any retry or finalizing settlement.
    pub async fn check_signature_status(
        &self,
        signature: &str,
    ) -> Result<SignatureReconciliationStatus, BridgeRelayerError> {
        let result = self
            .rpc_call(
                "getSignatureStatuses",
                json!([[signature], { "searchTransactionHistory": true }]),
            )
            .await?;

        if let Some(status_obj) = result.pointer("/value/0").filter(|value| !value.is_null()) {
            if let Some(tx_err) = status_obj.get("err").filter(|value| !value.is_null()) {
                return Ok(SignatureReconciliationStatus::FailedOnChain {
                    reason: tx_err.to_string(),
                });
            }

            let confirmation_status = status_obj
                .get("confirmationStatus")
                .and_then(Value::as_str)
                .unwrap_or("");
            let is_confirmed = match self.config.commitment.as_str() {
                "finalized" => confirmation_status == "finalized",
                "processed" => {
                    matches!(confirmation_status, "processed" | "confirmed" | "finalized")
                }
                _ => matches!(confirmation_status, "confirmed" | "finalized"),
            };

            if is_confirmed {
                let slot = status_obj.get("slot").and_then(Value::as_u64);
                return Ok(SignatureReconciliationStatus::Confirmed { slot });
            }
        }

        Ok(SignatureReconciliationStatus::PendingOrUnknown)
    }

    async fn fetch_latest_blockhash(&self) -> Result<String, BridgeRelayerError> {
        let result = self
            .rpc_call(
                "getLatestBlockhash",
                json!([{ "commitment": self.config.commitment }]),
            )
            .await?;

        result
            .pointer("/value/blockhash")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                BridgeRelayerError::SolanaRpc(
                    "getLatestBlockhash response missing value.blockhash".into(),
                )
            })
    }

    async fn estimate_priority_fee(&self) -> u64 {
        let Ok(result) = self
            .rpc_call("getRecentPrioritizationFees", json!([]))
            .await
        else {
            return self.config.min_priority_fee_microlamports;
        };

        let mut fees: Vec<u64> = result
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.get("prioritizationFee").and_then(Value::as_u64))
            .filter(|&fee| fee > 0)
            .collect();

        if fees.is_empty() {
            return self.config.min_priority_fee_microlamports;
        }
        fees.sort_unstable();
        let median = fees[fees.len() / 2];
        median.clamp(
            self.config.min_priority_fee_microlamports,
            self.config.max_priority_fee_microlamports,
        )
    }

    async fn poll_confirmation(
        &self,
        signature: &str,
    ) -> Result<ConfirmationPollOutcome, BridgeRelayerError> {
        let deadline = Instant::now() + self.config.confirmation_timeout_per_attempt;

        loop {
            let result = self
                .rpc_call(
                    "getSignatureStatuses",
                    json!([[signature], { "searchTransactionHistory": true }]),
                )
                .await?;

            if let Some(status_obj) = result.pointer("/value/0").filter(|value| !value.is_null()) {
                if let Some(tx_err) = status_obj.get("err").filter(|value| !value.is_null()) {
                    return Err(BridgeRelayerError::SolanaTxFailed {
                        signature: signature.to_owned(),
                        reason: tx_err.to_string(),
                    });
                }

                let confirmation_status = status_obj
                    .get("confirmationStatus")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let is_confirmed = match self.config.commitment.as_str() {
                    "finalized" => confirmation_status == "finalized",
                    "processed" => {
                        matches!(confirmation_status, "processed" | "confirmed" | "finalized")
                    }
                    _ => matches!(confirmation_status, "confirmed" | "finalized"),
                };

                if is_confirmed {
                    let slot = status_obj.get("slot").and_then(Value::as_u64);
                    return Ok(ConfirmationPollOutcome::Confirmed { slot });
                }
            }

            if Instant::now() >= deadline {
                return Ok(ConfirmationPollOutcome::NotConfirmed);
            }
            tokio::time::sleep(self.config.confirmation_poll_interval).await;
        }
    }

    async fn rpc_call(&self, method: &str, params: Value) -> Result<Value, BridgeRelayerError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });

        let response = self
            .http
            .post(&self.config.rpc_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| BridgeRelayerError::SolanaTransport(e.to_string()))?;

        let status = response.status();
        let body: Value = response
            .json()
            .await
            .map_err(|e| BridgeRelayerError::SolanaTransport(e.to_string()))?;

        if !status.is_success() {
            return Err(BridgeRelayerError::SolanaRpc(format!(
                "HTTP {status} from Solana RPC on {method}"
            )));
        }

        if let Some(err) = body.get("error").filter(|v| !v.is_null()) {
            return Err(BridgeRelayerError::SolanaRpc(format!("{method}: {err}")));
        }

        body.get("result").cloned().ok_or_else(|| {
            BridgeRelayerError::SolanaRpc(format!("missing result in {method} response"))
        })
    }

    fn build_and_sign_legacy_tx(
        &self,
        instructions: &[SolanaInstruction],
        recent_blockhash: [u8; 32],
    ) -> Result<(Vec<u8>, String), BridgeRelayerError> {
        let mut account_privileges: BTreeMap<SolanaPubkey, (bool, bool)> = BTreeMap::new();
        // Fee payer is always writable signer at index 0.
        account_privileges.insert(self.payer_pubkey, (true, true));

        for ix in instructions {
            let entry = account_privileges
                .entry(ix.program_id)
                .or_insert((false, false));
            entry.0 |= false;
            entry.1 |= false;

            for meta in &ix.accounts {
                let entry = account_privileges
                    .entry(meta.pubkey)
                    .or_insert((false, false));
                entry.0 |= meta.is_signer;
                entry.1 |= meta.is_writable;
            }
        }

        let mut writable_signers = vec![self.payer_pubkey];
        let mut readonly_signers = Vec::new();
        let mut writable_non_signers = Vec::new();
        let mut readonly_non_signers = Vec::new();

        for (pubkey, (is_signer, is_writable)) in account_privileges {
            if pubkey == self.payer_pubkey {
                continue;
            }
            match (is_signer, is_writable) {
                (true, true) => writable_signers.push(pubkey),
                (true, false) => readonly_signers.push(pubkey),
                (false, true) => writable_non_signers.push(pubkey),
                (false, false) => readonly_non_signers.push(pubkey),
            }
        }

        let num_required_signatures = u8::try_from(writable_signers.len() + readonly_signers.len())
            .map_err(|_| BridgeRelayerError::SolanaEncoding("too many signers".into()))?;
        let num_readonly_signed = u8::try_from(readonly_signers.len())
            .map_err(|_| BridgeRelayerError::SolanaEncoding("too many readonly signers".into()))?;
        let num_readonly_unsigned = u8::try_from(readonly_non_signers.len()).map_err(|_| {
            BridgeRelayerError::SolanaEncoding("too many readonly unsigned accounts".into())
        })?;

        let mut ordered_keys = Vec::with_capacity(
            writable_signers.len()
                + readonly_signers.len()
                + writable_non_signers.len()
                + readonly_non_signers.len(),
        );
        ordered_keys.extend(writable_signers);
        ordered_keys.extend(readonly_signers);
        ordered_keys.extend(writable_non_signers);
        ordered_keys.extend(readonly_non_signers);

        let key_index = |pk: SolanaPubkey| -> Result<u8, BridgeRelayerError> {
            ordered_keys
                .iter()
                .position(|k| *k == pk)
                .and_then(|idx| u8::try_from(idx).ok())
                .ok_or_else(|| {
                    BridgeRelayerError::SolanaEncoding("account index out of bounds".into())
                })
        };

        let mut message = Vec::new();
        message.push(num_required_signatures);
        message.push(num_readonly_signed);
        message.push(num_readonly_unsigned);

        encode_short_u16(&mut message, ordered_keys.len())?;
        for pk in &ordered_keys {
            message.extend_from_slice(&pk.0);
        }
        message.extend_from_slice(&recent_blockhash);

        encode_short_u16(&mut message, instructions.len())?;
        for ix in instructions {
            message.push(key_index(ix.program_id)?);
            encode_short_u16(&mut message, ix.accounts.len())?;
            for meta in &ix.accounts {
                message.push(key_index(meta.pubkey)?);
            }
            encode_short_u16(&mut message, ix.data.len())?;
            message.extend_from_slice(&ix.data);
        }

        let serialized_tx_len = 1 + 64 + message.len();
        if serialized_tx_len > SOLANA_TX_PACKET_LIMIT_BYTES {
            return Err(BridgeRelayerError::SolanaEncoding(format!(
                "serialized Solana legacy transaction size {serialized_tx_len} exceeds {SOLANA_TX_PACKET_LIMIT_BYTES}-byte packet limit"
            )));
        }

        let signature = self.payer_key.sign(&message);
        let sig_bytes = signature.to_bytes();
        let sig_b58 = bs58::encode(sig_bytes).into_string();

        let mut tx = Vec::with_capacity(serialized_tx_len);
        encode_short_u16(&mut tx, 1)?;
        tx.extend_from_slice(&sig_bytes);
        tx.extend_from_slice(&message);

        Ok((tx, sig_b58))
    }
}

enum ConfirmationPollOutcome {
    Confirmed { slot: Option<u64> },
    NotConfirmed,
}

fn decode_blockhash(blockhash: &str) -> Result<[u8; 32], BridgeRelayerError> {
    let bytes = bs58::decode(blockhash.trim()).into_vec().map_err(|e| {
        BridgeRelayerError::SolanaEncoding(format!("invalid blockhash base58: {e}"))
    })?;
    bytes.try_into().map_err(|v: Vec<u8>| {
        BridgeRelayerError::SolanaEncoding(format!(
            "expected 32-byte blockhash, got {} bytes",
            v.len()
        ))
    })
}

fn encode_short_u16(out: &mut Vec<u8>, len: usize) -> Result<(), BridgeRelayerError> {
    let mut rem = u16::try_from(len).map_err(|_| {
        BridgeRelayerError::SolanaEncoding(format!("compact-u16 length overflow: {len}"))
    })?;
    loop {
        let mut elem = (rem & 0x7f) as u8;
        rem >>= 7;
        if rem == 0 {
            out.push(elem);
            break;
        } else {
            elem |= 0x80;
            out.push(elem);
        }
    }
    Ok(())
}

/// ComputeBudget::SetComputeUnitLimit (discriminator 2, u32 LE).
fn set_compute_unit_limit_ix(program_id: SolanaPubkey, units: u32) -> SolanaInstruction {
    let mut data = Vec::with_capacity(5);
    data.push(2u8);
    data.extend_from_slice(&units.to_le_bytes());
    SolanaInstruction {
        program_id,
        accounts: Vec::new(),
        data,
    }
}

/// ComputeBudget::SetComputeUnitPrice (discriminator 3, u64 LE microlamports).
fn set_compute_unit_price_ix(program_id: SolanaPubkey, micro_lamports: u64) -> SolanaInstruction {
    let mut data = Vec::with_capacity(9);
    data.push(3u8);
    data.extend_from_slice(&micro_lamports.to_le_bytes());
    SolanaInstruction {
        program_id,
        accounts: Vec::new(),
        data,
    }
}
