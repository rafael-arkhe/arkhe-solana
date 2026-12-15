use crate::client::{AttestationProvider, CircleIrisClient};
use crate::error::CctpError;
use crate::types::{deterministic_settlement_nonce, CctpBurnEvent, CctpSettlementReceipt};
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::sync::Arc;
use std::time::Duration;

/// Port for minting/settling verified Circle CCTP USDC messages on Solana.
#[async_trait]
pub trait SolanaSettlementPort: Send + Sync {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError>;
}

/// Idempotent store tracking deterministic CCTP settlement nonces to prevent double-settlement.
#[async_trait]
pub trait SettlementNonceStore: Send + Sync {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt>;
    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError>;
    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError>;
    async fn release(&self, nonce: &str);
}

/// Configuration for the production Solana JSON-RPC Circle CCTP adapter.
#[derive(Debug, Clone)]
pub struct SolanaCctpRpcConfig {
    pub rpc_url: String,
    pub message_transmitter_program_id: String,
    pub token_messenger_minter_program_id: String,
    pub settlement_vault: String,
    pub signer_secret_key: [u8; 32],
    pub commitment: String,
    pub confirmation_timeout: Duration,
    pub poll_interval: Duration,
}

impl SolanaCctpRpcConfig {
    pub fn new(
        rpc_url: impl Into<String>,
        message_transmitter_program_id: impl Into<String>,
        token_messenger_minter_program_id: impl Into<String>,
        settlement_vault: impl Into<String>,
        signer_secret_key: [u8; 32],
    ) -> Self {
        Self {
            rpc_url: rpc_url.into(),
            message_transmitter_program_id: message_transmitter_program_id.into(),
            token_messenger_minter_program_id: token_messenger_minter_program_id.into(),
            settlement_vault: settlement_vault.into(),
            signer_secret_key,
            commitment: "confirmed".to_owned(),
            confirmation_timeout: Duration::from_secs(45),
            poll_interval: Duration::from_millis(500),
        }
    }
}

/// Production Solana JSON-RPC adapter building, Ed25519-signing, submitting, and confirming
/// Circle CCTP `receive_message` settlement transactions.
#[derive(Clone)]
pub struct SolanaRpcSettlementPort {
    rpc_url: String,
    message_transmitter_program_id: [u8; 32],
    token_messenger_minter_program_id: [u8; 32],
    settlement_vault: [u8; 32],
    signing_key: SigningKey,
    commitment: String,
    confirmation_timeout: Duration,
    poll_interval: Duration,
    http: Client,
}

impl SolanaRpcSettlementPort {
    pub fn new(config: SolanaCctpRpcConfig) -> Result<Self, CctpError> {
        let rpc_url = config.rpc_url.trim().to_owned();
        if rpc_url.is_empty() {
            return Err(CctpError::InvalidRequest(
                "solana rpc_url must not be empty".into(),
            ));
        }
        let message_transmitter_program_id = decode_pubkey(&config.message_transmitter_program_id)?;
        let token_messenger_minter_program_id =
            decode_pubkey(&config.token_messenger_minter_program_id)?;
        let settlement_vault = decode_pubkey(&config.settlement_vault)?;
        let signing_key = SigningKey::from_bytes(&config.signer_secret_key);
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        Ok(Self {
            rpc_url,
            message_transmitter_program_id,
            token_messenger_minter_program_id,
            settlement_vault,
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

    async fn rpc_call(&self, method: &str, params: Value) -> Result<Value, CctpError> {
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
            .map_err(|e| CctpError::SolanaDispatch(format!("{method} transport error: {e}")))?;

        if !resp.status().is_success() {
            return Err(CctpError::SolanaDispatch(format!(
                "{method} returned HTTP {}",
                resp.status()
            )));
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| CctpError::SolanaDispatch(format!("{method} invalid JSON: {e}")))?;

        if let Some(err) = body.get("error") {
            return Err(CctpError::SolanaDispatch(format!(
                "{method} RPC error: {err}"
            )));
        }

        body.get("result")
            .cloned()
            .ok_or_else(|| CctpError::SolanaDispatch(format!("{method} missing result")))
    }

    async fn fetch_latest_blockhash(&self) -> Result<[u8; 32], CctpError> {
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
                CctpError::SolanaDispatch("getLatestBlockhash missing blockhash".into())
            })?;
        decode_pubkey(blockhash_str)
    }

    async fn confirm_signature(&self, signature: &str) -> Result<(), CctpError> {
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
                    return Err(CctpError::SolanaDispatch(format!(
                        "Solana CCTP transaction {signature} failed on-chain: {tx_err}"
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
                return Err(CctpError::SolanaDispatch(format!(
                    "timed out confirming Solana CCTP transaction {signature}"
                )));
            }
            tokio::time::sleep(self.poll_interval).await;
        }
    }

    fn build_signed_cctp_tx(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
        recent_blockhash: [u8; 32],
    ) -> Result<(Vec<u8>, String), CctpError> {
        let payer_pubkey = self.signing_key.verifying_key().to_bytes();
        let mint_recipient_pubkey = decode_pubkey(&event.mint_recipient)?;

        let attestation_bytes = hex::decode(attestation_hex.trim_start_matches("0x"))
            .map_err(|e| CctpError::AttestationFailed(format!("invalid attestation hex: {e}")))?;
        let nonce_bytes = hex::decode(deterministic_nonce.trim_start_matches("0x"))
            .map_err(|e| CctpError::InvalidRequest(format!("invalid nonce hex: {e}")))?;
        let nonce_32: [u8; 32] = nonce_bytes.try_into().map_err(|_| {
            CctpError::InvalidRequest("deterministic_nonce must be 32 bytes".into())
        })?;

        let msg_len = u32::try_from(event.message_bytes.len())
            .map_err(|_| CctpError::InvalidRequest("cctp message exceeds u32 length".into()))?;
        let att_len = u32::try_from(attestation_bytes.len())
            .map_err(|_| CctpError::InvalidRequest("attestation exceeds u32 length".into()))?;

        // Anchor-style discriminator: sha256("global:receive_message")[..8]
        let discriminator = Sha256::digest(b"global:receive_message");
        let mut ix_data = Vec::with_capacity(
            8 + 4 + event.message_bytes.len() + 4 + attestation_bytes.len() + 32,
        );
        ix_data.extend_from_slice(&discriminator[..8]);
        ix_data.extend_from_slice(&msg_len.to_le_bytes());
        ix_data.extend_from_slice(&event.message_bytes);
        ix_data.extend_from_slice(&att_len.to_le_bytes());
        ix_data.extend_from_slice(&attestation_bytes);
        ix_data.extend_from_slice(&nonce_32);

        let tx_bytes = build_legacy_signed_tx(
            &self.signing_key,
            payer_pubkey,
            self.message_transmitter_program_id,
            &[
                (payer_pubkey, true, true),
                (self.settlement_vault, false, true),
                (mint_recipient_pubkey, false, true),
                (self.token_messenger_minter_program_id, false, false),
            ],
            &ix_data,
            recent_blockhash,
        )?;

        let sig_b58 = bs58::encode(&tx_bytes[1..65]).into_string();
        Ok((tx_bytes, sig_b58))
    }
}

#[async_trait]
impl SolanaSettlementPort for SolanaRpcSettlementPort {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        let recent_blockhash = self.fetch_latest_blockhash().await?;
        let (tx_bytes, expected_sig) = self.build_signed_cctp_tx(
            event,
            attestation_hex,
            deterministic_nonce,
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
                CctpError::SolanaDispatch("sendTransaction returned non-string signature".into())
            })?
            .to_owned();

        if submitted_sig != expected_sig {
            return Err(CctpError::SolanaDispatch(format!(
                "RPC returned unexpected signature {submitted_sig}, expected {expected_sig}"
            )));
        }

        self.confirm_signature(&submitted_sig).await?;
        Ok(submitted_sig)
    }
}

/// Persistent PostgreSQL settlement nonce replay store backed by `sqlx` with transactional
/// `INSERT ... ON CONFLICT DO NOTHING` reservations and lease expiration recovery.
#[derive(Clone)]
pub struct PostgresNonceStore {
    pool: PgPool,
    lease_duration: Duration,
}

impl PostgresNonceStore {
    /// Default lease duration for in-flight CCTP settlements (5 minutes).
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

    /// Ensures the `cctp_settlement_nonces` table and index exist.
    pub async fn ensure_schema(&self) -> Result<(), CctpError> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS cctp_settlement_nonces (
                deterministic_nonce TEXT PRIMARY KEY,
                status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled')),
                lease_expires_at TIMESTAMPTZ NOT NULL,
                reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                settled_at TIMESTAMPTZ,
                work_id TEXT,
                provenance_hash TEXT,
                source_domain INTEGER,
                destination_domain INTEGER,
                cctp_nonce BIGINT,
                source_tx_hash TEXT,
                message_hash TEXT,
                attestation_hex TEXT,
                solana_tx_signature TEXT,
                amount_minor_units BIGINT
            )
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| CctpError::Storage(e.to_string()))?;

        sqlx::query(
            r#"
            CREATE INDEX IF NOT EXISTS cctp_settlement_nonces_status_lease_idx
                ON cctp_settlement_nonces (status, lease_expires_at)
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(|e| CctpError::Storage(e.to_string()))?;

        Ok(())
    }
}

#[async_trait]
impl SettlementNonceStore for PostgresNonceStore {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt> {
        let row = sqlx::query(
            r#"
            SELECT
                deterministic_nonce,
                work_id,
                provenance_hash,
                source_domain,
                destination_domain,
                cctp_nonce,
                source_tx_hash,
                message_hash,
                attestation_hex,
                solana_tx_signature,
                amount_minor_units,
                settled_at
            FROM cctp_settlement_nonces
            WHERE deterministic_nonce = $1 AND status = 'settled'
            "#,
        )
        .bind(nonce)
        .fetch_optional(&self.pool)
        .await
        .ok()??;

        let source_domain_i32: i32 = row.try_get("source_domain").ok()?;
        let dest_domain_i32: i32 = row.try_get("destination_domain").ok()?;
        let cctp_nonce_i64: i64 = row.try_get("cctp_nonce").ok()?;
        let amount_i64: i64 = row.try_get("amount_minor_units").ok()?;
        let settled_at: DateTime<Utc> = row.try_get("settled_at").ok()?;

        Some(CctpSettlementReceipt {
            deterministic_nonce: row.try_get("deterministic_nonce").ok()?,
            work_id: row.try_get("work_id").ok()?,
            provenance_hash: row.try_get("provenance_hash").ok()?,
            source_domain: u32::try_from(source_domain_i32).ok()?,
            destination_domain: u32::try_from(dest_domain_i32).ok()?,
            cctp_nonce: u64::try_from(cctp_nonce_i64).ok()?,
            source_tx_hash: row.try_get("source_tx_hash").ok()?,
            message_hash: row.try_get("message_hash").ok()?,
            attestation_hex: row.try_get("attestation_hex").ok()?,
            solana_tx_signature: row.try_get("solana_tx_signature").ok()?,
            amount_minor_units: u64::try_from(amount_i64).ok()?,
            settled_at,
        })
    }

    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError> {
        let lease_chrono = chrono::Duration::from_std(self.lease_duration)
            .map_err(|e| CctpError::Storage(format!("invalid lease duration: {e}")))?;
        let lease_expires_at = Utc::now() + lease_chrono;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CctpError::Storage(e.to_string()))?;

        let inserted = sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (deterministic_nonce, status, lease_expires_at, reserved_at)
            VALUES ($1, 'in_flight', $2, NOW())
            ON CONFLICT (deterministic_nonce) DO NOTHING
            "#,
        )
        .bind(nonce)
        .bind(lease_expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| CctpError::Storage(e.to_string()))?;

        if inserted.rows_affected() == 1 {
            tx.commit()
                .await
                .map_err(|e| CctpError::Storage(e.to_string()))?;
            return Ok(());
        }

        // Row already exists: recover only if it is a stale in-flight lease.
        let reclaimed = sqlx::query(
            r#"
            UPDATE cctp_settlement_nonces
            SET lease_expires_at = $2, reserved_at = NOW()
            WHERE deterministic_nonce = $1
              AND status = 'in_flight'
              AND lease_expires_at <= NOW()
            "#,
        )
        .bind(nonce)
        .bind(lease_expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| CctpError::Storage(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| CctpError::Storage(e.to_string()))?;

        if reclaimed.rows_affected() == 1 {
            Ok(())
        } else {
            Err(CctpError::DuplicateNonce {
                nonce: nonce.to_owned(),
            })
        }
    }

    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError> {
        let source_domain = i32::try_from(receipt.source_domain)
            .map_err(|e| CctpError::Storage(format!("source_domain overflow: {e}")))?;
        let dest_domain = i32::try_from(receipt.destination_domain)
            .map_err(|e| CctpError::Storage(format!("destination_domain overflow: {e}")))?;
        let cctp_nonce = i64::try_from(receipt.cctp_nonce)
            .map_err(|e| CctpError::Storage(format!("cctp_nonce overflow: {e}")))?;
        let amount = i64::try_from(receipt.amount_minor_units)
            .map_err(|e| CctpError::Storage(format!("amount overflow: {e}")))?;

        let result = sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (
                deterministic_nonce, status, lease_expires_at, reserved_at, settled_at,
                work_id, provenance_hash, source_domain, destination_domain,
                cctp_nonce, source_tx_hash, message_hash, attestation_hex,
                solana_tx_signature, amount_minor_units
            )
            VALUES ($1, 'settled', NOW(), NOW(), $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            ON CONFLICT (deterministic_nonce) DO UPDATE
            SET status = 'settled',
                settled_at = EXCLUDED.settled_at,
                work_id = EXCLUDED.work_id,
                provenance_hash = EXCLUDED.provenance_hash,
                source_domain = EXCLUDED.source_domain,
                destination_domain = EXCLUDED.destination_domain,
                cctp_nonce = EXCLUDED.cctp_nonce,
                source_tx_hash = EXCLUDED.source_tx_hash,
                message_hash = EXCLUDED.message_hash,
                attestation_hex = EXCLUDED.attestation_hex,
                solana_tx_signature = EXCLUDED.solana_tx_signature,
                amount_minor_units = EXCLUDED.amount_minor_units
            WHERE cctp_settlement_nonces.status = 'in_flight'
            "#,
        )
        .bind(&receipt.deterministic_nonce)
        .bind(receipt.settled_at)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(source_domain)
        .bind(dest_domain)
        .bind(cctp_nonce)
        .bind(&receipt.source_tx_hash)
        .bind(&receipt.message_hash)
        .bind(&receipt.attestation_hex)
        .bind(&receipt.solana_tx_signature)
        .bind(amount)
        .execute(&self.pool)
        .await
        .map_err(|e| CctpError::Storage(e.to_string()))?;

        if result.rows_affected() == 0 {
            return Err(CctpError::DuplicateNonce {
                nonce: receipt.deterministic_nonce,
            });
        }
        Ok(())
    }

    async fn release(&self, nonce: &str) {
        if let Err(err) = sqlx::query(
            "DELETE FROM cctp_settlement_nonces WHERE deterministic_nonce = $1 AND status = 'in_flight'",
        )
        .bind(nonce)
        .execute(&self.pool)
        .await
        {
            tracing::warn!(nonce, error = %err, "failed to release in-flight CCTP nonce reservation");
        }
    }
}

#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Default)]
struct InMemoryState {
    in_flight: std::collections::HashSet<String>,
    settled: std::collections::HashMap<String, CctpSettlementReceipt>,
}

/// Thread-safe in-memory nonce store (available only in test or `in-memory-store` dev builds).
#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Clone, Default)]
pub struct InMemoryNonceStore {
    state: Arc<tokio::sync::RwLock<InMemoryState>>,
}

#[cfg(any(test, feature = "in-memory-store"))]
#[async_trait]
impl SettlementNonceStore for InMemoryNonceStore {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt> {
        self.state.read().await.settled.get(nonce).cloned()
    }

    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError> {
        let mut guard = self.state.write().await;
        if guard.settled.contains_key(nonce) || guard.in_flight.contains(nonce) {
            return Err(CctpError::DuplicateNonce {
                nonce: nonce.to_owned(),
            });
        }
        guard.in_flight.insert(nonce.to_owned());
        Ok(())
    }

    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError> {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(&receipt.deterministic_nonce);
        guard
            .settled
            .insert(receipt.deterministic_nonce.clone(), receipt);
        Ok(())
    }

    async fn release(&self, nonce: &str) {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(nonce);
    }
}

/// Idempotent Circle CCTP relayer that verifies Circle attestations and mints USDC on Solana.
#[derive(Clone)]
pub struct CctpRelayer {
    attestations: Arc<dyn AttestationProvider>,
    solana: Arc<dyn SolanaSettlementPort>,
    store: Arc<dyn SettlementNonceStore>,
}

impl CctpRelayer {
    pub fn new(
        attestations: Arc<dyn AttestationProvider>,
        solana: Arc<dyn SolanaSettlementPort>,
        store: Arc<dyn SettlementNonceStore>,
    ) -> Self {
        Self {
            attestations,
            solana,
            store,
        }
    }

    /// Production constructor requiring `CircleIrisClient`, `SolanaRpcSettlementPort`, and `PostgresNonceStore`.
    pub fn with_postgres_store(
        attestations: Arc<CircleIrisClient>,
        solana: Arc<SolanaRpcSettlementPort>,
        store: Arc<PostgresNonceStore>,
    ) -> Self {
        Self::new(attestations, solana, store)
    }

    /// Relays a verified EVM CCTP burn event to Solana with strict idempotency.
    pub async fn relay_burn_event(
        &self,
        event: &CctpBurnEvent,
    ) -> Result<CctpSettlementReceipt, CctpError> {
        if event.work_id.trim().is_empty() || event.provenance_hash.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "burn event must include non-empty work_id and provenance_hash".into(),
            ));
        }
        if event.amount_minor_units == 0 {
            return Err(CctpError::InvalidRequest(
                "burn event amount must be positive".into(),
            ));
        }
        if event.message_hash.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "burn event message_hash must not be empty".into(),
            ));
        }

        let nonce = deterministic_settlement_nonce(
            event.source_domain,
            event.destination_domain,
            event.cctp_nonce,
            &event.message_hash,
        );

        self.store.try_reserve(&nonce).await?;

        let result = self.execute_relay(event, &nonce).await;
        match result {
            Ok(receipt) => {
                self.store.record(receipt.clone()).await?;
                Ok(receipt)
            }
            Err(err) => {
                self.store.release(&nonce).await;
                Err(err)
            }
        }
    }

    async fn execute_relay(
        &self,
        event: &CctpBurnEvent,
        nonce: &str,
    ) -> Result<CctpSettlementReceipt, CctpError> {
        let att = self
            .attestations
            .fetch_attestation(&event.message_hash)
            .await?;

        if att.status != "complete" {
            return Err(CctpError::AttestationPending {
                message_hash: event.message_hash.clone(),
            });
        }

        let attestation_hex = att
            .attestation
            .filter(|a| !a.trim().is_empty())
            .ok_or_else(|| {
                CctpError::AttestationFailed("complete status missing attestation payload".into())
            })?;

        let solana_tx_signature = self
            .solana
            .mint_and_settle(event, &attestation_hex, nonce)
            .await?;

        Ok(CctpSettlementReceipt {
            deterministic_nonce: nonce.to_owned(),
            work_id: event.work_id.clone(),
            provenance_hash: event.provenance_hash.clone(),
            source_domain: event.source_domain,
            destination_domain: event.destination_domain,
            cctp_nonce: event.cctp_nonce,
            source_tx_hash: event.source_tx_hash.clone(),
            message_hash: event.message_hash.clone(),
            attestation_hex,
            solana_tx_signature,
            amount_minor_units: event.amount_minor_units,
            settled_at: Utc::now(),
        })
    }

    /// Looks up a previously settled receipt by its deterministic nonce.
    pub async fn get_receipt(&self, deterministic_nonce: &str) -> Option<CctpSettlementReceipt> {
        self.store.get(deterministic_nonce).await
    }
}

fn decode_pubkey(b58: &str) -> Result<[u8; 32], CctpError> {
    let bytes = bs58::decode(b58.trim())
        .into_vec()
        .map_err(|e| CctpError::InvalidRequest(format!("invalid base58 pubkey '{b58}': {e}")))?;
    bytes
        .try_into()
        .map_err(|_| CctpError::InvalidRequest(format!("pubkey '{b58}' must be 32 bytes")))
}

fn encode_compact_u16(mut val: usize, out: &mut Vec<u8>) -> Result<(), CctpError> {
    if val > usize::from(u16::MAX) {
        return Err(CctpError::SolanaDispatch(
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
    accounts: &[([u8; 32], bool, bool)],
    ix_data: &[u8],
    recent_blockhash: [u8; 32],
) -> Result<Vec<u8>, CctpError> {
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

    let find_index = |pk: [u8; 32]| -> Result<u8, CctpError> {
        let idx = ordered
            .iter()
            .position(|(k, _, _)| *k == pk)
            .ok_or_else(|| CctpError::SolanaDispatch("missing account key".into()))?;
        u8::try_from(idx).map_err(|_| CctpError::SolanaDispatch("too many accounts in tx".into()))
    };

    let mut message = Vec::with_capacity(128 + ix_data.len());
    message.push(
        u8::try_from(num_required_signatures)
            .map_err(|_| CctpError::SolanaDispatch("too many required signatures".into()))?,
    );
    message.push(
        u8::try_from(num_readonly_signed)
            .map_err(|_| CctpError::SolanaDispatch("too many readonly signed accounts".into()))?,
    );
    message
        .push(u8::try_from(num_readonly_unsigned).map_err(|_| {
            CctpError::SolanaDispatch("too many readonly unsigned accounts".into())
        })?);

    encode_compact_u16(ordered.len(), &mut message)?;
    for (pk, _, _) in &ordered {
        message.extend_from_slice(pk);
    }
    message.extend_from_slice(&recent_blockhash);

    encode_compact_u16(1, &mut message)?;
    message.push(find_index(program_id)?);
    encode_compact_u16(accounts.len(), &mut message)?;
    for &(pk, _, _) in accounts {
        message.push(find_index(pk)?);
    }
    encode_compact_u16(ix_data.len(), &mut message)?;
    message.extend_from_slice(ix_data);

    let signature = signing_key.sign(&message);
    let mut tx = Vec::with_capacity(1 + 64 + message.len());
    encode_compact_u16(1, &mut tx)?;
    tx.extend_from_slice(&signature.to_bytes());
    tx.extend_from_slice(&message);
    Ok(tx)
}
