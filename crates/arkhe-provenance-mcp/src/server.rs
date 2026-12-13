use crate::{
    metering::UsageLedger,
    preflight::HttpPreflightClient,
    royalty::{RoyaltyStatusArgs, RoyaltyStore},
    settlement::{NoopSolanaSettlement, RpcSolanaSettlement, SolanaSettlementPort},
    tools::provenance::{ProvenanceService, VerifyProvenanceRequest},
};
use arkhe_runtime_client::{ArkheRuntimeClient, ProposedWork};
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_SOLANA_PROGRAM_ID: &str = "ArkheVerify11111111111111111111111111111111";

/// Argumentos para submeter trabalho governado ao `arkhe-runtime` via `arkhe-runtime-client`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SubmitGovernedWorkArgs {
    /// Descrição ou ação da intenção de trabalho.
    pub prompt: String,
    /// Capacidade solicitada (padrão: `solana-settlement`).
    pub capability: Option<String>,
    /// Identificador do ator (padrão: `arkhe-provenance-mcp`).
    pub actor: Option<String>,
    /// Âncora de confiança opcional (ex.: digest do relatório de proveniência).
    pub trust_anchor: Option<String>,
}

/// Argumentos para consultar envelope de evidência no `arkhe-runtime`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetRuntimeEvidenceArgs {
    /// Digest hexadecimal de 64 caracteres da evidência.
    pub digest: String,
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
            runtime_url: std::env::var("ARKHE_RUNTIME_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            runtime_token: std::env::var("ARKHE_RUNTIME_TOKEN")
                .ok()
                .or_else(|| std::env::var("ARKHE_API_TOKEN").ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }
    }
}

#[derive(Clone)]
pub struct ArkheMcp {
    pub(crate) royalties: RoyaltyStore,
    pub(crate) usage: UsageLedger,
    pub(crate) config: ArkheMcpConfig,
    pub(crate) provenance_service: ProvenanceService,
    pub(crate) runtime_client: Option<ArkheRuntimeClient>,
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

        let runtime_client = match config.runtime_url.as_deref() {
            Some(url) if !url.trim().is_empty() => Some(
                ArkheRuntimeClient::new(url.to_string(), config.runtime_token.clone()).map_err(
                    |e| anyhow::anyhow!("configuração inválida de arkhe-runtime-client: {e}"),
                )?,
            ),
            _ => None,
        };

        let provenance_service = ProvenanceService::with_settlement(
            Arc::new(usage.clone()),
            Arc::new(preflight),
            Arc::clone(&settlement),
        );

        Ok(Self {
            royalties: RoyaltyStore::with_settlement(pool, settlement),
            usage,
            config,
            provenance_service,
            runtime_client,
        })
    }

    pub fn usage_ledger(&self) -> &UsageLedger {
        &self.usage
    }

    pub fn config(&self) -> &ArkheMcpConfig {
        &self.config
    }

    pub fn runtime_client(&self) -> Option<&ArkheRuntimeClient> {
        self.runtime_client.as_ref()
    }
}

#[tool_router(server_handler)]
impl ArkheMcp {
    #[tool(
        description = "Verify an Arkhe provenance report using the hardened internal preflight verifier, anchor verified evidence on Solana when settlement RPC is configured, and commit a metered UsageEvent."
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
        description = "Submete trabalho governado ao endpoint canônico POST /v1/work do arkhe-runtime usando o SDK compartilhado arkhe-runtime-client."
    )]
    async fn submit_governed_work(
        &self,
        Parameters(req): Parameters<SubmitGovernedWorkArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let client = self.runtime_client.as_ref().ok_or_else(|| {
            rmcp::ErrorData::new(
                rmcp::model::ErrorCode(-32001),
                "ARKHE_RUNTIME_URL não configurado neste servidor arkhe-provenance-mcp",
                None,
            )
        })?;
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let work = ProposedWork::from_prompt(
            req.actor.as_deref().unwrap_or("arkhe-provenance-mcp"),
            &req.prompt,
            req.capability.as_deref().unwrap_or("solana-settlement"),
            req.trust_anchor.as_deref(),
            now_secs,
        );
        let response = client
            .submit_work(&work)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(serde_json::to_string(&response).unwrap()),
        ]))
    }

    #[tool(
        description = "Consulta um envelope de evidência verificado em GET /v1/evidence/{digest} do arkhe-runtime usando arkhe-runtime-client."
    )]
    async fn get_runtime_evidence(
        &self,
        Parameters(req): Parameters<GetRuntimeEvidenceArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let client = self.runtime_client.as_ref().ok_or_else(|| {
            rmcp::ErrorData::new(
                rmcp::model::ErrorCode(-32001),
                "ARKHE_RUNTIME_URL não configurado neste servidor arkhe-provenance-mcp",
                None,
            )
        })?;
        let envelope = client
            .get_evidence(&req.digest)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(serde_json::to_string(&envelope).unwrap()),
        ]))
    }
}
