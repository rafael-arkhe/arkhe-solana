use crate::error::WormholeNttError;
use crate::types::{
    deterministic_ntt_nonce, NttMode, NttSettlementReceipt, VerifiedVaa, WormholeChainId,
};
use crate::vaa::{
    find_program_address, normalize_bytes32_id, parse_and_verify_vaa_async,
    validate_destination_ntt_manager, GuardianSetProvider,
};
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Port for completing verified Wormhole NTT royalty settlements on Solana.
#[async_trait]
pub trait SolanaNttPort: Send + Sync {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError>;
}

/// Idempotent replay guard store for consumed Wormhole VAAs.
#[async_trait]
pub trait VaaReplayStore: Send + Sync {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt>;
    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError>;
    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError>;
    async fn release(&self, vaa_hash: &str);
}

/// Canonical Solana legacy transaction packet size limit (MTU-safe UDP datagram limit).
pub const SOLANA_TX_PACKET_LIMIT_BYTES: usize = 1232;

/// Canonical Solana SPL Token Program ID.
pub const SPL_TOKEN_PROGRAM_ID: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// Canonical Solana Associated Token Account Program ID.
pub const ASSOCIATED_TOKEN_PROGRAM_ID: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";

fn anchor_discriminator(ix_name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"global:");
    hasher.update(ix_name.as_bytes());
    let digest = hasher.finalize();
    let mut disc = [0u8; 8];
    disc.copy_from_slice(&digest[..8]);
    disc
}

/// Canonical Anchor discriminator for the official Wormhole NTT Solana transceiver
/// `receive_wormhole_message` instruction: `sha256("global:receive_wormhole_message")[..8]`.
pub fn receive_wormhole_message_discriminator() -> [u8; 8] {
    anchor_discriminator("receive_wormhole_message")
}

/// Canonical Anchor discriminator for Wormhole NTT Solana `redeem`: `sha256("global:redeem")[..8]`.
pub fn redeem_discriminator() -> [u8; 8] {
    anchor_discriminator("redeem")
}

/// Canonical Anchor discriminator for Wormhole NTT Solana `release_inbound_mint`:
/// `sha256("global:release_inbound_mint")[..8]`.
pub fn release_inbound_mint_discriminator() -> [u8; 8] {
    anchor_discriminator("release_inbound_mint")
}

/// Canonical Anchor discriminator for Wormhole NTT Solana `release_inbound_unlock`:
/// `sha256("global:release_inbound_unlock")[..8]`.
pub fn release_inbound_unlock_discriminator() -> [u8; 8] {
    anchor_discriminator("release_inbound_unlock")
}

/// Encodes the canonical Wormhole NTT Solana `receive_wormhole_message` instruction data.
///
/// The VAA payload is read on-chain from the verified Wormhole `PostedVAA` account passed in
/// the instruction account metas, so instruction data consists solely of the 8-byte Anchor
/// discriminator.
pub fn encode_receive_wormhole_message_instruction() -> Vec<u8> {
    receive_wormhole_message_discriminator().to_vec()
}

/// Encodes the canonical Wormhole NTT Solana `redeem` instruction data.
pub fn encode_redeem_instruction() -> Vec<u8> {
    redeem_discriminator().to_vec()
}

/// Encodes Wormhole NTT Solana `release_inbound_mint` (`ReleaseInboundArgs { revert_on_delay }`).
pub fn encode_release_inbound_mint_instruction(revert_on_delay: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(9);
    data.extend_from_slice(&release_inbound_mint_discriminator());
    data.push(u8::from(revert_on_delay));
    data
}

/// Encodes Wormhole NTT Solana `release_inbound_unlock` (`ReleaseInboundArgs { revert_on_delay }`).
pub fn encode_release_inbound_unlock_instruction(revert_on_delay: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(9);
    data.extend_from_slice(&release_inbound_unlock_discriminator());
    data.push(u8::from(revert_on_delay));
    data
}

/// Dynamically derived per-VAA Wormhole NTT Solana PDAs for inbound settlement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NttInboundPdas {
    pub config: [u8; 32],
    pub peer: [u8; 32],
    pub transceiver_peer: [u8; 32],
    pub posted_vaa: [u8; 32],
    pub transceiver_message: [u8; 32],
    pub inbox_item: [u8; 32],
    pub inbox_rate_limit: [u8; 32],
    pub outbox_rate_limit: [u8; 32],
    pub token_authority: [u8; 32],
    pub custody: [u8; 32],
    pub recipient_ata: [u8; 32],
}

/// Derives all per-VAA Wormhole NTT Solana PDAs for `receive_wormhole_message`, `redeem`, and
/// `release_inbound_mint` / `release_inbound_unlock`.
pub fn derive_ntt_inbound_pdas(
    ntt_manager_program_id: &[u8; 32],
    wormhole_core_program_id: &[u8; 32],
    wormhole_transceiver_program_id: &[u8; 32],
    token_mint: &[u8; 32],
    vaa: &VerifiedVaa,
) -> Result<NttInboundPdas, WormholeNttError> {
    let spl_token_program_id = decode_pubkey(SPL_TOKEN_PROGRAM_ID)?;
    let ata_program_id = decode_pubkey(ASSOCIATED_TOKEN_PROGRAM_ID)?;
    let recipient_pubkey = decode_pubkey(&vaa.payload.recipient)?;
    let vaa_hash_bytes: [u8; 32] = hex::decode(vaa.vaa_hash.trim_start_matches("0x"))
        .map_err(|e| WormholeNttError::MalformedVaa(format!("invalid vaa_hash hex: {e}")))?
        .try_into()
        .map_err(|_| WormholeNttError::MalformedVaa("vaa_hash must be 32 bytes".into()))?;
    let chain_be = vaa.emitter_chain.to_be_bytes();

    let (config, _) = find_program_address(&[b"config"], ntt_manager_program_id)?;
    let (peer, _) = find_program_address(&[b"peer", &chain_be], ntt_manager_program_id)?;
    let (transceiver_peer, _) = find_program_address(
        &[b"transceiver_peer", &chain_be],
        wormhole_transceiver_program_id,
    )?;
    let (posted_vaa, _) =
        find_program_address(&[b"PostedVAA", &vaa_hash_bytes], wormhole_core_program_id)?;
    let (transceiver_message, _) = find_program_address(
        &[b"transceiver_message", &chain_be, &vaa.message_id],
        ntt_manager_program_id,
    )?;
    let (inbox_item, _) = find_program_address(
        &[b"inbox_item", &vaa.ntt_manager_message_digest],
        ntt_manager_program_id,
    )?;
    let (inbox_rate_limit, _) =
        find_program_address(&[b"inbox_rate_limit", &chain_be], ntt_manager_program_id)?;
    let (outbox_rate_limit, _) =
        find_program_address(&[b"outbox_rate_limit"], ntt_manager_program_id)?;
    let (token_authority, _) =
        find_program_address(&[b"token_authority"], ntt_manager_program_id)?;
    let (custody, _) = find_program_address(
        &[&token_authority, &spl_token_program_id, token_mint],
        &ata_program_id,
    )?;
    let (recipient_ata, _) = find_program_address(
        &[&recipient_pubkey, &spl_token_program_id, token_mint],
        &ata_program_id,
    )?;

    Ok(NttInboundPdas {
        config,
        peer,
        transceiver_peer,
        posted_vaa,
        transceiver_message,
        inbox_item,
        inbox_rate_limit,
        outbox_rate_limit,
        token_authority,
        custody,
        recipient_ata,
    })
}

/// On-chain Solana Address Lookup Table (ALT) account used for Versioned Transaction v0 compression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NttAddressLookupTableAccount {
    pub key: [u8; 32],
    pub addresses: Vec<[u8; 32]>,
}

/// Configuration for the production Solana JSON-RPC Wormhole NTT adapter targeting
/// the official Wormhole NTT Solana program with dynamically derived PDAs and Versioned Tx v0/ALT.
#[derive(Debug, Clone)]
pub struct SolanaNttRpcConfig {
    pub rpc_url: String,
    pub ntt_manager_program_id: String,
    pub wormhole_core_program_id: String,
    pub wormhole_transceiver_program_id: String,
    pub token_mint: String,
    pub system_program_id: String,
    pub signer_secret_key: [u8; 32],
    pub address_lookup_tables: Vec<NttAddressLookupTableAccount>,
    pub commitment: String,
    pub confirmation_timeout: Duration,
    pub poll_interval: Duration,
}

impl SolanaNttRpcConfig {
    pub fn new(
        rpc_url: impl Into<String>,
        ntt_manager_program_id: impl Into<String>,
        wormhole_core_program_id: impl Into<String>,
        wormhole_transceiver_program_id: impl Into<String>,
        token_mint: impl Into<String>,
        signer_secret_key: [u8; 32],
    ) -> Self {
        Self {
            rpc_url: rpc_url.into(),
            ntt_manager_program_id: ntt_manager_program_id.into(),
            wormhole_core_program_id: wormhole_core_program_id.into(),
            wormhole_transceiver_program_id: wormhole_transceiver_program_id.into(),
            token_mint: token_mint.into(),
            system_program_id: "11111111111111111111111111111111".to_owned(),
            signer_secret_key,
            address_lookup_tables: Vec::new(),
            commitment: "confirmed".to_owned(),
            confirmation_timeout: Duration::from_secs(45),
            poll_interval: Duration::from_millis(500),
        }
    }
}

/// Production Solana JSON-RPC adapter building, Ed25519-signing, submitting, and confirming
/// canonical Wormhole NTT inbound settlement instructions with dynamically derived PDAs.
#[derive(Clone)]
pub struct SolanaRpcNttPort {
    rpc_url: String,
    ntt_manager_program_id: [u8; 32],
    wormhole_core_program_id: [u8; 32],
    wormhole_transceiver_program_id: [u8; 32],
    token_mint: [u8; 32],
    system_program_id: [u8; 32],
    address_lookup_tables: Vec<NttAddressLookupTableAccount>,
    signing_key: SigningKey,
    commitment: String,
    confirmation_timeout: Duration,
    poll_interval: Duration,
    http: Client,
}

impl SolanaRpcNttPort {
    pub fn new(config: SolanaNttRpcConfig) -> Result<Self, WormholeNttError> {
        let rpc_url = config.rpc_url.trim().to_owned();
        if rpc_url.is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "solana rpc_url must not be empty".into(),
            ));
        }
        let ntt_manager_program_id = decode_pubkey(&config.ntt_manager_program_id)?;
        let wormhole_core_program_id = decode_pubkey(&config.wormhole_core_program_id)?;
        let wormhole_transceiver_program_id =
            decode_pubkey(&config.wormhole_transceiver_program_id)?;
        let token_mint = decode_pubkey(&config.token_mint)?;
        let system_program_id = decode_pubkey(&config.system_program_id)?;
        let signing_key = SigningKey::from_bytes(&config.signer_secret_key);
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| WormholeNttError::Transport(e.to_string()))?;

        Ok(Self {
            rpc_url,
            ntt_manager_program_id,
            wormhole_core_program_id,
            wormhole_transceiver_program_id,
            token_mint,
            system_program_id,
            address_lookup_tables: config.address_lookup_tables,
            signing_key,
            commitment: config.commitment,
            confirmation_timeout: config.confirmation_timeout,
            poll_interval: config.poll_interval,
            http,
        })
    }

    /// Returns the base58-encoded public key of the configured relayer fee-payer/signer.
    pub fn signer_pubkey(&self) -> String {
        bs58::encode(self.signing_key.verifying_key().to_bytes()).into_string()
    }

    async fn rpc_call(&self, method: &str, params: Value) -> Result<Value, WormholeNttError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });
        let resp = self
            .http
            .post(&self.rpc_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| {
                WormholeNttError::SolanaDispatch(format!("{method} transport error: {e}"))
            })?;

        if !resp.status().is_success() {
            return Err(WormholeNttError::SolanaDispatch(format!(
                "{method} returned HTTP {}",
                resp.status()
            )));
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| WormholeNttError::SolanaDispatch(format!("{method} invalid JSON: {e}")))?;

        if let Some(err) = body.get("error") {
            return Err(WormholeNttError::SolanaDispatch(format!(
                "{method} RPC error: {err}"
            )));
        }

        body.get("result")
            .cloned()
            .ok_or_else(|| WormholeNttError::SolanaDispatch(format!("{method} missing result")))
    }

    async fn fetch_latest_blockhash(&self) -> Result<[u8; 32], WormholeNttError> {
        let result = self
            .rpc_call(
                "getLatestBlockhash",
                json!([{ "commitment": self.commitment }]),
            )
            .await?;
        let blockhash_str = result
            .get("value")
            .and_then(|v| v.get("blockhash"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                WormholeNttError::SolanaDispatch("getLatestBlockhash missing blockhash".into())
            })?;
        decode_pubkey(blockhash_str)
    }

    async fn confirm_signature(&self, signature: &str) -> Result<(), WormholeNttError> {
        let deadline = tokio::time::Instant::now() + self.confirmation_timeout;
        loop {
            let result = self
                .rpc_call(
                    "getSignatureStatuses",
                    json!([[signature], { "searchTransactionHistory": true }]),
                )
                .await?;
            let status = result
                .get("value")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first());

            if let Some(entry) = status.filter(|v| !v.is_null()) {
                if let Some(tx_err) = entry.get("err").filter(|e| !e.is_null()) {
                    return Err(WormholeNttError::SolanaDispatch(format!(
                        "Solana NTT transaction {signature} failed on-chain: {tx_err}"
                    )));
                }
                let conf_status = entry
                    .get("confirmationStatus")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if matches!(conf_status, "confirmed" | "finalized") {
                    return Ok(());
                }
            }

            if tokio::time::Instant::now() >= deadline {
                return Err(WormholeNttError::SolanaDispatch(format!(
                    "timed out confirming Solana NTT transaction {signature}"
                )));
            }
            tokio::time::sleep(self.poll_interval).await;
        }
    }

    fn build_signed_v0_instruction_tx(
        &self,
        program_id: [u8; 32],
        accounts: &[([u8; 32], bool, bool)],
        ix_data: &[u8],
        recent_blockhash: [u8; 32],
    ) -> Result<(Vec<u8>, String), WormholeNttError> {
        let payer_pubkey = self.signing_key.verifying_key().to_bytes();
        let tx_bytes = build_v0_signed_tx(
            &self.signing_key,
            payer_pubkey,
            program_id,
            accounts,
            ix_data,
            recent_blockhash,
            &self.address_lookup_tables,
        )?;
        // First signature starts at byte 1 (after compact-u16 count = 1) and is 64 bytes.
        let sig_b58 = bs58::encode(&tx_bytes[1..65]).into_string();
        Ok((tx_bytes, sig_b58))
    }

    async fn send_and_confirm_instruction(
        &self,
        program_id: [u8; 32],
        accounts: &[([u8; 32], bool, bool)],
        ix_data: &[u8],
    ) -> Result<String, WormholeNttError> {
        let recent_blockhash = self.fetch_latest_blockhash().await?;
        let (tx_bytes, expected_sig) = self.build_signed_v0_instruction_tx(
            program_id,
            accounts,
            ix_data,
            recent_blockhash,
        )?;
        let encoded_tx = base64::engine::general_purpose::STANDARD.encode(&tx_bytes);

        let result = self
            .rpc_call(
                "sendTransaction",
                json!([
                    encoded_tx,
                    {
                        "encoding": "base64",
                        "preflightCommitment": self.commitment,
                        "skipPreflight": false
                    }
                ]),
            )
            .await?;

        let submitted_sig = result
            .as_str()
            .ok_or_else(|| {
                WormholeNttError::SolanaDispatch(
                    "sendTransaction returned non-string signature".into(),
                )
            })?
            .to_owned();

        if submitted_sig != expected_sig {
            return Err(WormholeNttError::SolanaDispatch(format!(
                "RPC returned unexpected signature {submitted_sig}, expected {expected_sig}"
            )));
        }

        self.confirm_signature(&submitted_sig).await?;
        Ok(submitted_sig)
    }
}

#[async_trait]
impl SolanaNttPort for SolanaRpcNttPort {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        _deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        if vaa.to_chain != WormholeChainId::Solana.id() {
            return Err(WormholeNttError::MalformedVaa(format!(
                "Wormhole NTT VAA to_chain {} does not target Solana ({})",
                vaa.to_chain,
                WormholeChainId::Solana.id()
            )));
        }
        validate_destination_ntt_manager(vaa, self.ntt_manager_program_id)?;

        let payer = self.signing_key.verifying_key().to_bytes();
        let spl_token_program_id = decode_pubkey(SPL_TOKEN_PROGRAM_ID)?;
        let pdas = derive_ntt_inbound_pdas(
            &self.ntt_manager_program_id,
            &self.wormhole_core_program_id,
            &self.wormhole_transceiver_program_id,
            &self.token_mint,
            vaa,
        )?;

        // Step 1: Wormhole transceiver receive_wormhole_message
        let receive_accounts = [
            (payer, true, true),
            (pdas.config, false, false),
            (pdas.transceiver_peer, false, false),
            (pdas.posted_vaa, false, false),
            (pdas.transceiver_message, false, true),
            (self.wormhole_core_program_id, false, false),
            (self.system_program_id, false, false),
        ];
        self.send_and_confirm_instruction(
            self.wormhole_transceiver_program_id,
            &receive_accounts,
            &encode_receive_wormhole_message_instruction(),
        )
        .await?;

        // Step 2: NTT Manager redeem
        let redeem_accounts = [
            (payer, true, true),
            (pdas.config, false, false),
            (pdas.peer, false, false),
            (pdas.transceiver_message, false, false),
            (self.wormhole_transceiver_program_id, false, false),
            (pdas.inbox_item, false, true),
            (pdas.inbox_rate_limit, false, true),
            (pdas.outbox_rate_limit, false, true),
            (self.system_program_id, false, false),
        ];
        self.send_and_confirm_instruction(
            self.ntt_manager_program_id,
            &redeem_accounts,
            &encode_redeem_instruction(),
        )
        .await?;

        // Step 3: NTT Manager release_inbound_mint (Burning) or release_inbound_unlock (Locking)
        match vaa.payload.mode {
            NttMode::Burning => {
                let mint_accounts = [
                    (payer, true, true),
                    (pdas.config, false, false),
                    (pdas.inbox_item, false, true),
                    (pdas.recipient_ata, false, true),
                    (pdas.token_authority, false, false),
                    (self.token_mint, false, true),
                    (spl_token_program_id, false, false),
                ];
                self.send_and_confirm_instruction(
                    self.ntt_manager_program_id,
                    &mint_accounts,
                    &encode_release_inbound_mint_instruction(false),
                )
                .await
            }
            NttMode::Locking => {
                let unlock_accounts = [
                    (payer, true, true),
                    (pdas.config, false, false),
                    (pdas.inbox_item, false, true),
                    (pdas.recipient_ata, false, true),
                    (pdas.token_authority, false, false),
                    (self.token_mint, false, false),
                    (pdas.custody, false, true),
                    (spl_token_program_id, false, false),
                ];
                self.send_and_confirm_instruction(
                    self.ntt_manager_program_id,
                    &unlock_accounts,
                    &encode_release_inbound_unlock_instruction(false),
                )
                .await
            }
        }
    }
}

/// Persistent PostgreSQL VAA replay store backed by `sqlx` with transactional
/// `INSERT ... ON CONFLICT DO NOTHING` reservations and lease expiration recovery.
#[derive(Clone)]
pub struct PostgresVaaStore {
    pool: PgPool,
    lease_duration: Duration,
}

impl PostgresVaaStore {
    /// Default lease duration for in-flight VAA settlements (5 minutes).
    pub const DEFAULT_LEASE_DURATION: Duration = Duration::from_secs(300);

    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            lease_duration: Self::DEFAULT_LEASE_DURATION,
        }
    }

    pub fn with_lease_duration(mut self, lease_duration: Duration) -> Self {
        self.lease_duration = lease_duration;
        self
    }

    /// Ensures the `wormhole_ntt_vaas` table and index exist.
    pub async fn ensure_schema(&self) -> Result<(), WormholeNttError> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS wormhole_ntt_vaas (
                vaa_hash TEXT PRIMARY KEY,
                status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled')),
                lease_expires_at TIMESTAMPTZ NOT NULL,
                reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                settled_at TIMESTAMPTZ,
                deterministic_nonce TEXT,
                work_id TEXT,
                provenance_hash TEXT,
                emitter_chain INTEGER,
                emitter_address TEXT,
                sequence BIGINT,
                amount_minor_units BIGINT,
                recipient TEXT,
                ntt_mode TEXT,
                solana_tx_signature TEXT
            )
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        sqlx::query(
            r#"
            CREATE INDEX IF NOT EXISTS wormhole_ntt_vaas_status_lease_idx
                ON wormhole_ntt_vaas (status, lease_expires_at)
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        Ok(())
    }
}

#[async_trait]
impl VaaReplayStore for PostgresVaaStore {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        let row = sqlx::query(
            r#"
            SELECT
                deterministic_nonce,
                vaa_hash,
                work_id,
                provenance_hash,
                emitter_chain,
                emitter_address,
                sequence,
                amount_minor_units,
                recipient,
                ntt_mode,
                solana_tx_signature,
                settled_at
            FROM wormhole_ntt_vaas
            WHERE vaa_hash = $1 AND status = 'settled'
            "#,
        )
        .bind(vaa_hash)
        .fetch_optional(&self.pool)
        .await
        .ok()??;

        let mode_str: String = row.try_get("ntt_mode").ok()?;
        let mode = match mode_str.as_str() {
            "locking" => NttMode::Locking,
            "burning" => NttMode::Burning,
            _ => return None,
        };
        let emitter_chain_i32: i32 = row.try_get("emitter_chain").ok()?;
        let sequence_i64: i64 = row.try_get("sequence").ok()?;
        let amount_i64: i64 = row.try_get("amount_minor_units").ok()?;
        let settled_at: DateTime<Utc> = row.try_get("settled_at").ok()?;

        Some(NttSettlementReceipt {
            deterministic_nonce: row.try_get("deterministic_nonce").ok()?,
            vaa_hash: row.try_get("vaa_hash").ok()?,
            work_id: row.try_get("work_id").ok()?,
            provenance_hash: row.try_get("provenance_hash").ok()?,
            emitter_chain: u16::try_from(emitter_chain_i32).ok()?,
            emitter_address: row.try_get("emitter_address").ok()?,
            sequence: u64::try_from(sequence_i64).ok()?,
            amount_minor_units: u64::try_from(amount_i64).ok()?,
            recipient: row.try_get("recipient").ok()?,
            mode,
            solana_tx_signature: row.try_get("solana_tx_signature").ok()?,
            settled_at,
        })
    }

    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError> {
        let lease_chrono = chrono::Duration::from_std(self.lease_duration)
            .map_err(|e| WormholeNttError::Storage(format!("invalid lease duration: {e}")))?;
        let lease_expires_at = Utc::now() + lease_chrono;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        let inserted = sqlx::query(
            r#"
            INSERT INTO wormhole_ntt_vaas (vaa_hash, status, lease_expires_at, reserved_at)
            VALUES ($1, 'in_flight', $2, NOW())
            ON CONFLICT (vaa_hash) DO NOTHING
            "#,
        )
        .bind(vaa_hash)
        .bind(lease_expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        if inserted.rows_affected() == 1 {
            tx.commit()
                .await
                .map_err(|e| WormholeNttError::Storage(e.to_string()))?;
            return Ok(());
        }

        // Row already exists: recover only if it is a stale in-flight lease.
        let reclaimed = sqlx::query(
            r#"
            UPDATE wormhole_ntt_vaas
            SET lease_expires_at = $2, reserved_at = NOW()
            WHERE vaa_hash = $1
              AND status = 'in_flight'
              AND lease_expires_at <= NOW()
            "#,
        )
        .bind(vaa_hash)
        .bind(lease_expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        if reclaimed.rows_affected() == 1 {
            Ok(())
        } else {
            Err(WormholeNttError::VaaAlreadyConsumed {
                vaa_hash: vaa_hash.to_owned(),
            })
        }
    }

    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError> {
        let emitter_chain = i32::from(receipt.emitter_chain);
        let sequence = i64::try_from(receipt.sequence)
            .map_err(|e| WormholeNttError::Storage(format!("sequence overflow: {e}")))?;
        let amount = i64::try_from(receipt.amount_minor_units)
            .map_err(|e| WormholeNttError::Storage(format!("amount overflow: {e}")))?;
        let mode_str = match receipt.mode {
            NttMode::Locking => "locking",
            NttMode::Burning => "burning",
        };

        let result = sqlx::query(
            r#"
            INSERT INTO wormhole_ntt_vaas (
                vaa_hash, status, lease_expires_at, reserved_at, settled_at,
                deterministic_nonce, work_id, provenance_hash,
                emitter_chain, emitter_address, sequence,
                amount_minor_units, recipient, ntt_mode, solana_tx_signature
            )
            VALUES ($1, 'settled', NOW(), NOW(), $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            ON CONFLICT (vaa_hash) DO UPDATE
            SET status = 'settled',
                settled_at = EXCLUDED.settled_at,
                deterministic_nonce = EXCLUDED.deterministic_nonce,
                work_id = EXCLUDED.work_id,
                provenance_hash = EXCLUDED.provenance_hash,
                emitter_chain = EXCLUDED.emitter_chain,
                emitter_address = EXCLUDED.emitter_address,
                sequence = EXCLUDED.sequence,
                amount_minor_units = EXCLUDED.amount_minor_units,
                recipient = EXCLUDED.recipient,
                ntt_mode = EXCLUDED.ntt_mode,
                solana_tx_signature = EXCLUDED.solana_tx_signature
            WHERE wormhole_ntt_vaas.status = 'in_flight'
            "#,
        )
        .bind(&receipt.vaa_hash)
        .bind(receipt.settled_at)
        .bind(&receipt.deterministic_nonce)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(emitter_chain)
        .bind(&receipt.emitter_address)
        .bind(sequence)
        .bind(amount)
        .bind(&receipt.recipient)
        .bind(mode_str)
        .bind(&receipt.solana_tx_signature)
        .execute(&self.pool)
        .await
        .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

        if result.rows_affected() == 0 {
            return Err(WormholeNttError::VaaAlreadyConsumed {
                vaa_hash: receipt.vaa_hash,
            });
        }
        Ok(())
    }

    async fn release(&self, vaa_hash: &str) {
        if let Err(err) = sqlx::query(
            "DELETE FROM wormhole_ntt_vaas WHERE vaa_hash = $1 AND status = 'in_flight'",
        )
        .bind(vaa_hash)
        .execute(&self.pool)
        .await
        {
            tracing::warn!(vaa_hash, error = %err, "failed to release in-flight VAA reservation");
        }
    }
}

#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Default)]
struct InMemoryVaaState {
    in_flight: std::collections::HashSet<String>,
    settled: HashMap<String, NttSettlementReceipt>,
}

/// Thread-safe in-memory VAA replay store (available only in test or `in-memory-store` dev builds).
#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Clone, Default)]
pub struct InMemoryVaaStore {
    state: Arc<tokio::sync::RwLock<InMemoryVaaState>>,
}

#[cfg(any(test, feature = "in-memory-store"))]
#[async_trait]
impl VaaReplayStore for InMemoryVaaStore {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        self.state.read().await.settled.get(vaa_hash).cloned()
    }

    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError> {
        let mut guard = self.state.write().await;
        if guard.settled.contains_key(vaa_hash) || guard.in_flight.contains(vaa_hash) {
            return Err(WormholeNttError::VaaAlreadyConsumed {
                vaa_hash: vaa_hash.to_owned(),
            });
        }
        guard.in_flight.insert(vaa_hash.to_owned());
        Ok(())
    }

    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError> {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(&receipt.vaa_hash);
        guard.settled.insert(receipt.vaa_hash.clone(), receipt);
        Ok(())
    }

    async fn release(&self, vaa_hash: &str) {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(vaa_hash);
    }
}

/// Idempotent Wormhole NTT relayer verifying guardian VAAs, provenance binding, and replay protection.
///
/// Phase 1 guardrail: inbound settlement fails closed with `WormholeNttError::SettlementDisabled`
/// after cryptographic VAA verification until Phase 2 wires `nttManager` token delivery,
/// `SolanaRpcNttPort`, and `PostgresVaaStore`.
#[derive(Clone)]
pub struct WormholeNttRelayer {
    solana: Arc<dyn SolanaNttPort>,
    store: Arc<dyn VaaReplayStore>,
    guardian_sets: Arc<dyn GuardianSetProvider>,
    trusted_emitters: HashMap<u16, String>,
    min_guardian_quorum: usize,
    expected_ntt_manager: Option<[u8; 32]>,
    settlement_enabled: bool,
}

impl WormholeNttRelayer {
    pub fn new(
        solana: Arc<dyn SolanaNttPort>,
        store: Arc<dyn VaaReplayStore>,
        guardian_sets: Arc<dyn GuardianSetProvider>,
        trusted_emitters: HashMap<u16, String>,
        min_guardian_quorum: usize,
    ) -> Self {
        Self {
            solana,
            store,
            guardian_sets,
            trusted_emitters,
            min_guardian_quorum,
            expected_ntt_manager: None,
            settlement_enabled: false,
        }
    }

    /// Configures the expected destination Solana `NttManager` program ID checked on every VAA.
    pub fn with_expected_ntt_manager(mut self, ntt_manager: [u8; 32]) -> Self {
        self.expected_ntt_manager = Some(ntt_manager);
        self
    }

    /// Explicitly enables or disables Solana settlement dispatch after VAA verification.
    /// Defaults to `false` (Phase 1 fail-closed guardrail).
    pub fn with_settlement_enabled(mut self, enabled: bool) -> Self {
        self.settlement_enabled = enabled;
        self
    }

    /// Production constructor requiring a persistent `PostgresVaaStore` and `SolanaRpcNttPort`.
    pub fn with_postgres_store(
        solana: Arc<SolanaRpcNttPort>,
        store: Arc<PostgresVaaStore>,
        guardian_sets: Arc<dyn GuardianSetProvider>,
        trusted_emitters: HashMap<u16, String>,
        min_guardian_quorum: usize,
    ) -> Self {
        Self::new(
            solana,
            store,
            guardian_sets,
            trusted_emitters,
            min_guardian_quorum,
        )
    }

    /// Verifies a raw VAA, checks provenance binding against expected work ID & provenance hash,
    /// enforces idempotent replay protection, and dispatches Solana NTT settlement when enabled.
    pub async fn relay_vaa(
        &self,
        raw_vaa: &[u8],
        expected_work_id: &str,
        expected_provenance_hash: &str,
    ) -> Result<NttSettlementReceipt, WormholeNttError> {
        let verified = parse_and_verify_vaa_async(
            raw_vaa,
            self.min_guardian_quorum,
            &self.trusted_emitters,
            self.guardian_sets.as_ref(),
        )
        .await?;

        if let Some(expected_manager) = self.expected_ntt_manager {
            validate_destination_ntt_manager(&verified, expected_manager)?;
        }

        let expected_work_bytes = normalize_bytes32_id(expected_work_id)?;
        let expected_prov_bytes = normalize_bytes32_id(expected_provenance_hash)?;
        if normalize_bytes32_id(&verified.payload.work_id)? != expected_work_bytes
            || normalize_bytes32_id(&verified.payload.provenance_hash)? != expected_prov_bytes
        {
            return Err(WormholeNttError::ProvenanceMismatch {
                expected_work_id: expected_work_id.to_owned(),
                expected_provenance_hash: expected_provenance_hash.to_owned(),
            });
        }

        if !self.settlement_enabled {
            return Err(WormholeNttError::SettlementDisabled(
                "Wormhole NTT inbound settlement is paused on-chain and disabled in relayer until Phase 2"
                    .into(),
            ));
        }

        self.store.try_reserve(&verified.vaa_hash).await?;

        let deterministic_nonce = deterministic_ntt_nonce(
            verified.emitter_chain,
            &verified.emitter_address,
            verified.sequence,
            &verified.vaa_hash,
        );

        match self
            .solana
            .complete_ntt_settlement(&verified, &deterministic_nonce)
            .await
        {
            Ok(solana_tx_signature) => {
                let receipt = NttSettlementReceipt {
                    deterministic_nonce,
                    vaa_hash: verified.vaa_hash,
                    work_id: expected_work_id.to_owned(),
                    provenance_hash: verified.payload.provenance_hash,
                    emitter_chain: verified.emitter_chain,
                    emitter_address: verified.emitter_address,
                    sequence: verified.sequence,
                    amount_minor_units: verified.payload.amount_minor_units,
                    recipient: verified.payload.recipient,
                    mode: verified.payload.mode,
                    solana_tx_signature,
                    settled_at: Utc::now(),
                };
                self.store.record(receipt.clone()).await?;
                Ok(receipt)
            }
            Err(err) => {
                self.store.release(&verified.vaa_hash).await;
                Err(err)
            }
        }
    }

    pub async fn get_receipt(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        self.store.get(vaa_hash).await
    }
}

fn decode_pubkey(b58: &str) -> Result<[u8; 32], WormholeNttError> {
    let bytes = bs58::decode(b58.trim()).into_vec().map_err(|e| {
        WormholeNttError::InvalidRequest(format!("invalid base58 pubkey '{b58}': {e}"))
    })?;
    bytes
        .try_into()
        .map_err(|_| WormholeNttError::InvalidRequest(format!("pubkey '{b58}' must be 32 bytes")))
}

fn encode_compact_u16(mut val: usize, out: &mut Vec<u8>) -> Result<(), WormholeNttError> {
    if val > usize::from(u16::MAX) {
        return Err(WormholeNttError::SolanaDispatch(
            "compact-u16 length overflow".into(),
        ));
    }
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
    Ok(())
}

/// Builds and Ed25519-signs a canonical Solana Versioned Transaction v0 with optional ALT compression.
fn build_v0_signed_tx(
    signing_key: &SigningKey,
    payer: [u8; 32],
    program_id: [u8; 32],
    accounts: &[([u8; 32], bool, bool)], // (pubkey, is_signer, is_writable)
    ix_data: &[u8],
    recent_blockhash: [u8; 32],
    address_lookup_tables: &[NttAddressLookupTableAccount],
) -> Result<Vec<u8>, WormholeNttError> {
    // Deduplicate accounts and merge signer/writable privileges.
    let mut merged: Vec<([u8; 32], bool, bool)> = Vec::new();
    let mut upsert = |pk: [u8; 32], is_signer: bool, is_writable: bool| {
        if let Some(entry) = merged.iter_mut().find(|(k, _, _)| *k == pk) {
            entry.1 |= is_signer;
            entry.2 |= is_writable;
        } else {
            merged.push((pk, is_signer, is_writable));
        }
    };

    upsert(payer, true, true);
    for &(pk, is_signer, is_writable) in accounts {
        upsert(pk, is_signer, is_writable);
    }
    upsert(program_id, false, false);

    // Partition non-signer non-program accounts into ALT lookups when present in a configured ALT.
    let mut static_accounts: Vec<([u8; 32], bool, bool)> = Vec::new();
    let mut lut_writable_keys: Vec<[u8; 32]> = Vec::new();
    let mut lut_readonly_keys: Vec<[u8; 32]> = Vec::new();
    let mut lut_entries: Vec<([u8; 32], Vec<u8>, Vec<u8>)> = address_lookup_tables
        .iter()
        .map(|alt| (alt.key, Vec::new(), Vec::new()))
        .collect();

    for &(pk, is_signer, is_writable) in &merged {
        if is_signer || pk == program_id {
            static_accounts.push((pk, is_signer, is_writable));
            continue;
        }
        let mut matched = false;
        for (alt_idx, alt) in address_lookup_tables.iter().enumerate() {
            if let Some(pos) = alt.addresses.iter().position(|addr| *addr == pk) {
                if let Ok(lut_index) = u8::try_from(pos) {
                    if is_writable {
                        lut_entries[alt_idx].1.push(lut_index);
                        lut_writable_keys.push(pk);
                    } else {
                        lut_entries[alt_idx].2.push(lut_index);
                        lut_readonly_keys.push(pk);
                    }
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            static_accounts.push((pk, is_signer, is_writable));
        }
    }

    // Canonical Solana static account ordering:
    // 1. writable signers, 2. readonly signers, 3. writable non-signers, 4. readonly non-signers.
    let mut ordered_static: Vec<([u8; 32], bool, bool)> = Vec::with_capacity(static_accounts.len());
    ordered_static.extend(static_accounts.iter().copied().filter(|&(_, s, w)| s && w));
    let num_writable_signed = ordered_static.len();
    ordered_static.extend(static_accounts.iter().copied().filter(|&(_, s, w)| s && !w));
    let num_readonly_signed = ordered_static.len() - num_writable_signed;
    let num_required_signatures = ordered_static.len();
    ordered_static.extend(static_accounts.iter().copied().filter(|&(_, s, w)| !s && w));
    let before_readonly_unsigned = ordered_static.len();
    ordered_static.extend(
        static_accounts
            .iter()
            .copied()
            .filter(|&(_, s, w)| !s && !w),
    );
    let num_readonly_unsigned = ordered_static.len() - before_readonly_unsigned;

    // Combined v0 account key index space: static keys, then ALT writable keys, then ALT readonly keys.
    let mut all_keys: Vec<[u8; 32]> = Vec::with_capacity(
        ordered_static.len() + lut_writable_keys.len() + lut_readonly_keys.len(),
    );
    all_keys.extend(ordered_static.iter().map(|(k, _, _)| *k));
    all_keys.extend_from_slice(&lut_writable_keys);
    all_keys.extend_from_slice(&lut_readonly_keys);

    let find_index = |pk: [u8; 32]| -> Result<u8, WormholeNttError> {
        let idx = all_keys
            .iter()
            .position(|k| *k == pk)
            .ok_or_else(|| WormholeNttError::SolanaDispatch("missing account key".into()))?;
        u8::try_from(idx)
            .map_err(|_| WormholeNttError::SolanaDispatch("too many accounts in tx".into()))
    };

    let active_luts: Vec<([u8; 32], Vec<u8>, Vec<u8>)> = lut_entries
        .into_iter()
        .filter(|(_, w, r)| !w.is_empty() || !r.is_empty())
        .collect();

    let mut message = Vec::with_capacity(160 + ix_data.len());
    // Versioned Transaction v0 prefix (0x80 | 0).
    message.push(0x80);
    message
        .push(u8::try_from(num_required_signatures).map_err(|_| {
            WormholeNttError::SolanaDispatch("too many required signatures".into())
        })?);
    message.push(u8::try_from(num_readonly_signed).map_err(|_| {
        WormholeNttError::SolanaDispatch("too many readonly signed accounts".into())
    })?);
    message.push(u8::try_from(num_readonly_unsigned).map_err(|_| {
        WormholeNttError::SolanaDispatch("too many readonly unsigned accounts".into())
    })?);

    encode_compact_u16(ordered_static.len(), &mut message)?;
    for (pk, _, _) in &ordered_static {
        message.extend_from_slice(pk);
    }
    message.extend_from_slice(&recent_blockhash);

    // 1 instruction
    encode_compact_u16(1, &mut message)?;
    message.push(find_index(program_id)?);
    encode_compact_u16(accounts.len(), &mut message)?;
    for &(pk, _, _) in accounts {
        message.push(find_index(pk)?);
    }
    encode_compact_u16(ix_data.len(), &mut message)?;
    message.extend_from_slice(ix_data);

    // Address table lookups
    encode_compact_u16(active_luts.len(), &mut message)?;
    for (lut_key, writable_idxs, readonly_idxs) in &active_luts {
        message.extend_from_slice(lut_key);
        encode_compact_u16(writable_idxs.len(), &mut message)?;
        message.extend_from_slice(writable_idxs);
        encode_compact_u16(readonly_idxs.len(), &mut message)?;
        message.extend_from_slice(readonly_idxs);
    }

    let serialized_len = 1 + 64 + message.len();
    if serialized_len > SOLANA_TX_PACKET_LIMIT_BYTES {
        return Err(WormholeNttError::SolanaDispatch(format!(
            "serialized Solana v0 transaction ({serialized_len} bytes) exceeds packet limit ({SOLANA_TX_PACKET_LIMIT_BYTES} bytes)"
        )));
    }

    let signature = signing_key.sign(&message);
    let mut tx = Vec::with_capacity(serialized_len);
    encode_compact_u16(1, &mut tx)?;
    tx.extend_from_slice(&signature.to_bytes());
    tx.extend_from_slice(&message);
    Ok(tx)
}
