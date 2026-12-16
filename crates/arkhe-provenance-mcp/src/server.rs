use crate::{
    auth::{
        extract_authenticated_tenant, jwt_auth_middleware, resolve_verified_tenant_id, AuthSource,
        JwtAuthenticator, SCOPE_RUNTIME_EVIDENCE_READ,
    },
    metering::{UsageEvent, UsageLedger, UsageLedgerPort},
    preflight::HttpPreflightClient,
    royalty::{RoyaltyStatusArgs, RoyaltyStore},
    runtime_client::{HttpRuntimeEvidenceClient, NoopRuntimeEvidenceClient, RuntimeEvidencePort},
    settlement::{
        parse_signer_keypair, BridgeRelayerConfig, DurableBridgeSettlementDispatcher,
        NoopSolanaSettlement, PgCrossChainReceiptStore, RpcSolanaSettlement, SolanaSettlementPort,
    },
    tools::provenance::{ProvenanceService, VerifyProvenanceRequest},
};
use axum::{middleware, routing::get, Router};
use chrono::Utc;
use http::request::Parts;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    tool, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const DEFAULT_SOLANA_PROGRAM_ID: &str = "ArkheVerify11111111111111111111111111111111";

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RuntimeEvidenceLookupArgs {
    /// 64-character hexadecimal BLAKE3 digest stored in `arkhe-runtime` (`PgWormGraph`).
    pub digest: String,
    /// Optional object kind to also fetch via `GET /v1/objects/{kind}/{digest}`.
    #[serde(default)]
    pub object_kind: Option<String>,
    /// Optional caller-generated idempotency key for metering this lookup.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VerifyAnchorTransactionArgs {
    /// Base58-encoded Solana transaction signature broadcast by the creator wallet.
    pub tx_signature: String,
    /// 64-character hexadecimal BLAKE3 work `record_hash` anchored by the transaction.
    pub record_hash: String,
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
    /// Explicit Wormhole guardian quorum threshold (required to enable live Wormhole NTT relayer).
    pub wormhole_min_guardian_quorum: Option<usize>,
    pub runtime_url: Option<String>,
    /// Token Bearer estático compartilhado (`ARKHE_API_TOKEN` com fallback para `ARKHE_RUNTIME_TOKEN`).
    /// Nunca é registrado em logs.
    ///
    /// **Isolamento de rede obrigatório**: exige rede privada isolada (VPC/mesh/loopback)
    /// até a adoção de tokens delegados compatíveis no `arkhe-runtime` ou mTLS ponta a ponta.
    pub runtime_token: Option<String>,
    pub runtime_delegation_key: Option<String>,
    pub runtime_token_exchange_url: Option<String>,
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
                "wormhole_min_guardian_quorum",
                &self.wormhole_min_guardian_quorum,
            )
            .field("runtime_url", &self.runtime_url)
            .field(
                "runtime_token",
                &self.runtime_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "runtime_delegation_key",
                &self.runtime_delegation_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "runtime_token_exchange_url",
                &self.runtime_token_exchange_url,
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

impl ArkheMcpConfig {
    pub fn from_env() -> Self {
        let wormhole_trusted_emitters = std::env::var("ARKHE_WORMHOLE_TRUSTED_EMITTERS")
            .ok()
            .map(|raw| parse_trusted_emitters(&raw))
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
            solana_signer_keypair: std::env::var("ARKHE_SOLANA_SIGNER_KEYPAIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    std::env::var("ARKHE_SOLANA_SIGNER_KEYPAIR_PATH")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .or_else(|| {
                    std::env::var("ARKHE_SOLANA_SIGNER_KEYPAIR_JSON")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                }),
            solana_voucher_authority_keypair: std::env::var(
                "ARKHE_SOLANA_VOUCHER_AUTHORITY_KEYPAIR",
            )
            .ok(),
            circle_iris_base_url: std::env::var("ARKHE_CIRCLE_IRIS_URL").ok(),
            wormhole_trusted_emitters,
            wormhole_min_guardian_quorum,
            runtime_url: std::env::var("ARKHE_RUNTIME_URL").ok(),
            runtime_token: std::env::var("ARKHE_API_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    std::env::var("ARKHE_RUNTIME_TOKEN")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                }),
            runtime_delegation_key: None,
            runtime_token_exchange_url: None,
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
    pub(crate) solana_settlement: Arc<dyn SolanaSettlementPort>,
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
            wormhole_min_guardian_quorum: config.wormhole_min_guardian_quorum,
        };
        let bridge_dispatcher = Arc::new(DurableBridgeSettlementDispatcher::from_config(
            pool.clone(),
            rpc_client,
            &bridge_config,
        )?);
        let receipt_store = Arc::new(PgCrossChainReceiptStore::new(pool.clone()));

        // Cliente consolidado sobre `arkhe-runtime-client` usando token Bearer estático.
        // Isolamento de rede obrigatório: o token estático compartilhado exige rede privada
        // isolada até a adoção futura de tokens delegados no `arkhe-runtime` ou mTLS ponta a ponta.
        let runtime_evidence: Arc<dyn RuntimeEvidencePort> = match config.runtime_url.as_deref() {
            Some(runtime_url) if !runtime_url.trim().is_empty() => {
                let token = config
                    .runtime_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "ARKHE_RUNTIME_URL exige ARKHE_API_TOKEN ou ARKHE_RUNTIME_TOKEN configurado (fail-closed)"
                        )
                    })?;
                Arc::new(HttpRuntimeEvidenceClient::with_static_token(
                    runtime_url,
                    token,
                )?)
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

        let royalties = RoyaltyStore::with_settlement_and_receipts(
            pool,
            Arc::clone(&solana_settlement),
            receipt_store,
        );

        Ok(Self {
            royalties,
            usage,
            config,
            solana_settlement,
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

/// Builds the Axum router with unauthenticated `/health` and JWT-protected `/mcp`.
pub fn build_router(
    shared: ArkheMcp,
    authenticator: Arc<JwtAuthenticator>,
    cancellation: CancellationToken,
) -> Router {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_cancellation_token(cancellation);

    let service = StreamableHttpService::new(
        move || Ok(shared.clone()),
        LocalSessionManager::default().into(),
        config,
    );

    let mcp_router =
        Router::new()
            .nest_service("/mcp", service)
            .route_layer(middleware::from_fn_with_state(
                authenticator,
                jwt_auth_middleware,
            ));

    Router::new()
        .route("/health", get(|| async { "ok" }))
        .merge(mcp_router)
}

fn normalize_digest_hex(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("digest must be a 64-character hexadecimal string");
    }
    Ok(trimmed)
}

#[tool_router(server_handler)]
impl ArkheMcp {
    #[tool(
        description = "Verify an Arkhe provenance report using the hardened internal preflight verifier, verify linked PgWormGraph evidence via arkhe-runtime when configured, prepare a non-custodial unsigned Solana anchor_record transaction when settlement RPC and creator_wallet are provided, and commit a metered UsageEvent with onchain_write=false."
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

        let response = self
            .provenance_service
            .verify(auth, req)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        let payload = serde_json::to_string(&response)
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload),
        ]))
    }

    #[tool(
        description = "Verify a broadcast Solana anchor_record transaction read-only by checking getSignatureStatuses and strictly decoding the [b\"work\", record_hash] Anchor PDA owned by 85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY."
    )]
    async fn verify_anchor_transaction(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(req): Parameters<VerifyAnchorTransactionArgs>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let _auth = extract_authenticated_tenant(&parts).map_err(|e| {
            rmcp::ErrorData::new(rmcp::model::ErrorCode(-32001), e.to_string(), None)
        })?;
        let verified = self
            .solana_settlement
            .verify_anchor_transaction(&req.tx_signature, &req.record_hash)
            .await
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        let payload = serde_json::to_string(&verified)
            .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None))?;
        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload),
        ]))
    }

    #[tool(
        description = "Read and reconcile the current royalty status for an Arkhe work by UUID or BLAKE3 hash across PostgreSQL and read-only Borsh-decoded Solana Work PDAs."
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

        if auth.auth_source == AuthSource::BearerJwt {
            if !auth.has_scope(SCOPE_RUNTIME_EVIDENCE_READ) {
                return Err(rmcp::ErrorData::new(
                    rmcp::model::ErrorCode(0),
                    format!(
                        "authorization denied: missing required scope {SCOPE_RUNTIME_EVIDENCE_READ}"
                    ),
                    None,
                ));
            }

            let normalized_digest = normalize_digest_hex(&req.digest)
                .map_err(|e| rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_owned(), None))?;

            let owns_evidence = self
                .usage
                .tenant_owns_evidence(verified_tenant, &normalized_digest)
                .await
                .map_err(|e| {
                    rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
                })?;
            if !owns_evidence {
                return Err(rmcp::ErrorData::new(
                    rmcp::model::ErrorCode(0),
                    "authorization denied: evidence digest not owned by authenticated tenant"
                        .to_owned(),
                    None,
                ));
            }

            let request_id = Uuid::new_v4();
            let idempotency_key = req
                .idempotency_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| request_id.to_string());

            if self
                .usage
                .find_idempotency(verified_tenant, &idempotency_key)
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
            let req_bytes = serde_json::to_vec(&req).map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
            })?;
            let request_digest = format!("{:x}", Sha256::digest(&req_bytes));

            let envelope = self
                .runtime_evidence
                .get_evidence(verified_tenant, &normalized_digest)
                .await
                .map_err(|e| {
                    rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
                })?;
            let object = if let Some(kind) = req.object_kind.as_deref() {
                Some(
                    self.runtime_evidence
                        .get_object(verified_tenant, kind, &normalized_digest)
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
            })
            .to_string();

            let event = UsageEvent {
                request_id,
                idempotency_key,
                request_digest,
                tenant_id: verified_tenant.clone(),
                tool: "get_runtime_evidence".to_owned(),
                tool_version: env!("CARGO_PKG_VERSION").to_owned(),
                price_book_version: self.config.price_book_version.clone(),
                pricing_rule_id: "runtime-evidence-read".to_owned(),
                started_at,
                duration_ms: started.elapsed().as_millis().try_into().unwrap_or(i64::MAX),
                bytes_in: req_bytes.len() as i64,
                bytes_out: payload.len() as i64,
                execution_status: "completed".to_owned(),
                domain_outcome: "FOUND".to_owned(),
                verification_level: None,
                estimated_cost_usd: None,
                billable_units: 1,
                billable_amount_usd: Decimal::ZERO,
                evidence_hash: Some(normalized_digest.clone()),
                metadata: serde_json::json!({
                    "runtime_evidence_digest": normalized_digest,
                    "object_kind": req.object_kind,
                }),
            };

            // Fail-closed metering before returning runtime evidence.
            self.usage.append(event).await.map_err(|e| {
                rmcp::ErrorData::new(rmcp::model::ErrorCode(0), e.to_string(), None)
            })?;

            return Ok(rmcp::model::CallToolResult::success(vec![
                rmcp::model::ContentBlock::text(payload),
            ]));
        }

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
        })
        .to_string();

        Ok(rmcp::model::CallToolResult::success(vec![
            rmcp::model::ContentBlock::text(payload),
        ]))
    }
}
