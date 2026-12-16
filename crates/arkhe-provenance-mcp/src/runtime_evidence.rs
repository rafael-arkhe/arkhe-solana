//! Tipos de referência cruzada entre eventos de uso locais (`usage_events`) e
//! recibos de evidência consultados via [`crate::runtime_client::HttpRuntimeEvidenceClient`].

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Referência cruzada na tabela local `usage_events` pelo `evidence_hash`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEventReference {
    pub request_id: Uuid,
    pub domain_outcome: String,
    pub execution_status: String,
}
