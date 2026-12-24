use crate::error::BridgeRelayerError;
use crate::service::UnifiedBridgeRelayerService;
use crate::solana::SignatureReconciliationStatus;
use crate::store::{BridgeProtocol, PgBridgeReplayStore, ReplayRowState};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use circle_gateway::{deterministic_settlement_nonce, CctpBurnEvent};
use serde::Deserialize;
use sqlx::{PgPool, Row};
use std::time::Duration;
use tokio::sync::watch;
use tracing::{error, info, warn};

/// Configuration for the PostgreSQL outbox polling worker.
#[derive(Debug, Clone)]
pub struct OutboxWorkerConfig {
    pub poll_interval: Duration,
    pub retry_backoff: Duration,
    /// Idle sleep interval for the dedicated reconciliation loop when no eligible
    /// `reconciliation_required` rows are ready.
    pub reconcile_poll_interval: Duration,
    /// Delay applied to `next_attempt_at` when a `reconciliation_required` job is still
    /// `PendingOrUnknown` or hits a transient RPC error, preventing head-of-line blocking.
    pub reconcile_backoff: Duration,
    /// Run one reconciliation step after at most this many consecutive queued jobs are
    /// processed in `run_protocol_loop`, ensuring `reconciliation_required` jobs are never
    /// starved even when `run_protocol_loop` is invoked standalone.
    pub reconcile_every_n_ticks: usize,
    /// Lease TTL after which an `in_flight` outbox row is considered stale and eligible
    /// for fail-closed crash recovery via [`PgBridgeOutboxWorker::recover_stale_in_flight_one`].
    pub in_flight_lease_ttl: Duration,
}

impl Default for OutboxWorkerConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(500),
            retry_backoff: Duration::from_secs(5),
            reconcile_poll_interval: Duration::from_secs(2),
            reconcile_backoff: Duration::from_secs(10),
            reconcile_every_n_ticks: 4,
            in_flight_lease_ttl: PgBridgeReplayStore::DEFAULT_IN_FLIGHT_LEASE_TTL,
        }
    }
}

/// Claimed row from `bridge_settlement_outbox`.
#[derive(Debug, Clone)]
pub struct OutboxJob {
    pub idempotency_key: String,
    pub protocol: BridgeProtocol,
    pub work_id: String,
    pub content_hash: String,
    pub evidence_hash: String,
    pub provenance_hash: String,
    pub payload: serde_json::Value,
    pub attempt_count: i32,
    pub max_attempts: i32,
}

/// Outcome of a single outbox polling step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboxStepOutcome {
    Empty,
    Settled {
        idempotency_key: String,
        protocol: BridgeProtocol,
        receipt_id: String,
        solana_tx_signature: String,
    },
    Retried {
        idempotency_key: String,
        protocol: BridgeProtocol,
        attempt_count: i32,
        error: String,
    },
    DeadLettered {
        idempotency_key: String,
        protocol: BridgeProtocol,
        attempt_count: i32,
        error: String,
    },
    ReconciliationRequired {
        idempotency_key: String,
        protocol: BridgeProtocol,
        attempt_count: i32,
        solana_tx_signature: Option<String>,
        error: String,
    },
}

/// Wire payload stored in `bridge_settlement_outbox.payload` by `arkhe-provenance-mcp`.
#[derive(Debug, Deserialize)]
pub(super) struct OutboxBridgeSpecPayload {
    pub(super) work_id: String,
    pub(super) amount_minor_units: u64,
    pub(super) currency: String,
    source_chain_id: u32,
    destination_chain_id: u32,
    recipient: String,
    #[serde(default)]
    pub(super) source_tx_hash: Option<String>,
    #[serde(default)]
    bridge_nonce: u64,
    #[serde(default)]
    message_hash: Option<String>,
    #[serde(default)]
    message_bytes_hex: Option<String>,
    #[serde(default)]
    raw_vaa_base64: Option<String>,
    #[serde(default)]
    pub(super) provenance_hash: Option<String>,
}

/// Protocol-isolated PostgreSQL outbox worker backed by `UnifiedBridgeRelayerService`.
///
/// Claims rows using `FOR UPDATE SKIP LOCKED` partitioned by `protocol` so a Circle Iris
/// outage never stalls Wormhole NTT settlement and vice versa.
#[derive(Clone)]
pub struct PgBridgeOutboxWorker {
    pub(super) pool: PgPool,
    pub(super) relayer: UnifiedBridgeRelayerService,
    pub(super) config: OutboxWorkerConfig,
}

impl PgBridgeOutboxWorker {
    pub fn new(
        pool: PgPool,
        relayer: UnifiedBridgeRelayerService,
        config: OutboxWorkerConfig,
    ) -> Self {
        Self {
            pool,
            relayer,
            config,
        }
    }

    pub fn relayer(&self) -> &UnifiedBridgeRelayerService {
        &self.relayer
    }

    /// Atomically claims the next eligible queued row for `protocol` using `FOR UPDATE SKIP LOCKED`.
    pub async fn claim_next_job(
        &self,
        protocol: BridgeProtocol,
    ) -> Result<Option<OutboxJob>, BridgeRelayerError> {
        let row = sqlx::query(
            r#"
            WITH next_job AS (
                SELECT idempotency_key, protocol
                FROM bridge_settlement_outbox
                WHERE protocol = $1
                  AND status = 'queued'
                  AND next_attempt_at <= NOW()
                ORDER BY created_at ASC
                FOR UPDATE SKIP LOCKED
                LIMIT 1
            )
            UPDATE bridge_settlement_outbox o
            SET status = 'in_flight',
                attempt_count = o.attempt_count + 1,
                claimed_at = NOW(),
                updated_at = NOW()
            FROM next_job
            WHERE o.idempotency_key = next_job.idempotency_key
              AND o.protocol = next_job.protocol
            RETURNING
                o.idempotency_key,
                o.protocol,
                o.work_id,
                o.content_hash,
                o.evidence_hash,
                o.provenance_hash,
                o.payload,
                o.attempt_count,
                o.max_attempts
            "#,
        )
        .bind(protocol.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        let Some(row) = row else {
            return Ok(None);
        };

        let proto_str: String = row
            .try_get("protocol")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(Some(OutboxJob {
            idempotency_key: row
                .try_get("idempotency_key")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            protocol: BridgeProtocol::from_db_str(&proto_str)?,
            work_id: row
                .try_get("work_id")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            content_hash: row
                .try_get("content_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            evidence_hash: row
                .try_get("evidence_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            provenance_hash: row
                .try_get("provenance_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            payload: row
                .try_get("payload")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            attempt_count: row
                .try_get("attempt_count")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            max_attempts: row
                .try_get("max_attempts")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        }))
    }

    /// Claims and processes a single outbox job for `protocol`.
    pub async fn process_one(
        &self,
        protocol: BridgeProtocol,
    ) -> Result<OutboxStepOutcome, BridgeRelayerError> {
        let Some(job) = self.claim_next_job(protocol).await? else {
            return Ok(OutboxStepOutcome::Empty);
        };

        match self.execute_job(&job).await {
            Ok((receipt_id, solana_tx_signature)) => {
                self.mark_settled(&job, &receipt_id, &solana_tx_signature)
                    .await?;
                Ok(OutboxStepOutcome::Settled {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    receipt_id,
                    solana_tx_signature,
                })
            }
            Err(err) => {
                let err_msg = err.to_string();
                if err.requires_reconciliation() {
                    let sig = err.reconciliation_signature().map(ToOwned::to_owned);
                    let replay_key = extract_replay_key(&job).ok();
                    self.mark_reconciliation_required(
                        &job,
                        replay_key.as_deref(),
                        sig.as_deref(),
                        &err_msg,
                    )
                    .await?;
                    return Ok(OutboxStepOutcome::ReconciliationRequired {
                        idempotency_key: job.idempotency_key,
                        protocol: job.protocol,
                        attempt_count: job.attempt_count,
                        solana_tx_signature: sig,
                        error: err_msg,
                    });
                }
                let exhausted = job.attempt_count >= job.max_attempts;
                if exhausted {
                    self.mark_dead_letter(&job, &err_msg).await?;
                    Ok(OutboxStepOutcome::DeadLettered {
                        idempotency_key: job.idempotency_key,
                        protocol: job.protocol,
                        attempt_count: job.attempt_count,
                        error: err_msg,
                    })
                } else {
                    self.requeue_with_backoff(&job, &err_msg).await?;
                    Ok(OutboxStepOutcome::Retried {
                        idempotency_key: job.idempotency_key,
                        protocol: job.protocol,
                        attempt_count: job.attempt_count,
                        error: err_msg,
                    })
                }
            }
        }
    }

    async fn execute_job(&self, job: &OutboxJob) -> Result<(String, String), BridgeRelayerError> {
        let spec: OutboxBridgeSpecPayload =
            serde_json::from_value(job.payload.clone()).map_err(|e| {
                BridgeRelayerError::InvalidConfig(format!("invalid outbox payload: {e}"))
            })?;

        let provenance_hash = spec
            .provenance_hash
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(job.provenance_hash.as_str())
            .to_owned();

        match job.protocol {
            BridgeProtocol::CircleCctp => {
                let message_hash = spec
                    .message_hash
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BridgeRelayerError::InvalidConfig(
                            "circle_cctp outbox payload missing message_hash".into(),
                        )
                    })?
                    .to_owned();
                let source_tx_hash = spec
                    .source_tx_hash
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BridgeRelayerError::InvalidConfig(
                            "circle_cctp outbox payload missing source_tx_hash".into(),
                        )
                    })?
                    .to_owned();
                let message_bytes = match spec
                    .message_bytes_hex
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(raw_hex) => {
                        hex::decode(raw_hex.trim_start_matches("0x")).map_err(|e| {
                            BridgeRelayerError::InvalidConfig(format!(
                                "invalid message_bytes_hex: {e}"
                            ))
                        })?
                    }
                    None => message_hash.as_bytes().to_vec(),
                };

                let event = CctpBurnEvent {
                    work_id: spec.work_id.clone(),
                    provenance_hash,
                    source_domain: spec.source_chain_id,
                    destination_domain: spec.destination_chain_id,
                    cctp_nonce: format!("0x{:064x}", spec.bridge_nonce),
                    source_tx_hash: source_tx_hash.clone(),
                    amount_minor_units: spec.amount_minor_units,
                    mint_recipient: spec.recipient.clone(),
                    message_bytes,
                    message_hash,
                };

                let receipt = self.relayer.relay_cctp_burn(&event).await?;
                self.record_cross_chain_receipt(
                    &receipt.deterministic_nonce,
                    &receipt.work_id,
                    BridgeProtocol::CircleCctp,
                    receipt.amount_minor_units,
                    if spec.currency.trim().is_empty() {
                        "USDC"
                    } else {
                        spec.currency.trim()
                    },
                    &receipt.solana_tx_signature,
                    Some(receipt.source_tx_hash.as_str()),
                )
                .await?;
                Ok((receipt.deterministic_nonce, receipt.solana_tx_signature))
            }
            BridgeProtocol::WormholeNtt => {
                let raw_b64 = spec
                    .raw_vaa_base64
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BridgeRelayerError::InvalidConfig(
                            "wormhole_ntt outbox payload missing raw_vaa_base64".into(),
                        )
                    })?;
                let raw_vaa = BASE64_STANDARD.decode(raw_b64).map_err(|e| {
                    BridgeRelayerError::InvalidConfig(format!("invalid raw_vaa_base64: {e}"))
                })?;

                let receipt = self
                    .relayer
                    .relay_wormhole_vaa(&raw_vaa, &spec.work_id, &provenance_hash)
                    .await?;
                self.record_cross_chain_receipt(
                    &receipt.vaa_hash,
                    &receipt.work_id,
                    BridgeProtocol::WormholeNtt,
                    receipt.amount_minor_units,
                    if spec.currency.trim().is_empty() {
                        "ARKHE"
                    } else {
                        spec.currency.trim()
                    },
                    &receipt.solana_tx_signature,
                    spec.source_tx_hash.as_deref(),
                )
                .await?;
                Ok((receipt.vaa_hash, receipt.solana_tx_signature))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn record_cross_chain_receipt(
        &self,
        receipt_id: &str,
        work_id: &str,
        protocol: BridgeProtocol,
        amount_minor_units: u64,
        currency: &str,
        solana_tx_signature: &str,
        source_tx_hash: Option<&str>,
    ) -> Result<(), BridgeRelayerError> {
        let amount_i64 = i64::try_from(amount_minor_units)
            .map_err(|e| BridgeRelayerError::Database(format!("amount overflow: {e}")))?;
        sqlx::query(
            r#"
            INSERT INTO cross_chain_receipts (
                receipt_id,
                work_id,
                protocol,
                status,
                amount_minor_units,
                currency,
                solana_tx_signature,
                source_tx_hash
            )
            VALUES ($1, $2, $3, 'settled', $4, $5, $6, $7)
            ON CONFLICT (receipt_id) DO NOTHING
            "#,
        )
        .bind(receipt_id)
        .bind(work_id)
        .bind(protocol.as_str())
        .bind(amount_i64)
        .bind(currency)
        .bind(solana_tx_signature)
        .bind(source_tx_hash)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    pub(super) async fn mark_settled(
        &self,
        job: &OutboxJob,
        receipt_id: &str,
        solana_tx_signature: &str,
    ) -> Result<(), BridgeRelayerError> {
        sqlx::query(
            r#"
            UPDATE bridge_settlement_outbox
            SET status = 'settled',
                receipt_id = $3,
                solana_tx_signature = $4,
                last_error = NULL,
                settled_at = NOW(),
                updated_at = NOW()
            WHERE idempotency_key = $1 AND protocol = $2
            "#,
        )
        .bind(&job.idempotency_key)
        .bind(job.protocol.as_str())
        .bind(receipt_id)
        .bind(solana_tx_signature)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    async fn requeue_with_backoff(
        &self,
        job: &OutboxJob,
        err_msg: &str,
    ) -> Result<(), BridgeRelayerError> {
        let backoff_secs = self.config.retry_backoff.as_secs_f64();
        sqlx::query(
            r#"
            UPDATE bridge_settlement_outbox
            SET status = 'queued',
                last_error = $3,
                next_attempt_at = NOW() + make_interval(secs => $4),
                updated_at = NOW()
            WHERE idempotency_key = $1 AND protocol = $2
            "#,
        )
        .bind(&job.idempotency_key)
        .bind(job.protocol.as_str())
        .bind(err_msg)
        .bind(backoff_secs)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    pub(super) async fn mark_dead_letter(
        &self,
        job: &OutboxJob,
        err_msg: &str,
    ) -> Result<(), BridgeRelayerError> {
        sqlx::query(
            r#"
            UPDATE bridge_settlement_outbox
            SET status = 'dead_letter',
                last_error = $3,
                updated_at = NOW()
            WHERE idempotency_key = $1 AND protocol = $2
            "#,
        )
        .bind(&job.idempotency_key)
        .bind(job.protocol.as_str())
        .bind(err_msg)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    pub(super) async fn mark_reconciliation_required(
        &self,
        job: &OutboxJob,
        receipt_id: Option<&str>,
        solana_tx_signature: Option<&str>,
        err_msg: &str,
    ) -> Result<(), BridgeRelayerError> {
        sqlx::query(
            r#"
            UPDATE bridge_settlement_outbox
            SET status = 'reconciliation_required',
                receipt_id = COALESCE($3, receipt_id),
                solana_tx_signature = COALESCE($4, solana_tx_signature),
                last_error = $5,
                next_attempt_at = NOW(),
                updated_at = NOW()
            WHERE idempotency_key = $1 AND protocol = $2
            "#,
        )
        .bind(&job.idempotency_key)
        .bind(job.protocol.as_str())
        .bind(receipt_id)
        .bind(solana_tx_signature)
        .bind(err_msg)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    pub(super) async fn reschedule_reconciliation(
        &self,
        job: &OutboxJob,
        err_msg: &str,
    ) -> Result<(), BridgeRelayerError> {
        let backoff_secs = self.config.reconcile_backoff.as_secs_f64();
        sqlx::query(
            r#"
            UPDATE bridge_settlement_outbox
            SET last_error = $3,
                next_attempt_at = NOW() + make_interval(secs => $4),
                updated_at = NOW()
            WHERE idempotency_key = $1
              AND protocol = $2
              AND status = 'reconciliation_required'
            "#,
        )
        .bind(&job.idempotency_key)
        .bind(job.protocol.as_str())
        .bind(err_msg)
        .bind(backoff_secs)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    pub(super) async fn requeue_after_reconciled_failure(
        &self,
        job: &OutboxJob,
        err_msg: &str,
    ) -> Result<(), BridgeRelayerError> {
        let backoff_secs = self.config.retry_backoff.as_secs_f64();
        sqlx::query(
            r#"
            UPDATE bridge_settlement_outbox
            SET status = 'queued',
                solana_tx_signature = NULL,
                last_error = $3,
                next_attempt_at = NOW() + make_interval(secs => $4),
                updated_at = NOW()
            WHERE idempotency_key = $1 AND protocol = $2
            "#,
        )
        .bind(&job.idempotency_key)
        .bind(job.protocol.as_str())
        .bind(err_msg)
        .bind(backoff_secs)
        .execute(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        Ok(())
    }

    pub(super) async fn requeue_or_dead_letter(
        &self,
        job: &OutboxJob,
        err_msg: &str,
    ) -> Result<OutboxStepOutcome, BridgeRelayerError> {
        if job.attempt_count >= job.max_attempts {
            self.mark_dead_letter(job, err_msg).await?;
            Ok(OutboxStepOutcome::DeadLettered {
                idempotency_key: job.idempotency_key.clone(),
                protocol: job.protocol,
                attempt_count: job.attempt_count,
                error: err_msg.to_owned(),
            })
        } else {
            self.requeue_with_backoff(job, err_msg).await?;
            Ok(OutboxStepOutcome::Retried {
                idempotency_key: job.idempotency_key.clone(),
                protocol: job.protocol,
                attempt_count: job.attempt_count,
                error: err_msg.to_owned(),
            })
        }
    }

    /// Recovers at most one stale `in_flight` outbox row for `protocol` whose lease
    /// (`COALESCE(claimed_at, updated_at) + config.in_flight_lease_ttl`) has expired.
    ///
    /// Inspects authoritative state in `bridge_settlement_replay` fail-closed before
    /// finalizing (`settled`), locking for reconciliation (`reconciliation_required`),
    /// or requeuing (`queued` with backoff / `dead_letter` if exhausted).
    pub async fn recover_stale_in_flight_one(
        &self,
        protocol: BridgeProtocol,
    ) -> Result<OutboxStepOutcome, BridgeRelayerError> {
        let lease_secs = self.config.in_flight_lease_ttl.as_secs_f64();
        let row = sqlx::query(
            r#"
            WITH stale_job AS (
                SELECT idempotency_key, protocol
                FROM bridge_settlement_outbox
                WHERE protocol = $1
                  AND status = 'in_flight'
                  AND COALESCE(claimed_at, updated_at) < NOW() - make_interval(secs => $2)
                ORDER BY COALESCE(claimed_at, updated_at) ASC
                FOR UPDATE SKIP LOCKED
                LIMIT 1
            )
            UPDATE bridge_settlement_outbox o
            SET claimed_at = NOW(),
                updated_at = NOW()
            FROM stale_job
            WHERE o.idempotency_key = stale_job.idempotency_key
              AND o.protocol = stale_job.protocol
            RETURNING
                o.idempotency_key,
                o.protocol,
                o.work_id,
                o.content_hash,
                o.evidence_hash,
                o.provenance_hash,
                o.payload,
                o.attempt_count,
                o.max_attempts,
                o.solana_tx_signature,
                o.receipt_id
            "#,
        )
        .bind(protocol.as_str())
        .bind(lease_secs)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        let Some(row) = row else {
            return Ok(OutboxStepOutcome::Empty);
        };

        let proto_str: String = row
            .try_get("protocol")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        let job = OutboxJob {
            idempotency_key: row
                .try_get("idempotency_key")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            protocol: BridgeProtocol::from_db_str(&proto_str)?,
            work_id: row
                .try_get("work_id")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            content_hash: row
                .try_get("content_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            evidence_hash: row
                .try_get("evidence_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            provenance_hash: row
                .try_get("provenance_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            payload: row
                .try_get("payload")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            attempt_count: row
                .try_get("attempt_count")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            max_attempts: row
                .try_get("max_attempts")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        };
        let stored_sig: Option<String> = row
            .try_get::<Option<String>, _>("solana_tx_signature")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?
            .filter(|s| !s.trim().is_empty());
        let stored_receipt_id: Option<String> = row
            .try_get::<Option<String>, _>("receipt_id")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?
            .filter(|s| !s.trim().is_empty());

        let replay_key = match stored_receipt_id {
            Some(id) => id,
            None => match extract_replay_key(&job) {
                Ok(key) => key,
                Err(err) => {
                    let err_msg =
                        format!("recovered stale in_flight outbox row with invalid payload: {err}");
                    if let Some(sig) = stored_sig {
                        self.mark_reconciliation_required(&job, None, Some(&sig), &err_msg)
                            .await?;
                        return Ok(OutboxStepOutcome::ReconciliationRequired {
                            idempotency_key: job.idempotency_key,
                            protocol: job.protocol,
                            attempt_count: job.attempt_count,
                            solana_tx_signature: Some(sig),
                            error: err_msg,
                        });
                    }
                    return self.requeue_or_dead_letter(&job, &err_msg).await;
                }
            },
        };

        let replay_state = self
            .relayer
            .store()
            .inspect_replay_state(job.protocol, &replay_key)
            .await?;

        match replay_state {
            ReplayRowState::Settled {
                solana_tx_signature,
            } => {
                let spec: OutboxBridgeSpecPayload = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        BridgeRelayerError::InvalidConfig(format!("invalid outbox payload: {e}"))
                    })?;
                let default_currency = match job.protocol {
                    BridgeProtocol::CircleCctp => "USDC",
                    BridgeProtocol::WormholeNtt => "ARKHE",
                };
                let currency = if spec.currency.trim().is_empty() {
                    default_currency
                } else {
                    spec.currency.trim()
                };
                self.record_cross_chain_receipt(
                    &replay_key,
                    &spec.work_id,
                    job.protocol,
                    spec.amount_minor_units,
                    currency,
                    &solana_tx_signature,
                    spec.source_tx_hash.as_deref(),
                )
                .await?;
                self.mark_settled(&job, &replay_key, &solana_tx_signature)
                    .await?;
                Ok(OutboxStepOutcome::Settled {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    receipt_id: replay_key,
                    solana_tx_signature,
                })
            }
            ReplayRowState::ReconciliationRequired {
                solana_tx_signature,
                last_error,
            } => {
                let sig = solana_tx_signature.or(stored_sig);
                let err_msg = last_error.unwrap_or_else(|| {
                    "recovered stale in_flight outbox row; replay row requires reconciliation"
                        .into()
                });
                self.mark_reconciliation_required(
                    &job,
                    Some(&replay_key),
                    sig.as_deref(),
                    &err_msg,
                )
                .await?;
                Ok(OutboxStepOutcome::ReconciliationRequired {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    attempt_count: job.attempt_count,
                    solana_tx_signature: sig,
                    error: err_msg,
                })
            }
            ReplayRowState::InFlight {
                solana_tx_signature: Some(sig),
                ..
            } => {
                let err_msg = "recovered stale in_flight outbox row with recorded solana_tx_signature; reconciliation required".to_owned();
                self.relayer
                    .store()
                    .mark_reconciliation_required_row(
                        job.protocol,
                        &replay_key,
                        Some(&sig),
                        &err_msg,
                    )
                    .await?;
                self.mark_reconciliation_required(&job, Some(&replay_key), Some(&sig), &err_msg)
                    .await?;
                Ok(OutboxStepOutcome::ReconciliationRequired {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    attempt_count: job.attempt_count,
                    solana_tx_signature: Some(sig),
                    error: err_msg,
                })
            }
            ReplayRowState::InFlight {
                solana_tx_signature: None,
                lease_expired,
            } => {
                if let Some(sig) = stored_sig {
                    let err_msg = "recovered stale in_flight outbox row with recorded solana_tx_signature; reconciliation required".to_owned();
                    self.relayer
                        .store()
                        .mark_reconciliation_required_row(
                            job.protocol,
                            &replay_key,
                            Some(&sig),
                            &err_msg,
                        )
                        .await?;
                    self.mark_reconciliation_required(
                        &job,
                        Some(&replay_key),
                        Some(&sig),
                        &err_msg,
                    )
                    .await?;
                    return Ok(OutboxStepOutcome::ReconciliationRequired {
                        idempotency_key: job.idempotency_key,
                        protocol: job.protocol,
                        attempt_count: job.attempt_count,
                        solana_tx_signature: Some(sig),
                        error: err_msg,
                    });
                }
                if !lease_expired {
                    warn!(
                        protocol = job.protocol.as_str(),
                        idempotency_key = %job.idempotency_key,
                        replay_key = %replay_key,
                        "stale in_flight outbox row deferred fail-closed because replay lease is still active"
                    );
                    return Ok(OutboxStepOutcome::Empty);
                }
                let err_msg =
                    "recovered stale in_flight outbox row after expired unsigned replay lease"
                        .to_owned();
                self.requeue_or_dead_letter(&job, &err_msg).await
            }
            ReplayRowState::Missing => {
                if let Some(sig) = stored_sig {
                    let err_msg = "recovered stale in_flight outbox row with recorded solana_tx_signature; reconciliation required".to_owned();
                    self.relayer
                        .store()
                        .mark_reconciliation_required_row(
                            job.protocol,
                            &replay_key,
                            Some(&sig),
                            &err_msg,
                        )
                        .await?;
                    self.mark_reconciliation_required(
                        &job,
                        Some(&replay_key),
                        Some(&sig),
                        &err_msg,
                    )
                    .await?;
                    return Ok(OutboxStepOutcome::ReconciliationRequired {
                        idempotency_key: job.idempotency_key,
                        protocol: job.protocol,
                        attempt_count: job.attempt_count,
                        solana_tx_signature: Some(sig),
                        error: err_msg,
                    });
                }
                let err_msg =
                    "recovered stale in_flight outbox row after lease expiration (pre-dispatch)"
                        .to_owned();
                self.requeue_or_dead_letter(&job, &err_msg).await
            }
            ReplayRowState::DeadLetter { last_error } => {
                if let Some(sig) = stored_sig {
                    let err_msg = "recovered stale in_flight outbox row with recorded solana_tx_signature; reconciliation required".to_owned();
                    self.relayer
                        .store()
                        .mark_reconciliation_required_row(
                            job.protocol,
                            &replay_key,
                            Some(&sig),
                            &err_msg,
                        )
                        .await?;
                    self.mark_reconciliation_required(
                        &job,
                        Some(&replay_key),
                        Some(&sig),
                        &err_msg,
                    )
                    .await?;
                    return Ok(OutboxStepOutcome::ReconciliationRequired {
                        idempotency_key: job.idempotency_key,
                        protocol: job.protocol,
                        attempt_count: job.attempt_count,
                        solana_tx_signature: Some(sig),
                        error: err_msg,
                    });
                }
                let err_msg = last_error.unwrap_or_else(|| {
                    "recovered stale in_flight outbox row; replay ledger already dead_letter".into()
                });
                self.mark_dead_letter(&job, &err_msg).await?;
                Ok(OutboxStepOutcome::DeadLettered {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    attempt_count: job.attempt_count,
                    error: err_msg,
                })
            }
        }
    }

    /// Reconciles one eligible `reconciliation_required` outbox job via Solana JSON-RPC
    /// `getSignatureStatuses` before allowing any retry or finalizing settlement.
    ///
    /// # Scheduling & concurrency contract
    /// - Atomically claims at most one row matching `protocol = $1 AND status = 'reconciliation_required'
    ///   AND next_attempt_at <= NOW()` ordered by `next_attempt_at ASC, updated_at ASC` using
    ///   `FOR UPDATE SKIP LOCKED` and advances `next_attempt_at` by `config.reconcile_backoff` so
    ///   concurrent workers never duplicate RPC checks.
    /// - Re-advances `next_attempt_at` by `config.reconcile_backoff` whenever the transaction is
    ///   still `PendingOrUnknown` or encounters a transient RPC error, preventing head-of-line
    ///   blocking of subsequent `reconciliation_required` jobs.
    pub async fn reconcile_one(
        &self,
        protocol: BridgeProtocol,
    ) -> Result<OutboxStepOutcome, BridgeRelayerError> {
        let backoff_secs = self.config.reconcile_backoff.as_secs_f64();
        let row = sqlx::query(
            r#"
            WITH next_reconcile AS (
                SELECT idempotency_key, protocol
                FROM bridge_settlement_outbox
                WHERE protocol = $1
                  AND status = 'reconciliation_required'
                  AND next_attempt_at <= NOW()
                ORDER BY next_attempt_at ASC, updated_at ASC
                FOR UPDATE SKIP LOCKED
                LIMIT 1
            )
            UPDATE bridge_settlement_outbox o
            SET next_attempt_at = NOW() + make_interval(secs => $2),
                updated_at = NOW()
            FROM next_reconcile
            WHERE o.idempotency_key = next_reconcile.idempotency_key
              AND o.protocol = next_reconcile.protocol
            RETURNING
                o.idempotency_key,
                o.protocol,
                o.work_id,
                o.content_hash,
                o.evidence_hash,
                o.provenance_hash,
                o.payload,
                o.attempt_count,
                o.max_attempts,
                o.solana_tx_signature,
                o.receipt_id,
                o.last_error
            "#,
        )
        .bind(protocol.as_str())
        .bind(backoff_secs)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

        let Some(row) = row else {
            return Ok(OutboxStepOutcome::Empty);
        };

        let proto_str: String = row
            .try_get("protocol")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        let job = OutboxJob {
            idempotency_key: row
                .try_get("idempotency_key")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            protocol: BridgeProtocol::from_db_str(&proto_str)?,
            work_id: row
                .try_get("work_id")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            content_hash: row
                .try_get("content_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            evidence_hash: row
                .try_get("evidence_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            provenance_hash: row
                .try_get("provenance_hash")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            payload: row
                .try_get("payload")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            attempt_count: row
                .try_get("attempt_count")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
            max_attempts: row
                .try_get("max_attempts")
                .map_err(|e| BridgeRelayerError::Database(e.to_string()))?,
        };
        let stored_sig: Option<String> = row
            .try_get("solana_tx_signature")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        let stored_receipt_id: Option<String> = row
            .try_get("receipt_id")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;
        let stored_err: String = row
            .try_get::<Option<String>, _>("last_error")
            .map_err(|e| BridgeRelayerError::Database(e.to_string()))?
            .unwrap_or_else(|| "reconciliation required".into());

        let replay_key = match stored_receipt_id {
            Some(ref id) if !id.trim().is_empty() => id.clone(),
            _ => extract_replay_key(&job)?,
        };

        let signature = match stored_sig.filter(|s| !s.trim().is_empty()) {
            Some(sig) => sig,
            None => {
                // Check if replay store recorded a signature even if outbox row didn't.
                let replay_sig = self
                    .relayer
                    .store()
                    .get_reconciliation_required_row(job.protocol, &replay_key)
                    .await?
                    .and_then(|(sig, _)| sig)
                    .filter(|s| !s.trim().is_empty());
                match replay_sig {
                    Some(sig) => sig,
                    None => {
                        return Ok(OutboxStepOutcome::ReconciliationRequired {
                            idempotency_key: job.idempotency_key,
                            protocol: job.protocol,
                            attempt_count: job.attempt_count,
                            solana_tx_signature: None,
                            error: stored_err,
                        });
                    }
                }
            }
        };

        match self
            .relayer
            .submitter()
            .check_signature_status(&signature)
            .await
        {
            Ok(SignatureReconciliationStatus::Confirmed { .. }) => {
                let spec: OutboxBridgeSpecPayload = serde_json::from_value(job.payload.clone())
                    .map_err(|e| {
                        BridgeRelayerError::InvalidConfig(format!("invalid outbox payload: {e}"))
                    })?;
                let provenance_hash = spec
                    .provenance_hash
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(job.provenance_hash.as_str());
                let default_currency = match job.protocol {
                    BridgeProtocol::CircleCctp => "USDC",
                    BridgeProtocol::WormholeNtt => "ARKHE",
                };
                let currency = if spec.currency.trim().is_empty() {
                    default_currency
                } else {
                    spec.currency.trim()
                };

                self.relayer
                    .store()
                    .finalize_reconciled_settlement(
                        job.protocol,
                        &replay_key,
                        &spec.work_id,
                        provenance_hash,
                        spec.amount_minor_units,
                        currency,
                        &signature,
                        spec.source_tx_hash.as_deref(),
                    )
                    .await?;
                self.record_cross_chain_receipt(
                    &replay_key,
                    &spec.work_id,
                    job.protocol,
                    spec.amount_minor_units,
                    currency,
                    &signature,
                    spec.source_tx_hash.as_deref(),
                )
                .await?;
                self.mark_settled(&job, &replay_key, &signature).await?;

                Ok(OutboxStepOutcome::Settled {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    receipt_id: replay_key,
                    solana_tx_signature: signature,
                })
            }
            Ok(SignatureReconciliationStatus::FailedOnChain { reason }) => {
                let err_msg =
                    format!("reconciled on-chain failure for signature {signature}: {reason}");
                self.relayer
                    .store()
                    .clear_reconciliation_for_retry(job.protocol, &replay_key)
                    .await?;
                self.requeue_after_reconciled_failure(&job, &err_msg)
                    .await?;
                Ok(OutboxStepOutcome::Retried {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    attempt_count: job.attempt_count,
                    error: err_msg,
                })
            }
            Ok(SignatureReconciliationStatus::PendingOrUnknown) => {
                self.reschedule_reconciliation(&job, &stored_err).await?;
                Ok(OutboxStepOutcome::ReconciliationRequired {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    attempt_count: job.attempt_count,
                    solana_tx_signature: Some(signature),
                    error: stored_err,
                })
            }
            Err(rpc_err) => {
                let err_msg = format!("reconciliation RPC check failed: {rpc_err}");
                self.reschedule_reconciliation(&job, &err_msg).await?;
                Ok(OutboxStepOutcome::ReconciliationRequired {
                    idempotency_key: job.idempotency_key,
                    protocol: job.protocol,
                    attempt_count: job.attempt_count,
                    solana_tx_signature: Some(signature),
                    error: err_msg,
                })
            }
        }
    }

    fn log_step_outcome(
        &self,
        protocol: BridgeProtocol,
        outcome: &OutboxStepOutcome,
        from_reconcile: bool,
    ) {
        match outcome {
            OutboxStepOutcome::Empty => {}
            OutboxStepOutcome::Settled {
                idempotency_key,
                receipt_id,
                solana_tx_signature,
                ..
            } => {
                info!(
                    protocol = protocol.as_str(),
                    idempotency_key = %idempotency_key,
                    receipt_id = %receipt_id,
                    solana_tx_signature = %solana_tx_signature,
                    reconciled = from_reconcile,
                    "settled cross-chain outbox job"
                );
            }
            OutboxStepOutcome::Retried {
                idempotency_key,
                attempt_count,
                error,
                ..
            } => {
                warn!(
                    protocol = protocol.as_str(),
                    idempotency_key = %idempotency_key,
                    attempt_count,
                    error = %error,
                    reconciled = from_reconcile,
                    "requeued failed cross-chain outbox job"
                );
            }
            OutboxStepOutcome::DeadLettered {
                idempotency_key,
                attempt_count,
                error,
                ..
            } => {
                error!(
                    protocol = protocol.as_str(),
                    idempotency_key = %idempotency_key,
                    attempt_count,
                    error = %error,
                    "moved exhausted cross-chain outbox job to dead_letter"
                );
            }
            OutboxStepOutcome::ReconciliationRequired {
                idempotency_key,
                attempt_count,
                solana_tx_signature,
                error,
                ..
            } => {
                warn!(
                    protocol = protocol.as_str(),
                    idempotency_key = %idempotency_key,
                    attempt_count,
                    solana_tx_signature = ?solana_tx_signature,
                    error = %error,
                    reconciled = from_reconcile,
                    "cross-chain outbox job awaiting reconciliation"
                );
            }
        }
    }

    /// Runs a continuous polling loop for a single protocol until `shutdown` fires.
    ///
    /// Processes queued jobs via [`Self::process_one`] and periodically reconciles
    /// `reconciliation_required` jobs via [`Self::reconcile_one`] whenever the queued backlog
    /// is empty or after at most `config.reconcile_every_n_ticks` consecutive queued jobs.
    pub async fn run_protocol_loop(
        &self,
        protocol: BridgeProtocol,
        mut shutdown: watch::Receiver<bool>,
    ) {
        info!(
            protocol = protocol.as_str(),
            "starting isolated bridge outbox worker"
        );
        let reconcile_cadence = self.config.reconcile_every_n_ticks.max(1);
        let mut processed_since_reconcile: usize = 0;

        loop {
            if *shutdown.borrow() {
                break;
            }

            let mut did_work = false;
            let mut should_sleep = false;

            match self.process_one(protocol).await {
                Ok(OutboxStepOutcome::Empty) => {}
                Ok(outcome) => {
                    self.log_step_outcome(protocol, &outcome, false);
                    did_work = true;
                    processed_since_reconcile += 1;
                }
                Err(err) => {
                    error!(
                        protocol = protocol.as_str(),
                        error = %err,
                        "outbox polling cycle failed"
                    );
                    should_sleep = true;
                }
            }

            let run_reconcile = !did_work || processed_since_reconcile >= reconcile_cadence;
            if !should_sleep && run_reconcile && !*shutdown.borrow() {
                processed_since_reconcile = 0;
                match self.recover_stale_in_flight_one(protocol).await {
                    Ok(OutboxStepOutcome::Empty) => {}
                    Ok(outcome) => {
                        self.log_step_outcome(protocol, &outcome, true);
                        did_work = true;
                    }
                    Err(err) => {
                        error!(
                            protocol = protocol.as_str(),
                            error = %err,
                            "outbox stale in-flight recovery cycle failed"
                        );
                        should_sleep = true;
                    }
                }
                if !should_sleep && !*shutdown.borrow() {
                    match self.reconcile_one(protocol).await {
                        Ok(OutboxStepOutcome::Empty) => {}
                        Ok(outcome) => {
                            self.log_step_outcome(protocol, &outcome, true);
                            did_work = true;
                        }
                        Err(err) => {
                            error!(
                                protocol = protocol.as_str(),
                                error = %err,
                                "outbox reconciliation cycle failed"
                            );
                            should_sleep = true;
                        }
                    }
                }
            }

            if should_sleep || !did_work {
                tokio::select! {
                    _ = tokio::time::sleep(self.config.poll_interval) => {}
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
        }
        info!(
            protocol = protocol.as_str(),
            "stopped isolated bridge outbox worker"
        );
    }

    /// Runs a continuous reconciliation polling loop for `reconciliation_required` jobs of a
    /// single protocol until `shutdown` fires.
    pub async fn run_reconciliation_loop(
        &self,
        protocol: BridgeProtocol,
        mut shutdown: watch::Receiver<bool>,
    ) {
        info!(
            protocol = protocol.as_str(),
            "starting isolated bridge outbox reconciliation worker"
        );
        loop {
            if *shutdown.borrow() {
                break;
            }
            let mut did_work = false;
            let mut should_sleep = false;

            match self.recover_stale_in_flight_one(protocol).await {
                Ok(OutboxStepOutcome::Empty) => {}
                Ok(outcome) => {
                    self.log_step_outcome(protocol, &outcome, true);
                    did_work = true;
                }
                Err(err) => {
                    error!(
                        protocol = protocol.as_str(),
                        error = %err,
                        "outbox stale in-flight recovery polling cycle failed"
                    );
                    should_sleep = true;
                }
            }

            if !should_sleep && !*shutdown.borrow() {
                match self.reconcile_one(protocol).await {
                    Ok(OutboxStepOutcome::Empty) => {}
                    Ok(outcome) => {
                        self.log_step_outcome(protocol, &outcome, true);
                        did_work = true;
                    }
                    Err(err) => {
                        error!(
                            protocol = protocol.as_str(),
                            error = %err,
                            "outbox reconciliation polling cycle failed"
                        );
                        should_sleep = true;
                    }
                }
            }

            if should_sleep || !did_work {
                tokio::select! {
                    _ = tokio::time::sleep(self.config.reconcile_poll_interval) => {}
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
        }
        info!(
            protocol = protocol.as_str(),
            "stopped isolated bridge outbox reconciliation worker"
        );
    }

    /// Runs independent Circle CCTP and Wormhole NTT dispatch and reconciliation loops
    /// concurrently (4 tasks total) so an outage or pending confirmation in one bridge protocol
    /// never stalls queued dispatch or reconciliation.
    pub async fn run_isolated_workers(&self, shutdown: watch::Receiver<bool>) {
        let cctp_dispatch = self.clone();
        let ntt_dispatch = self.clone();
        let cctp_reconcile = self.clone();
        let ntt_reconcile = self.clone();
        let cctp_dispatch_shutdown = shutdown.clone();
        let ntt_dispatch_shutdown = shutdown.clone();
        let cctp_reconcile_shutdown = shutdown.clone();
        let ntt_reconcile_shutdown = shutdown;

        tokio::join!(
            cctp_dispatch.run_protocol_loop(BridgeProtocol::CircleCctp, cctp_dispatch_shutdown),
            ntt_dispatch.run_protocol_loop(BridgeProtocol::WormholeNtt, ntt_dispatch_shutdown),
            cctp_reconcile
                .run_reconciliation_loop(BridgeProtocol::CircleCctp, cctp_reconcile_shutdown),
            ntt_reconcile
                .run_reconciliation_loop(BridgeProtocol::WormholeNtt, ntt_reconcile_shutdown),
        );
    }
}

pub(super) fn extract_replay_key(job: &OutboxJob) -> Result<String, BridgeRelayerError> {
    let spec: OutboxBridgeSpecPayload = serde_json::from_value(job.payload.clone())
        .map_err(|e| BridgeRelayerError::InvalidConfig(format!("invalid outbox payload: {e}")))?;
    match job.protocol {
        BridgeProtocol::CircleCctp => {
            let message_hash = spec
                .message_hash
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    BridgeRelayerError::InvalidConfig(
                        "circle_cctp outbox payload missing message_hash".into(),
                    )
                })?;
            let cctp_nonce = format!("0x{:064x}", spec.bridge_nonce);
            Ok(deterministic_settlement_nonce(
                spec.source_chain_id,
                spec.destination_chain_id,
                &cctp_nonce,
                message_hash,
            ))
        }
        BridgeProtocol::WormholeNtt => {
            let raw_b64 = spec
                .raw_vaa_base64
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    BridgeRelayerError::InvalidConfig(
                        "wormhole_ntt outbox payload missing raw_vaa_base64".into(),
                    )
                })?;
            let raw_vaa = BASE64_STANDARD.decode(raw_b64).map_err(|e| {
                BridgeRelayerError::InvalidConfig(format!("invalid raw_vaa_base64: {e}"))
            })?;
            if raw_vaa.len() < 6 {
                return Err(BridgeRelayerError::InvalidConfig("VAA too short".into()));
            }
            let sig_count = usize::from(raw_vaa[5]);
            let sigs_end = 6 + sig_count * 66;
            if raw_vaa.len() <= sigs_end {
                return Err(BridgeRelayerError::InvalidConfig("VAA missing body".into()));
            }
            Ok(hex::encode(wormhole_ntt::compute_vaa_digest(
                &raw_vaa[sigs_end..],
            )))
        }
    }
}
