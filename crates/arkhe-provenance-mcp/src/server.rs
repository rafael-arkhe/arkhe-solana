use crate::{
    auth::{extract_authenticated_tenant, resolve_verified_tenant_id},
    metering::{UsageEvent, UsageLedger, UsageLedgerPort},
    preflight::HttpPreflightClient,
    royalty::{RoyaltyStatusArgs, RoyaltyStore},
    runtime_client::{
        HttpRuntimeEvidenceClient, NoopRuntimeEvidenceClient, RuntimeCredentialProvider,
        RuntimeEvidencePort,
    },
    settlement::{
        BridgeSettlementDispatcher, NoopSolanaSettlement, RpcSolanaSettlement, SolanaSettlementPort,
    },
    tools::provenance::{ProvenanceService, VerifyProvenanceRequest},
};
use chrono::Utc;
use http::request::Parts;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    tool, tool_router,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

const DEFAULT_SOLANA_PROGRAM_ID: &str = "ArkheVerify11111111111111111111111111111111";

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RuntimeEvidenceLookupArgs {
    /// 64-character hexadecimal BLAKE3 digest stored in `arkhe-runtime` (`PgWormGraph`).
    pub digest: String,
    /// Optional object kind to also fetch via `GET /v1/objects/{kind}/{digest}`.
    #[serde(default)]
    pub object_kind: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ArkheMcpConfig {
    pub sol_price_usd: Option<String>,
    pub verify_cost_usd: Option<String>,
    pub royalty_lookup_cost_usd: Option<String>,
    pub price_book_version: String,
    pub solana_rpc_url: Option<String>,
    pub solana_program_id: Option<String>,
    pub runtime_url: Option<String>,
    pub runtime_delegation_key: Option<String>,
    pub runtime_token_exchange_url: Option<String>,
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
            runtime_url: std::env::var("ARKHE_RUNTIME_URL").ok(),
            runtime_delegation_key: std::env::var("ARKHE_RUNTIME_DELEGATION_KEY").ok(),
            runtime_token_exchange_url: std::env::var("ARKHE_RUNTIME_TOKEN_EXCHANGE_URL").ok(),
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
    pub(crate) runtime_evidence: Arc<dyn RuntimeEvidencePort>,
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

        let runtime_evidence: Arc<dyn RuntimeEvidencePort> = match config.runtime_url.as_deref() {
            Some(runtime_url) if !runtime_url.trim().is_empty() => {
                let credentials = if let Some(exchange_url) = config
                    .runtime_token_exchange_url
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    RuntimeCredentialProvider::token_exchange(exchange_url)?
                } else if let Some(delegation_key) = config
                    .runtime_delegation_key
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    RuntimeCredentialProvider::signed_delegation(delegation_key.as_bytes())?
                } else {
                    anyhow::bail!(
                        "ARKHE_RUNTIME_URL requires ARKHE_RUNTIME_TOKEN_EXCHANGE_URL or ARKHE_RUNTIME_DELEGATION_KEY; static ARKHE_RUNTIME_TOKEN is disallowed"
                    );
                };
                Arc::new(HttpRuntimeEvidenceClient::new(runtime_url, credentials)?)
            }
            _ => Arc::new(NoopRuntimeEvidenceClient),
        };

        let provenance_service = ProvenanceService::with_full_settlement_and_runtime(
            Arc::new(usage.clone()),
            Arc::new(preflight),
            Arc::clone(&solana_settlement),
            bridge_dispatcher.clone(),
            Arc::clone(&runtime_evidence),
            config.price_book_version.clone(),
            config.verify_estimated_cost(),
        );

        let royalties =
            RoyaltyStore::with_settlement_and_receipts(pool, solana_settlement, bridge_dispatcher);

        Ok(Self {
            royalties,
            usage,
            config,
            runtime_evidence,
            provenance_service,
        })
    }

    pub fn usage_ledger(&self) -> &UsageLedger {
        &self.usage
    }

    pub fn config(&self) -> &ArkheMcpConfig {
        &self.config
    }

    /// Indica se o cliente HTTP de evidências do `arkhe-runtime` está configurado.
    pub fn runtime_evidence_configured(&self) -> bool {
        self.runtime_evidence.is_enabled()
    }
}

#[tool_router(server_handler)]
impl ArkheMcp {
    #[tool(
        description = "Verify an Arkhe provenance report using the hardened internal preflight verifier, verify linked PgWormGraph evidence via arkhe-runtime when configured, anchor verified evidence on Solana when settlement RPC is configured, and commit a metered UsageEvent."
    )]
    async fn verify_provenance(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(mut req): Parameters<VerifyProvenanceRequest>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let auth = extract_authenticated_tenant(&parts).map_err(|e| {
            rmcp::ErrorData::new(rmcp::model::ErrorCode(-32001), e.to_string(), None)
        })?;
        let verified_tenant =
            resolve_verified_tenant_id(auth, Some(&req.tenant_id)).map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(-32001), e.to_string(), None)
            })?;
        req.tenant_id = verified_tenant;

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
        Extension(parts): Extension<Parts>,
        Parameters(mut req): Parameters<RoyaltyStatusArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let auth = extract_authenticated_tenant(&parts).map_err(|e| {
            rmcp::ErrorData::new(rmcp::model::ErrorCode(-32001), e.to_string(), None)
        })?;
        let verified_tenant =
            resolve_verified_tenant_id(auth, Some(&req.tenant_id)).map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(-32001), e.to_string(), None)
            })?;
        req.tenant_id = verified_tenant.clone();

        if req.idempotency_key.trim().is_empty() {
            return Err(rmcp::ErrorData::new(
                rmcp::model::ErrorCode(0),
                "idempotency_key is required".to_owned(),
                None,
            ));
        }

        if self
            .usage
            .find_idempotency(&verified_tenant, &req.idempotency_key)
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

        let response = self
            .royalties
            .get(&req.work_id, &verified_tenant)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;

        let payload = serde_json::to_string(&response)
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;

        let event = UsageEvent {
            request_id: Uuid::new_v4(),
            idempotency_key: req.idempotency_key,
            request_digest,
            tenant_id: verified_tenant,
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

    #[tool(
        description = "Query verifiable PgWormGraph evidence envelopes and objects from arkhe-runtime via delegated per-tenant authenticated HTTP (GET /v1/evidence/{digest} and GET /v1/objects/{kind}/{digest})."
    )]
    async fn get_runtime_evidence(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(req): Parameters<RuntimeEvidenceLookupArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let auth = extract_authenticated_tenant(&parts).map_err(|e| {
            rmcp::ErrorData::new(rmcp::model::ErrorCode(-32001), e.to_string(), None)
        })?;
        let verified_tenant = &auth.tenant_id;

        let envelope = self
            .runtime_evidence
            .get_evidence(verified_tenant, &req.digest)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        let object = if let Some(kind) = req.object_kind.as_deref() {
            Some(
                self.runtime_evidence
                    .get_object(verified_tenant, kind, &req.digest)
                    .await
                    .map_err(|e| {
                        rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
                    })?,
            )
        } else {
            None
        };
        let payload = serde_json::json!({
            "tenant_id": verified_tenant,
            "envelope": envelope,
            "object": object,
        });
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload.to_string()),
        ]))
    }
}
