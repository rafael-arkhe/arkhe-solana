use crate::error::CctpError;
use crate::relayer::SettlementNonceStore;
use crate::types::CctpSettlementReceipt;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};

const CREATE_CCTP_NONCES_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS cctp_settlement_nonces (
    deterministic_nonce TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled', 'reconciliation_required')),
    work_id TEXT,
    provenance_hash TEXT,
    source_domain INTEGER,
    destination_domain INTEGER,
    cctp_nonce TEXT,
    source_tx_hash TEXT,
    message_hash TEXT,
    attestation_hex TEXT,
    solana_tx_signature TEXT,
    amount_minor_units BIGINT,
    settled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
)
"#;

/// PostgreSQL-backed `SettlementNonceStore` providing durable, multi-instance replay protection
/// across relayer restarts.
#[derive(Clone)]
pub struct PostgresNonceStore {
    pool: PgPool,
}

impl PostgresNonceStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Ensures the `cctp_settlement_nonces` table exists (idempotent).
    pub async fn ensure_schema(&self) -> Result<(), CctpError> {
        sqlx::query(CREATE_CCTP_NONCES_TABLE_SQL)
            .execute(&self.pool)
            .await
            .map_err(|e| CctpError::Storage(format!("failed to ensure nonce schema: {e}")))?;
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
        .await;

        match row {
            Ok(Some(row)) => {
                let source_domain: i32 = row.try_get("source_domain").ok()?;
                let destination_domain: i32 = row.try_get("destination_domain").ok()?;
                let amount_minor_units: i64 = row.try_get("amount_minor_units").ok()?;
                let settled_at: DateTime<Utc> = row.try_get("settled_at").ok()?;

                Some(CctpSettlementReceipt {
                    deterministic_nonce: row.try_get("deterministic_nonce").ok()?,
                    work_id: row.try_get("work_id").ok()?,
                    provenance_hash: row.try_get("provenance_hash").ok()?,
                    source_domain: u32::try_from(source_domain).ok()?,
                    destination_domain: u32::try_from(destination_domain).ok()?,
                    cctp_nonce: row.try_get("cctp_nonce").ok()?,
                    source_tx_hash: row.try_get("source_tx_hash").ok()?,
                    message_hash: row.try_get("message_hash").ok()?,
                    attestation_hex: row.try_get("attestation_hex").ok()?,
                    solana_tx_signature: row.try_get("solana_tx_signature").ok()?,
                    amount_minor_units: u64::try_from(amount_minor_units).ok()?,
                    settled_at,
                })
            }
            Ok(None) => None,
            Err(err) => {
                tracing::error!(error = %err, nonce = %nonce, "failed to fetch CCTP settlement receipt");
                None
            }
        }
    }

    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError> {
        let result = sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (deterministic_nonce, status)
            VALUES ($1, 'in_flight')
            ON CONFLICT (deterministic_nonce) DO NOTHING
            "#,
        )
        .bind(nonce)
        .execute(&self.pool)
        .await
        .map_err(|e| CctpError::Storage(format!("failed to reserve nonce {nonce}: {e}")))?;

        if result.rows_affected() == 0 {
            let existing = sqlx::query(
                "SELECT status, solana_tx_signature FROM cctp_settlement_nonces WHERE deterministic_nonce = $1",
            )
            .bind(nonce)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| CctpError::Storage(format!("failed to inspect nonce {nonce}: {e}")))?;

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
            .map_err(|_| CctpError::Storage("source_domain exceeds i32".into()))?;
        let destination_domain = i32::try_from(receipt.destination_domain)
            .map_err(|_| CctpError::Storage("destination_domain exceeds i32".into()))?;
        let amount_minor_units = i64::try_from(receipt.amount_minor_units)
            .map_err(|_| CctpError::Storage("amount_minor_units exceeds i64".into()))?;

        sqlx::query(
            r#"
            INSERT INTO cctp_settlement_nonces (
                deterministic_nonce,
                status,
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
                settled_at,
                updated_at
            )
            VALUES ($1, 'settled', $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, NOW())
            ON CONFLICT (deterministic_nonce) DO UPDATE SET
                status = 'settled',
                work_id = EXCLUDED.work_id,
                provenance_hash = EXCLUDED.provenance_hash,
                source_domain = EXCLUDED.source_domain,
                destination_domain = EXCLUDED.destination_domain,
                cctp_nonce = EXCLUDED.cctp_nonce,
                source_tx_hash = EXCLUDED.source_tx_hash,
                message_hash = EXCLUDED.message_hash,
                attestation_hex = EXCLUDED.attestation_hex,
                solana_tx_signature = EXCLUDED.solana_tx_signature,
                amount_minor_units = EXCLUDED.amount_minor_units,
                settled_at = EXCLUDED.settled_at,
                updated_at = NOW()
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
        .bind(amount_minor_units)
        .bind(receipt.settled_at)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            CctpError::Storage(format!(
                "failed to persist CCTP settlement receipt {}: {e}",
                receipt.deterministic_nonce
            ))
        })?;

        Ok(())
    }

    async fn release(&self, nonce: &str) {
        if let Err(err) = sqlx::query(
            r#"
            DELETE FROM cctp_settlement_nonces
            WHERE deterministic_nonce = $1 AND status = 'in_flight'
            "#,
        )
        .bind(nonce)
        .execute(&self.pool)
        .await
        {
            tracing::error!(error = %err, nonce = %nonce, "failed to release in-flight CCTP nonce");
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
                deterministic_nonce, status, solana_tx_signature, updated_at
            )
            VALUES ($1, 'reconciliation_required', $2, NOW())
            ON CONFLICT (deterministic_nonce) DO UPDATE
            SET status = 'reconciliation_required',
                solana_tx_signature = COALESCE(EXCLUDED.solana_tx_signature, cctp_settlement_nonces.solana_tx_signature),
                updated_at = NOW()
            WHERE cctp_settlement_nonces.status <> 'settled'
            "#,
        )
        .bind(nonce)
        .bind(solana_tx_signature)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            CctpError::Storage(format!(
                "failed to mark CCTP nonce {nonce} reconciliation_required: {e}"
            ))
        })?;
        Ok(())
    }
}
