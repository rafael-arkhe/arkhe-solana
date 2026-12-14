use crate::{
    metering::UsageLedger,
    preflight::HttpPreflightClient,
    royalty::{RoyaltyStatusArgs, RoyaltyStore},
    runtime_client::{HttpRuntimeEvidenceClient, NoopRuntimeEvidenceClient, RuntimeEvidencePort},
    settlement::{NoopSolanaSettlement, RpcSolanaSettlement, SolanaSettlementPort},
    tools::provenance::{ProvenanceService, VerifyProvenanceRequest},
};
use arkhe_runtime_client::{ArkheRuntimeClient, ProposedWork};
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_SOLANA_PROGRAM_ID: &str = "ArkheVerify11111111111111111111111111111111";

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RuntimeEvidenceLookupArgs {
    /// 64-character hexadecimal BLAKE3 digest stored in `arkhe-runtime` (`PgWormGraph`).
    pub digest: String,
    /// Optional object kind to also fetch via `GET /v1/objects/{kind}/{digest}`.
    #[serde(default)]
    pub object_kind: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArkheMcpConfig {
    pub sol_price_usd: Option<String>,
    pub verify_cost_usd: Option<String>,
    pub royalty_lookup_cost_usd: Option<String>,
    pub solana_rpc_url: Option<String>,
    pub solana_program_id: Option<String>,
    pub runtime_url: Option<String>,
    pub runtime_token: Option<String>,
}

impl ArkheMcpConfig {
    pub fn from_env() -> Self {
        Self {
            sol_price_usd: std::env::var("ARKHE_SOL_PRICE_USD").ok(),
            verify_cost_usd: std::env::var("ARKHE_VERIFY_ESTIMATED_COST_USD").ok(),
            royalty_lookup_cost_usd: std::env::var("ARKHE_ROYALTY_LOOKUP_ESTIMATED_COST_USD").ok(),
            solana_rpc_url: std::env::var("ARKHE_SOLANA_RPC_URL").ok(),
            solana_program_id: std::env::var("ARKHE_SOLANA_PROGRAM_ID").ok(),
            runtime_url: std::env::var("ARKHE_RUNTIME_URL").ok(),
            runtime_token: std::env::var("ARKHE_RUNTIME_TOKEN").ok(),
        }
    }
}

#[derive(Clone)]
pub struct ArkheMcp {
    pub(crate) royalties: RoyaltyStore,
    pub(crate) usage: UsageLedger,
    pub(crate) config: ArkheMcpConfig,
    pub(crate) runtime_evidence: Arc<dyn RuntimeEvidencePort>,
    pub(crate) provenance_service: ProvenanceService,
    pub(crate) runtime_evidence: Arc<dyn RuntimeEvidencePort>,
}

impl ArkheMcp {
    pub fn new(
        pool: PgPool,
        preflight_base_url: impl Into<String>,
        _price_book_version: impl Into<String>,
        config: ArkheMcpConfig,
    ) -> anyhow::Result<Self> {
        let usage = UsageLedger::new(pool.clone());
        let preflight = HttpPreflightClient::new(preflight_base_url)?;

        let settlement: Arc<dyn SolanaSettlementPort> = match config.solana_rpc_url.as_deref() {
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
            Some(runtime_url) if !runtime_url.trim().is_empty() => Arc::new(
                HttpRuntimeEvidenceClient::new(runtime_url, config.runtime_token.clone())?,
            ),
            _ => Arc::new(NoopRuntimeEvidenceClient),
        };

        let provenance_service = ProvenanceService::with_settlement_and_runtime(
            Arc::new(usage.clone()),
            Arc::new(preflight),
            Arc::clone(&settlement),
            Arc::clone(&runtime_evidence),
        );

        Ok(Self {
            royalties: RoyaltyStore::with_settlement(pool, settlement),
            usage,
            config,
            runtime_evidence,
            provenance_service,
            runtime_evidence,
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
        self.runtime_evidence.is_configured()
    }
}

#[tool_router(server_handler)]
impl ArkheMcp {
    #[tool(
        description = "Verify an Arkhe provenance report using the hardened internal preflight verifier, verify linked PgWormGraph evidence via arkhe-runtime when configured, anchor verified evidence on Solana when settlement RPC is configured, and commit a metered UsageEvent."
    )]
    async fn verify_provenance(
        &self,
        Parameters(req): Parameters<VerifyProvenanceRequest>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let response =
            self.provenance_service.verify(req).await.map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
            })?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(serde_json::to_string(&response).unwrap()),
        ]))
    }

    #[tool(
        description = "Read the current royalty status for an Arkhe work by UUID or BLAKE3 hash and reconcile PostgreSQL state against on-chain Solana settlement accounts."
    )]
    async fn get_royalty_status(
        &self,
        Parameters(req): Parameters<RoyaltyStatusArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let response =
            self.royalties.get(&req.work_id).await.map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
            })?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(serde_json::to_string(&response).unwrap()),
        ]))
    }

    #[tool(
        description = "Query verifiable PgWormGraph evidence envelopes and objects from arkhe-runtime via authenticated HTTP (GET /v1/evidence/{digest} and GET /v1/objects/{kind}/{digest})."
    )]
    async fn get_runtime_evidence(
        &self,
        Parameters(req): Parameters<RuntimeEvidenceLookupArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let envelope = self
            .runtime_evidence
            .get_evidence(&req.digest)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        let object = if let Some(kind) = req.object_kind.as_deref() {
            Some(
                self.runtime_evidence
                    .get_object(kind, &req.digest)
                    .await
                    .map_err(|e| {
                        rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
                    })?,
            )
        } else {
            None
        };
        let payload = serde_json::json!({
            "envelope": envelope,
            "object": object,
        });
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload.to_string()),
        ]))
    }
}
