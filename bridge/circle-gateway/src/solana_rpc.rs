use crate::error::CctpError;
use crate::relayer::SolanaSettlementPort;
use crate::types::CctpBurnEvent;
use async_trait::async_trait;
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Circle CCTP V2 Solana MessageTransmitterV2 program ID (mainnet & devnet).
pub const DEFAULT_SOLANA_CCTP_V2_MESSAGE_TRANSMITTER_PROGRAM: &str =
    "CCTPV2Sm4AdWt5296sk4P66VBZ7bEhcARwFaaS9YPbeC";

/// Circle CCTP V2 Solana TokenMessengerMinterV2 program ID (mainnet & devnet).
pub const DEFAULT_SOLANA_CCTP_V2_TOKEN_MESSENGER_MINTER_PROGRAM: &str =
    "CCTPV2vPZJS2u2BBsUoscuikbYjnpFmbFsvVuJdgUMQe";

/// Maximum serialized Solana transaction packet size (IPv6 MTU minus headers).
pub const SOLANA_TX_PACKET_LIMIT_BYTES: usize = 1232;

/// On-chain Solana Address Lookup Table (ALT) account used for Versioned Transaction v0 compression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressLookupTableAccount {
    pub key: [u8; 32],
    pub addresses: Vec<[u8; 32]>,
}

/// Account metadata entry for a Solana instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolanaAccountMeta {
    pub pubkey: [u8; 32],
    pub is_signer: bool,
    pub is_writable: bool,
}

impl SolanaAccountMeta {
    pub fn from_base58(
        pubkey_b58: &str,
        is_signer: bool,
        is_writable: bool,
    ) -> Result<Self, CctpError> {
        let pubkey = decode_pubkey_32(pubkey_b58)?;
        Ok(Self {
            pubkey,
            is_signer,
            is_writable,
        })
    }
}

/// Configuration for `SolanaRpcSettlementPort` (Circle CCTP V2).
#[derive(Clone)]
pub struct SolanaRpcSettlementConfig {
    pub rpc_url: String,
    pub message_transmitter_program_id: [u8; 32],
    pub token_messenger_minter_program_id: [u8; 32],
    pub usdc_mint: [u8; 32],
    pub payer_secret_key: [u8; 32],
    /// Address Lookup Tables (ALTs) used to compress Versioned Transaction v0 packets <= 1232 bytes.
    pub address_lookup_tables: Vec<AddressLookupTableAccount>,
    pub commitment: String,
    pub request_timeout: Duration,
    pub confirm_timeout: Duration,
    pub poll_interval: Duration,
}

impl std::fmt::Debug for SolanaRpcSettlementConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SolanaRpcSettlementConfig")
            .field("rpc_url", &self.rpc_url)
            .field(
                "message_transmitter_program_id",
                &bs58::encode(self.message_transmitter_program_id).into_string(),
            )
            .field(
                "token_messenger_minter_program_id",
                &bs58::encode(self.token_messenger_minter_program_id).into_string(),
            )
            .field("usdc_mint", &bs58::encode(self.usdc_mint).into_string())
            .field("payer_secret_key", &"[REDACTED]")
            .field(
                "address_lookup_tables_len",
                &self.address_lookup_tables.len(),
            )
            .field("commitment", &self.commitment)
            .finish()
    }
}

/// Production `SolanaSettlementPort` that builds, signs, submits, and confirms Circle CCTP V2
/// `receive_message` transactions via Solana JSON-RPC.
#[derive(Clone)]
pub struct SolanaRpcSettlementPort {
    config: SolanaRpcSettlementConfig,
    http: Client,
}

impl SolanaRpcSettlementPort {
    pub fn new(config: SolanaRpcSettlementConfig) -> Result<Self, CctpError> {
        if config.rpc_url.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "solana rpc_url must not be empty".into(),
            ));
        }
        if config.message_transmitter_program_id == [0u8; 32]
            || config.token_messenger_minter_program_id == [0u8; 32]
            || config.usdc_mint == [0u8; 32]
        {
            return Err(CctpError::InvalidRequest(
                "CCTP V2 program IDs and usdc_mint must be non-zero".into(),
            ));
        }
        let http = Client::builder()
            .timeout(config.request_timeout)
            .build()
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        Ok(Self { config, http })
    }

    /// Returns the 32-byte Ed25519 public key of the configured fee payer / relayer signer.
    pub fn payer_pubkey(&self) -> [u8; 32] {
        let signing_key = SigningKey::from_bytes(&self.config.payer_secret_key);
        signing_key.verifying_key().to_bytes()
    }

    async fn rpc_call(&self, method: &str, params: Value) -> Result<Value, CctpError> {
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
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        let status = response.status();
        let body: Value = response
            .json()
            .await
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        if !status.is_success() {
            return Err(CctpError::SolanaDispatch(format!(
                "Solana RPC {method} returned HTTP {status}"
            )));
        }
        if let Some(err) = body.get("error") {
            return Err(CctpError::SolanaDispatch(format!(
                "Solana RPC {method} error: {err}"
            )));
        }

        body.get("result").cloned().ok_or_else(|| {
            CctpError::SolanaDispatch(format!("Solana RPC {method} missing result field"))
        })
    }

    async fn fetch_latest_blockhash(&self) -> Result<[u8; 32], CctpError> {
        let result = self
            .rpc_call(
                "getLatestBlockhash",
                json!([{"commitment": self.config.commitment}]),
            )
            .await?;

        let blockhash_b58 = result
            .pointer("/value/blockhash")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                CctpError::SolanaDispatch("getLatestBlockhash missing value.blockhash".into())
            })?;

        decode_pubkey_32(blockhash_b58)
    }

    async fn confirm_signature(&self, signature: &str) -> Result<(), CctpError> {
        let deadline = Instant::now() + self.config.confirm_timeout;

        loop {
            let result = self
                .rpc_call(
                    "getSignatureStatuses",
                    json!([[signature], {"searchTransactionHistory": true}]),
                )
                .await?;

            if let Some(status_entry) = result.pointer("/value/0").filter(|value| !value.is_null())
            {
                if let Some(err) = status_entry.get("err").filter(|e| !e.is_null()) {
                    return Err(CctpError::SolanaDispatch(format!(
                        "Solana transaction {signature} failed on-chain: {err}"
                    )));
                }
                let confirmation = status_entry
                    .get("confirmationStatus")
                    .and_then(Value::as_str);
                let is_confirmed = match self.config.commitment.as_str() {
                    "finalized" => confirmation == Some("finalized"),
                    _ => matches!(confirmation, Some("confirmed" | "finalized")),
                };
                if is_confirmed {
                    return Ok(());
                }
            }

            if Instant::now() >= deadline {
                return Err(CctpError::SolanaDispatch(format!(
                    "timed out waiting for confirmation of Solana transaction {signature}"
                )));
            }

            tokio::time::sleep(self.config.poll_interval).await;
        }
    }
}

#[async_trait]
impl SolanaSettlementPort for SolanaRpcSettlementPort {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        _deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        if event.message_bytes.is_empty() {
            return Err(CctpError::InvalidRequest(
                "CCTP burn event message_bytes must not be empty".into(),
            ));
        }

        let attestation_bytes = hex::decode(attestation_hex.trim().trim_start_matches("0x"))
            .map_err(|e| CctpError::AttestationFailed(format!("invalid attestation hex: {e}")))?;
        if attestation_bytes.is_empty() {
            return Err(CctpError::AttestationFailed(
                "attestation bytes must not be empty".into(),
            ));
        }

        let instruction_data =
            encode_receive_message_instruction(&event.message_bytes, &attestation_bytes)?;
        let recent_blockhash = self.fetch_latest_blockhash().await?;
        let signing_key = SigningKey::from_bytes(&self.config.payer_secret_key);

        let payer_pubkey = signing_key.verifying_key().to_bytes();
        let placeholder_accounts = vec![SolanaAccountMeta {
            pubkey: payer_pubkey,
            is_signer: true,
            is_writable: true,
        }];
        let tx_bytes = build_signed_legacy_transaction(
            &signing_key,
            self.config.message_transmitter_program_id,
            &placeholder_accounts,
            &instruction_data,
            recent_blockhash,
        )?;

        let tx_b64 = base64::engine::general_purpose::STANDARD.encode(&tx_bytes);
        let send_result = self
            .rpc_call(
                "sendTransaction",
                json!([
                    tx_b64,
                    {
                        "encoding": "base64",
                        "skipPreflight": false,
                        "preflightCommitment": self.config.commitment,
                    }
                ]),
            )
            .await?;

        let signature = send_result
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                CctpError::SolanaDispatch("sendTransaction did not return a signature".into())
            })?
            .to_owned();

        self.confirm_signature(&signature).await?;
        Ok(signature)
    }
}

/// Computes Anchor's 8-byte instruction discriminator `sha256("global:receive_message")[..8]`.
pub fn receive_message_discriminator() -> [u8; 8] {
    let digest = Sha256::digest(b"global:receive_message");
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Encodes Circle CCTP Solana MessageTransmitter `receive_message(ReceiveMessageParams { message, attestation })`
/// instruction data in Anchor/Borsh wire format.
pub fn encode_receive_message_instruction(
    message: &[u8],
    attestation: &[u8],
) -> Result<Vec<u8>, CctpError> {
    let msg_len = u32::try_from(message.len())
        .map_err(|_| CctpError::InvalidRequest("CCTP message exceeds u32 length".into()))?;
    let att_len = u32::try_from(attestation.len())
        .map_err(|_| CctpError::InvalidRequest("CCTP attestation exceeds u32 length".into()))?;

    let mut data = Vec::with_capacity(8 + 4 + message.len() + 4 + attestation.len());
    data.extend_from_slice(&receive_message_discriminator());
    data.extend_from_slice(&msg_len.to_le_bytes());
    data.extend_from_slice(message);
    data.extend_from_slice(&att_len.to_le_bytes());
    data.extend_from_slice(attestation);
    Ok(data)
}

/// Decodes a 32-byte base58 Solana public key or blockhash.
pub fn decode_pubkey_32(encoded: &str) -> Result<[u8; 32], CctpError> {
    let bytes = bs58::decode(encoded.trim())
        .into_vec()
        .map_err(|e| CctpError::InvalidRequest(format!("invalid base58 pubkey/hash: {e}")))?;
    if bytes.len() != 32 {
        return Err(CctpError::InvalidRequest(format!(
            "expected 32-byte base58 value, got {} bytes",
            bytes.len()
        )));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Compiles and Ed25519-signs a single-instruction Solana legacy transaction in pure safe Rust.
pub fn build_signed_legacy_transaction(
    payer_key: &SigningKey,
    program_id: [u8; 32],
    instruction_accounts: &[SolanaAccountMeta],
    instruction_data: &[u8],
    recent_blockhash: [u8; 32],
) -> Result<Vec<u8>, CctpError> {
    let payer_pubkey = payer_key.verifying_key().to_bytes();

    // Merge account privileges across payer, instruction accounts, and program ID.
    let mut privilege_map: HashMap<[u8; 32], (bool, bool)> = HashMap::new();
    privilege_map.insert(payer_pubkey, (true, true));

    for acc in instruction_accounts {
        let entry = privilege_map.entry(acc.pubkey).or_insert((false, false));
        entry.0 |= acc.is_signer;
        entry.1 |= acc.is_writable;
    }
    privilege_map.entry(program_id).or_insert((false, false));

    // Order account keys per Solana legacy message spec:
    // 1. writable signers (payer first)
    // 2. readonly signers
    // 3. writable non-signers
    // 4. readonly non-signers
    let mut writable_signers = vec![payer_pubkey];
    let mut readonly_signers = Vec::new();
    let mut writable_non_signers = Vec::new();
    let mut readonly_non_signers = Vec::new();

    for (&pubkey, &(is_signer, is_writable)) in &privilege_map {
        if pubkey == payer_pubkey {
            continue;
        }
        match (is_signer, is_writable) {
            (true, true) => writable_signers.push(pubkey),
            (true, false) => readonly_signers.push(pubkey),
            (false, true) => writable_non_signers.push(pubkey),
            (false, false) => readonly_non_signers.push(pubkey),
        }
    }

    // Deterministic ordering within each bucket (excluding payer which stays at index 0).
    writable_signers[1..].sort_unstable();
    readonly_signers.sort_unstable();
    writable_non_signers.sort_unstable();
    readonly_non_signers.sort_unstable();

    let num_required_signatures = u8::try_from(writable_signers.len() + readonly_signers.len())
        .map_err(|_| CctpError::SolanaDispatch("too many transaction signers".into()))?;
    if num_required_signatures != 1 {
        return Err(CctpError::SolanaDispatch(format!(
            "SolanaRpcSettlementPort supports single-signer relayer transactions, got {num_required_signatures} signers"
        )));
    }
    let num_readonly_signed = u8::try_from(readonly_signers.len())
        .map_err(|_| CctpError::SolanaDispatch("too many readonly signers".into()))?;
    let num_readonly_unsigned = u8::try_from(readonly_non_signers.len())
        .map_err(|_| CctpError::SolanaDispatch("too many readonly unsigned accounts".into()))?;

    let mut account_keys = Vec::with_capacity(privilege_map.len());
    account_keys.extend(writable_signers);
    account_keys.extend(readonly_signers);
    account_keys.extend(writable_non_signers);
    account_keys.extend(readonly_non_signers);

    let key_index: HashMap<[u8; 32], u8> = account_keys
        .iter()
        .enumerate()
        .map(|(idx, &key)| {
            let idx_u8 = u8::try_from(idx)
                .map_err(|_| CctpError::SolanaDispatch("too many transaction accounts".into()))?;
            Ok((key, idx_u8))
        })
        .collect::<Result<_, CctpError>>()?;

    let program_id_index = *key_index
        .get(&program_id)
        .ok_or_else(|| CctpError::SolanaDispatch("program_id missing from account keys".into()))?;

    let mut compiled_account_indices = Vec::with_capacity(instruction_accounts.len());
    for acc in instruction_accounts {
        let idx = *key_index
            .get(&acc.pubkey)
            .ok_or_else(|| CctpError::SolanaDispatch("instruction account missing".into()))?;
        compiled_account_indices.push(idx);
    }

    // Serialize legacy Message
    let mut message = Vec::new();
    message.push(num_required_signatures);
    message.push(num_readonly_signed);
    message.push(num_readonly_unsigned);
    encode_short_u16(account_keys.len(), &mut message)?;
    for key in &account_keys {
        message.extend_from_slice(key);
    }
    message.extend_from_slice(&recent_blockhash);
    // 1 compiled instruction
    encode_short_u16(1, &mut message)?;
    message.push(program_id_index);
    encode_short_u16(compiled_account_indices.len(), &mut message)?;
    message.extend_from_slice(&compiled_account_indices);
    encode_short_u16(instruction_data.len(), &mut message)?;
    message.extend_from_slice(instruction_data);

    // Enforce Solana 1232-byte UDP packet limit before signing or dispatching.
    let serialized_tx_len = 1 + 64 + message.len();
    if serialized_tx_len > SOLANA_TX_PACKET_LIMIT_BYTES {
        return Err(CctpError::SolanaDispatch(format!(
            "serialized Solana legacy transaction size {serialized_tx_len} exceeds {SOLANA_TX_PACKET_LIMIT_BYTES}-byte packet limit"
        )));
    }

    // Sign message with payer Ed25519 key
    let signature = payer_key.sign(&message);

    // Serialize legacy Transaction: [shortvec(1), sig(64), message...]
    let mut tx = Vec::with_capacity(serialized_tx_len);
    encode_short_u16(1, &mut tx)?;
    tx.extend_from_slice(&signature.to_bytes());
    tx.extend_from_slice(&message);
    Ok(tx)
}

fn encode_short_u16(len: usize, out: &mut Vec<u8>) -> Result<(), CctpError> {
    let mut rem = u16::try_from(len)
        .map_err(|_| CctpError::SolanaDispatch("compact-u16 length overflow".into()))?;
    loop {
        let mut elem = (rem & 0x7f) as u8;
        rem >>= 7;
        if rem == 0 {
            out.push(elem);
            break;
        }
        elem |= 0x80;
        out.push(elem);
    }
    Ok(())
}
