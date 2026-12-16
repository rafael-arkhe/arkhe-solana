use arkhe_federation_proto::{
    connect_mtls_channel, EvidenceQueryServiceClient, GetEvidenceRequest, GetObjectRequest,
    MtlsMaterials, ObjectKind, PROTOCOL_VERSION,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

pub const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_DELEGATED_TOKEN_TTL_SECS: i64 = 60;
pub const RUNTIME_TOKEN_AUDIENCE: &str = "arkhe-runtime";
pub const RUNTIME_TOKEN_ISSUER: &str = "arkhe-provenance-mcp";
pub const RUNTIME_EVIDENCE_READ_SCOPE: &str = "evidence:read";

#[derive(Debug, Error)]
pub enum RuntimeEvidenceError {
    #[error("invalid runtime evidence digest: {0}")]
    InvalidDigest(String),
    #[error("invalid runtime object kind: {0}")]
    InvalidKind(String),
    #[error("runtime HTTP request failed: {0}")]
    Http(String),
    #[error("runtime authentication failed (HTTP 401/403)")]
    Unauthorized,
    #[error("runtime delegation configuration error: {0}")]
    DelegationConfig(String),
    #[error("runtime evidence not found: {0}")]
    NotFound(String),
    #[error("runtime returned unexpected HTTP status {status}: {body}")]
    UnexpectedStatus { status: u16, body: String },
    #[error("invalid runtime JSON response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeEvidenceEnvelope {
    pub record_hash: String,
    pub kind: String,
    #[serde(default)]
    pub subject: Option<serde_json::Value>,
    #[serde(default)]
    pub payload_digest: Option<serde_json::Value>,
    #[serde(default)]
    pub policy_digest: Option<serde_json::Value>,
    #[serde(default)]
    pub causal_parents: Vec<serde_json::Value>,
    #[serde(default)]
    pub raw: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeObjectRecord {
    pub kind: String,
    pub digest: String,
    pub payload: serde_json::Value,
}

/// Claims embedded in a short-lived, tenant-scoped delegated credential presented to `arkhe-runtime`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DelegatedRuntimeTokenClaims {
    pub tenant_id: String,
    pub iss: String,
    pub aud: String,
    pub scope: String,
    pub iat: i64,
    pub exp: i64,
    pub jti: String,
}

#[derive(Debug, Deserialize)]
struct TokenExchangeResponse {
    access_token: String,
    #[serde(default)]
    tenant_id: Option<String>,
}

/// Per-request credential provider that mints or exchanges a tenant-scoped token for `arkhe-runtime`.
/// Shared static service tokens (`ARKHE_RUNTIME_TOKEN`) are intentionally unsupported.
#[derive(Clone)]
pub enum RuntimeCredentialProvider {
    SignedDelegation {
        signing_key: Vec<u8>,
        issuer: String,
        ttl_secs: i64,
    },
    TokenExchange {
        exchange_url: String,
        http: Client,
    },
}

impl std::fmt::Debug for RuntimeCredentialProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedDelegation {
                issuer, ttl_secs, ..
            } => f
                .debug_struct("SignedDelegation")
                .field("signing_key", &"[REDACTED]")
                .field("issuer", issuer)
                .field("ttl_secs", ttl_secs)
                .finish(),
            Self::TokenExchange { exchange_url, .. } => f
                .debug_struct("TokenExchange")
                .field("exchange_url", exchange_url)
                .finish(),
        }
    }
}

impl RuntimeCredentialProvider {
    pub fn signed_delegation(
        signing_key: impl Into<Vec<u8>>,
    ) -> Result<Self, RuntimeEvidenceError> {
        let signing_key = signing_key.into();
        if signing_key.is_empty() || signing_key.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(RuntimeEvidenceError::DelegationConfig(
                "ARKHE_RUNTIME_DELEGATION_KEY must not be empty".into(),
            ));
        }
        Ok(Self::SignedDelegation {
            signing_key,
            issuer: RUNTIME_TOKEN_ISSUER.to_owned(),
            ttl_secs: DEFAULT_DELEGATED_TOKEN_TTL_SECS,
        })
    }

    pub fn token_exchange(exchange_url: impl Into<String>) -> Result<Self, RuntimeEvidenceError> {
        let exchange_url = exchange_url.into().trim().trim_end_matches('/').to_owned();
        if exchange_url.is_empty() {
            return Err(RuntimeEvidenceError::DelegationConfig(
                "ARKHE_RUNTIME_TOKEN_EXCHANGE_URL must not be empty".into(),
            ));
        }
        let http = Client::builder()
            .connect_timeout(DEFAULT_RUNTIME_TIMEOUT)
            .timeout(DEFAULT_RUNTIME_TIMEOUT)
            .build()
            .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
        Ok(Self::TokenExchange { exchange_url, http })
    }

    pub async fn credential_for_tenant(
        &self,
        tenant_id: &str,
    ) -> Result<String, RuntimeEvidenceError> {
        let tenant_id = tenant_id.trim();
        if tenant_id.is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }

        match self {
            Self::SignedDelegation {
                signing_key,
                issuer,
                ttl_secs,
            } => {
                let now = Utc::now().timestamp();
                let claims = DelegatedRuntimeTokenClaims {
                    tenant_id: tenant_id.to_owned(),
                    iss: issuer.clone(),
                    aud: RUNTIME_TOKEN_AUDIENCE.to_owned(),
                    scope: RUNTIME_EVIDENCE_READ_SCOPE.to_owned(),
                    iat: now,
                    exp: now + *ttl_secs,
                    jti: Uuid::new_v4().to_string(),
                };
                sign_delegated_runtime_token(&claims, signing_key)
            }
            Self::TokenExchange { exchange_url, http } => {
                let resp = http
                    .post(exchange_url)
                    .json(&serde_json::json!({
                        "grant_type": "urn:ietf:params:oauth:grant-type:token-exchange",
                        "tenant_id": tenant_id,
                        "audience": RUNTIME_TOKEN_AUDIENCE,
                        "scope": RUNTIME_EVIDENCE_READ_SCOPE,
                    }))
                    .send()
                    .await
                    .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
                let status = resp.status();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(RuntimeEvidenceError::Unauthorized);
                }
                if !status.is_success() {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(RuntimeEvidenceError::UnexpectedStatus {
                        status: status.as_u16(),
                        body,
                    });
                }
                let exchanged: TokenExchangeResponse = resp
                    .json()
                    .await
                    .map_err(|e| RuntimeEvidenceError::InvalidResponse(e.to_string()))?;
                if exchanged.access_token.trim().is_empty() {
                    return Err(RuntimeEvidenceError::Unauthorized);
                }
                if let Some(returned_tenant) = exchanged.tenant_id.as_deref() {
                    if returned_tenant.trim() != tenant_id {
                        return Err(RuntimeEvidenceError::Unauthorized);
                    }
                }
                Ok(exchanged.access_token)
            }
        }
    }
}

pub fn sign_delegated_runtime_token(
    claims: &DelegatedRuntimeTokenClaims,
    signing_key: &[u8],
) -> Result<String, RuntimeEvidenceError> {
    let payload_bytes = serde_json::to_vec(claims)
        .map_err(|e| RuntimeEvidenceError::DelegationConfig(e.to_string()))?;
    let encoded_payload = URL_SAFE_NO_PAD.encode(payload_bytes);
    let signing_input = format!("v1.{encoded_payload}");
    let mut mac = HmacSha256::new_from_slice(signing_key)
        .map_err(|e| RuntimeEvidenceError::DelegationConfig(e.to_string()))?;
    mac.update(signing_input.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(format!("{signing_input}.{sig}"))
}

/// Verifies a delegated tenant-scoped bearer token minted by `arkhe-provenance-mcp` for `arkhe-runtime`.
pub fn verify_delegated_runtime_token(
    token: &str,
    signing_key: &[u8],
    now_unix: i64,
) -> Result<DelegatedRuntimeTokenClaims, RuntimeEvidenceError> {
    let mut parts = token.trim().split('.');
    let version = parts.next().ok_or(RuntimeEvidenceError::Unauthorized)?;
    let encoded_payload = parts.next().ok_or(RuntimeEvidenceError::Unauthorized)?;
    let encoded_sig = parts.next().ok_or(RuntimeEvidenceError::Unauthorized)?;
    if version != "v1"
        || parts.next().is_some()
        || encoded_payload.is_empty()
        || encoded_sig.is_empty()
    {
        return Err(RuntimeEvidenceError::Unauthorized);
    }

    let provided_sig = URL_SAFE_NO_PAD
        .decode(encoded_sig)
        .map_err(|_| RuntimeEvidenceError::Unauthorized)?;
    let signing_input = format!("v1.{encoded_payload}");
    let mut mac =
        HmacSha256::new_from_slice(signing_key).map_err(|_| RuntimeEvidenceError::Unauthorized)?;
    mac.update(signing_input.as_bytes());
    mac.verify_slice(&provided_sig)
        .map_err(|_| RuntimeEvidenceError::Unauthorized)?;

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(encoded_payload)
        .map_err(|_| RuntimeEvidenceError::Unauthorized)?;
    let claims: DelegatedRuntimeTokenClaims =
        serde_json::from_slice(&payload_bytes).map_err(|_| RuntimeEvidenceError::Unauthorized)?;

    if claims.tenant_id.trim().is_empty()
        || claims.aud != RUNTIME_TOKEN_AUDIENCE
        || claims.exp <= now_unix
        || claims.exp <= claims.iat
    {
        return Err(RuntimeEvidenceError::Unauthorized);
    }

    Ok(claims)
}

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait RuntimeEvidencePort: Send + Sync {
    fn is_enabled(&self) -> bool;

    async fn get_evidence(
        &self,
        tenant_id: &str,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError>;

    async fn get_object(
        &self,
        tenant_id: &str,
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError>;
}

#[derive(Debug, Clone, Default)]
pub struct NoopRuntimeEvidenceClient;

#[async_trait]
impl RuntimeEvidencePort for NoopRuntimeEvidenceClient {
    fn is_enabled(&self) -> bool {
        false
    }

    async fn get_evidence(
        &self,
        _tenant_id: &str,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        Err(RuntimeEvidenceError::NotFound(format!(
            "ARKHE_RUNTIME_URL not configured (digest={digest})"
        )))
    }

    async fn get_object(
        &self,
        _tenant_id: &str,
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError> {
        Err(RuntimeEvidenceError::NotFound(format!(
            "ARKHE_RUNTIME_URL not configured (kind={kind}, digest={digest})"
        )))
    }
}

#[derive(Debug, Clone)]
pub struct HttpRuntimeEvidenceClient {
    base_url: String,
    credentials: RuntimeCredentialProvider,
    http: Client,
}

impl HttpRuntimeEvidenceClient {
    pub fn new(
        base_url: impl Into<String>,
        credentials: RuntimeCredentialProvider,
    ) -> Result<Self, RuntimeEvidenceError> {
        let base_url = base_url.into().trim().trim_end_matches('/').to_string();
        if base_url.is_empty() {
            return Err(RuntimeEvidenceError::Http(
                "ARKHE_RUNTIME_URL must not be empty".into(),
            ));
        }
        let http = Client::builder()
            .connect_timeout(DEFAULT_RUNTIME_TIMEOUT)
            .timeout(DEFAULT_RUNTIME_TIMEOUT)
            .build()
            .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
        Ok(Self {
            base_url,
            credentials,
            http,
        })
    }

    pub fn with_delegation_key(
        base_url: impl Into<String>,
        signing_key: impl Into<Vec<u8>>,
    ) -> Result<Self, RuntimeEvidenceError> {
        Self::new(
            base_url,
            RuntimeCredentialProvider::signed_delegation(signing_key)?,
        )
    }

    pub fn with_token_exchange(
        base_url: impl Into<String>,
        exchange_url: impl Into<String>,
    ) -> Result<Self, RuntimeEvidenceError> {
        Self::new(
            base_url,
            RuntimeCredentialProvider::token_exchange(exchange_url)?,
        )
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn attach_auth(
        &self,
        req: reqwest::RequestBuilder,
        tenant_id: &str,
    ) -> Result<reqwest::RequestBuilder, RuntimeEvidenceError> {
        let delegated_token = self.credentials.credential_for_tenant(tenant_id).await?;
        Ok(req.bearer_auth(delegated_token))
    }
}

pub fn normalize_digest_hex(digest: &str) -> Result<String, RuntimeEvidenceError> {
    let normalized = digest.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RuntimeEvidenceError::InvalidDigest(
            "expected 64-character hexadecimal BLAKE3 digest".into(),
        ));
    }
    Ok(normalized)
}

fn validate_object_kind(kind: &str) -> Result<&str, RuntimeEvidenceError> {
    let trimmed = kind.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(RuntimeEvidenceError::InvalidKind(
            "object kind must contain only ASCII alphanumeric, '-' or '_' characters".into(),
        ));
    }
    Ok(trimmed)
}

#[async_trait]
impl RuntimeEvidencePort for HttpRuntimeEvidenceClient {
    fn is_enabled(&self) -> bool {
        true
    }

    async fn get_evidence(
        &self,
        tenant_id: &str,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        let normalized = normalize_digest_hex(digest)?;
        let url = format!("{}/v1/evidence/{normalized}", self.base_url);
        let resp = self
            .attach_auth(self.http.get(&url), tenant_id)
            .await?
            .send()
            .await
            .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        if status.as_u16() == 404 {
            return Err(RuntimeEvidenceError::NotFound(normalized));
        }
        if !status.is_success() {
            return Err(RuntimeEvidenceError::UnexpectedStatus {
                status: status.as_u16(),
                body,
            });
        }
        let raw: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| RuntimeEvidenceError::InvalidResponse(e.to_string()))?;
        let record_hash = raw
            .get("record_hash")
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| normalized.clone());
        let kind = raw
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let causal_parents = raw
            .get("causal_parents")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(RuntimeEvidenceEnvelope {
            record_hash,
            kind,
            subject: raw.get("subject").cloned(),
            payload_digest: raw.get("payload_digest").cloned(),
            policy_digest: raw.get("policy_digest").cloned(),
            causal_parents,
            raw,
        })
    }

    async fn get_object(
        &self,
        tenant_id: &str,
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError> {
        let kind = validate_object_kind(kind)?;
        let normalized = normalize_digest_hex(digest)?;
        let url = format!("{}/v1/objects/{kind}/{normalized}", self.base_url);
        let resp = self
            .attach_auth(self.http.get(&url), tenant_id)
            .await?
            .send()
            .await
            .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        if status.as_u16() == 404 {
            return Err(RuntimeEvidenceError::NotFound(format!(
                "{kind}/{normalized}"
            )));
        }
        if !status.is_success() {
            return Err(RuntimeEvidenceError::UnexpectedStatus {
                status: status.as_u16(),
                body,
            });
        }
        let payload: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| RuntimeEvidenceError::InvalidResponse(e.to_string()))?;
        Ok(RuntimeObjectRecord {
            kind: kind.to_string(),
            digest: normalized,
            payload,
        })
    }
}

/// Configuração mTLS gRPC para consulta de evidências e objetos canônicos no `arkhe-runtime`.
#[derive(Debug, Clone)]
pub struct GrpcRuntimeEvidenceConfig {
    pub endpoint: String,
    pub server_domain: String,
    pub mtls: MtlsMaterials,
    pub timeout: Duration,
}

impl GrpcRuntimeEvidenceConfig {
    /// Carrega a configuração mTLS gRPC a partir das variáveis de ambiente padrão da malha.
    pub fn from_env() -> Option<Self> {
        let endpoint = std::env::var("ARKHE_RUNTIME_GRPC_ENDPOINT")
            .or_else(|_| std::env::var("ARKHE_RUNTIME_URL"))
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| v.starts_with("https://"))?;
        let ca_path = std::env::var("ARKHE_MTLS_CA_CERT").ok()?;
        let cert_path = std::env::var("ARKHE_MTLS_CERT").ok()?;
        let key_path = std::env::var("ARKHE_MTLS_KEY").ok()?;
        let ca_cert_pem = std::fs::read(&ca_path).ok()?;
        let cert_pem = std::fs::read(&cert_path).ok()?;
        let key_pem = std::fs::read(&key_path).ok()?;
        let server_domain = std::env::var("ARKHE_RUNTIME_SERVER_DOMAIN")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "arkhe-runtime.local".to_string());
        Some(Self {
            endpoint,
            server_domain,
            mtls: MtlsMaterials {
                ca_cert_pem,
                cert_pem,
                key_pem,
            },
            timeout: DEFAULT_RUNTIME_TIMEOUT,
        })
    }
}

/// Cliente gRPC mTLS canônico (`EvidenceQueryService`) para o `arkhe-runtime`.
#[derive(Debug, Clone)]
pub struct GrpcRuntimeEvidenceClient {
    config: GrpcRuntimeEvidenceConfig,
}

impl GrpcRuntimeEvidenceClient {
    pub fn new(config: GrpcRuntimeEvidenceConfig) -> Result<Self, RuntimeEvidenceError> {
        if !config.endpoint.starts_with("https://") {
            return Err(RuntimeEvidenceError::Http(
                "FAIL_CLOSED: endpoint gRPC do arkhe-runtime deve usar https:// com mTLS".into(),
            ));
        }
        Ok(Self { config })
    }

    pub fn from_env() -> Option<Self> {
        GrpcRuntimeEvidenceConfig::from_env().and_then(|cfg| Self::new(cfg).ok())
    }

    /// Recupera os bytes canônicos brutos (`bytes payload`) de um objeto tipado (`ObjectKind`).
    pub async fn get_object_bytes(
        &self,
        tenant_id: &str,
        kind: ObjectKind,
        digest: &str,
    ) -> Result<Vec<u8>, RuntimeEvidenceError> {
        let tenant_id = tenant_id.trim();
        if tenant_id.is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        let normalized = normalize_digest_hex(digest)?;
        let digest_bytes = hex::decode(&normalized)
            .map_err(|e| RuntimeEvidenceError::InvalidDigest(e.to_string()))?;

        let channel = connect_mtls_channel(
            &self.config.endpoint,
            &self.config.server_domain,
            &self.config.mtls,
            self.config.timeout,
        )
        .await
        .map_err(|e| RuntimeEvidenceError::Http(format!("FAIL_CLOSED mTLS gRPC: {e}")))?;

        let mut client = EvidenceQueryServiceClient::new(channel);
        let resp = client
            .get_object(GetObjectRequest {
                protocol_version: PROTOCOL_VERSION.to_string(),
                tenant_id: tenant_id.to_string(),
                kind: kind as i32,
                digest: digest_bytes,
            })
            .await
            .map_err(|status| match status.code() {
                arkhe_federation_proto::tonic::Code::Unauthenticated
                | arkhe_federation_proto::tonic::Code::PermissionDenied => {
                    RuntimeEvidenceError::Unauthorized
                }
                arkhe_federation_proto::tonic::Code::NotFound => {
                    RuntimeEvidenceError::NotFound(format!("{kind:?}/{normalized}"))
                }
                _ => RuntimeEvidenceError::Http(status.to_string()),
            })?
            .into_inner();

        if !resp.found {
            return Err(RuntimeEvidenceError::NotFound(format!(
                "{kind:?}/{normalized}"
            )));
        }
        Ok(resp.payload)
    }
}

fn parse_object_kind(kind: &str) -> Result<ObjectKind, RuntimeEvidenceError> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "work-intent" | "work_intent" | "workintent" => Ok(ObjectKind::WorkIntent),
        "worker-execution-record" | "worker_execution_record" | "wer" => {
            Ok(ObjectKind::WorkerExecutionRecord)
        }
        "calibration-prediction" | "calibration_prediction" => {
            Ok(ObjectKind::CalibrationPrediction)
        }
        "calibration-outcome" | "calibration_outcome" => Ok(ObjectKind::CalibrationOutcome),
        "calibration-report" | "calibration_report" => Ok(ObjectKind::CalibrationReport),
        other => Err(RuntimeEvidenceError::InvalidKind(format!(
            "tipo de objeto canônico desconhecido: {other}"
        ))),
    }
}

#[async_trait]
impl RuntimeEvidencePort for GrpcRuntimeEvidenceClient {
    fn is_enabled(&self) -> bool {
        true
    }

    async fn get_evidence(
        &self,
        tenant_id: &str,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        let tenant_id = tenant_id.trim();
        if tenant_id.is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        let normalized = normalize_digest_hex(digest)?;
        let digest_bytes = hex::decode(&normalized)
            .map_err(|e| RuntimeEvidenceError::InvalidDigest(e.to_string()))?;

        let channel = connect_mtls_channel(
            &self.config.endpoint,
            &self.config.server_domain,
            &self.config.mtls,
            self.config.timeout,
        )
        .await
        .map_err(|e| RuntimeEvidenceError::Http(format!("FAIL_CLOSED mTLS gRPC: {e}")))?;

        let mut client = EvidenceQueryServiceClient::new(channel);
        let resp = client
            .get_evidence(GetEvidenceRequest {
                protocol_version: PROTOCOL_VERSION.to_string(),
                tenant_id: tenant_id.to_string(),
                digest: digest_bytes,
            })
            .await
            .map_err(|status| match status.code() {
                arkhe_federation_proto::tonic::Code::Unauthenticated
                | arkhe_federation_proto::tonic::Code::PermissionDenied => {
                    RuntimeEvidenceError::Unauthorized
                }
                arkhe_federation_proto::tonic::Code::NotFound => {
                    RuntimeEvidenceError::NotFound(normalized.clone())
                }
                _ => RuntimeEvidenceError::Http(status.to_string()),
            })?
            .into_inner();

        if !resp.found {
            return Err(RuntimeEvidenceError::NotFound(normalized));
        }
        let env = resp
            .envelope
            .ok_or_else(|| RuntimeEvidenceError::InvalidResponse("envelope ausente".into()))?;
        let record_hash = if env.record_hash.is_empty() {
            normalized
        } else {
            hex::encode(&env.record_hash)
        };
        let causal_parents: Vec<serde_json::Value> = env
            .causal_parents
            .iter()
            .map(|p| serde_json::Value::String(hex::encode(p)))
            .collect();
        let raw = serde_json::json!({
            "transport": "grpc-mtls",
            "protocol_version": env.protocol_version,
            "record_hash": record_hash,
            "kind": env.kind,
            "tenant_id": env.tenant_id,
            "causal_parents": causal_parents,
        });
        Ok(RuntimeEvidenceEnvelope {
            record_hash,
            kind: env.kind,
            subject: Some(serde_json::Value::String(hex::encode(&env.subject_digest))),
            payload_digest: Some(serde_json::Value::String(hex::encode(&env.payload_digest))),
            policy_digest: Some(serde_json::Value::String(hex::encode(&env.policy_digest))),
            causal_parents,
            raw,
        })
    }

    async fn get_object(
        &self,
        tenant_id: &str,
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError> {
        let parsed_kind = parse_object_kind(kind)?;
        let normalized = normalize_digest_hex(digest)?;
        let bytes = self.get_object_bytes(tenant_id, parsed_kind, &normalized).await?;
        let payload = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_else(|_| {
            serde_json::json!({
                "encoding": "base64",
                "canonical_bytes_b64": URL_SAFE_NO_PAD.encode(&bytes),
            })
        });
        Ok(RuntimeObjectRecord {
            kind: kind.trim().to_string(),
            digest: normalized,
            payload,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::Path,
        http::{HeaderMap, StatusCode},
        routing::get,
        Json, Router,
    };
    use serde_json::json;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn http_runtime_client_fetches_evidence_and_objects_with_delegated_tenant_token() {
        let expected_digest = "a".repeat(64);
        let expected_ev = expected_digest.clone();
        let expected_obj = expected_digest.clone();
        let delegation_key = b"runtime-delegation-secret-32byte".to_vec();
        let key_ev = delegation_key.clone();
        let key_obj = delegation_key.clone();

        let app = Router::new()
            .route(
                "/v1/evidence/{digest}",
                get(move |headers: HeaderMap, Path(digest): Path<String>| {
                    let expected = expected_ev.clone();
                    let key = key_ev.clone();
                    async move {
                        let token = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.strip_prefix("Bearer "))
                            .unwrap_or("");
                        let claims = match verify_delegated_runtime_token(
                            token,
                            &key,
                            Utc::now().timestamp(),
                        ) {
                            Ok(c) if c.tenant_id == "tenant-alpha" => c,
                            _ => {
                                return (
                                    StatusCode::UNAUTHORIZED,
                                    Json(json!({"error": "denied"})),
                                );
                            }
                        };
                        if digest != expected {
                            return (StatusCode::NOT_FOUND, Json(json!({"error": "missing"})));
                        }
                        (
                            StatusCode::OK,
                            Json(json!({
                                "record_hash": digest,
                                "kind": "work-authorization",
                                "subject": claims.tenant_id,
                                "causal_parents": ["b".repeat(64)]
                            })),
                        )
                    }
                }),
            )
            .route(
                "/v1/objects/{kind}/{digest}",
                get(
                    move |headers: HeaderMap, Path((kind, digest)): Path<(String, String)>| {
                        let expected = expected_obj.clone();
                        let key = key_obj.clone();
                        async move {
                            let token = headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .and_then(|v| v.strip_prefix("Bearer "))
                                .unwrap_or("");
                            if !matches!(
                                verify_delegated_runtime_token(token, &key, Utc::now().timestamp()),
                                Ok(c) if c.tenant_id == "tenant-alpha"
                            ) {
                                return (
                                    StatusCode::UNAUTHORIZED,
                                    Json(json!({"error": "denied"})),
                                );
                            }
                            if digest != expected || kind != "work-intent" {
                                return (StatusCode::NOT_FOUND, Json(json!({"error": "missing"})));
                            }
                            (
                                StatusCode::OK,
                                Json(
                                    json!({ "kind": kind, "digest": digest, "intent": "Publish" }),
                                ),
                            )
                        }
                    },
                ),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = HttpRuntimeEvidenceClient::with_delegation_key(
            format!("http://{addr}"),
            delegation_key,
        )
        .unwrap();

        let env = client
            .get_evidence("tenant-alpha", &expected_digest)
            .await
            .unwrap();
        assert_eq!(env.record_hash, expected_digest);
        assert_eq!(env.kind, "work-authorization");
        assert_eq!(env.causal_parents.len(), 1);

        let obj = client
            .get_object("tenant-alpha", "work-intent", &expected_digest)
            .await
            .unwrap();
        assert_eq!(obj.kind, "work-intent");
        assert_eq!(obj.digest, expected_digest);
        assert_eq!(obj.payload["intent"], "Publish");

        assert!(matches!(
            client.get_evidence("tenant-alpha", "not-hex").await,
            Err(RuntimeEvidenceError::InvalidDigest(_))
        ));

        // Different tenant is rejected by runtime verifying tenant scope
        assert!(matches!(
            client.get_evidence("tenant-beta", &expected_digest).await,
            Err(RuntimeEvidenceError::Unauthorized)
        ));

        // Empty tenant_id fails closed locally before sending request
        assert!(matches!(
            client.get_evidence("   ", &expected_digest).await,
            Err(RuntimeEvidenceError::Unauthorized)
        ));

        server.abort();
    }

    #[tokio::test]
    async fn grpc_get_object_returns_canonical_bytes() {
        use arkhe_federation_proto::tonic::{self, Request, Response, Status};
        use arkhe_federation_proto::{
            EvidenceQueryService, EvidenceQueryServiceServer, GetEvidenceResponse,
            GetObjectResponse,
        };
        use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, KeyPair};
        use tokio_stream::wrappers::TcpListenerStream;

        struct CanonicalBytesServer;

        #[tonic::async_trait]
        impl EvidenceQueryService for CanonicalBytesServer {
            async fn get_evidence(
                &self,
                _request: Request<GetEvidenceRequest>,
            ) -> Result<Response<GetEvidenceResponse>, Status> {
                Ok(Response::new(GetEvidenceResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    found: false,
                    envelope: None,
                }))
            }

            async fn get_object(
                &self,
                request: Request<GetObjectRequest>,
            ) -> Result<Response<GetObjectResponse>, Status> {
                let req = request.into_inner();
                if req.protocol_version != PROTOCOL_VERSION {
                    return Err(Status::failed_precondition("protocol_version mismatch"));
                }
                if req.tenant_id.trim().is_empty() {
                    return Err(Status::unauthenticated("tenant_id vazio"));
                }
                Ok(Response::new(GetObjectResponse {
                    protocol_version: PROTOCOL_VERSION.to_string(),
                    found: true,
                    kind: req.kind,
                    digest: req.digest,
                    payload: b"\x01\x02canonical-postcard-bytes\xff".to_vec(),
                }))
            }
        }

        let ca_key = KeyPair::generate().unwrap();
        let mut ca_params = CertificateParams::default();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let mut ca_dn = DistinguishedName::new();
        ca_dn.push(DnType::CommonName, "arkhe-solana-seam-ca");
        ca_params.distinguished_name = ca_dn;
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let ca_pem = ca_cert.pem().into_bytes();

        let issue = |cn: &str| {
            let key = KeyPair::generate().unwrap();
            let mut params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
            let mut dn = DistinguishedName::new();
            dn.push(DnType::CommonName, cn);
            params.distinguished_name = dn;
            let cert = params.signed_by(&key, &ca_cert, &ca_key).unwrap();
            MtlsMaterials {
                ca_cert_pem: ca_pem.clone(),
                cert_pem: cert.pem().into_bytes(),
                key_pem: key.serialize_pem().into_bytes(),
            }
        };

        let server_mtls = issue("arkhe-runtime.local");
        let client_mtls = issue("arkhe-solana.local");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let incoming = TcpListenerStream::new(listener);
        let server_task = tokio::spawn(async move {
            tonic::transport::Server::builder()
                .tls_config(server_mtls.server_tls_config())
                .unwrap()
                .add_service(EvidenceQueryServiceServer::new(CanonicalBytesServer))
                .serve_with_incoming(incoming)
                .await
                .unwrap();
        });

        let client = GrpcRuntimeEvidenceClient::new(GrpcRuntimeEvidenceConfig {
            endpoint: format!("https://{addr}"),
            server_domain: "localhost".to_string(),
            mtls: client_mtls,
            timeout: Duration::from_secs(5),
        })
        .expect("GrpcRuntimeEvidenceClient::new");

        let digest = "a".repeat(64);
        let bytes = client
            .get_object_bytes("tenant-solana", ObjectKind::WorkIntent, &digest)
            .await
            .expect("get_object_bytes deve retornar bytes canônicos sobre mTLS");
        assert_eq!(bytes, b"\x01\x02canonical-postcard-bytes\xff");

        server_task.abort();
    }
}
