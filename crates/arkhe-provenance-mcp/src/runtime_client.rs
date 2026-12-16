use async_trait::async_trait;
#[cfg(test)]
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
#[cfg(test)]
use chrono::Utc;
#[cfg(test)]
use hmac::{Hmac, Mac};
#[cfg(test)]
use reqwest::Client;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use sha2::Sha256;
use std::time::Duration;
use thiserror::Error;
#[cfg(test)]
use uuid::Uuid;

#[cfg(test)]
type HmacSha256 = Hmac<Sha256>;

pub const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(test)]
pub const DEFAULT_DELEGATED_TOKEN_TTL_SECS: i64 = 60;
#[cfg(test)]
pub const RUNTIME_TOKEN_AUDIENCE: &str = "arkhe-runtime";
#[cfg(test)]
pub const RUNTIME_TOKEN_ISSUER: &str = "arkhe-provenance-mcp";
#[cfg(test)]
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

/// Claims legado de credencial delegada (isolado exclusivamente em `#[cfg(test)]`).
#[cfg(test)]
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

#[cfg(test)]
#[derive(Debug, Deserialize)]
struct TokenExchangeResponse {
    access_token: String,
    #[serde(default)]
    tenant_id: Option<String>,
}

/// Provedor legado de credenciais delegadas (isolado exclusivamente em `#[cfg(test)]`).
#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

/// Verifica um token delegado legado HMAC-SHA256 (isolado exclusivamente em `#[cfg(test)]`).
#[cfg(test)]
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
enum RuntimeClientTransport {
    /// Transporte canônico sobre `arkhe_runtime_client::ArkheRuntimeClient` com token Bearer estático.
    ///
    /// **Isolamento de rede obrigatório**: o uso de token Bearer estático compartilhado
    /// (`ARKHE_API_TOKEN` / `ARKHE_RUNTIME_TOKEN`) exige isolamento em rede privada
    /// (VPC/mesh interno ou loopback) até a adoção futura de tokens delegados ou mTLS ponta a ponta.
    StaticSdk(arkhe_runtime_client::ArkheRuntimeClient),
    #[cfg(test)]
    LegacyDelegated {
        credentials: RuntimeCredentialProvider,
        http: Client,
    },
}

#[derive(Debug, Clone)]
pub struct HttpRuntimeEvidenceClient {
    base_url: String,
    transport: RuntimeClientTransport,
}

impl HttpRuntimeEvidenceClient {
    /// Cria um cliente consolidado sobre `arkhe_runtime_client::ArkheRuntimeClient`
    /// autenticado com token Bearer estático (`ARKHE_API_TOKEN` / `ARKHE_RUNTIME_TOKEN`).
    ///
    /// **Isolamento de rede obrigatório**: o token estático compartilhado exige rede privada
    /// isolada até a adoção de tokens delegados ou mTLS ponta a ponta.
    pub fn with_static_token(
        base_url: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self, RuntimeEvidenceError> {
        let base_url = base_url.into().trim().trim_end_matches('/').to_string();
        if base_url.is_empty() {
            return Err(RuntimeEvidenceError::Http(
                "ARKHE_RUNTIME_URL must not be empty".into(),
            ));
        }
        let token = token.into().trim().to_string();
        if token.is_empty() {
            return Err(RuntimeEvidenceError::DelegationConfig(
                "ARKHE_API_TOKEN / ARKHE_RUNTIME_TOKEN não pode estar vazio".into(),
            ));
        }
        let sdk = arkhe_runtime_client::ArkheRuntimeClient::with_timeout(
            base_url.clone(),
            Some(token),
            DEFAULT_RUNTIME_TIMEOUT,
        )
        .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
        Ok(Self {
            base_url,
            transport: RuntimeClientTransport::StaticSdk(sdk),
        })
    }

    #[cfg(test)]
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
            transport: RuntimeClientTransport::LegacyDelegated { credentials, http },
        })
    }

    #[cfg(test)]
    pub fn with_delegation_key(
        base_url: impl Into<String>,
        signing_key: impl Into<Vec<u8>>,
    ) -> Result<Self, RuntimeEvidenceError> {
        Self::new(
            base_url,
            RuntimeCredentialProvider::signed_delegation(signing_key)?,
        )
    }

    #[cfg(test)]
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
}

fn map_sdk_error(
    err: arkhe_runtime_client::RuntimeClientError,
    not_found_label: String,
) -> RuntimeEvidenceError {
    match err {
        arkhe_runtime_client::RuntimeClientError::InvalidBaseUrl => {
            RuntimeEvidenceError::Http("ARKHE_RUNTIME_URL must not be empty".into())
        }
        arkhe_runtime_client::RuntimeClientError::InvalidDigest(msg) => {
            RuntimeEvidenceError::InvalidDigest(msg)
        }
        arkhe_runtime_client::RuntimeClientError::Transport { source, .. } => {
            RuntimeEvidenceError::Http(source.to_string())
        }
        arkhe_runtime_client::RuntimeClientError::HttpStatus { status, body } => match status {
            401 | 403 => RuntimeEvidenceError::Unauthorized,
            404 => RuntimeEvidenceError::NotFound(not_found_label),
            _ => RuntimeEvidenceError::UnexpectedStatus { status, body },
        },
        arkhe_runtime_client::RuntimeClientError::InvalidResponse(msg) => {
            RuntimeEvidenceError::InvalidResponse(msg)
        }
    }
}

fn decode_object_payload(bytes: &[u8]) -> serde_json::Value {
    if let Ok(json_val) = serde_json::from_slice::<serde_json::Value>(bytes) {
        return json_val;
    }
    serde_json::json!({
        "encoding": "canonical_bytes_hex",
        "byte_len": bytes.len(),
        "canonical_bytes_hex": hex::encode(bytes),
    })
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
        if tenant_id.trim().is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        let normalized = normalize_digest_hex(digest)?;
        match &self.transport {
            RuntimeClientTransport::StaticSdk(sdk) => {
                let envelope = sdk
                    .get_evidence(&normalized)
                    .await
                    .map_err(|err| map_sdk_error(err, normalized.clone()))?;
                let raw = serde_json::to_value(&envelope)
                    .map_err(|e| RuntimeEvidenceError::InvalidResponse(e.to_string()))?;
                Ok(RuntimeEvidenceEnvelope {
                    record_hash: envelope.record_hash.to_hex(),
                    kind: envelope.kind,
                    subject: Some(serde_json::Value::String(envelope.subject.to_hex())),
                    payload_digest: Some(serde_json::Value::String(
                        envelope.payload_digest.to_hex(),
                    )),
                    policy_digest: envelope
                        .policy_digest
                        .map(|d| serde_json::Value::String(d.to_hex())),
                    causal_parents: envelope
                        .causal_parents
                        .into_iter()
                        .map(|d| serde_json::Value::String(d.to_hex()))
                        .collect(),
                    raw,
                })
            }
            #[cfg(test)]
            RuntimeClientTransport::LegacyDelegated { credentials, http } => {
                let url = format!("{}/v1/evidence/{normalized}", self.base_url);
                let delegated_token = credentials.credential_for_tenant(tenant_id).await?;
                let resp = http
                    .get(&url)
                    .bearer_auth(delegated_token)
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
        }
    }

    async fn get_object(
        &self,
        tenant_id: &str,
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError> {
        if tenant_id.trim().is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        let kind = validate_object_kind(kind)?;
        let normalized = normalize_digest_hex(digest)?;
        match &self.transport {
            RuntimeClientTransport::StaticSdk(sdk) => {
                let bytes = sdk
                    .get_object(kind, &normalized)
                    .await
                    .map_err(|err| map_sdk_error(err, format!("{kind}/{normalized}")))?;
                Ok(RuntimeObjectRecord {
                    kind: kind.to_string(),
                    digest: normalized,
                    payload: decode_object_payload(&bytes),
                })
            }
            #[cfg(test)]
            RuntimeClientTransport::LegacyDelegated { credentials, http } => {
                let url = format!("{}/v1/objects/{kind}/{normalized}", self.base_url);
                let delegated_token = credentials.credential_for_tenant(tenant_id).await?;
                let resp = http
                    .get(&url)
                    .bearer_auth(delegated_token)
                    .send()
                    .await
                    .map_err(|e| RuntimeEvidenceError::Http(e.to_string()))?;
                let status = resp.status();
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(RuntimeEvidenceError::Unauthorized);
                }
                if status.as_u16() == 404 {
                    return Err(RuntimeEvidenceError::NotFound(format!(
                        "{kind}/{normalized}"
                    )));
                }
                if !status.is_success() {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(RuntimeEvidenceError::UnexpectedStatus {
                        status: status.as_u16(),
                        body,
                    });
                }
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| RuntimeEvidenceError::InvalidResponse(e.to_string()))?;
                Ok(RuntimeObjectRecord {
                    kind: kind.to_string(),
                    digest: normalized,
                    payload: decode_object_payload(&bytes),
                })
            }
        }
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
    async fn static_token_contract_fetches_evidence_and_canonical_object_bytes() {
        let expected_digest = "c".repeat(64);
        let expected_ev = expected_digest.clone();
        let expected_obj = expected_digest.clone();
        let canonical_bytes: Vec<u8> = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02, 0x03];
        let canonical_bytes_clone = canonical_bytes.clone();

        let app = Router::new()
            .route(
                "/v1/evidence/{digest}",
                get(move |headers: HeaderMap, Path(digest): Path<String>| {
                    let expected = expected_ev.clone();
                    async move {
                        let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
                        if auth != Some("Bearer static-runtime-token") {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({"error": "unauthorized"})),
                            );
                        }
                        if digest != expected {
                            return (StatusCode::NOT_FOUND, Json(json!({"error": "missing"})));
                        }
                        let digest32 = arkhe_runtime_client::Digest32([0xCC; 32]);
                        let envelope = arkhe_runtime_client::EvidenceEnvelope {
                            record_hash: digest32,
                            kind: "WorkIntent".into(),
                            subject: digest32,
                            payload_digest: digest32,
                            policy_digest: None,
                            causal_parents: vec![],
                        };
                        (
                            StatusCode::OK,
                            Json(serde_json::to_value(envelope).unwrap()),
                        )
                    }
                }),
            )
            .route(
                "/v1/objects/{kind}/{digest}",
                get(
                    move |headers: HeaderMap, Path((kind, digest)): Path<(String, String)>| {
                        let expected = expected_obj.clone();
                        let bytes = canonical_bytes_clone.clone();
                        async move {
                            let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
                            if auth != Some("Bearer static-runtime-token") {
                                return (StatusCode::UNAUTHORIZED, Vec::new());
                            }
                            if kind != "WorkIntent" || digest != expected {
                                return (StatusCode::NOT_FOUND, Vec::new());
                            }
                            (StatusCode::OK, bytes)
                        }
                    },
                ),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let sdk = arkhe_runtime_client::ArkheRuntimeClient::new(
            format!("http://{addr}"),
            Some("static-runtime-token".to_string()),
        )
        .unwrap();

        let ev = sdk.get_evidence(&expected_digest).await.unwrap();
        assert_eq!(ev.record_hash.to_hex(), expected_digest);
        assert_eq!(ev.kind, "WorkIntent");

        let raw = sdk
            .get_object("WorkIntent", &expected_digest)
            .await
            .unwrap();
        assert_eq!(raw, canonical_bytes);

        server.abort();
    }

    #[tokio::test]
    async fn provenance_mcp_fetches_object_bytes_with_static_token() {
        let expected_digest = "d".repeat(64);
        let expected_obj = expected_digest.clone();
        // Bytes canônicos binários (não JSON) como retornados por GET /v1/objects/{kind}/{digest}.
        let canonical_bytes: Vec<u8> = vec![0x00, 0xFF, 0x10, 0x42, 0x99, 0xAB, 0xCD];
        let canonical_bytes_clone = canonical_bytes.clone();

        let app = Router::new().route(
            "/v1/objects/{kind}/{digest}",
            get(
                move |headers: HeaderMap, Path((kind, digest)): Path<(String, String)>| {
                    let expected = expected_obj.clone();
                    let bytes = canonical_bytes_clone.clone();
                    async move {
                        let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
                        if auth != Some("Bearer arkhe-static-shared-token") {
                            return (StatusCode::UNAUTHORIZED, Vec::new());
                        }
                        if kind != "WorkIntent" || digest != expected {
                            return (StatusCode::NOT_FOUND, Vec::new());
                        }
                        (StatusCode::OK, bytes)
                    }
                },
            ),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = HttpRuntimeEvidenceClient::with_static_token(
            format!("http://{addr}"),
            "arkhe-static-shared-token",
        )
        .unwrap();

        let obj = client
            .get_object("tenant-alpha", "WorkIntent", &expected_digest)
            .await
            .unwrap();
        assert_eq!(obj.kind, "WorkIntent");
        assert_eq!(obj.digest, expected_digest);
        assert_eq!(obj.payload["encoding"], "canonical_bytes_hex");
        assert_eq!(obj.payload["byte_len"], canonical_bytes.len());
        assert_eq!(
            obj.payload["canonical_bytes_hex"],
            hex::encode(&canonical_bytes)
        );

        // Token inválido retorna Unauthorized
        let bad_client =
            HttpRuntimeEvidenceClient::with_static_token(format!("http://{addr}"), "wrong-token")
                .unwrap();
        assert!(matches!(
            bad_client
                .get_object("tenant-alpha", "WorkIntent", &expected_digest)
                .await,
            Err(RuntimeEvidenceError::Unauthorized)
        ));

        // tenant_id vazio falha fechado localmente
        assert!(matches!(
            client
                .get_object("   ", "WorkIntent", &expected_digest)
                .await,
            Err(RuntimeEvidenceError::Unauthorized)
        ));

        server.abort();
    }
}
