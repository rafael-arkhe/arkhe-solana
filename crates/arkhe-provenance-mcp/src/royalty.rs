use crate::settlement::{
    CrossChainReceipt, NoopSolanaSettlement, OnChainRoyaltyAccount, PgCrossChainReceiptStore,
    RoyaltyReceiptSource, SettlementError, SettlementProtocol, SolanaSettlementPort,
};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Row};
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RoyaltyStatusArgs {
    /// Ignored/validated against the verified gateway assertion; tenant_id is derived exclusively from the gateway header.
    #[serde(default)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored_at_slot: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_signature: Option<String>,
    pub slot: u64,
}

impl From<OnChainRoyaltyAccount> for OnChainSettlementView {
    fn from(value: OnChainRoyaltyAccount) -> Self {
        Self {
            account_address: value.account_address,
            state: value.state,
            currency: value.currency,
            authority: value.authority,
            metadata_uri: value.metadata_uri,
            anchored_at_slot: value.anchored_at_slot,
            tx_signature: value.tx_signature,
            slot: value.slot,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    #[serde(default)]
    pub reconciled_state: Option<String>,
    #[serde(default)]
    pub reconciled_total_minor_units: u64,
    #[serde(default)]
    pub discrepancy_detected: bool,
    #[serde(default)]
    pub solana_receipts: Vec<CrossChainReceipt>,
    #[serde(default)]
    pub bridge_receipts: Vec<CrossChainReceipt>,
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
            db_status.discrepancy_detected = !drift.is_empty();
            db_status.reconciled_state = Some(chain.state.clone());
            db_status.onchain_settlement = Some(chain.into());
            db_status.drift_reasons = drift;
        }
    }

    db_status
}

/// Reconciles PostgreSQL royalty state against Solana-native and cross-chain bridge receipts.
pub fn reconcile_cross_chain_receipts(
    mut status: RoyaltyStatus,
    receipts: Vec<CrossChainReceipt>,
) -> RoyaltyStatus {
    let mut solana_receipts = Vec::new();
    let mut bridge_receipts = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut total_minor_units = 0u64;

    for receipt in receipts {
        if !seen_ids.insert(receipt.receipt_id.clone()) {
            continue;
        }
        if receipt.status == "settled" {
            total_minor_units = total_minor_units.saturating_add(receipt.amount_minor_units);
        }
        match receipt.protocol {
            SettlementProtocol::SolanaNative => solana_receipts.push(receipt),
            SettlementProtocol::CircleCctp | SettlementProtocol::WormholeNtt => {
                bridge_receipts.push(receipt)
            }
        }
    }

    let has_settled_receipt = solana_receipts
        .iter()
        .chain(bridge_receipts.iter())
        .any(|r| r.status == "settled");

    let pg_state = status.state.as_deref();
    let receipt_discrepancy = match (pg_state, has_settled_receipt) {
        (Some("pending" | "unsettled" | "failed"), true) => true,
        (None, true) => true,
        (Some("settled"), false) if !solana_receipts.is_empty() || !bridge_receipts.is_empty() => {
            true
        }
        _ => false,
    };

    let reconciled_state = if has_settled_receipt {
        Some("settled".to_owned())
    } else {
        status.reconciled_state.or_else(|| status.state.clone())
    };

    if has_settled_receipt && !status.found {
        status.found = true;
    }

    if receipt_discrepancy {
        status.discrepancy_detected = true;
        if status.reconciliation == ReconciliationState::Unanchored
            || status.reconciliation == ReconciliationState::NotFound
        {
            status.reconciliation = ReconciliationState::Drifted;
        }
    } else if has_settled_receipt && status.reconciliation == ReconciliationState::Unanchored {
        status.reconciliation = ReconciliationState::Matched;
    }

    status.solana_receipts = solana_receipts;
    status.bridge_receipts = bridge_receipts;
    status.reconciled_state = reconciled_state;
    status.reconciled_total_minor_units = total_minor_units;
    status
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

/// Collects deduplicated candidate work keys (requested `work_id`, canonical `work_uuid`,
/// and `blake3_hash`) preserving insertion order.
pub fn collect_candidate_work_keys(work_id: &str, db_status: &RoyaltyStatus) -> Vec<String> {
    let mut keys = Vec::with_capacity(3);
    if !work_id.is_empty() {
        keys.push(work_id.to_owned());
    }
    if let Some(uuid) = db_status.work_uuid {
        let uuid_str = uuid.to_string();
        if !keys.contains(&uuid_str) {
            keys.push(uuid_str);
        }
    }
    if let Some(hash) = &db_status.blake3_hash {
        if !hash.is_empty() && !keys.contains(hash) {
            keys.push(hash.clone());
        }
    }
    keys
}

/// Reconciles `db_status` against Solana RPC and batched cross-chain receipts concurrently.
pub async fn reconcile_royalty_with_sources(
    db_status: RoyaltyStatus,
    work_keys: &[String],
    settlement: &dyn SolanaSettlementPort,
    receipt_source: Option<&dyn RoyaltyReceiptSource>,
) -> RoyaltyStatus {
    let receipts_fut = async {
        match receipt_source {
            Some(source) if !work_keys.is_empty() => source.receipts_for_work_keys(work_keys).await,
            _ => Vec::new(),
        }
    };

    let (reconciled, receipts) = tokio::join!(
        reconcile_with_settlement_port(db_status, settlement),
        receipts_fut,
    );

    reconcile_cross_chain_receipts(reconciled, receipts)
}

#[derive(Clone)]
pub struct RoyaltyStore {
    pool: PgPool,
    settlement: Arc<dyn SolanaSettlementPort>,
    receipt_source: Option<Arc<dyn RoyaltyReceiptSource>>,
}

impl RoyaltyStore {
    pub fn new(pool: PgPool) -> Self {
        Self::with_settlement(pool, Arc::new(NoopSolanaSettlement))
    }

    pub fn with_settlement(pool: PgPool, settlement: Arc<dyn SolanaSettlementPort>) -> Self {
        let receipt_source = Arc::new(PgCrossChainReceiptStore::new(pool.clone()));
        Self {
            pool,
            settlement,
            receipt_source: Some(receipt_source),
        }
    }

    pub fn with_receipt_source(
        pool: PgPool,
        receipt_source: Arc<dyn RoyaltyReceiptSource>,
    ) -> Self {
        Self {
            pool,
            settlement: Arc::new(NoopSolanaSettlement),
            receipt_source: Some(receipt_source),
        }
    }

    pub fn with_settlement_and_receipts(
        pool: PgPool,
        settlement: Arc<dyn SolanaSettlementPort>,
        receipt_source: Arc<dyn RoyaltyReceiptSource>,
    ) -> Self {
        Self {
            pool,
            settlement,
            receipt_source: Some(receipt_source),
        }
    }

    pub async fn get(&self, work_id: &str, tenant_id: &str) -> Result<RoyaltyStatus, sqlx::Error> {
        let tenant_id = tenant_id.trim();
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT set_config('app.current_tenant_id', $1, true)")
            .bind(tenant_id)
            .execute(&mut *tx)
            .await?;

        let row = if let Ok(id) = Uuid::parse_str(work_id) {
            sqlx::query(
                r#"
                SELECT w.uuid, w.blake3_hash, r.state, r.split, r.currency, r.source,
                       r.updated_at::text AS updated_at
                FROM works w
                LEFT JOIN royalty_status r ON r.work_uuid = w.uuid
                WHERE w.uuid = $1 AND w.tenant_id = $2
                LIMIT 1
                "#,
            )
            .bind(id)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT w.uuid, w.blake3_hash, r.state, r.split, r.currency, r.source,
                       r.updated_at::text AS updated_at
                FROM works w
                LEFT JOIN royalty_status r ON r.work_uuid = w.uuid
                WHERE w.blake3_hash = $1 AND w.tenant_id = $2
                LIMIT 1
                "#,
            )
            .bind(work_id)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?
        };
        tx.commit().await?;

        let db_status = if let Some(row) = row {
            RoyaltyStatus {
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
                reconciled_state: None,
                reconciled_total_minor_units: 0,
                discrepancy_detected: false,
                solana_receipts: Vec::new(),
                bridge_receipts: Vec::new(),
            }
        } else {
            // Fail closed: do not reconcile on-chain or cross-chain receipts for works
            // that do not exist or do not belong to the authenticated tenant.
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
                reconciled_state: None,
                reconciled_total_minor_units: 0,
                discrepancy_detected: false,
                solana_receipts: Vec::new(),
                bridge_receipts: Vec::new(),
            });
        };

        let work_keys = collect_candidate_work_keys(work_id, &db_status);
        Ok(reconcile_royalty_with_sources(
            db_status,
            &work_keys,
            self.settlement.as_ref(),
            self.receipt_source.as_deref(),
        )
        .await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn pg_pending_status() -> RoyaltyStatus {
        RoyaltyStatus {
            found: true,
            work_uuid: Some(Uuid::new_v4()),
            blake3_hash: Some("a".repeat(64)),
            state: Some("pending".into()),
            split: None,
            currency: Some("USDC".into()),
            source: Some("postgres".into()),
            updated_at: Some("2026-12-12T00:00:00Z".into()),
            reconciliation: ReconciliationState::Unanchored,
            onchain_settlement: None,
            drift_reasons: Vec::new(),
            reconciled_state: None,
            reconciled_total_minor_units: 0,
            discrepancy_detected: false,
            solana_receipts: Vec::new(),
            bridge_receipts: Vec::new(),
        }
    }

    #[test]
    fn reconciles_postgres_pending_with_cctp_and_wormhole_receipts() {
        let receipts = vec![
            CrossChainReceipt {
                receipt_id: "cctp-1".into(),
                work_id: "work-1".into(),
                protocol: SettlementProtocol::CircleCctp,
                status: "settled".into(),
                amount_minor_units: 1_500_000,
                currency: "USDC".into(),
                solana_tx_signature: "sol_cctp_1".into(),
                source_tx_hash: Some("0xabc".into()),
                recorded_at: Utc::now(),
            },
            CrossChainReceipt {
                receipt_id: "ntt-1".into(),
                work_id: "work-1".into(),
                protocol: SettlementProtocol::WormholeNtt,
                status: "settled".into(),
                amount_minor_units: 500_000,
                currency: "ARKHE".into(),
                solana_tx_signature: "sol_ntt_1".into(),
                source_tx_hash: Some("0xdef".into()),
                recorded_at: Utc::now(),
            },
            CrossChainReceipt {
                receipt_id: "sol-1".into(),
                work_id: "work-1".into(),
                protocol: SettlementProtocol::SolanaNative,
                status: "settled".into(),
                amount_minor_units: 250_000,
                currency: "USDC".into(),
                solana_tx_signature: "sol_native_1".into(),
                source_tx_hash: None,
                recorded_at: Utc::now(),
            },
        ];

        let reconciled = reconcile_cross_chain_receipts(pg_pending_status(), receipts);
        assert_eq!(reconciled.reconciled_state.as_deref(), Some("settled"));
        assert_eq!(reconciled.reconciled_total_minor_units, 2_250_000);
        assert!(reconciled.discrepancy_detected);
        assert_eq!(reconciled.reconciliation, ReconciliationState::Drifted);
        assert_eq!(reconciled.solana_receipts.len(), 1);
        assert_eq!(reconciled.bridge_receipts.len(), 2);
    }

    #[test]
    fn collect_candidate_work_keys_deduplicates_aliases_in_order() {
        let status = pg_pending_status();
        let uuid_str = status.work_uuid.unwrap().to_string();
        let hash = status.blake3_hash.clone().unwrap();

        assert_eq!(
            collect_candidate_work_keys(&uuid_str, &status),
            vec![uuid_str.clone(), hash.clone()]
        );
        assert_eq!(
            collect_candidate_work_keys(&hash, &status),
            vec![hash.clone(), uuid_str.clone()]
        );
        assert_eq!(
            collect_candidate_work_keys("custom-alias", &status),
            vec!["custom-alias".to_owned(), uuid_str, hash]
        );
    }
}
