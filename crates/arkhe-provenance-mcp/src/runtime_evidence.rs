//! Tipos compartilhados de referência cruzada de evidências de uso no `arkhe-provenance-mcp`.
//!
//! O cliente HTTP duplicado anteriormente mantido neste módulo foi removido e consolidado
//! em [`crate::runtime_client::HttpRuntimeEvidenceClient`], construído diretamente sobre
//! o SDK oficial `arkhe-runtime-client` com autenticação via token Bearer estático
//! (`ARKHE_API_TOKEN` / `ARKHE_RUNTIME_TOKEN`).
//!
//! **Isolamento de rede obrigatório**: o uso de token Bearer estático compartilhado exige
//! isolamento em rede privada até a adoção futura de tokens delegados ou mTLS ponta a ponta.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Referência cruzada na tabela local `usage_events` pelo `evidence_hash`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEventReference {
    pub request_id: Uuid,
    pub domain_outcome: String,
    pub execution_status: String,
}
