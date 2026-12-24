//! Fail-closed stale `in_flight` recovery and on-chain signature reconciliation
//! for [`crate::outbox::PgBridgeOutboxWorker`].

use crate::error::BridgeRelayerError;
use crate::outbox::{
    extract_replay_key, OutboxBridgeSpecPayload, OutboxJob, OutboxStepOutcome, PgBridgeOutboxWorker,
};
use crate::solana::SignatureReconciliationStatus;
use crate::store::{BridgeProtocol, ReplayRowState};
use sqlx::Row;
use tracing::warn;

impl PgBridgeOutboxWorker {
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
}
