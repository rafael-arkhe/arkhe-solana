//! Cliente HTTP opcional e desacoplado para consulta de recibos de evidência
//! no `arkhe-runtime` (`GET /v1/evidence/{digest}`).
//!
//! Este módulo evita qualquer acoplamento com crates internos do repositório
//! `arkhe-chain`, consumindo apenas o contrato JSON estável da API HTTP.

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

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
