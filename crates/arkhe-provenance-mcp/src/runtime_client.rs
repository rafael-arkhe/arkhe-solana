use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

pub const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(10);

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

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait RuntimeEvidencePort: Send + Sync {
    fn is_enabled(&self) -> bool;

    async fn get_evidence(
        &self,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError>;

    async fn get_object(
        &self,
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
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        Err(RuntimeEvidenceError::NotFound(format!(
            "ARKHE_RUNTIME_URL not configured (digest={digest})"
        )))
    }

    async fn get_object(
        &self,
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
    bearer_token: Option<String>,
    http: Client,
}

impl HttpRuntimeEvidenceClient {
    pub fn new(
        base_url: impl Into<String>,
        bearer_token: Option<String>,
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
            bearer_token: bearer_token.filter(|s| !s.trim().is_empty()),
            http,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn attach_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(token) = &self.bearer_token {
            req.bearer_auth(token)
        } else {
            req
        }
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
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        let normalized = normalize_digest_hex(digest)?;
        let url = format!("{}/v1/evidence/{normalized}", self.base_url);
        let resp = self
            .attach_auth(self.http.get(&url))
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
        kind: &str,
        digest: &str,
    ) -> Result<RuntimeObjectRecord, RuntimeEvidenceError> {
        let kind = validate_object_kind(kind)?;
        let normalized = normalize_digest_hex(digest)?;
        let url = format!("{}/v1/objects/{kind}/{normalized}", self.base_url);
        let resp = self
            .attach_auth(self.http.get(&url))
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
    async fn http_runtime_client_fetches_evidence_and_objects_with_bearer_auth() {
        let expected_digest = "a".repeat(64);
        let expected_ev = expected_digest.clone();
        let expected_obj = expected_digest.clone();

        let app = Router::new()
            .route(
                "/v1/evidence/{digest}",
                get(move |headers: HeaderMap, Path(digest): Path<String>| {
                    let expected = expected_ev.clone();
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if auth != "Bearer runtime-secret" {
                            return (StatusCode::UNAUTHORIZED, Json(json!({"error": "denied"})));
                        }
                        if digest != expected {
                            return (StatusCode::NOT_FOUND, Json(json!({"error": "missing"})));
                        }
                        (
                            StatusCode::OK,
                            Json(json!({
                                "record_hash": digest,
                                "kind": "work-authorization",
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
                        async move {
                            let auth = headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("");
                            if auth != "Bearer runtime-secret" {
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

        let client =
            HttpRuntimeEvidenceClient::new(format!("http://{addr}"), Some("runtime-secret".into()))
                .unwrap();

        let env = client.get_evidence(&expected_digest).await.unwrap();
        assert_eq!(env.record_hash, expected_digest);
        assert_eq!(env.kind, "work-authorization");
        assert_eq!(env.causal_parents.len(), 1);

        let obj = client
            .get_object("work-intent", &expected_digest)
            .await
            .unwrap();
        assert_eq!(obj.kind, "work-intent");
        assert_eq!(obj.digest, expected_digest);
        assert_eq!(obj.payload["intent"], "Publish");

        assert!(matches!(
            client.get_evidence("not-hex").await,
            Err(RuntimeEvidenceError::InvalidDigest(_))
        ));

        let unauth_client = HttpRuntimeEvidenceClient::new(format!("http://{addr}"), None).unwrap();
        assert!(matches!(
            unauth_client.get_evidence(&expected_digest).await,
            Err(RuntimeEvidenceError::Unauthorized)
        ));

        server.abort();
    }
}
