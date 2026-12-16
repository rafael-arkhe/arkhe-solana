//! Cliente HTTP opcional e desacoplado para consulta de recibos de evidência
//! no `arkhe-runtime` (`GET /v1/evidence/{digest}`).
//!
//! Este módulo evita qualquer acoplamento com crates internos do repositório
//! `arkhe-chain`, consumindo apenas o contrato JSON estável da API HTTP.

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

/// Envelope de evidência retornado por `GET /v1/evidence/{digest}` no `arkhe-runtime`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeEvidenceEnvelope {
    /// Hash/digest do registro no WormGraph (64 caracteres hexadecimais).
    #[serde(default)]
    pub record_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merkle_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formal_verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// Campos adicionais preservados para auditoria sem acoplar o DTO a versões internas.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Referência cruzada na tabela local `usage_events` pelo `evidence_hash`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEventReference {
    pub request_id: Uuid,
    pub domain_outcome: String,
    pub execution_status: String,
}

/// Parâmetros da ferramenta MCP `verify_runtime_evidence`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct VerifyRuntimeEvidenceRequest {
    /// Digest BLAKE3 em hexadecimal (64 caracteres) da evidência a verificar no `arkhe-runtime`.
    pub digest: String,
}

/// Resposta da ferramenta MCP `verify_runtime_evidence`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyRuntimeEvidenceResponse {
    pub digest: String,
    pub verified: bool,
    pub envelope: RuntimeEvidenceEnvelope,
    pub usage_event_matched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_event: Option<UsageEventReference>,
}

/// Erros de consulta ao endpoint de evidências do `arkhe-runtime`.
#[derive(Debug, Error)]
pub enum RuntimeEvidenceError {
    #[error("ARKHE_RUNTIME_URL não configurado; consulta de evidências no runtime desabilitada")]
    Unconfigured,
    #[error("digest de evidência inválido (esperado 64 caracteres hexadecimais): {0}")]
    InvalidDigest(String),
    #[error("evidência não encontrada no arkhe-runtime para o digest {0}")]
    NotFound(String),
    #[error("autenticação rejeitada pelo arkhe-runtime (verifique ARKHE_RUNTIME_TOKEN)")]
    Unauthorized,
    #[error("falha na comunicação HTTP com o arkhe-runtime: {0}")]
    Http(String),
}

/// Valida e normaliza um digest hexadecimal de 64 caracteres (BLAKE3 / SHA-256).
pub fn normalize_digest(raw: &str) -> Result<String, RuntimeEvidenceError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RuntimeEvidenceError::InvalidDigest(trimmed.to_string()));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Porta abstrata para consulta de evidências no `arkhe-runtime`.
#[async_trait]
pub trait RuntimeEvidencePort: Send + Sync {
    /// Busca e valida o recibo de evidência para o `digest` informado.
    async fn fetch_evidence(
        &self,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError>;

    /// Indica se o cliente está efetivamente configurado com `ARKHE_RUNTIME_URL`.
    fn is_configured(&self) -> bool;
}

/// Implementação fail-closed utilizada quando `ARKHE_RUNTIME_URL` não é informado.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnconfiguredRuntimeEvidenceClient;

#[async_trait]
impl RuntimeEvidencePort for UnconfiguredRuntimeEvidenceClient {
    async fn fetch_evidence(
        &self,
        _digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        Err(RuntimeEvidenceError::Unconfigured)
    }

    fn is_configured(&self) -> bool {
        false
    }
}

/// Cliente HTTP para `GET /v1/evidence/{digest}` no `arkhe-runtime`.
#[derive(Clone)]
pub struct HttpRuntimeEvidenceClient {
    base_url: String,
    token: Option<String>,
    client: reqwest::Client,
}

impl HttpRuntimeEvidenceClient {
    /// Cria um novo cliente HTTP apontando para `base_url` com token Bearer opcional.
    pub fn new(
        base_url: impl Into<String>,
        token: Option<String>,
    ) -> Result<Self, RuntimeEvidenceError> {
        let base_url = base_url.into().trim().trim_end_matches('/').to_string();
        if base_url.is_empty() {
            return Err(RuntimeEvidenceError::Unconfigured);
        }
        let token = token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|err| RuntimeEvidenceError::Http(err.to_string()))?;

        Ok(Self {
            base_url,
            token,
            client,
        })
    }
}

#[async_trait]
impl RuntimeEvidencePort for HttpRuntimeEvidenceClient {
    async fn fetch_evidence(
        &self,
        digest: &str,
    ) -> Result<RuntimeEvidenceEnvelope, RuntimeEvidenceError> {
        let normalized = normalize_digest(digest)?;
        let url = format!("{}/v1/evidence/{}", self.base_url, normalized);

        let mut request = self.client.get(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }

        let response = request
            .send()
            .await
            .map_err(|err| RuntimeEvidenceError::Http(err.to_string()))?;

        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(RuntimeEvidenceError::NotFound(normalized));
        }
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(RuntimeEvidenceError::Unauthorized);
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(RuntimeEvidenceError::Http(format!(
                "HTTP {}: {}",
                status.as_u16(),
                body
            )));
        }

        let mut envelope: RuntimeEvidenceEnvelope = response
            .json()
            .await
            .map_err(|err| RuntimeEvidenceError::Http(format!("JSON inválido: {err}")))?;

        if envelope.record_hash.is_empty() {
            envelope.record_hash = normalized;
        }

        Ok(envelope)
    }

    fn is_configured(&self) -> bool {
        true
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

    const SAMPLE_DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[tokio::test]
    async fn http_client_fetches_evidence_with_bearer_token() {
        let app = Router::new().route(
            "/v1/evidence/{digest}",
            get(|headers: HeaderMap, Path(digest): Path<String>| async move {
                let auth = headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok());
                if auth != Some("Bearer runtime-secret") {
                    return (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"})));
                }
                if digest != SAMPLE_DIGEST {
                    return (StatusCode::NOT_FOUND, Json(json!({"error": "not_found"})));
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "record_hash": digest,
                        "formal_verdict": "OK",
                        "merkle_root": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    })),
                )
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = HttpRuntimeEvidenceClient::new(
            format!("http://{addr}"),
            Some("runtime-secret".to_string()),
        )
        .unwrap();
        assert!(client.is_configured());

        let env = client.fetch_evidence(SAMPLE_DIGEST).await.unwrap();
        assert_eq!(env.record_hash, SAMPLE_DIGEST);
        assert_eq!(env.formal_verdict.as_deref(), Some("OK"));

        let missing = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
        assert!(matches!(
            client.fetch_evidence(missing).await,
            Err(RuntimeEvidenceError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn http_client_rejects_invalid_digest_and_unauthorized() {
        let app = Router::new().route(
            "/v1/evidence/{digest}",
            get(|| async { (StatusCode::UNAUTHORIZED, Json(json!({"error": "denied"}))) }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = HttpRuntimeEvidenceClient::new(format!("http://{addr}"), None).unwrap();
        assert!(matches!(
            client.fetch_evidence("not-a-hex-digest").await,
            Err(RuntimeEvidenceError::InvalidDigest(_))
        ));
        assert!(matches!(
            client.fetch_evidence(SAMPLE_DIGEST).await,
            Err(RuntimeEvidenceError::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn unconfigured_client_fails_closed() {
        let client = UnconfiguredRuntimeEvidenceClient;
        assert!(!client.is_configured());
        assert!(matches!(
            client.fetch_evidence(SAMPLE_DIGEST).await,
            Err(RuntimeEvidenceError::Unconfigured)
        ));
    }
}
