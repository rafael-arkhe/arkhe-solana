use crate::{
    metering::{UsageEvent, UsageLedger, UsageLedgerPort},
    preflight::HttpPreflightClient,
    royalty::{RoyaltyStatusArgs, RoyaltyStore},
    runtime_client::{HttpRuntimeEvidenceClient, NoopRuntimeEvidenceClient, RuntimeEvidencePort},
    settlement::{
        parse_signer_keypair, BridgeRelayerConfig, DurableBridgeSettlementDispatcher,
        NoopSolanaSettlement, PgCrossChainReceiptStore, RpcSolanaSettlement, SettlementAnchorPort,
        SolanaSettlementPort, DEFAULT_SOLANA_PROGRAM_ID,
    },
    tools::provenance::{ProvenanceService, VerifyProvenanceRequest},
};
use chrono::Utc;
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;
use wormhole_ntt::GuardianSet;

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RuntimeEvidenceLookupArgs {
    /// 64-character hexadecimal BLAKE3 digest stored in `arkhe-runtime` (`PgWormGraph`).
    pub digest: String,
    /// Optional object kind to also fetch via `GET /v1/objects/{kind}/{digest}`.
    #[serde(default)]
    pub object_kind: Option<String>,
}

#[derive(Clone, Default)]
pub struct ArkheMcpConfig {
    pub sol_price_usd: Option<String>,
    pub verify_cost_usd: Option<String>,
    pub royalty_lookup_cost_usd: Option<String>,
    pub price_book_version: String,
    pub solana_rpc_url: Option<String>,
    pub solana_program_id: Option<String>,
    /// Solana payer/anchor Ed25519 keypair (JSON byte array, base58, or path). Never logged.
    pub solana_signer_keypair: Option<String>,
    /// Optional separate checkpoint authority Ed25519 keypair for royalty vouchers. Never logged.
    pub solana_voucher_authority_keypair: Option<String>,
    /// Explicit Circle Iris API base URL (required to enable live Circle CCTP relayer).
    pub circle_iris_base_url: Option<String>,
    /// Explicit Wormhole trusted emitter map (`chain_id -> 32-byte hex emitter`).
    pub wormhole_trusted_emitters: HashMap<u16, String>,
    /// Explicit Wormhole guardian sets for secp256k1 VAA signature verification.
    pub wormhole_guardian_sets: Vec<GuardianSet>,
    /// Explicit Wormhole guardian quorum threshold (required to enable live Wormhole NTT relayer).
    pub wormhole_min_guardian_quorum: Option<usize>,
    pub runtime_url: Option<String>,
    pub runtime_token: Option<String>,
}

impl fmt::Debug for ArkheMcpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArkheMcpConfig")
            .field("sol_price_usd", &self.sol_price_usd)
            .field("verify_cost_usd", &self.verify_cost_usd)
            .field("royalty_lookup_cost_usd", &self.royalty_lookup_cost_usd)
            .field("price_book_version", &self.price_book_version)
            .field("solana_rpc_url", &self.solana_rpc_url)
            .field("solana_program_id", &self.solana_program_id)
            .field(
                "solana_signer_keypair",
                &self.solana_signer_keypair.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "solana_voucher_authority_keypair",
                &self
                    .solana_voucher_authority_keypair
                    .as_ref()
                    .map(|_| "[REDACTED]"),
            )
            .field("circle_iris_base_url", &self.circle_iris_base_url)
            .field(
                "wormhole_trusted_emitters_count",
                &self.wormhole_trusted_emitters.len(),
            )
            .field(
                "wormhole_guardian_sets_count",
                &self.wormhole_guardian_sets.len(),
            )
            .field(
                "wormhole_min_guardian_quorum",
                &self.wormhole_min_guardian_quorum,
            )
            .field("runtime_url", &self.runtime_url)
            .field(
                "runtime_token",
                &self.runtime_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Parses `ARKHE_WORMHOLE_TRUSTED_EMITTERS` from either a JSON object (`{"2":"0x..."}`) or
/// comma-separated `chain_id=emitter_hex` pairs.
pub fn parse_trusted_emitters(raw: &str) -> HashMap<u16, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return HashMap::new();
    }
    if trimmed.starts_with('{') {
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(trimmed) {
            return map
                .into_iter()
                .filter_map(|(k, v)| {
                    let chain_id = k.trim().parse::<u16>().ok()?;
                    let emitter = v.trim().to_owned();
                    (!emitter.is_empty()).then_some((chain_id, emitter))
                })
                .collect();
        }
    }
    trimmed
        .split(',')
        .filter_map(|entry| {
            let (chain, emitter) = entry.split_once('=')?;
            let chain_id = chain.trim().parse::<u16>().ok()?;
            let emitter = emitter.trim().to_owned();
            (!emitter.is_empty()).then_some((chain_id, emitter))
        })
        .collect()
}

/// Parses `ARKHE_WORMHOLE_GUARDIAN_SETS` from JSON (`{"4":["0x<40-hex>",...]}`).
pub fn parse_guardian_sets(raw: &str) -> Vec<GuardianSet> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(map) = serde_json::from_str::<HashMap<String, Vec<String>>>(trimmed) else {
        return Vec::new();
    };
    let mut sets = Vec::new();
    for (index_str, addr_strs) in map {
        let Ok(index) = index_str.trim().parse::<u32>() else {
            continue;
        };
        let mut keys = Vec::with_capacity(addr_strs.len());
        let mut valid = !addr_strs.is_empty();
        for addr_hex in addr_strs {
            let cleaned = addr_hex
                .trim()
                .strip_prefix("0x")
                .or_else(|| addr_hex.trim().strip_prefix("0X"))
                .unwrap_or(addr_hex.trim());
            match hex::decode(cleaned) {
                Ok(bytes) if bytes.len() == 20 => {
                    let mut arr = [0u8; 20];
                    arr.copy_from_slice(&bytes);
                    keys.push(arr);
                }
                _ => {
                    valid = false;
                    break;
                }
            }
        }
        if valid {
            sets.push(GuardianSet::new(index, keys));
        }
    }
    sets
}

impl ArkheMcpConfig {
    pub fn from_env() -> Self {
        let wormhole_trusted_emitters = std::env::var("ARKHE_WORMHOLE_TRUSTED_EMITTERS")
            .ok()
            .map(|raw| parse_trusted_emitters(&raw))
            .unwrap_or_default();
        let wormhole_guardian_sets = std::env::var("ARKHE_WORMHOLE_GUARDIAN_SETS")
            .ok()
            .map(|raw| parse_guardian_sets(&raw))
            .unwrap_or_default();
        let wormhole_min_guardian_quorum = std::env::var("ARKHE_WORMHOLE_MIN_GUARDIAN_QUORUM")
            .ok()
            .and_then(|raw| raw.trim().parse::<usize>().ok());

        Self {
            sol_price_usd: std::env::var("ARKHE_SOL_PRICE_USD").ok(),
            verify_cost_usd: std::env::var("ARKHE_VERIFY_ESTIMATED_COST_USD").ok(),
            royalty_lookup_cost_usd: std::env::var("ARKHE_ROYALTY_LOOKUP_ESTIMATED_COST_USD").ok(),
            price_book_version: std::env::var("ARKHE_PRICE_BOOK_VERSION")
                .unwrap_or_else(|_| "phase-b-settlement-v1".into()),
            solana_rpc_url: std::env::var("ARKHE_SOLANA_RPC_URL").ok(),
            solana_program_id: std::env::var("ARKHE_SOLANA_PROGRAM_ID").ok(),
            solana_signer_keypair: std::env::var("ARKHE_SOLANA_SIGNER_KEYPAIR").ok(),
            solana_voucher_authority_keypair: std::env::var(
                "ARKHE_SOLANA_VOUCHER_AUTHORITY_KEYPAIR",
            )
            .ok(),
            circle_iris_base_url: std::env::var("ARKHE_CIRCLE_IRIS_URL").ok(),
            wormhole_trusted_emitters,
            wormhole_guardian_sets,
            wormhole_min_guardian_quorum,
            runtime_url: std::env::var("ARKHE_RUNTIME_URL").ok(),
            runtime_token: std::env::var("ARKHE_RUNTIME_TOKEN").ok(),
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

        let signer = config
            .solana_signer_keypair
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(parse_signer_keypair)
            .transpose()?
            .map(Arc::new);

        let voucher_authority = config
            .solana_voucher_authority_keypair
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(parse_signer_keypair)
            .transpose()?
            .map(Arc::new);

        let rpc_client: Option<Arc<RpcSolanaSettlement>> =
            match config.solana_rpc_url.as_deref().map(str::trim) {
                Some(rpc_url) if !rpc_url.is_empty() => {
                    let program_id = config
                        .solana_program_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(DEFAULT_SOLANA_PROGRAM_ID);
                    Some(Arc::new(RpcSolanaSettlement::with_signers(
                        rpc_url,
                        program_id,
                        signer,
                        voucher_authority,
                    )?))
                }
                _ => None,
            };

        let solana_settlement: Arc<dyn SolanaSettlementPort> = match &rpc_client {
            Some(rpc) => Arc::clone(rpc) as Arc<dyn SolanaSettlementPort>,
            None => Arc::new(NoopSolanaSettlement),
        };

        let bridge_config = BridgeRelayerConfig {
            circle_iris_base_url: config.circle_iris_base_url.clone(),
            wormhole_trusted_emitters: config.wormhole_trusted_emitters.clone(),
            wormhole_guardian_sets: config.wormhole_guardian_sets.clone(),
            wormhole_min_guardian_quorum: config.wormhole_min_guardian_quorum,
        };
        let bridge_dispatcher = Arc::new(DurableBridgeSettlementDispatcher::from_config(
            pool.clone(),
            rpc_client,
            &bridge_config,
        )?);
        let receipt_store = Arc::new(PgCrossChainReceiptStore::new(pool.clone()));

        let runtime_evidence: Arc<dyn RuntimeEvidencePort> = match config.runtime_url.as_deref() {
            Some(runtime_url) if !runtime_url.trim().is_empty() => Arc::new(
                HttpRuntimeEvidenceClient::new(runtime_url, config.runtime_token.clone())?,
            ),
            _ => Arc::new(NoopRuntimeEvidenceClient),
        };

        let provenance_service = ProvenanceService::with_all(
            Arc::new(usage.clone()),
            Arc::new(preflight),
            Arc::clone(&solana_settlement),
            bridge_dispatcher as Arc<dyn SettlementAnchorPort>,
            Arc::clone(&runtime_evidence),
            config.price_book_version.clone(),
            config.verify_estimated_cost(),
        );

        let royalties =
            RoyaltyStore::with_settlement_and_receipts(pool, solana_settlement, receipt_store);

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

    pub fn royalties(&self) -> &RoyaltyStore {
        &self.royalties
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
