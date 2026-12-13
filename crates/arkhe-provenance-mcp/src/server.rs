use crate::{
    metering::{UsageEvent, UsageLedger, UsageLedgerPort},
    preflight::HttpPreflightClient,
    royalty::{RoyaltyStatusArgs, RoyaltyStore},
    settlement::{
        BridgeSettlementDispatcher, NoopSolanaSettlement, RpcSolanaSettlement, SolanaSettlementPort,
    },
    tools::provenance::{ProvenanceService, VerifyProvenanceRequest},
};
use chrono::Utc;
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

const DEFAULT_SOLANA_PROGRAM_ID: &str = "ArkheVerify11111111111111111111111111111111";

#[derive(Debug, Clone)]
pub struct ArkheMcpConfig {
    pub sol_price_usd: Option<String>,
    pub verify_cost_usd: Option<String>,
    pub royalty_lookup_cost_usd: Option<String>,
    pub price_book_version: String,
    pub solana_rpc_url: Option<String>,
    pub solana_program_id: Option<String>,
    pub cctp_gateway_address: Option<String>,
    pub wormhole_ntt_gateway_address: Option<String>,
}

impl ArkheMcpConfig {
    pub fn from_env() -> Self {
        Self {
            sol_price_usd: std::env::var("ARKHE_SOL_PRICE_USD").ok(),
            verify_cost_usd: std::env::var("ARKHE_VERIFY_ESTIMATED_COST_USD").ok(),
            royalty_lookup_cost_usd: std::env::var("ARKHE_ROYALTY_LOOKUP_ESTIMATED_COST_USD").ok(),
            price_book_version: std::env::var("ARKHE_PRICE_BOOK_VERSION")
                .unwrap_or_else(|_| "phase-b-settlement-v1".into()),
            solana_rpc_url: std::env::var("ARKHE_SOLANA_RPC_URL").ok(),
            solana_program_id: std::env::var("ARKHE_SOLANA_PROGRAM_ID").ok(),
            cctp_gateway_address: std::env::var("ARKHE_CCTP_GATEWAY_ADDRESS").ok(),
            wormhole_ntt_gateway_address: std::env::var("ARKHE_WORMHOLE_NTT_GATEWAY_ADDRESS").ok(),
        }
    }

    pub fn verify_estimated_cost(&self) -> Option<Decimal> {
        self.verify_cost_usd
            .as_deref()
            .and_then(|s| Decimal::from_str(s).ok())
    }

    pub fn royalty_lookup_estimated_cost(&self) -> Option<Decimal> {
        self.royalty_lookup_cost_usd
            .as_deref()
            .and_then(|s| Decimal::from_str(s).ok())
    }
}

#[derive(Clone)]
pub struct ArkheMcp {
    pub(crate) royalties: RoyaltyStore,
    pub(crate) usage: UsageLedger,
    pub(crate) config: ArkheMcpConfig,
    pub(crate) provenance_service: ProvenanceService,
}

impl ArkheMcp {
    pub fn new(
        pool: PgPool,
        preflight_base_url: impl Into<String>,
        price_book_version: impl Into<String>,
        mut config: ArkheMcpConfig,
    ) -> anyhow::Result<Self> {
        let price_book_version = price_book_version.into();
        if !price_book_version.trim().is_empty() {
            config.price_book_version = price_book_version;
        }

        let usage = UsageLedger::new(pool.clone());
        let preflight = HttpPreflightClient::new(preflight_base_url)?;
        let bridge_dispatcher = Arc::new(BridgeSettlementDispatcher::new());

        let solana_settlement: Arc<dyn SolanaSettlementPort> =
            match config.solana_rpc_url.as_deref() {
                Some(rpc_url) if !rpc_url.trim().is_empty() => {
                    let program_id = config
                        .solana_program_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(DEFAULT_SOLANA_PROGRAM_ID);
                    Arc::new(RpcSolanaSettlement::new(rpc_url, program_id)?)
                }
                _ => Arc::new(NoopSolanaSettlement),
            };

        let provenance_service = ProvenanceService::with_full_settlement(
            Arc::new(usage.clone()),
            Arc::new(preflight),
            Arc::clone(&solana_settlement),
            bridge_dispatcher.clone(),
            config.price_book_version.clone(),
            config.verify_estimated_cost(),
        );

        let royalties =
            RoyaltyStore::with_settlement_and_receipts(pool, solana_settlement, bridge_dispatcher);

        Ok(Self {
            royalties,
            usage,
            config,
            provenance_service,
        })
    }

    pub fn usage_ledger(&self) -> &UsageLedger {
        &self.usage
    }

    pub fn config(&self) -> &ArkheMcpConfig {
        &self.config
    }
}

#[tool_router(server_handler)]
impl ArkheMcp {
    #[tool(
        description = "Verify an Arkhe provenance report using the hardened internal preflight verifier, optionally anchor on Solana and dispatch cross-chain royalty settlement via Circle CCTP or Wormhole NTT, and commit a metered UsageEvent."
    )]
    async fn verify_provenance(
        &self,
        Parameters(req): Parameters<VerifyProvenanceRequest>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let response =
            self.provenance_service.verify(req).await.map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
            })?;
        let payload = serde_json::to_string(&response)
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload),
        ]))
    }

    #[tool(
        description = "Read and reconcile the current royalty status for an Arkhe work by UUID or BLAKE3 hash across PostgreSQL, Solana on-chain settlement accounts, and Circle CCTP / Wormhole NTT cross-chain receipts."
    )]
    async fn get_royalty_status(
        &self,
        Parameters(req): Parameters<RoyaltyStatusArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        if req.tenant_id.trim().is_empty() || req.idempotency_key.trim().is_empty() {
            return Err(rmcp::ErrorData::new(
                rmcp::model::ErrorCode(0),
                "tenant_id and idempotency_key are required".to_owned(),
                None,
            ));
        }

        if self
            .usage
            .find_idempotency(&req.tenant_id, &req.idempotency_key)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?
            .is_some()
        {
            return Err(rmcp::ErrorData::new(
                rmcp::model::ErrorCode(0),
                "duplicate idempotency key".to_owned(),
                None,
            ));
        }

        let started_at = Utc::now();
        let started = Instant::now();
        let req_bytes = serde_json::to_vec(&req)
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        let request_digest = format!("{:x}", Sha256::digest(&req_bytes));

        let response =
            self.royalties.get(&req.work_id).await.map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
            })?;

        let payload = serde_json::to_string(&response)
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;

        let event = UsageEvent {
            request_id: Uuid::new_v4(),
            idempotency_key: req.idempotency_key,
            request_digest,
            tenant_id: req.tenant_id,
            tool: "get_royalty_status".to_owned(),
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
            price_book_version: self.config.price_book_version.clone(),
            pricing_rule_id: "royalty-status-reconciled".to_owned(),
            started_at,
            duration_ms: started.elapsed().as_millis().try_into().unwrap_or(i64::MAX),
            bytes_in: req_bytes.len() as i64,
            bytes_out: payload.len() as i64,
            execution_status: "completed".to_owned(),
            domain_outcome: if response.found {
                "FOUND".to_owned()
            } else {
                "NOT_FOUND".to_owned()
            },
            verification_level: None,
            estimated_cost_usd: self.config.royalty_lookup_estimated_cost(),
            billable_units: 1,
            billable_amount_usd: Decimal::ZERO,
            evidence_hash: None,
            metadata: serde_json::json!({
                "work_id": req.work_id,
                "reconciliation": response.reconciliation,
                "solana_receipt_count": response.solana_receipts.len(),
                "bridge_receipt_count": response.bridge_receipts.len(),
                "discrepancy_detected": response.discrepancy_detected,
                "sol_price_usd": self.config.sol_price_usd,
            }),
        };

        // Fail-closed metering before returning reconciled royalty status.
        self.usage
            .append(event)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;

        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload),
        ]))
    }
}
