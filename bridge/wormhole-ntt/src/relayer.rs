use crate::error::WormholeNttError;
use crate::types::{deterministic_ntt_nonce, NttMode, NttSettlementReceipt, VerifiedVaa};
use crate::vaa::{normalize_bytes32_id, parse_and_verify_vaa_async, GuardianSetProvider};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::net::IpAddr;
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
    async fn mark_reconciliation_required(
        &self,
        vaa_hash: &str,
        solana_tx_signature: Option<&str>,
        reason: &str,
    ) -> Result<(), WormholeNttError>;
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
                status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled', 'reconciliation_required')),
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
            let existing = sqlx::query(
                "SELECT status, solana_tx_signature FROM wormhole_ntt_vaas WHERE vaa_hash = $1",
            )
            .bind(vaa_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| WormholeNttError::Storage(e.to_string()))?;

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
            WHERE wormhole_ntt_vaas.status IN ('in_flight', 'reconciliation_required')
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

    async fn mark_reconciliation_required(
        &self,
        vaa_hash: &str,
        solana_tx_signature: Option<&str>,
        _reason: &str,
    ) -> Result<(), WormholeNttError> {
        sqlx::query(
            r#"
            INSERT INTO wormhole_ntt_vaas (
                vaa_hash, status, lease_expires_at, reserved_at, solana_tx_signature
            )
            VALUES ($1, 'reconciliation_required', NOW(), NOW(), $2)
            ON CONFLICT (vaa_hash) DO UPDATE
            SET status = 'reconciliation_required',
                solana_tx_signature = COALESCE(EXCLUDED.solana_tx_signature, wormhole_ntt_vaas.solana_tx_signature)
            WHERE wormhole_ntt_vaas.status <> 'settled'
            "#,
        )
        .bind(vaa_hash)
        .bind(solana_tx_signature)
        .execute(&self.pool)
        .await
        .map_err(|e| WormholeNttError::Storage(e.to_string()))?;
        Ok(())
    }
}

#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Default)]
struct InMemoryVaaState {
    in_flight: std::collections::HashSet<String>,
    reconciliation_required: HashMap<String, (Option<String>, String)>,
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
        if let Some((sig, reason)) = guard.reconciliation_required.get(vaa_hash) {
            return Err(WormholeNttError::ReconciliationRequired {
                solana_tx_signature: sig.clone(),
                reason: reason.clone(),
            });
        }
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
        guard.reconciliation_required.remove(&receipt.vaa_hash);
        guard.settled.insert(receipt.vaa_hash.clone(), receipt);
        Ok(())
    }

    async fn release(&self, vaa_hash: &str) {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(vaa_hash);
    }

    async fn mark_reconciliation_required(
        &self,
        vaa_hash: &str,
        solana_tx_signature: Option<&str>,
        reason: &str,
    ) -> Result<(), WormholeNttError> {
        let mut guard = self.state.write().await;
        if guard.settled.contains_key(vaa_hash) {
            return Ok(());
        }
        guard.in_flight.remove(vaa_hash);
        let existing_sig = guard
            .reconciliation_required
            .get(vaa_hash)
            .and_then(|(s, _)| s.clone());
        let sig = solana_tx_signature.map(ToOwned::to_owned).or(existing_sig);
        guard
            .reconciliation_required
            .insert(vaa_hash.to_owned(), (sig, reason.to_owned()));
        Ok(())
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

    /// Production constructor requiring a persistent `PostgresVaaStore` and `SolanaNttPort`.
    pub fn with_postgres_store(
        solana: Arc<dyn SolanaNttPort>,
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
                if let Err(record_err) = self.store.record(receipt.clone()).await {
                    let _ = self
                        .store
                        .mark_reconciliation_required(
                            &receipt.vaa_hash,
                            Some(&receipt.solana_tx_signature),
                            &format!(
                                "settled on-chain but failed to persist receipt: {record_err}"
                            ),
                        )
                        .await;
                    return Err(record_err);
                }
                Ok(receipt)
            }
            Err(err) => {
                if err.requires_reconciliation() {
                    if let Err(store_err) = self
                        .store
                        .mark_reconciliation_required(
                            &verified.vaa_hash,
                            err.reconciliation_signature(),
                            &err.to_string(),
                        )
                        .await
                    {
                        tracing::error!(
                            vaa_hash = %verified.vaa_hash,
                            error = %store_err,
                            "failed to transition VAA reservation to reconciliation_required"
                        );
                    }
                } else {
                    self.store.release(&verified.vaa_hash).await;
                }
                Err(err)
            }
        }
    }

    pub async fn get_receipt(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        self.store.get(vaa_hash).await
    }
}

/// Maximum allowed byte size for managed Wormhole executor and Solana RPC HTTP responses (2 MiB).
pub const MAX_EXECUTOR_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// Default TCP/TLS connect timeout for managed Wormhole executor HTTP calls.
pub const EXECUTOR_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default end-to-end request timeout for managed Wormhole executor HTTP calls.
pub const EXECUTOR_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Validates an outbound HTTP endpoint URL for `ManagedWormholeExecutorPort`.
///
/// Enforces:
/// - `https://` scheme, or `http://` strictly for loopback hosts (`127.0.0.0/8`, `::1`, `localhost`)
/// - no embedded `user:pass@` credentials
/// - no link-local (`169.254.0.0/16`, `fe80::/10`), unspecified (`0.0.0.0`, `::`), or cloud metadata hosts
pub fn validate_executor_endpoint_url(
    field: &str,
    raw_url: &str,
) -> Result<reqwest::Url, WormholeNttError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(WormholeNttError::InvalidRequest(format!(
            "{field} must not be empty"
        )));
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|e| {
        WormholeNttError::InvalidRequest(format!("invalid {field} '{trimmed}': {e}"))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WormholeNttError::InvalidRequest(format!(
            "{field} must not contain embedded userinfo credentials"
        )));
    }
    let host = parsed.host_str().filter(|h| !h.is_empty()).ok_or_else(|| {
        WormholeNttError::InvalidRequest(format!("{field} must include a valid host"))
    })?;
    let host_unbracketed = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let is_loopback = if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                if v4.is_link_local() || v4.is_unspecified() {
                    return Err(WormholeNttError::InvalidRequest(format!(
                        "{field} host '{host}' is in a forbidden link-local/metadata range"
                    )));
                }
                v4.is_loopback()
            }
            IpAddr::V6(v6) => {
                let is_link_local_v6 = (v6.segments()[0] & 0xffc0) == 0xfe80;
                let mapped_forbidden = v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_link_local() || v4.is_unspecified());
                if is_link_local_v6 || v6.is_unspecified() || mapped_forbidden {
                    return Err(WormholeNttError::InvalidRequest(format!(
                        "{field} host '{host}' is in a forbidden link-local/metadata range"
                    )));
                }
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        }
    } else {
        let normalized = host_unbracketed.trim_end_matches('.').to_ascii_lowercase();
        if matches!(
            normalized.as_str(),
            "metadata.google.internal"
                | "metadata.goog"
                | "metadata"
                | "instance-data"
                | "metadata.azure.internal"
        ) {
            return Err(WormholeNttError::InvalidRequest(format!(
                "{field} host '{host}' targets a forbidden metadata endpoint"
            )));
        }
        normalized == "localhost" || normalized.ends_with(".localhost")
    };

    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if is_loopback => Ok(parsed),
        scheme => Err(WormholeNttError::InvalidRequest(format!(
            "{field} must use https:// (or http:// only for loopback), got '{scheme}://{host}'"
        ))),
    }
}

async fn read_bounded_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(content_len) = resp.content_length() {
        if content_len > max_bytes as u64 {
            return Err(format!(
                "HTTP response Content-Length ({content_len} bytes) exceeds maximum allowed ({max_bytes} bytes)"
            ));
        }
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!(
                "HTTP response body exceeds maximum allowed size ({max_bytes} bytes)"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Configuration for delegating Wormhole NTT Solana redemption to a managed executor service
/// and confirming on-chain completion via Solana JSON-RPC.
#[derive(Debug, Clone)]
pub struct ManagedWormholeExecutorConfig {
    pub executor_base_url: String,
    pub solana_rpc_url: String,
    pub ntt_manager_program_id: String,
    pub api_key: Option<String>,
    pub poll_interval: Duration,
    pub max_confirm_polls: u32,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl ManagedWormholeExecutorConfig {
    pub fn new(
        executor_base_url: impl Into<String>,
        solana_rpc_url: impl Into<String>,
        ntt_manager_program_id: impl Into<String>,
    ) -> Self {
        Self {
            executor_base_url: executor_base_url.into(),
            solana_rpc_url: solana_rpc_url.into(),
            ntt_manager_program_id: ntt_manager_program_id.into(),
            api_key: None,
            poll_interval: Duration::from_millis(250),
            max_confirm_polls: 40,
            connect_timeout: EXECUTOR_HTTP_CONNECT_TIMEOUT,
            request_timeout: EXECUTOR_HTTP_REQUEST_TIMEOUT,
        }
    }

    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub fn with_polling(mut self, poll_interval: Duration, max_confirm_polls: u32) -> Self {
        self.poll_interval = poll_interval;
        self.max_confirm_polls = max_confirm_polls;
        self
    }

    pub fn with_timeouts(mut self, connect_timeout: Duration, request_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self.request_timeout = request_timeout;
        self
    }
}

#[derive(serde::Deserialize)]
struct ManagedNttExecuteResponse {
    #[serde(alias = "tx_signature", alias = "signature")]
    solana_tx_signature: String,
    #[serde(default, alias = "ntt_transceiver_message_account")]
    ntt_state_account: Option<String>,
}

/// Production `SolanaNttPort` that delegates Wormhole NTT Solana redemption (including Core
/// Bridge `verify_signatures`/`post_vaa`, NTT `receive_wormhole_message`, and `release_inbound`)
/// to a managed Wormhole executor, then confirms signature finality and optional NTT state account
/// ownership via Solana JSON-RPC.
#[derive(Clone)]
pub struct ManagedWormholeExecutorPort {
    executor_base_url: String,
    solana_rpc_url: String,
    ntt_manager_program_id: String,
    api_key: Option<String>,
    poll_interval: Duration,
    max_confirm_polls: u32,
    http: reqwest::Client,
}

impl ManagedWormholeExecutorPort {
    pub fn new(config: ManagedWormholeExecutorConfig) -> Result<Self, WormholeNttError> {
        let executor_base_url =
            validate_executor_endpoint_url("executor_base_url", &config.executor_base_url)?
                .as_str()
                .trim_end_matches('/')
                .to_owned();
        let solana_rpc_url =
            validate_executor_endpoint_url("solana_rpc_url", &config.solana_rpc_url)?
                .as_str()
                .trim_end_matches('/')
                .to_owned();
        if config.connect_timeout.is_zero() {
            return Err(WormholeNttError::InvalidRequest(
                "connect_timeout must be non-zero".into(),
            ));
        }
        if config.request_timeout.is_zero() {
            return Err(WormholeNttError::InvalidRequest(
                "request_timeout must be non-zero".into(),
            ));
        }
        let ntt_manager_program_id = config.ntt_manager_program_id.trim().to_owned();
        let program_bytes = bs58::decode(&ntt_manager_program_id)
            .into_vec()
            .map_err(|e| {
                WormholeNttError::InvalidRequest(format!(
                    "invalid base58 ntt_manager_program_id: {e}"
                ))
            })?;
        if program_bytes.len() != 32 {
            return Err(WormholeNttError::InvalidRequest(format!(
                "ntt_manager_program_id must decode to 32 bytes, got {}",
                program_bytes.len()
            )));
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .build()
            .map_err(|e| WormholeNttError::Transport(e.to_string()))?;
        Ok(Self {
            executor_base_url,
            solana_rpc_url,
            ntt_manager_program_id,
            api_key: config.api_key,
            poll_interval: config.poll_interval,
            max_confirm_polls: config.max_confirm_polls.max(1),
            http,
        })
    }

    async fn confirm_signature(&self, signature: &str) -> Result<(), WormholeNttError> {
        for attempt in 0..self.max_confirm_polls {
            let rpc_body = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "getSignatureStatuses",
                "params": [[signature], { "searchTransactionHistory": true }]
            });
            let resp = self
                .http
                .post(&self.solana_rpc_url)
                .json(&rpc_body)
                .send()
                .await
                .map_err(|e| WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("Solana RPC confirmation error: {e}"),
                })?;

            if !resp.status().is_success() {
                return Err(WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!(
                        "Solana RPC getSignatureStatuses returned HTTP {}",
                        resp.status()
                    ),
                });
            }

            let body_bytes = read_bounded_response_bytes(resp, MAX_EXECUTOR_RESPONSE_BYTES)
                .await
                .map_err(|e| WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("Solana RPC response error: {e}"),
                })?;
            let body: serde_json::Value = serde_json::from_slice(&body_bytes).map_err(|e| {
                WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("invalid Solana RPC JSON: {e}"),
                }
            })?;

            if let Some(err) = body.get("error") {
                return Err(WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("Solana RPC error confirming {signature}: {err}"),
                });
            }

            if let Some(status_entry) = body.pointer("/result/value/0") {
                if !status_entry.is_null() {
                    if let Some(tx_err) = status_entry.get("err") {
                        if !tx_err.is_null() {
                            return Err(WormholeNttError::SolanaDispatch(format!(
                                "Solana NTT transaction {signature} failed on-chain: {tx_err}"
                            )));
                        }
                    }
                    let confirmed = matches!(
                        status_entry
                            .get("confirmationStatus")
                            .and_then(serde_json::Value::as_str),
                        Some("confirmed" | "finalized")
                    );
                    if confirmed {
                        return Ok(());
                    }
                }
            }

            if attempt + 1 < self.max_confirm_polls {
                tokio::time::sleep(self.poll_interval).await;
            }
        }

        Err(WormholeNttError::ReconciliationRequired {
            solana_tx_signature: Some(signature.to_owned()),
            reason: format!(
                "timed out waiting for Solana confirmation of NTT signature {signature}"
            ),
        })
    }

    async fn verify_ntt_state_account(&self, account: &str) -> Result<(), WormholeNttError> {
        let rpc_body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getAccountInfo",
            "params": [account, { "encoding": "base64", "commitment": "confirmed" }]
        });
        let resp = self
            .http
            .post(&self.solana_rpc_url)
            .json(&rpc_body)
            .send()
            .await
            .map_err(|e| {
                WormholeNttError::Transport(format!("Solana RPC getAccountInfo error: {e}"))
            })?;

        if !resp.status().is_success() {
            return Err(WormholeNttError::SolanaDispatch(format!(
                "Solana RPC getAccountInfo returned HTTP {}",
                resp.status()
            )));
        }

        let body_bytes = read_bounded_response_bytes(resp, MAX_EXECUTOR_RESPONSE_BYTES)
            .await
            .map_err(|e| WormholeNttError::Transport(format!("Solana RPC response error: {e}")))?;
        let body: serde_json::Value = serde_json::from_slice(&body_bytes)
            .map_err(|e| WormholeNttError::Transport(format!("invalid Solana RPC JSON: {e}")))?;

        let value = body.pointer("/result/value").ok_or_else(|| {
            WormholeNttError::SolanaDispatch(format!(
                "Solana NTT state account {account} missing from RPC response"
            ))
        })?;
        if value.is_null() {
            return Err(WormholeNttError::SolanaDispatch(format!(
                "Solana NTT state account {account} does not exist on-chain"
            )));
        }
        let owner = value
            .get("owner")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if owner != self.ntt_manager_program_id {
            return Err(WormholeNttError::SolanaDispatch(format!(
                "Solana NTT state account {account} owner {owner} != expected {}",
                self.ntt_manager_program_id
            )));
        }
        Ok(())
    }
}

#[async_trait]
impl SolanaNttPort for ManagedWormholeExecutorPort {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        let url = format!("{}/v1/ntt/execute", self.executor_base_url);
        let payload = serde_json::json!({
            "emitter_chain": vaa.emitter_chain,
            "emitter_address": vaa.emitter_address,
            "sequence": vaa.sequence,
            "vaa_hash": vaa.vaa_hash,
            "deterministic_nonce": deterministic_nonce,
            "ntt_manager_program_id": self.ntt_manager_program_id,
            "recipient": vaa.payload.recipient,
            "amount_minor_units": vaa.payload.amount_minor_units,
            "work_id": vaa.payload.work_id,
            "provenance_hash": vaa.payload.provenance_hash,
        });

        let mut req = self.http.post(&url).json(&payload);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| WormholeNttError::ReconciliationRequired {
                solana_tx_signature: None,
                reason: format!("managed Wormhole executor transport error: {e}"),
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = read_bounded_response_bytes(resp, MAX_EXECUTOR_RESPONSE_BYTES)
                .await
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default();
            if status.is_server_error() {
                return Err(WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: None,
                    reason: format!("managed Wormhole executor returned HTTP {status}: {err_text}"),
                });
            }
            return Err(WormholeNttError::SolanaDispatch(format!(
                "managed Wormhole executor returned HTTP {status}: {err_text}"
            )));
        }

        let resp_bytes = read_bounded_response_bytes(resp, MAX_EXECUTOR_RESPONSE_BYTES)
            .await
            .map_err(|e| WormholeNttError::ReconciliationRequired {
                solana_tx_signature: None,
                reason: format!("managed Wormhole executor response error: {e}"),
            })?;
        let executed: ManagedNttExecuteResponse =
            serde_json::from_slice(&resp_bytes).map_err(|e| {
                WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: None,
                    reason: format!("invalid managed Wormhole executor response: {e}"),
                }
            })?;

        if executed.solana_tx_signature.trim().is_empty() {
            return Err(WormholeNttError::ReconciliationRequired {
                solana_tx_signature: None,
                reason: "managed Wormhole executor returned empty solana_tx_signature".into(),
            });
        }

        self.confirm_signature(&executed.solana_tx_signature)
            .await?;
        if let Some(account) = executed
            .ntt_state_account
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            self.verify_ntt_state_account(account).await.map_err(|e| {
                WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: Some(executed.solana_tx_signature.clone()),
                    reason: e.to_string(),
                }
            })?;
        }
        Ok(executed.solana_tx_signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::NttRoyaltyPayload;
    use axum::{
        http::{header, HeaderMap, StatusCode},
        routing::{any, post},
        Json, Router,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    const VALID_PROGRAM_ID: &str = "11111111111111111111111111111111";

    fn confirmed_signature_rpc_response() -> (StatusCode, Json<serde_json::Value>) {
        (
            StatusCode::OK,
            Json(serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "value": [{ "err": null, "confirmationStatus": "confirmed" }]
                }
            })),
        )
    }

    fn sample_verified_vaa() -> VerifiedVaa {
        VerifiedVaa {
            version: 1,
            guardian_set_index: 4,
            signature_count: 13,
            timestamp: 1_700_000_000,
            nonce: 1,
            emitter_chain: 2,
            emitter_address: "b".repeat(64),
            sequence: 7,
            consistency_level: 1,
            vaa_hash: "a".repeat(64),
            payload: NttRoyaltyPayload {
                work_id: "arkhe:work:hardening-test".into(),
                provenance_hash: "c".repeat(64),
                amount_minor_units: 1_000_000,
                recipient: VALID_PROGRAM_ID.into(),
                mode: NttMode::Burning,
            },
        }
    }

    #[test]
    fn managed_executor_rejects_invalid_and_metadata_urls() {
        let valid_loopback = "http://127.0.0.1:8899";
        let default_cfg =
            ManagedWormholeExecutorConfig::new(valid_loopback, valid_loopback, VALID_PROGRAM_ID);
        assert_eq!(default_cfg.connect_timeout, EXECUTOR_HTTP_CONNECT_TIMEOUT);
        assert_eq!(default_cfg.request_timeout, EXECUTOR_HTTP_REQUEST_TIMEOUT);

        for bad_url in [
            "",
            "not-a-url",
            "ftp://executor.example.com",
            "http://executor.example.com",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
            "https://[fe80::1]/v1",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://user:pass@executor.example.com",
        ] {
            let err_exec = ManagedWormholeExecutorPort::new(ManagedWormholeExecutorConfig::new(
                bad_url,
                valid_loopback,
                VALID_PROGRAM_ID,
            ));
            assert!(
                err_exec.is_err(),
                "executor_base_url must reject unsafe URL: {bad_url}"
            );

            let err_rpc = ManagedWormholeExecutorPort::new(ManagedWormholeExecutorConfig::new(
                valid_loopback,
                bad_url,
                VALID_PROGRAM_ID,
            ));
            assert!(
                err_rpc.is_err(),
                "solana_rpc_url must reject unsafe URL: {bad_url}"
            );
        }
    }

    #[tokio::test]
    async fn managed_executor_rejects_302_redirect_without_leaking_authorization() {
        let target_hits = Arc::new(AtomicUsize::new(0));
        let leaked_auth = Arc::new(AtomicBool::new(false));
        let hits_clone = Arc::clone(&target_hits);
        let auth_clone = Arc::clone(&leaked_auth);

        let app = Router::new()
            .route("/", post(|| async { confirmed_signature_rpc_response() }))
            .route(
                "/v1/ntt/execute",
                post(|| async {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, "/redirected-execute")],
                    )
                }),
            )
            .route(
                "/redirected-execute",
                any(move |headers: HeaderMap| {
                    let hits = Arc::clone(&hits_clone);
                    let leaked = Arc::clone(&auth_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        if headers.contains_key(header::AUTHORIZATION) {
                            leaked.store(true, Ordering::SeqCst);
                        }
                        (
                            StatusCode::OK,
                            Json(serde_json::json!({ "solana_tx_signature": "sig-redirected" })),
                        )
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let port = ManagedWormholeExecutorPort::new(
            ManagedWormholeExecutorConfig::new(&base_url, &base_url, VALID_PROGRAM_ID)
                .with_api_key("super-secret-bearer-token"),
        )
        .expect("loopback config should construct");

        let result = port
            .complete_ntt_settlement(&sample_verified_vaa(), "nonce-redirect")
            .await;
        assert!(
            result.is_err(),
            "302 redirect on managed executor must fail closed"
        );
        assert_eq!(
            target_hits.load(Ordering::SeqCst),
            0,
            "client must not follow 302 redirect"
        );
        assert!(
            !leaked_auth.load(Ordering::SeqCst),
            "Authorization header must never be sent to redirect target"
        );

        server.abort();
    }

    #[tokio::test]
    async fn managed_executor_enforces_request_timeout() {
        let app = Router::new()
            .route("/", post(|| async { confirmed_signature_rpc_response() }))
            .route(
                "/v1/ntt/execute",
                post(|| async {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    (
                        StatusCode::OK,
                        Json(serde_json::json!({ "solana_tx_signature": "sig-slow" })),
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let port = ManagedWormholeExecutorPort::new(
            ManagedWormholeExecutorConfig::new(&base_url, &base_url, VALID_PROGRAM_ID)
                .with_timeouts(Duration::from_secs(1), Duration::from_millis(200)),
        )
        .expect("loopback config should construct");

        let started = std::time::Instant::now();
        let result = port
            .complete_ntt_settlement(&sample_verified_vaa(), "nonce-timeout")
            .await;
        let elapsed = started.elapsed();

        assert!(
            result.is_err(),
            "stalled managed executor response must fail with timeout"
        );
        assert!(
            elapsed < Duration::from_millis(1200),
            "request timeout did not fire promptly: elapsed={elapsed:?}"
        );

        server.abort();
    }

    #[tokio::test]
    async fn managed_executor_rejects_response_exceeding_2_mib() {
        let app = Router::new()
            .route("/", post(|| async { confirmed_signature_rpc_response() }))
            .route(
                "/v1/ntt/execute",
                post(|| async {
                    let oversized = serde_json::json!({
                        "solana_tx_signature": "sig-oversized",
                        "padding": "x".repeat(MAX_EXECUTOR_RESPONSE_BYTES + 1024),
                    });
                    (StatusCode::OK, Json(oversized))
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let port = ManagedWormholeExecutorPort::new(ManagedWormholeExecutorConfig::new(
            &base_url,
            &base_url,
            VALID_PROGRAM_ID,
        ))
        .expect("loopback config should construct");

        let result = port
            .complete_ntt_settlement(&sample_verified_vaa(), "nonce-oversized")
            .await;
        assert!(
            result.is_err(),
            "executor response exceeding {} bytes must fail closed",
            MAX_EXECUTOR_RESPONSE_BYTES
        );

        server.abort();
    }
}
