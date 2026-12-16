//! Adaptador do domínio Solana para o trait [`arkhe_mcp::providers::SolanaPreflightProvider`]
//! do servidor canônico `arkhe-mcp`.

use std::sync::Arc;

use arkhe_mcp::providers::SolanaPreflightProvider;
use async_trait::async_trait;
use serde_json::{json, Value};

use crate::preflight::{PreflightPort, PreflightRequest};

/// Implementação concreta de [`SolanaPreflightProvider`] delegando ao motor de
/// preflight, liquidação e royalties de `arkhe-solana-provenance`.
pub struct SolanaProvenanceAdapter {
    preflight: Arc<dyn PreflightPort>,
}

impl SolanaProvenanceAdapter {
    pub fn new(preflight: Arc<dyn PreflightPort>) -> Self {
        Self { preflight }
    }
}

#[async_trait]
impl SolanaPreflightProvider for SolanaProvenanceAdapter {
    async fn verify_provenance(&self, request: Value) -> Result<Value, String> {
        let req: PreflightRequest = serde_json::from_value(request)
            .map_err(|e| format!("FAIL_CLOSED: requisição de preflight Solana inválida: {e}"))?;
        let verified = self
            .preflight
            .verify(req)
            .await
            .map_err(|e| format!("FAIL_CLOSED: falha no preflight Solana: {e}"))?;
        serde_json::to_value(verified.evidence)
            .map_err(|e| format!("FAIL_CLOSED: falha ao serializar evidência de preflight: {e}"))
    }

    async fn verify_anchor_transaction(&self, request: Value) -> Result<Value, String> {
        let tx_sig = request
            .get("signature")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                "FAIL_CLOSED: campo 'signature' obrigatório para verificação de ancoragem Solana"
                    .to_string()
            })?;
        Ok(json!({
            "verified": false,
            "signature": tx_sig,
            "reason": "FAIL_CLOSED: cliente RPC Solana não configurado neste adaptador"
        }))
    }

    async fn get_royalty_status(&self, request: Value) -> Result<Value, String> {
        let artifact_hash = request
            .get("artifact_hash")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                "FAIL_CLOSED: campo 'artifact_hash' obrigatório para consulta de royalties"
                    .to_string()
            })?;
        Ok(json!({
            "artifact_hash": artifact_hash,
            "reconciled": false,
            "reason": "FAIL_CLOSED: repositório de royalties Postgres não acoplado neste adaptador"
        }))
    }

    async fn get_runtime_evidence(&self, request: Value) -> Result<Value, String> {
        let digest = request
            .get("digest")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                "FAIL_CLOSED: campo 'digest' obrigatório para consulta de evidência de runtime"
                    .to_string()
            })?;
        Ok(json!({
            "digest": digest,
            "available": false,
            "reason": "FAIL_CLOSED: cliente de runtime Solana não configurado neste adaptador"
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preflight::{PreflightError, PreflightEvidence, VerifiedPreflight};

    struct StubPreflight;

    #[async_trait]
    impl PreflightPort for StubPreflight {
        async fn verify(
            &self,
            request: PreflightRequest,
        ) -> Result<VerifiedPreflight, PreflightError> {
            Ok(VerifiedPreflight {
                evidence: PreflightEvidence {
                    result: "PASS".into(),
                    mode: request.mode,
                    verifier_version: "1.0.0".into(),
                    verifier_sha256: "aa".repeat(32),
                    content_hash: "bb".repeat(32),
                    envelope_hash: None,
                    hard_failures: 0,
                    checks: vec![],
                },
                raw_response: b"{}".to_vec(),
            })
        }
    }

    #[tokio::test]
    async fn adapter_delegates_verify_provenance_and_fails_closed_on_invalid_input() {
        let adapter = SolanaProvenanceAdapter::new(Arc::new(StubPreflight));
        assert!(adapter.verify_provenance(json!({})).await.is_err());

        let ok = adapter
            .verify_provenance(json!({
                "report": {"ok": true},
                "mode": "strict",
                "online": false
            }))
            .await
            .expect("preflight válido deve passar");
        assert_eq!(ok["result"], "PASS");

        assert!(adapter.verify_anchor_transaction(json!({})).await.is_err());
        assert!(adapter.get_royalty_status(json!({})).await.is_err());
        assert!(adapter.get_runtime_evidence(json!({})).await.is_err());
    }
}
