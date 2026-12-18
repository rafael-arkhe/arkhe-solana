use crate::error::WormholeNttError;
use crate::types::{deterministic_ntt_nonce, NttMode, NttSettlementReceipt, VerifiedVaa};
use crate::vaa::{normalize_bytes32_id, parse_and_verify_vaa_async, GuardianSetProvider};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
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
