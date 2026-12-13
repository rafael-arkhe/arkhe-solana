use crate::settlement::{CrossChainReceipt, RoyaltyReceiptSource, SettlementProtocol};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Row};
use std::collections::HashSet;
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
pub struct RoyaltyStatus {
    pub found: bool,
    pub work_uuid: Option<Uuid>,
    pub blake3_hash: Option<String>,
    pub state: Option<String>,
    pub split: Option<Value>,
    pub currency: Option<String>,
    pub source: Option<String>,
    pub updated_at: Option<String>,
    pub reconciled_state: Option<String>,
    pub reconciled_total_minor_units: u64,
    pub discrepancy_detected: bool,
    #[serde(default)]
    pub solana_receipts: Vec<CrossChainReceipt>,
    #[serde(default)]
    pub bridge_receipts: Vec<CrossChainReceipt>,
}

/// Reconciles PostgreSQL royalty state against Solana-native and cross-chain bridge receipts.
pub fn reconcile_royalty_status(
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
    let discrepancy_detected = match (pg_state, has_settled_receipt) {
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
        status.state.clone()
    };

    if has_settled_receipt && !status.found {
        status.found = true;
    }

    status.solana_receipts = solana_receipts;
    status.bridge_receipts = bridge_receipts;
    status.reconciled_state = reconciled_state;
    status.reconciled_total_minor_units = total_minor_units;
    status.discrepancy_detected = discrepancy_detected;
    status
}

#[derive(Clone)]
pub struct RoyaltyStore {
    pool: PgPool,
    receipt_source: Option<Arc<dyn RoyaltyReceiptSource>>,
}

impl RoyaltyStore {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            receipt_source: None,
        }
    }

    pub fn with_receipt_source(
        pool: PgPool,
        receipt_source: Arc<dyn RoyaltyReceiptSource>,
    ) -> Self {
        Self {
            pool,
            receipt_source: Some(receipt_source),
        }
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

        let base = if let Some(row) = row {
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
                reconciled_state: None,
                reconciled_total_minor_units: 0,
                discrepancy_detected: false,
                solana_receipts: Vec::new(),
                bridge_receipts: Vec::new(),
            }
        } else {
            RoyaltyStatus {
                found: false,
                work_uuid: None,
                blake3_hash: None,
                state: None,
                split: None,
                currency: None,
                source: None,
                updated_at: None,
                reconciled_state: None,
                reconciled_total_minor_units: 0,
                discrepancy_detected: false,
                solana_receipts: Vec::new(),
                bridge_receipts: Vec::new(),
            }
        };

        let mut receipts = Vec::new();
        if let Some(source) = &self.receipt_source {
            receipts.extend(source.receipts_for_work(work_id).await);
            if let Some(uuid) = base.work_uuid {
                let uuid_str = uuid.to_string();
                if uuid_str != work_id {
                    receipts.extend(source.receipts_for_work(&uuid_str).await);
                }
            }
            if let Some(hash) = &base.blake3_hash {
                if hash != work_id {
                    receipts.extend(source.receipts_for_work(hash).await);
                }
            }
        }

        Ok(reconcile_royalty_status(base, receipts))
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

        let reconciled = reconcile_royalty_status(pg_pending_status(), receipts);
        assert_eq!(reconciled.reconciled_state.as_deref(), Some("settled"));
        assert_eq!(reconciled.reconciled_total_minor_units, 2_250_000);
        assert!(reconciled.discrepancy_detected);
        assert_eq!(reconciled.solana_receipts.len(), 1);
        assert_eq!(reconciled.bridge_receipts.len(), 2);
    }
}
