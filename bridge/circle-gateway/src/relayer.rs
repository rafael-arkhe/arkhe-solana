use crate::client::{AttestationProvider, CircleIrisClient};
use crate::error::CctpError;
use crate::types::{
    deterministic_settlement_nonce, parse_cctp_nonce_bytes32, CctpBurnEvent, CctpSettlementReceipt,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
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
    async fn mark_reconciliation_required(
        &self,
        nonce: &str,
        solana_tx_signature: Option<&str>,
        reason: &str,
    ) -> Result<(), CctpError>;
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
                status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled', 'reconciliation_required')),
                lease_expires_at TIMESTAMPTZ NOT NULL,
                reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
                settled_at TIMESTAMPTZ,
                work_id TEXT,
                provenance_hash TEXT,
                source_domain INTEGER,
                destination_domain INTEGER,
                cctp_nonce TEXT,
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
        let amount_i64: i64 = row.try_get("amount_minor_units").ok()?;
        let settled_at: DateTime<Utc> = row.try_get("settled_at").ok()?;

        Some(CctpSettlementReceipt {
            deterministic_nonce: row.try_get("deterministic_nonce").ok()?,
            work_id: row.try_get("work_id").ok()?,
            provenance_hash: row.try_get("provenance_hash").ok()?,
            source_domain: u32::try_from(source_domain_i32).ok()?,
            destination_domain: u32::try_from(dest_domain_i32).ok()?,
            cctp_nonce: row.try_get("cctp_nonce").ok()?,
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
            let existing = sqlx::query(
                "SELECT status, solana_tx_signature FROM cctp_settlement_nonces WHERE deterministic_nonce = $1",
            )
            .bind(nonce)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| CctpError::Storage(e.to_string()))?;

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
            WHERE cctp_settlement_nonces.status IN ('in_flight', 'reconciliation_required')
            "#,
        )
        .bind(&receipt.deterministic_nonce)
        .bind(receipt.settled_at)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(source_domain)
        .bind(dest_domain)
        .bind(&receipt.cctp_nonce)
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

    async fn mark_reconciliation_required(
        &self,
        nonce: &str,
        solana_tx_signature: Option<&str>,
        _reason: &str,
    ) -> Result<(), CctpError> {
        sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (
                deterministic_nonce, status, lease_expires_at, reserved_at, solana_tx_signature
            )
            VALUES ($1, 'reconciliation_required', NOW(), NOW(), $2)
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
        .map_err(|e| CctpError::Storage(e.to_string()))?;
        Ok(())
    }
}

#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Default)]
struct InMemoryState {
    in_flight: std::collections::HashSet<String>,
    reconciliation_required: std::collections::HashMap<String, (Option<String>, String)>,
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
        if let Some((sig, reason)) = guard.reconciliation_required.get(nonce) {
            return Err(CctpError::ReconciliationRequired {
                solana_tx_signature: sig.clone(),
                reason: reason.clone(),
            });
        }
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
            .reconciliation_required
            .remove(&receipt.deterministic_nonce);
        guard
            .settled
            .insert(receipt.deterministic_nonce.clone(), receipt);
        Ok(())
    }

    async fn release(&self, nonce: &str) {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(nonce);
    }

    async fn mark_reconciliation_required(
        &self,
        nonce: &str,
        solana_tx_signature: Option<&str>,
        reason: &str,
    ) -> Result<(), CctpError> {
        let mut guard = self.state.write().await;
        if guard.settled.contains_key(nonce) {
            return Ok(());
        }
        guard.in_flight.remove(nonce);
        let existing_sig = guard
            .reconciliation_required
            .get(nonce)
            .and_then(|(s, _)| s.clone());
        let sig = solana_tx_signature.map(ToOwned::to_owned).or(existing_sig);
        guard
            .reconciliation_required
            .insert(nonce.to_owned(), (sig, reason.to_owned()));
        Ok(())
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

    /// Production constructor requiring `CircleIrisClient`, a `SolanaSettlementPort`, and `PostgresNonceStore`.
    pub fn with_postgres_store(
        attestations: Arc<CircleIrisClient>,
        solana: Arc<dyn SolanaSettlementPort>,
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
        // Fail-closed validation of full 256-bit CCTP V2 bytes32 nonce.
        parse_cctp_nonce_bytes32(&event.cctp_nonce)?;

        let nonce = deterministic_settlement_nonce(
            event.source_domain,
            event.destination_domain,
            &event.cctp_nonce,
            &event.message_hash,
        );

        self.store.try_reserve(&nonce).await?;

        let result = self.execute_relay(event, &nonce).await;
        match result {
            Ok(receipt) => {
                if let Err(record_err) = self.store.record(receipt.clone()).await {
                    let _ = self
                        .store
                        .mark_reconciliation_required(
                            &nonce,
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
                            &nonce,
                            err.reconciliation_signature(),
                            &err.to_string(),
                        )
                        .await
                    {
                        tracing::error!(
                            nonce = %nonce,
                            error = %store_err,
                            "failed to transition CCTP nonce reservation to reconciliation_required"
                        );
                    }
                } else {
                    self.store.release(&nonce).await;
                }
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
            .fetch_attestation(
                event.source_domain,
                &event.source_tx_hash,
                &event.message_hash,
            )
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
            cctp_nonce: event.cctp_nonce.clone(),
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
