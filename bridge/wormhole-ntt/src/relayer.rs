use crate::error::WormholeNttError;
use crate::types::{deterministic_ntt_nonce, NttMode, NttSettlementReceipt, VerifiedVaa};
use crate::vaa::{normalize_bytes32_id, parse_and_verify_vaa_async, GuardianSetProvider};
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

/// Canonical Anchor discriminator for the official Wormhole NTT Solana transceiver
/// `receive_wormhole_message` instruction: `sha256("global:receive_wormhole_message")[..8]`.
pub fn receive_wormhole_message_discriminator() -> [u8; 8] {
    let digest = Sha256::digest(b"global:receive_wormhole_message");
    let mut disc = [0u8; 8];
    disc.copy_from_slice(&digest[..8]);
    disc
}

/// Encodes the canonical Wormhole NTT Solana `receive_wormhole_message` instruction data.
///
/// The VAA payload is read on-chain from the verified Wormhole `PostedVaa` account passed in
/// the instruction account metas, so instruction data consists solely of the 8-byte Anchor
/// discriminator.
pub fn encode_receive_wormhole_message_instruction() -> Vec<u8> {
    receive_wormhole_message_discriminator().to_vec()
}

/// Configuration for the production Solana JSON-RPC Wormhole NTT adapter targeting
/// the official Wormhole NTT Solana program (`receive_wormhole_message`) with an on-chain
/// `PostedVaa` account and official NTT PDAs.
#[derive(Debug, Clone)]
pub struct SolanaNttRpcConfig {
    pub rpc_url: String,
    pub ntt_manager_program_id: String,
    pub wormhole_core_program_id: String,
    pub wormhole_transceiver_program_id: String,
    pub posted_vaa_account: String,
    pub ntt_config_pda: String,
    pub ntt_peer_pda: String,
    pub transceiver_message_pda: String,
    pub inbox_item_pda: String,
    pub custody_account: String,
    pub system_program_id: String,
    pub signer_secret_key: [u8; 32],
    pub commitment: String,
    pub confirmation_timeout: Duration,
    pub poll_interval: Duration,
}

impl SolanaNttRpcConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        rpc_url: impl Into<String>,
        ntt_manager_program_id: impl Into<String>,
        wormhole_core_program_id: impl Into<String>,
        wormhole_transceiver_program_id: impl Into<String>,
        posted_vaa_account: impl Into<String>,
        ntt_config_pda: impl Into<String>,
        ntt_peer_pda: impl Into<String>,
        transceiver_message_pda: impl Into<String>,
        inbox_item_pda: impl Into<String>,
        custody_account: impl Into<String>,
        signer_secret_key: [u8; 32],
    ) -> Self {
        Self {
            rpc_url: rpc_url.into(),
            ntt_manager_program_id: ntt_manager_program_id.into(),
            wormhole_core_program_id: wormhole_core_program_id.into(),
            wormhole_transceiver_program_id: wormhole_transceiver_program_id.into(),
            posted_vaa_account: posted_vaa_account.into(),
            ntt_config_pda: ntt_config_pda.into(),
            ntt_peer_pda: ntt_peer_pda.into(),
            transceiver_message_pda: transceiver_message_pda.into(),
            inbox_item_pda: inbox_item_pda.into(),
            custody_account: custody_account.into(),
            system_program_id: "11111111111111111111111111111111".to_owned(),
            signer_secret_key,
            commitment: "confirmed".to_owned(),
            confirmation_timeout: Duration::from_secs(45),
            poll_interval: Duration::from_millis(500),
        }
    }
}

/// Production Solana JSON-RPC adapter building, Ed25519-signing, submitting, and confirming
/// canonical Wormhole NTT inbound `receive_wormhole_message` instructions.
#[derive(Clone)]
pub struct SolanaRpcNttPort {
    rpc_url: String,
    ntt_manager_program_id: [u8; 32],
    wormhole_core_program_id: [u8; 32],
    wormhole_transceiver_program_id: [u8; 32],
    posted_vaa_account: [u8; 32],
    ntt_config_pda: [u8; 32],
    ntt_peer_pda: [u8; 32],
    transceiver_message_pda: [u8; 32],
    inbox_item_pda: [u8; 32],
    custody_account: [u8; 32],
    system_program_id: [u8; 32],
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
        let posted_vaa_account = decode_pubkey(&config.posted_vaa_account)?;
        let ntt_config_pda = decode_pubkey(&config.ntt_config_pda)?;
        let ntt_peer_pda = decode_pubkey(&config.ntt_peer_pda)?;
        let transceiver_message_pda = decode_pubkey(&config.transceiver_message_pda)?;
        let inbox_item_pda = decode_pubkey(&config.inbox_item_pda)?;
        let custody_account = decode_pubkey(&config.custody_account)?;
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
            posted_vaa_account,
            ntt_config_pda,
            ntt_peer_pda,
            transceiver_message_pda,
            inbox_item_pda,
            custody_account,
            system_program_id,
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

    fn build_signed_ntt_tx(
        &self,
        vaa: &VerifiedVaa,
        _deterministic_nonce: &str,
        recent_blockhash: [u8; 32],
    ) -> Result<(Vec<u8>, String), WormholeNttError> {
        let payer_pubkey = self.signing_key.verifying_key().to_bytes();
        let recipient_pubkey = decode_pubkey(&vaa.payload.recipient)?;

        let ix_data = encode_receive_wormhole_message_instruction();

        let tx_bytes = build_legacy_signed_tx(
            &self.signing_key,
            payer_pubkey,
            self.ntt_manager_program_id,
            &[
                (payer_pubkey, true, true),
                (self.ntt_config_pda, false, false),
                (self.ntt_peer_pda, false, false),
                (self.posted_vaa_account, false, false),
                (self.transceiver_message_pda, false, true),
                (self.inbox_item_pda, false, true),
                (self.custody_account, false, true),
                (recipient_pubkey, false, true),
                (self.wormhole_transceiver_program_id, false, false),
                (self.wormhole_core_program_id, false, false),
                (self.system_program_id, false, false),
            ],
            &ix_data,
            recent_blockhash,
        )?;

        // First signature starts at byte 1 (after compact-u16 count = 1) and is 64 bytes.
        let sig_b58 = bs58::encode(&tx_bytes[1..65]).into_string();
        Ok((tx_bytes, sig_b58))
    }
}

#[async_trait]
impl SolanaNttPort for SolanaRpcNttPort {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        let recent_blockhash = self.fetch_latest_blockhash().await?;
        let (tx_bytes, expected_sig) =
            self.build_signed_ntt_tx(vaa, deterministic_nonce, recent_blockhash)?;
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
            settlement_enabled: false,
        }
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
                    // `expected_work_id` was cryptographically bound to `verified.payload.work_id`
                    // above via `normalize_bytes32_id`; preserve the caller's canonical work ID
                    // (e.g. URN or hex) for cross-protocol reconciliation.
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

/// Builds and Ed25519-signs a canonical Solana legacy transaction with one instruction.
fn build_legacy_signed_tx(
    signing_key: &SigningKey,
    payer: [u8; 32],
    program_id: [u8; 32],
    accounts: &[([u8; 32], bool, bool)], // (pubkey, is_signer, is_writable)
    ix_data: &[u8],
    recent_blockhash: [u8; 32],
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

    // Canonical Solana account ordering:
    // 1. writable signers, 2. readonly signers, 3. writable non-signers, 4. readonly non-signers.
    let mut ordered: Vec<([u8; 32], bool, bool)> = Vec::with_capacity(merged.len());
    ordered.extend(merged.iter().copied().filter(|&(_, s, w)| s && w));
    let num_writable_signed = ordered.len();
    ordered.extend(merged.iter().copied().filter(|&(_, s, w)| s && !w));
    let num_readonly_signed = ordered.len() - num_writable_signed;
    let num_required_signatures = ordered.len();
    ordered.extend(merged.iter().copied().filter(|&(_, s, w)| !s && w));
    let before_readonly_unsigned = ordered.len();
    ordered.extend(merged.iter().copied().filter(|&(_, s, w)| !s && !w));
    let num_readonly_unsigned = ordered.len() - before_readonly_unsigned;

    let find_index = |pk: [u8; 32]| -> Result<u8, WormholeNttError> {
        let idx = ordered
            .iter()
            .position(|(k, _, _)| *k == pk)
            .ok_or_else(|| WormholeNttError::SolanaDispatch("missing account key".into()))?;
        u8::try_from(idx)
            .map_err(|_| WormholeNttError::SolanaDispatch("too many accounts in tx".into()))
    };

    let mut message = Vec::with_capacity(128 + ix_data.len());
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

    encode_compact_u16(ordered.len(), &mut message)?;
    for (pk, _, _) in &ordered {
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

    let serialized_len = 1 + 64 + message.len();
    if serialized_len > SOLANA_TX_PACKET_LIMIT_BYTES {
        return Err(WormholeNttError::SolanaDispatch(format!(
            "serialized Solana legacy transaction ({serialized_len} bytes) exceeds packet limit ({SOLANA_TX_PACKET_LIMIT_BYTES} bytes)"
        )));
    }

    let signature = signing_key.sign(&message);
    let mut tx = Vec::with_capacity(serialized_len);
    encode_compact_u16(1, &mut tx)?;
    tx.extend_from_slice(&signature.to_bytes());
    tx.extend_from_slice(&message);
    Ok(tx)
}
