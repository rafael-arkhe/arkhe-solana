use crate::settlement::{
    NoopSolanaSettlement, OnChainRoyaltyAccount, SettlementError, SolanaSettlementPort,
};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Row};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RoyaltyStatusArgs {
    /// Metering identity. Phase A accepts a caller-supplied tenant; OAuth replaces this later.
    pub tenant_id: String,
    /// Caller-generated idempotency key. Reuse is rejected.
    pub idempotency_key: String,
    /// Work UUID or 64-hex BLAKE3 hash.
    pub work_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationState {
    Matched,
    Drifted,
    Unanchored,
    NotFound,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnChainSettlementView {
    pub account_address: String,
    pub state: String,
    pub currency: Option<String>,
    pub tx_signature: String,
    pub slot: u64,
}

impl From<OnChainRoyaltyAccount> for OnChainSettlementView {
    fn from(value: OnChainRoyaltyAccount) -> Self {
        Self {
            account_address: value.account_address,
            state: value.state,
            currency: value.currency,
            tx_signature: value.tx_signature,
            slot: value.slot,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoyaltyStatus {
    pub found: bool,
    pub work_uuid: Option<Uuid>,
    pub blake3_hash: Option<String>,
    pub state: Option<String>,
    pub split: Option<Value>,
    pub currency: Option<String>,
    pub source: Option<String>,
    pub updated_at: Option<String>,
    pub reconciliation: ReconciliationState,
    pub onchain_settlement: Option<OnChainSettlementView>,
    pub drift_reasons: Vec<String>,
}

/// Reconciles a PostgreSQL `royalty_status` row against an on-chain Solana settlement account.
pub fn reconcile_royalty_status(
    mut db_status: RoyaltyStatus,
    onchain_result: Result<Option<OnChainRoyaltyAccount>, SettlementError>,
) -> RoyaltyStatus {
    if !db_status.found {
        db_status.reconciliation = ReconciliationState::NotFound;
        db_status.onchain_settlement = None;
        db_status.drift_reasons.clear();
        return db_status;
    }

    match onchain_result {
        Err(err) => {
            db_status.reconciliation = ReconciliationState::Unavailable;
            db_status.onchain_settlement = None;
            db_status.drift_reasons = vec![err.to_string()];
        }
        Ok(None) => {
            db_status.reconciliation = ReconciliationState::Unanchored;
            db_status.onchain_settlement = None;
            db_status.drift_reasons.clear();
        }
        Ok(Some(chain)) => {
            let mut drift = Vec::new();
            match db_status.state.as_deref() {
                Some(db_state) if db_state.eq_ignore_ascii_case(&chain.state) => {}
                Some(db_state) => drift.push(format!(
                    "state mismatch: db={db_state}, solana={}",
                    chain.state
                )),
                None => drift.push(format!("state missing in db, solana={}", chain.state)),
            }

            if let (Some(db_currency), Some(chain_currency)) =
                (db_status.currency.as_deref(), chain.currency.as_deref())
            {
                if !db_currency.eq_ignore_ascii_case(chain_currency) {
                    drift.push(format!(
                        "currency mismatch: db={db_currency}, solana={chain_currency}"
                    ));
                }
            }

            db_status.reconciliation = if drift.is_empty() {
                ReconciliationState::Matched
            } else {
                ReconciliationState::Drifted
            };
            db_status.onchain_settlement = Some(chain.into());
            db_status.drift_reasons = drift;
        }
    }

    db_status
}

/// Reconciles an existing `RoyaltyStatus` against a `SolanaSettlementPort`.
pub async fn reconcile_with_settlement_port(
    db_status: RoyaltyStatus,
    settlement: &dyn SolanaSettlementPort,
) -> RoyaltyStatus {
    if !db_status.found {
        return reconcile_royalty_status(db_status, Ok(None));
    }

    if !settlement.is_enabled() {
        return reconcile_royalty_status(db_status, Ok(None));
    }

    let lookup_key = db_status
        .blake3_hash
        .clone()
        .or_else(|| db_status.work_uuid.map(|u| u.to_string()))
        .unwrap_or_default();

    let onchain = settlement.get_royalty_settlement(&lookup_key).await;
    reconcile_royalty_status(db_status, onchain)
}

#[derive(Clone)]
pub struct RoyaltyStore {
    pool: PgPool,
    settlement: Arc<dyn SolanaSettlementPort>,
}

impl RoyaltyStore {
    pub fn new(pool: PgPool) -> Self {
        Self::with_settlement(pool, Arc::new(NoopSolanaSettlement))
    }

    pub fn with_settlement(pool: PgPool, settlement: Arc<dyn SolanaSettlementPort>) -> Self {
        Self { pool, settlement }
    }

    pub async fn get(&self, work_id: &str) -> Result<RoyaltyStatus, sqlx::Error> {
        let row = if let Ok(id) = Uuid::parse_str(work_id) {
            sqlx::query(
                r#"
                SELECT w.uuid, w.blake3_hash, r.state, r.split, r.currency, r.source,
                       r.updated_at::text AS updated_at
                FROM works w
                LEFT JOIN royalty_status r ON r.work_uuid = w.uuid
                WHERE w.uuid = $1
                LIMIT 1
                "#,
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT w.uuid, w.blake3_hash, r.state, r.split, r.currency, r.source,
                       r.updated_at::text AS updated_at
                FROM works w
                LEFT JOIN royalty_status r ON r.work_uuid = w.uuid
                WHERE w.blake3_hash = $1
                LIMIT 1
                "#,
            )
            .bind(work_id)
            .fetch_optional(&self.pool)
            .await?
        };

        let Some(row) = row else {
            return Ok(RoyaltyStatus {
                found: false,
                work_uuid: None,
                blake3_hash: None,
                state: None,
                split: None,
                currency: None,
                source: None,
                updated_at: None,
                reconciliation: ReconciliationState::NotFound,
                onchain_settlement: None,
                drift_reasons: Vec::new(),
            });
        };

        let db_status = RoyaltyStatus {
            found: true,
            work_uuid: Some(row.get("uuid")),
            blake3_hash: row.try_get::<String, _>("blake3_hash").ok(),
            state: row.try_get::<Option<String>, _>("state").unwrap_or(None),
            split: row.try_get::<Option<Value>, _>("split").unwrap_or(None),
            currency: row.try_get::<Option<String>, _>("currency").unwrap_or(None),
            source: row.try_get::<Option<String>, _>("source").unwrap_or(None),
            updated_at: row
                .try_get::<Option<String>, _>("updated_at")
                .unwrap_or(None),
            reconciliation: ReconciliationState::Unanchored,
            onchain_settlement: None,
            drift_reasons: Vec::new(),
        };

        Ok(reconcile_with_settlement_port(db_status, self.settlement.as_ref()).await)
    }
}
