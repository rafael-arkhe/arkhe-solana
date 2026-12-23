use crate::error::BridgeRelayerError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use circle_gateway::{CctpError, CctpSettlementReceipt, SettlementNonceStore};
use serde::{Deserialize, Serialize};
use sqlx::postgres::types::PgInterval;
use sqlx::{PgPool, Row};
use std::time::Duration;
use wormhole_ntt::{NttSettlementReceipt, VaaReplayStore, WormholeNttError};

/// Cross-chain bridge protocol key stored in `bridge_settlement_replay.protocol`.
/// Matches `arkhe_provenance_mcp::settlement::SettlementProtocol` snake_case serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeProtocol {
    CircleCctp,
    WormholeNtt,
}

impl BridgeProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CircleCctp => "circle_cctp",
            Self::WormholeNtt => "wormhole_ntt",
        }
    }

    pub fn from_db_str(s: &str) -> Result<Self, BridgeRelayerError> {
        match s {
            "circle_cctp" => Ok(Self::CircleCctp),
            "wormhole_ntt" => Ok(Self::WormholeNtt),
            other => Err(BridgeRelayerError::Database(format!(
                "unknown bridge protocol '{other}'"
            ))),
        }
    }
}

/// Dead-letter entry for operator inspection and manual requeue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeadLetterEntry {
    pub protocol: BridgeProtocol,
    pub deterministic_nonce: String,
    pub work_id: Option<String>,
    pub provenance_hash: Option<String>,
    pub attempt_count: i32,
    pub last_error: Option<String>,
    pub dead_lettered_at: Option<DateTime<Utc>>,
}

/// Authoritative state of a `(protocol, deterministic_nonce)` row in
/// `bridge_settlement_replay`, used by outbox crash recovery to decide fail-closed
/// transitions without risking duplicate Solana dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayRowState {
    /// No replay ledger row exists for `(protocol, deterministic_nonce)`.
    Missing,
    /// Replay ledger confirms the settlement already landed on-chain.
    Settled { solana_tx_signature: String },
    /// Replay ledger locked this settlement for on-chain reconciliation.
    ReconciliationRequired {
        solana_tx_signature: Option<String>,
        last_error: Option<String>,
    },
    /// Replay ledger still holds an `in_flight` lease.
    InFlight {
        solana_tx_signature: Option<String>,
        lease_expired: bool,
    },
    /// Replay ledger moved this settlement to `dead_letter`.
    DeadLetter { last_error: Option<String> },
}

/// Reconciliation view wire-compatible with `arkhe_provenance_mcp::settlement::CrossChainReceipt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciliationReceipt {
    pub receipt_id: String,
    pub work_id: String,
    pub protocol: BridgeProtocol,
    pub status: String,
    pub amount_minor_units: u64,
    pub currency: String,
    pub solana_tx_signature: String,
    pub source_tx_hash: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

/// Unified PostgreSQL replay and outbox store implementing both
/// `circle_gateway::SettlementNonceStore` and `wormhole_ntt::VaaReplayStore`
/// on the single `bridge_settlement_replay` table.
#[derive(Clone)]
pub struct PgBridgeReplayStore {
    pool: PgPool,
    in_flight_lease_ttl: Duration,
}

impl PgBridgeReplayStore {
    /// Default TTL for `in_flight` settlement leases (5 minutes), exceeding total
    /// attestation timeout plus Solana confirmation retry budget.
    pub const DEFAULT_IN_FLIGHT_LEASE_TTL: Duration = Duration::from_secs(300);

    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            in_flight_lease_ttl: Self::DEFAULT_IN_FLIGHT_LEASE_TTL,
        }
    }

    pub fn with_in_flight_lease_ttl(mut self, in_flight_lease_ttl: Duration) -> Self {
        self.in_flight_lease_ttl = in_flight_lease_ttl;
        self
    }

    pub fn in_flight_lease_ttl(&self) -> Duration {
        self.in_flight_lease_ttl
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Transitions an in-flight (or newly seen) settlement row to `dead_letter` status so it
    /// remains replay-protected until explicitly requeued by an operator.
    pub async fn mark_dead_letter(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
        work_id: Option<&str>,
        provenance_hash: Option<&str>,
        error_message: &str,
    ) -> Result<(), BridgeRelayerError> {
        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (
                protocol, deterministic_nonce, status, work_id, provenance_hash,
                attempt_count, last_error, dead_lettered_at, updated_at
            )
            VALUES ($1, $2, 'dead_letter', $3, $4, 1, $5, NOW(), NOW())
            ON CONFLICT (protocol, deterministic_nonce) DO UPDATE
            SET status = 'dead_letter',
                work_id = COALESCE(EXCLUDED.work_id, bridge_settlement_replay.work_id),
                provenance_hash = COALESCE(EXCLUDED.provenance_hash, bridge_settlement_replay.provenance_hash),
                attempt_count = bridge_settlement_replay.attempt_count + 1,
                last_error = EXCLUDED.last_error,
                dead_lettered_at = NOW(),
                updated_at = NOW()
            WHERE bridge_settlement_replay.status NOT IN ('settled', 'reconciliation_required')
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .bind(work_id)
        .bind(provenance_hash)
        .bind(error_message)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        Ok(())
    }

    /// Lists dead-lettered settlements for operator triage.
    pub async fn list_dead_letters(
        &self,
        protocol: Option<BridgeProtocol>,
        limit: i64,
    ) -> Result<Vec<DeadLetterEntry>, BridgeRelayerError> {
        let rows = if let Some(proto) = protocol {
            sqlx::query(
                r#"
                SELECT protocol, deterministic_nonce, work_id, provenance_hash,
                       attempt_count, last_error, dead_lettered_at
                FROM bridge_settlement_replay
                WHERE status = 'dead_letter' AND protocol = $1
                ORDER BY dead_lettered_at DESC NULLS LAST
                LIMIT $2
                "#,
            )
            .bind(proto.as_str())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                r#"
                SELECT protocol, deterministic_nonce, work_id, provenance_hash,
                       attempt_count, last_error, dead_lettered_at
                FROM bridge_settlement_replay
                WHERE status = 'dead_letter'
                ORDER BY dead_lettered_at DESC NULLS LAST
                LIMIT $1
                "#,
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await
        }
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
            let proto_str: String = row
                .try_get("protocol")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
            entries.push(DeadLetterEntry {
                protocol: BridgeProtocol::from_db_str(&proto_str)?,
                deterministic_nonce: row
                    .try_get("deterministic_nonce")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
                work_id: row
                    .try_get("work_id")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
                provenance_hash: row
                    .try_get("provenance_hash")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
                attempt_count: row
                    .try_get("attempt_count")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
                last_error: row
                    .try_get("last_error")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
                dead_lettered_at: row
                    .try_get("dead_lettered_at")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            });
        }

        Ok(entries)
    }

    /// Removes a `dead_letter` row so the settlement can be replayed after operator remediation.
    /// Never removes a `settled` or `in_flight` row.
    pub async fn requeue_dead_letter(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<bool, BridgeRelayerError> {
        let res = sqlx::query(
            r#"
            DELETE FROM bridge_settlement_replay
            WHERE protocol = $1 AND deterministic_nonce = $2 AND status = 'dead_letter'
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        Ok(res.rows_affected() > 0)
    }

    /// Returns settled receipts for `work_id` in a format wire-compatible with
    /// `arkhe_provenance_mcp::settlement::CrossChainReceipt`.
    pub async fn reconciliation_receipts_for_work(
        &self,
        work_id: &str,
    ) -> Result<Vec<ReconciliationReceipt>, BridgeRelayerError> {
        let rows = sqlx::query(
            r#"
            SELECT protocol, deterministic_nonce, work_id, status, amount_minor_units,
                   currency, solana_tx_signature, source_tx_hash, settled_at
            FROM bridge_settlement_replay
            WHERE work_id = $1 AND status = 'settled'
            ORDER BY settled_at DESC NULLS LAST
            "#,
        )
        .bind(work_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        let mut receipts = Vec::with_capacity(rows.len());
        for row in rows {
            receipts.push(row_to_reconciliation_receipt(&row)?);
        }
        Ok(receipts)
    }

    /// Fetches a single settled reconciliation receipt by `(protocol, deterministic_nonce)`.
    pub async fn reconciliation_receipt_by_id(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<Option<ReconciliationReceipt>, BridgeRelayerError> {
        let row = sqlx::query(
            r#"
            SELECT protocol, deterministic_nonce, work_id, status, amount_minor_units,
                   currency, solana_tx_signature, source_tx_hash, settled_at
            FROM bridge_settlement_replay
            WHERE protocol = $1 AND deterministic_nonce = $2 AND status = 'settled'
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        row.as_ref().map(row_to_reconciliation_receipt).transpose()
    }

    async fn try_reserve_row(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<bool, BridgeRelayerError> {
        let lease_micros = i64::try_from(self.in_flight_lease_ttl.as_micros()).map_err(|_| {
            BridgeRelayerError::InvalidConfig(
                "in_flight_lease_ttl exceeds PostgreSQL interval range".into(),
            )
        })?;
        let lease_ttl = PgInterval {
            months: 0,
            days: 0,
            microseconds: lease_micros,
        };

        let row = sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (protocol, deterministic_nonce, status, attempt_count, updated_at)
            VALUES ($1, $2, 'in_flight', 1, NOW())
            ON CONFLICT (protocol, deterministic_nonce) DO UPDATE
            SET attempt_count = bridge_settlement_replay.attempt_count + 1,
                updated_at = NOW()
            WHERE bridge_settlement_replay.status = 'in_flight'
              AND bridge_settlement_replay.updated_at < NOW() - $3
            RETURNING deterministic_nonce
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .bind(lease_ttl)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        Ok(row.is_some())
    }

    async fn release_in_flight(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<(), BridgeRelayerError> {
        // Fail-closed: if a Solana transaction signature was already recorded on this row,
        // never delete the lock — transition to `reconciliation_required` instead.
        let transitioned = sqlx::query(
            r#"
            UPDATE bridge_settlement_replay
            SET status = 'reconciliation_required',
                last_error = COALESCE(last_error, 'release requested after solana_tx_signature recorded'),
                updated_at = NOW()
            WHERE protocol = $1
              AND deterministic_nonce = $2
              AND status = 'in_flight'
              AND solana_tx_signature IS NOT NULL
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        if transitioned.rows_affected() > 0 {
            return Ok(());
        }

        sqlx::query(
            r#"
            DELETE FROM bridge_settlement_replay
            WHERE protocol = $1
              AND deterministic_nonce = $2
              AND status = 'in_flight'
              AND solana_tx_signature IS NULL
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    /// Transitions a replay row fail-closed to `reconciliation_required` so `try_reserve`
    /// blocks duplicate submissions until on-chain status is verified via `getSignatureStatuses`.
    pub async fn mark_reconciliation_required_row(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
        solana_tx_signature: Option<&str>,
        error_message: &str,
    ) -> Result<(), BridgeRelayerError> {
        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (
                protocol, deterministic_nonce, status, solana_tx_signature,
                attempt_count, last_error, updated_at
            )
            VALUES ($1, $2, 'reconciliation_required', $3, 1, $4, NOW())
            ON CONFLICT (protocol, deterministic_nonce) DO UPDATE
            SET status = 'reconciliation_required',
                solana_tx_signature = COALESCE(EXCLUDED.solana_tx_signature, bridge_settlement_replay.solana_tx_signature),
                last_error = EXCLUDED.last_error,
                updated_at = NOW()
            WHERE bridge_settlement_replay.status <> 'settled'
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .bind(solana_tx_signature)
        .bind(error_message)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    /// Inspects whether a replay row is currently locked in `reconciliation_required` and returns
    /// `(solana_tx_signature, last_error)` when present.
    pub async fn get_reconciliation_required_row(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<Option<(Option<String>, Option<String>)>, BridgeRelayerError> {
        let row = sqlx::query(
            r#"
            SELECT solana_tx_signature, last_error
            FROM bridge_settlement_replay
            WHERE protocol = $1
              AND deterministic_nonce = $2
              AND status = 'reconciliation_required'
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        match row {
            Some(row) => Ok(Some((
                row.try_get("solana_tx_signature")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
                row.try_get("last_error")
                    .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            ))),
            None => Ok(None),
        }
    }

    /// Inspects the authoritative replay ledger state for `(protocol, deterministic_nonce)`.
    pub async fn inspect_replay_state(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<ReplayRowState, BridgeRelayerError> {
        let lease_micros = i64::try_from(self.in_flight_lease_ttl.as_micros()).map_err(|_| {
            BridgeRelayerError::InvalidConfig(
                "in_flight_lease_ttl exceeds PostgreSQL interval range".into(),
            )
        })?;
        let lease_ttl = PgInterval {
            months: 0,
            days: 0,
            microseconds: lease_micros,
        };

        let row = sqlx::query(
            r#"
            SELECT status,
                   solana_tx_signature,
                   last_error,
                   (updated_at < NOW() - $3) AS lease_expired
            FROM bridge_settlement_replay
            WHERE protocol = $1
              AND deterministic_nonce = $2
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .bind(lease_ttl)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        let Some(row) = row else {
            return Ok(ReplayRowState::Missing);
        };

        let status: String = row
            .try_get("status")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        let solana_tx_signature: Option<String> = row
            .try_get::<Option<String>, _>("solana_tx_signature")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?
            .filter(|s| !s.trim().is_empty());
        let last_error: Option<String> = row
            .try_get("last_error")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        let lease_expired: bool = row
            .try_get("lease_expired")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        match status.as_str() {
            "settled" => match solana_tx_signature {
                Some(sig) => Ok(ReplayRowState::Settled {
                    solana_tx_signature: sig,
                }),
                None => Ok(ReplayRowState::ReconciliationRequired {
                    solana_tx_signature: None,
                    last_error: Some(
                        "settled replay row missing solana_tx_signature; manual reconciliation required"
                            .into(),
                    ),
                }),
            },
            "reconciliation_required" => Ok(ReplayRowState::ReconciliationRequired {
                solana_tx_signature,
                last_error,
            }),
            "in_flight" => Ok(ReplayRowState::InFlight {
                solana_tx_signature,
                lease_expired,
            }),
            "dead_letter" => Ok(ReplayRowState::DeadLetter { last_error }),
            other => Err(BridgeRelayerError::Database(format!(
                "unknown bridge_settlement_replay status '{other}'"
            ))),
        }
    }

    /// Finalizes a `reconciliation_required` row as `settled` once `getSignatureStatuses`
    /// confirms the already-dispatched transaction landed on-chain.
    #[allow(clippy::too_many_arguments)]
    pub async fn finalize_reconciled_settlement(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
        work_id: &str,
        provenance_hash: &str,
        amount_minor_units: u64,
        currency: &str,
        solana_tx_signature: &str,
        source_tx_hash: Option<&str>,
    ) -> Result<(), BridgeRelayerError> {
        let amount_i64 = i64::try_from(amount_minor_units)
            .map_err(|e| BridgeRelayerError::Database(format!("amount overflow: {e}")))?;
        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (
                protocol, deterministic_nonce, status, work_id, provenance_hash,
                amount_minor_units, currency, solana_tx_signature, source_tx_hash,
                settled_at, updated_at, last_error
            )
            VALUES ($1, $2, 'settled', $3, $4, $5, $6, $7, $8, NOW(), NOW(), NULL)
            ON CONFLICT (protocol, deterministic_nonce) DO UPDATE
            SET status = 'settled',
                work_id = COALESCE(EXCLUDED.work_id, bridge_settlement_replay.work_id),
                provenance_hash = COALESCE(EXCLUDED.provenance_hash, bridge_settlement_replay.provenance_hash),
                amount_minor_units = COALESCE(EXCLUDED.amount_minor_units, bridge_settlement_replay.amount_minor_units),
                currency = COALESCE(EXCLUDED.currency, bridge_settlement_replay.currency),
                solana_tx_signature = EXCLUDED.solana_tx_signature,
                source_tx_hash = COALESCE(EXCLUDED.source_tx_hash, bridge_settlement_replay.source_tx_hash),
                settled_at = COALESCE(bridge_settlement_replay.settled_at, NOW()),
                updated_at = NOW(),
                last_error = NULL
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .bind(work_id)
        .bind(provenance_hash)
        .bind(amount_i64)
        .bind(currency)
        .bind(solana_tx_signature)
        .bind(source_tx_hash)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    /// Removes a `reconciliation_required` row ONLY after `getSignatureStatuses` confirms the
    /// previously submitted transaction failed on-chain (`err != null`), making retry safe.
    pub async fn clear_reconciliation_for_retry(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<bool, BridgeRelayerError> {
        let res = sqlx::query(
            r#"
            DELETE FROM bridge_settlement_replay
            WHERE protocol = $1
              AND deterministic_nonce = $2
              AND status = 'reconciliation_required'
            "#,
        )
        .bind(protocol.as_str())
        .bind(deterministic_nonce)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }
}

fn row_to_reconciliation_receipt(
    row: &sqlx::postgres::PgRow,
) -> Result<ReconciliationReceipt, BridgeRelayerError> {
    let proto_str: String = row
        .try_get("protocol")
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
    let amount_i64: i64 = row
        .try_get("amount_minor_units")
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
    let amount_minor_units = u64::try_from(amount_i64).map_err(|_| {
        BridgeRelayerError::Database(format!("negative amount_minor_units {amount_i64}"))
    })?;

    Ok(ReconciliationReceipt {
        receipt_id: row
            .try_get("deterministic_nonce")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        work_id: row
            .try_get("work_id")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        protocol: BridgeProtocol::from_db_str(&proto_str)?,
        status: row
            .try_get("status")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        amount_minor_units,
        currency: row
            .try_get("currency")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        solana_tx_signature: row
            .try_get("solana_tx_signature")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        source_tx_hash: row
            .try_get("source_tx_hash")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        recorded_at: row
            .try_get("settled_at")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
    })
}

#[async_trait]
impl SettlementNonceStore for PgBridgeReplayStore {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt> {
        let row = sqlx::query(
            r#"
            SELECT receipt_payload
            FROM bridge_settlement_replay
            WHERE protocol = 'circle_cctp' AND deterministic_nonce = $1 AND status = 'settled'
            "#,
        )
        .bind(nonce)
        .fetch_optional(&self.pool)
        .await
        .ok()??;

        let payload: serde_json::Value = row.try_get("receipt_payload").ok()?;
        serde_json::from_value(payload).ok()
    }

    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError> {
        let inserted = self
            .try_reserve_row(BridgeProtocol::CircleCctp, nonce)
            .await
            .map_err(|e| CctpError::SolanaDispatch(format!("replay ledger error: {e}")))?;
        if !inserted {
            if let Some((sig, last_err)) = self
                .get_reconciliation_required_row(BridgeProtocol::CircleCctp, nonce)
                .await
                .map_err(|e| CctpError::Storage(format!("replay ledger error: {e}")))?
            {
                return Err(CctpError::ReconciliationRequired {
                    solana_tx_signature: sig,
                    reason: last_err.unwrap_or_else(|| {
                        format!(
                            "CCTP nonce {nonce} is locked in reconciliation_required; reconcile on-chain status before retry"
                        )
                    }),
                });
            }
            return Err(CctpError::DuplicateNonce {
                nonce: nonce.to_owned(),
            });
        }
        Ok(())
    }

    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError> {
        let payload = serde_json::to_value(&receipt)
            .map_err(|e| CctpError::SolanaDispatch(format!("receipt encode error: {e}")))?;
        let amount_i64 = i64::try_from(receipt.amount_minor_units)
            .map_err(|_| CctpError::InvalidRequest("amount_minor_units exceeds i64::MAX".into()))?;

        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (
                protocol, deterministic_nonce, status, work_id, provenance_hash,
                amount_minor_units, currency, solana_tx_signature, source_tx_hash,
                receipt_payload, settled_at, updated_at, last_error
            )
            VALUES (
                'circle_cctp', $1, 'settled', $2, $3,
                $4, 'USDC', $5, $6,
                $7, $8, NOW(), NULL
            )
            ON CONFLICT (protocol, deterministic_nonce) DO UPDATE
            SET status = 'settled',
                work_id = EXCLUDED.work_id,
                provenance_hash = EXCLUDED.provenance_hash,
                amount_minor_units = EXCLUDED.amount_minor_units,
                currency = EXCLUDED.currency,
                solana_tx_signature = EXCLUDED.solana_tx_signature,
                source_tx_hash = EXCLUDED.source_tx_hash,
                receipt_payload = EXCLUDED.receipt_payload,
                settled_at = EXCLUDED.settled_at,
                updated_at = NOW(),
                last_error = NULL
            "#,
        )
        .bind(&receipt.deterministic_nonce)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(amount_i64)
        .bind(&receipt.solana_tx_signature)
        .bind(&receipt.source_tx_hash)
        .bind(payload)
        .bind(receipt.settled_at)
        .execute(&self.pool)
        .await
        .map_err(|e| CctpError::SolanaDispatch(format!("failed to persist CCTP receipt: {e}")))?;

        Ok(())
    }

    async fn release(&self, nonce: &str) {
        if let Err(err) = self
            .release_in_flight(BridgeProtocol::CircleCctp, nonce)
            .await
        {
            tracing::error!(nonce, error = %err, "failed to release in-flight CCTP nonce");
        }
    }

    async fn mark_reconciliation_required(
        &self,
        nonce: &str,
        solana_tx_signature: Option<&str>,
        reason: &str,
    ) -> Result<(), CctpError> {
        self.mark_reconciliation_required_row(
            BridgeProtocol::CircleCctp,
            nonce,
            solana_tx_signature,
            reason,
        )
        .await
        .map_err(|e| {
            CctpError::Storage(format!("failed to mark CCTP reconciliation_required: {e}"))
        })
    }
}

#[async_trait]
impl VaaReplayStore for PgBridgeReplayStore {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        let row = sqlx::query(
            r#"
            SELECT receipt_payload
            FROM bridge_settlement_replay
            WHERE protocol = 'wormhole_ntt' AND deterministic_nonce = $1 AND status = 'settled'
            "#,
        )
        .bind(vaa_hash)
        .fetch_optional(&self.pool)
        .await
        .ok()??;

        let payload: serde_json::Value = row.try_get("receipt_payload").ok()?;
        serde_json::from_value(payload).ok()
    }

    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError> {
        let inserted = self
            .try_reserve_row(BridgeProtocol::WormholeNtt, vaa_hash)
            .await
            .map_err(|e| WormholeNttError::SolanaDispatch(format!("replay ledger error: {e}")))?;
        if !inserted {
            if let Some((sig, last_err)) = self
                .get_reconciliation_required_row(BridgeProtocol::WormholeNtt, vaa_hash)
                .await
                .map_err(|e| WormholeNttError::Storage(format!("replay ledger error: {e}")))?
            {
                return Err(WormholeNttError::ReconciliationRequired {
                    solana_tx_signature: sig,
                    reason: last_err.unwrap_or_else(|| {
                        format!(
                            "VAA {vaa_hash} is locked in reconciliation_required; reconcile on-chain status before retry"
                        )
                    }),
                });
            }
            return Err(WormholeNttError::VaaAlreadyConsumed {
                vaa_hash: vaa_hash.to_owned(),
            });
        }
        Ok(())
    }

    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError> {
        let payload = serde_json::to_value(&receipt)
            .map_err(|e| WormholeNttError::SolanaDispatch(format!("receipt encode error: {e}")))?;
        let amount_i64 = i64::try_from(receipt.amount_minor_units).map_err(|_| {
            WormholeNttError::InvalidRequest("amount_minor_units exceeds i64::MAX".into())
        })?;
        let source_ref = format!(
            "wormhole:{}:{}:{}",
            receipt.emitter_chain, receipt.emitter_address, receipt.sequence
        );

        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (
                protocol, deterministic_nonce, status, work_id, provenance_hash,
                amount_minor_units, currency, solana_tx_signature, source_tx_hash,
                receipt_payload, settled_at, updated_at, last_error
            )
            VALUES (
                'wormhole_ntt', $1, 'settled', $2, $3,
                $4, 'ARKHE', $5, $6,
                $7, $8, NOW(), NULL
            )
            ON CONFLICT (protocol, deterministic_nonce) DO UPDATE
            SET status = 'settled',
                work_id = EXCLUDED.work_id,
                provenance_hash = EXCLUDED.provenance_hash,
                amount_minor_units = EXCLUDED.amount_minor_units,
                currency = EXCLUDED.currency,
                solana_tx_signature = EXCLUDED.solana_tx_signature,
                source_tx_hash = EXCLUDED.source_tx_hash,
                receipt_payload = EXCLUDED.receipt_payload,
                settled_at = EXCLUDED.settled_at,
                updated_at = NOW(),
                last_error = NULL
            "#,
        )
        .bind(&receipt.vaa_hash)
        .bind(&receipt.work_id)
        .bind(&receipt.provenance_hash)
        .bind(amount_i64)
        .bind(&receipt.solana_tx_signature)
        .bind(source_ref)
        .bind(payload)
        .bind(receipt.settled_at)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            WormholeNttError::SolanaDispatch(format!("failed to persist NTT receipt: {e}"))
        })?;

        Ok(())
    }

    async fn release(&self, vaa_hash: &str) {
        if let Err(err) = self
            .release_in_flight(BridgeProtocol::WormholeNtt, vaa_hash)
            .await
        {
            tracing::error!(vaa_hash, error = %err, "failed to release in-flight VAA hash");
        }
    }

    async fn mark_reconciliation_required(
        &self,
        vaa_hash: &str,
        solana_tx_signature: Option<&str>,
        reason: &str,
    ) -> Result<(), WormholeNttError> {
        self.mark_reconciliation_required_row(
            BridgeProtocol::WormholeNtt,
            vaa_hash,
            solana_tx_signature,
            reason,
        )
        .await
        .map_err(|e| {
            WormholeNttError::Storage(format!("failed to mark NTT reconciliation_required: {e}"))
        })
    }
}
