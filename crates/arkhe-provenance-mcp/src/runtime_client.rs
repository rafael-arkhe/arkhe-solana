use arkhe_runtime_client::{
    validate_object_kind as sdk_validate_object_kind, ArkheRuntimeClient,
    DelegatedRuntimeTokenClaims as SdkDelegatedClaims, RuntimeClientError,
    RuntimeCredentialProvider as SdkCredentialProvider,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

pub const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_DELEGATED_TOKEN_TTL_SECS: i64 = 60;
pub const RUNTIME_TOKEN_AUDIENCE: &str = arkhe_runtime_client::RUNTIME_TOKEN_AUDIENCE;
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
    /// Bytes canônicos brutos retornados por `GET /v1/objects/{kind}/{digest}`.
    #[serde(default)]
    pub canonical_bytes: Vec<u8>,
    /// Visão JSON opcional quando `canonical_bytes` contém UTF-8 JSON válido.
    #[serde(default)]
    pub payload: serde_json::Value,
}

/// Claims embedded in a short-lived, tenant-scoped delegated credential presented to `arkhe-runtime`.
pub type DelegatedRuntimeTokenClaims = SdkDelegatedClaims;

/// Per-request credential provider that mints or exchanges a tenant-scoped token for `arkhe-runtime`.
/// Shared static service tokens (`ARKHE_RUNTIME_TOKEN`) are intentionally unsupported.
#[derive(Clone, Debug)]
pub struct RuntimeCredentialProvider {
    inner: SdkCredentialProvider,
}

impl RuntimeCredentialProvider {
    pub fn signed_delegation(
        signing_key: impl Into<Vec<u8>>,
    ) -> Result<Self, RuntimeEvidenceError> {
        let inner = SdkCredentialProvider::signed_delegation_with_metadata(
            signing_key,
            RUNTIME_TOKEN_ISSUER,
            RUNTIME_EVIDENCE_READ_SCOPE,
            DEFAULT_DELEGATED_TOKEN_TTL_SECS,
        )
        .map_err(|e| RuntimeEvidenceError::DelegationConfig(e.to_string()))?;
        Ok(Self { inner })
    }

    pub fn token_exchange(exchange_url: impl Into<String>) -> Result<Self, RuntimeEvidenceError> {
        let inner = SdkCredentialProvider::token_exchange_with_scope(
            exchange_url,
            RUNTIME_EVIDENCE_READ_SCOPE,
        )
        .map_err(|e| RuntimeEvidenceError::DelegationConfig(e.to_string()))?;
        Ok(Self { inner })
    }

    pub async fn credential_for_tenant(
        &self,
        tenant_id: &str,
    ) -> Result<String, RuntimeEvidenceError> {
        let tenant_id = tenant_id.trim();
        if tenant_id.is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        self.inner
            .credential_for_tenant(tenant_id)
            .await
            .map_err(map_sdk_error)?
            .ok_or(RuntimeEvidenceError::Unauthorized)
    }

    fn into_sdk(self) -> SdkCredentialProvider {
        self.inner
    }
}

pub fn sign_delegated_runtime_token(
    claims: &DelegatedRuntimeTokenClaims,
    signing_key: &[u8],
) -> Result<String, RuntimeEvidenceError> {
    arkhe_runtime_client::sign_delegated_runtime_token(claims, signing_key)
        .map_err(|e| RuntimeEvidenceError::DelegationConfig(e.to_string()))
}

/// Verifies a delegated tenant-scoped bearer token minted by `arkhe-provenance-mcp` for `arkhe-runtime`.
pub fn verify_delegated_runtime_token(
    token: &str,
    signing_key: &[u8],
    now_unix: i64,
) -> Result<DelegatedRuntimeTokenClaims, RuntimeEvidenceError> {
    arkhe_runtime_client::verify_delegated_runtime_token(token, signing_key, now_unix)
        .map_err(|_| RuntimeEvidenceError::Unauthorized)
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

/// Adaptador de `arkhe-provenance-mcp` sobre o SDK canônico [`ArkheRuntimeClient`].
#[derive(Debug, Clone)]
pub struct HttpRuntimeEvidenceClient {
    base_url: String,
    sdk: ArkheRuntimeClient,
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
        let sdk = ArkheRuntimeClient::with_credentials_and_timeout(
            base_url.clone(),
            credentials.into_sdk(),
            RUNTIME_TOKEN_ISSUER,
            DEFAULT_RUNTIME_TIMEOUT,
        )
        .map_err(map_sdk_error)?;
        Ok(Self { base_url, sdk })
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

fn validate_object_kind(kind: &str) -> Result<&'static str, RuntimeEvidenceError> {
    sdk_validate_object_kind(kind).map_err(|e| RuntimeEvidenceError::InvalidKind(e.to_string()))
}

fn map_sdk_error(err: RuntimeClientError) -> RuntimeEvidenceError {
    match err {
        RuntimeClientError::InvalidBaseUrl => {
            RuntimeEvidenceError::Http("ARKHE_RUNTIME_URL must not be empty".into())
        }
        RuntimeClientError::InvalidDigest(msg) => RuntimeEvidenceError::InvalidDigest(msg),
        RuntimeClientError::InvalidObjectKind(msg) => RuntimeEvidenceError::InvalidKind(msg),
        RuntimeClientError::CredentialError(msg) => RuntimeEvidenceError::DelegationConfig(msg),
        RuntimeClientError::Unauthorized(_) => RuntimeEvidenceError::Unauthorized,
        RuntimeClientError::Transport { source, .. } => {
            RuntimeEvidenceError::Http(source.to_string())
        }
        RuntimeClientError::HttpStatus {
            status: 401 | 403, ..
        } => RuntimeEvidenceError::Unauthorized,
        RuntimeClientError::HttpStatus { status: 404, body } => {
            RuntimeEvidenceError::NotFound(body)
        }
        RuntimeClientError::HttpStatus { status, body } => {
            RuntimeEvidenceError::UnexpectedStatus { status, body }
        }
        RuntimeClientError::InvalidResponse(msg) => RuntimeEvidenceError::InvalidResponse(msg),
    }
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
        let tenant = tenant_id.trim();
        if tenant.is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        let normalized = normalize_digest_hex(digest)?;
        let raw = self
            .sdk
            .get_evidence_value_for_actor(tenant, &normalized)
            .await
            .map_err(|err| match err {
                RuntimeClientError::HttpStatus { status: 404, .. } => {
                    RuntimeEvidenceError::NotFound(normalized.clone())
                }
                other => map_sdk_error(other),
            })?;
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
        let tenant = tenant_id.trim();
        if tenant.is_empty() {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        let canonical_kind = validate_object_kind(kind)?;
        let normalized = normalize_digest_hex(digest)?;
        let canonical_bytes = self
            .sdk
            .get_canonical_object_for_actor(tenant, canonical_kind, &normalized)
            .await
            .map_err(|err| match err {
                RuntimeClientError::HttpStatus { status: 404, .. } => {
                    RuntimeEvidenceError::NotFound(format!("{canonical_kind}/{normalized}"))
                }
                other => map_sdk_error(other),
            })?;
        let payload = serde_json::from_slice::<serde_json::Value>(&canonical_bytes)
            .unwrap_or(serde_json::Value::Null);
        Ok(RuntimeObjectRecord {
            kind: canonical_kind.to_string(),
            digest: normalized,
            canonical_bytes,
            payload,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Bytes,
        extract::Path,
        http::{HeaderMap, StatusCode},
        routing::get,
        Json, Router,
    };
    use chrono::Utc;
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
                            if digest != expected || kind != "WorkIntent" {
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
            .get_object("tenant-alpha", "WorkIntent", &expected_digest)
            .await
            .unwrap();
        assert_eq!(obj.kind, "WorkIntent");
        assert_eq!(obj.digest, expected_digest);
        assert_eq!(obj.payload["intent"], "Publish");
        assert!(!obj.canonical_bytes.is_empty());

        // Non-canonical kind is rejected fail-closed locally
        assert!(matches!(
            client
                .get_object("tenant-alpha", "work-intent", &expected_digest)
                .await,
            Err(RuntimeEvidenceError::InvalidKind(_))
        ));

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
    async fn provenance_mcp_reads_canonical_object_bytes() {
        let digest = "c".repeat(64);
        let expected_digest = digest.clone();
        let delegation_key = b"provenance-canonical-bytes-key-32b".to_vec();
        let server_key = delegation_key.clone();
        // Bytes canônicos binários (não-JSON) simulando serialização canônica do arkhe-runtime.
        let raw_canonical: Vec<u8> = vec![0x00, 0x01, 0xA5, 0x5A, 0xDE, 0xAD, 0xBE, 0xEF];
        let raw_for_server = raw_canonical.clone();

        let app = Router::new().route(
            "/v1/objects/{kind}/{digest}",
            get(
                move |headers: HeaderMap, Path((kind, d)): Path<(String, String)>| {
                    let key = server_key.clone();
                    let exp = expected_digest.clone();
                    let bytes = raw_for_server.clone();
                    async move {
                        let token = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.strip_prefix("Bearer "))
                            .unwrap_or("");
                        let claims =
                            verify_delegated_runtime_token(token, &key, Utc::now().timestamp())
                                .expect("token HMAC delegado deve ser válido");
                        assert_eq!(claims.tenant_id, "tenant-provenance");
                        assert_eq!(kind, "WorkerExecutionRecord");
                        assert_eq!(d, exp);
                        (StatusCode::OK, Bytes::from(bytes))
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

        let record = client
            .get_object("tenant-provenance", "WorkerExecutionRecord", &digest)
            .await
            .expect("leitura de bytes canônicos deve suceder sem exigir JSON");
        assert_eq!(record.kind, "WorkerExecutionRecord");
        assert_eq!(record.digest, digest);
        assert_eq!(record.canonical_bytes, raw_canonical);

        // Qualquer tipo fora dos 5 CamelCase canônicos deve falhar fechado
        assert!(matches!(
            client
                .get_object("tenant-provenance", "receipt", &digest)
                .await,
            Err(RuntimeEvidenceError::InvalidKind(_))
        ));

        server.abort();
    }

    #[tokio::test]
    async fn get_object_decodes_canonical_bytes_for_five_camelcase_kinds() {
        let digest = "d".repeat(64);
        let expected_digest = digest.clone();
        let delegation_key = b"provenance-five-kinds-secret-32b".to_vec();
        let server_key = delegation_key.clone();

        let app = Router::new().route(
            "/v1/objects/{kind}/{digest}",
            get(
                move |headers: HeaderMap, Path((kind, d)): Path<(String, String)>| {
                    let key = server_key.clone();
                    let exp = expected_digest.clone();
                    async move {
                        let token = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.strip_prefix("Bearer "))
                            .unwrap_or("");
                        let claims =
                            verify_delegated_runtime_token(token, &key, Utc::now().timestamp())
                                .expect("token HMAC delegado deve ser válido");
                        assert_eq!(claims.tenant_id, "tenant-canonical-5");
                        assert_eq!(d, exp);
                        let mut payload = vec![0x00, 0xFF, 0xA5];
                        payload.extend_from_slice(kind.as_bytes());
                        (StatusCode::OK, Bytes::from(payload))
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

        let five_kinds = [
            "WorkIntent",
            "WorkerExecutionRecord",
            "CalibrationPrediction",
            "CalibrationOutcome",
            "CalibrationReport",
        ];

        for kind in five_kinds {
            let record = client
                .get_object("tenant-canonical-5", kind, &digest)
                .await
                .unwrap_or_else(|e| panic!("tipo canônico {kind} deve decodificar bytes: {e}"));
            assert_eq!(record.kind, kind);
            assert_eq!(record.digest, digest);
            let mut expected_bytes = vec![0x00, 0xFF, 0xA5];
            expected_bytes.extend_from_slice(kind.as_bytes());
            assert_eq!(record.canonical_bytes, expected_bytes);
        }

        // Qualquer tipo fora dos 5 tipos CamelCase falha fechado
        for invalid in ["work-intent", "ExecutionReceipt", "unknown"] {
            assert!(matches!(
                client
                    .get_object("tenant-canonical-5", invalid, &digest)
                    .await,
                Err(RuntimeEvidenceError::InvalidKind(_))
            ));
        }

        server.abort();
    }

    #[test]
    fn verify_delegated_runtime_token_enforces_ttl_skew_and_required_claims() {
        let key = b"provenance-delegated-token-hardening-key";
        let now = 1_700_000_030_i64;
        let base_claims = DelegatedRuntimeTokenClaims {
            iss: RUNTIME_TOKEN_ISSUER.into(),
            aud: RUNTIME_TOKEN_AUDIENCE.into(),
            tenant_id: "tenant-hardened".into(),
            scope: RUNTIME_EVIDENCE_READ_SCOPE.into(),
            iat: now,
            exp: now + 300,
            jti: "jti-hardened-1".into(),
        };

        // Limite superior válido: TTL == 300s e iat dentro da tolerância de 30s
        let valid_token = sign_delegated_runtime_token(&base_claims, key).unwrap();
        let verified = verify_delegated_runtime_token(&valid_token, key, now).unwrap();
        assert_eq!(verified, base_claims);

        let max_skew_claims = DelegatedRuntimeTokenClaims {
            iat: now + 30,
            exp: now + 90,
            ..base_claims.clone()
        };
        let max_skew_token = sign_delegated_runtime_token(&max_skew_claims, key).unwrap();
        assert!(verify_delegated_runtime_token(&max_skew_token, key, now).is_ok());

        // Casos negativos que devem falhar fechado
        let invalid_cases = [
            (
                "TTL > 300s",
                DelegatedRuntimeTokenClaims {
                    iat: now,
                    exp: now + 301,
                    ..base_claims.clone()
                },
            ),
            (
                "iat skew > 30s",
                DelegatedRuntimeTokenClaims {
                    iat: now + 31,
                    exp: now + 91,
                    ..base_claims.clone()
                },
            ),
            (
                "iss vazio",
                DelegatedRuntimeTokenClaims {
                    iss: "   ".into(),
                    ..base_claims.clone()
                },
            ),
            (
                "jti vazio",
                DelegatedRuntimeTokenClaims {
                    jti: "".into(),
                    ..base_claims.clone()
                },
            ),
            (
                "scope vazio",
                DelegatedRuntimeTokenClaims {
                    scope: " \t ".into(),
                    ..base_claims.clone()
                },
            ),
        ];

        for (label, bad_claims) in invalid_cases {
            let token = sign_delegated_runtime_token(&bad_claims, key).unwrap();
            assert!(
                matches!(
                    verify_delegated_runtime_token(&token, key, now),
                    Err(RuntimeEvidenceError::Unauthorized)
                ),
                "caso inválido '{label}' deveria falhar fechado com Unauthorized"
            );
        }
    }
}
