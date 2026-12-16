use arkhe_verify_primitives::{
    decode_fixed_hex, decode_hex, verify_ml_dsa_65_with_context_bytes,
};
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightRequest {
    pub report: serde_json::Value,
    pub mode: String,
    pub online: bool,
    pub c2pa_a: Option<String>,
    pub c2pa_b: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightEvidence {
    pub result: String,
    pub mode: String,
    pub verifier_version: String,
    pub verifier_sha256: String,
    pub content_hash: String,
    pub envelope_hash: Option<String>,
    pub hard_failures: u32,
    pub checks: Vec<PreflightCheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightCheck {
    pub id: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPreflight {
    pub evidence: PreflightEvidence,
    pub raw_response: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum PreflightError {
    #[error("preflight transport failure: {0}")]
    Transport(String),
    #[error("preflight returned malformed evidence: {0}")]
    Malformed(String),
    #[error("preflight evidence failed validation: {0}")]
    InvalidEvidence(String),
}

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait PreflightPort: Send + Sync {
    async fn verify(&self, request: PreflightRequest) -> Result<VerifiedPreflight, PreflightError>;
}

#[derive(Clone)]
pub struct HttpPreflightClient {
    client: Client,
    base_url: String,
}

impl HttpPreflightClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self, PreflightError> {
        let client = Client::builder()
            .build()
            .map_err(|e| PreflightError::Transport(e.to_string()))?;

        Ok(Self {
            client,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        })
    }
}

#[async_trait]
impl PreflightPort for HttpPreflightClient {
    async fn verify(&self, request: PreflightRequest) -> Result<VerifiedPreflight, PreflightError> {
        let response = self
            .client
            .post(format!("{}/internal/verify", self.base_url))
            .json(&request)
            .send()
            .await
            .map_err(|e| PreflightError::Transport(e.to_string()))?;

        if !response.status().is_success() {
            return Err(PreflightError::Transport(format!(
                "HTTP status {}",
                response.status()
            )));
        }

        let raw_response = response
            .bytes()
            .await
            .map_err(|e| PreflightError::Transport(e.to_string()))?
            .to_vec();

        let evidence: PreflightEvidence = serde_json::from_slice(&raw_response)
            .map_err(|e| PreflightError::Malformed(e.to_string()))?;

        validate_evidence(&request, &evidence)?;
        verify_local_primitives_on_raw_response(&raw_response, &evidence)?;

        Ok(VerifiedPreflight {
            evidence,
            raw_response,
        })
    }
}

/// Verificação local obrigatória com `arkhe-verify-primitives` antes de aceitar
/// respostas do `HttpPreflightClient`: valida digests canônicos de 32 bytes e,
/// quando o payload traz assinatura ML-DSA-65, exige verificação estrita FIPS 204.
pub fn verify_local_primitives_on_raw_response(
    raw_response: &[u8],
    evidence: &PreflightEvidence,
) -> Result<(), PreflightError> {
    let content_hash = decode_fixed_hex::<32>(&evidence.content_hash).map_err(|err| {
        PreflightError::InvalidEvidence(format!(
            "content_hash inválido na verificação local arkhe-verify-primitives: {err}"
        ))
    })?;
    decode_fixed_hex::<32>(&evidence.verifier_sha256).map_err(|err| {
        PreflightError::InvalidEvidence(format!(
            "verifier_sha256 inválido na verificação local arkhe-verify-primitives: {err}"
        ))
    })?;
    if let Some(envelope_hash) = evidence.envelope_hash.as_deref() {
        decode_fixed_hex::<32>(envelope_hash).map_err(|err| {
            PreflightError::InvalidEvidence(format!(
                "envelope_hash inválido na verificação local arkhe-verify-primitives: {err}"
            ))
        })?;
    }

    let raw_json: serde_json::Value = serde_json::from_slice(raw_response)
        .map_err(|e| PreflightError::Malformed(e.to_string()))?;

    let sig_hex = raw_json
        .get("mldsa65_signature_hex")
        .and_then(serde_json::Value::as_str);
    let pk_hex = raw_json
        .get("mldsa65_public_key_hex")
        .and_then(serde_json::Value::as_str);
    let ctx_str = raw_json
        .get("fips204_context")
        .and_then(serde_json::Value::as_str);

    if sig_hex.is_some() || pk_hex.is_some() || ctx_str.is_some() {
        let sig_bytes = decode_hex(sig_hex.ok_or_else(|| {
            PreflightError::InvalidEvidence(
                "mldsa65_signature_hex ausente no envelope PQC do preflight".into(),
            )
        })?)
        .map_err(|err| {
            PreflightError::InvalidEvidence(format!("mldsa65_signature_hex malformado: {err}"))
        })?;
        let pk_bytes = decode_hex(pk_hex.ok_or_else(|| {
            PreflightError::InvalidEvidence(
                "mldsa65_public_key_hex ausente no envelope PQC do preflight".into(),
            )
        })?)
        .map_err(|err| {
            PreflightError::InvalidEvidence(format!("mldsa65_public_key_hex malformado: {err}"))
        })?;
        let ctx_bytes = ctx_str
            .ok_or_else(|| {
                PreflightError::InvalidEvidence(
                    "fips204_context ausente no envelope PQC do preflight".into(),
                )
            })?
            .as_bytes();

        verify_ml_dsa_65_with_context_bytes(&content_hash, &sig_bytes, &pk_bytes, ctx_bytes)
            .map_err(|err| {
                PreflightError::InvalidEvidence(format!(
                    "verificação local ML-DSA-65 (arkhe-verify-primitives) falhou: {err}"
                ))
            })?;
    }

    Ok(())
}

pub fn validate_evidence(
    request: &PreflightRequest,
    evidence: &PreflightEvidence,
) -> Result<(), PreflightError> {
    if evidence.mode != request.mode {
        return Err(PreflightError::InvalidEvidence("mode mismatch".into()));
    }

    if evidence.result != "PASS" && evidence.result != "FAIL" {
        return Err(PreflightError::InvalidEvidence("unknown result".into()));
    }

    if evidence.checks.is_empty() {
        return Err(PreflightError::InvalidEvidence("empty checks".into()));
    }

    let mut ids = std::collections::HashSet::new();
    for check in &evidence.checks {
        if !ids.insert(check.id.as_str()) {
            return Err(PreflightError::InvalidEvidence(format!(
                "duplicate check id: {}",
                check.id
            )));
        }
    }

    if evidence.result == "PASS" && evidence.hard_failures != 0 {
        return Err(PreflightError::InvalidEvidence(
            "PASS with non-zero hard_failures".into(),
        ));
    }

    if request.mode == "release" && evidence.result == "PASS" && evidence.envelope_hash.is_none() {
        return Err(PreflightError::InvalidEvidence(
            "release PASS without envelope_hash".into(),
        ));
    }

    decode_fixed_hex::<32>(&evidence.content_hash).map_err(|err| {
        PreflightError::InvalidEvidence(format!("invalid content_hash: {err}"))
    })?;
    decode_fixed_hex::<32>(&evidence.verifier_sha256).map_err(|err| {
        PreflightError::InvalidEvidence(format!("invalid verifier_sha256: {err}"))
    })?;
    if let Some(envelope_hash) = evidence.envelope_hash.as_deref() {
        decode_fixed_hex::<32>(envelope_hash).map_err(|err| {
            PreflightError::InvalidEvidence(format!("invalid envelope_hash: {err}"))
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_evidence() -> PreflightEvidence {
        PreflightEvidence {
            result: "PASS".into(),
            mode: "release".into(),
            verifier_version: "0.1.0".into(),
            verifier_sha256: "a".repeat(64),
            content_hash: "b".repeat(64),
            envelope_hash: Some("c".repeat(64)),
            hard_failures: 0,
            checks: vec![PreflightCheck {
                id: "schema".into(),
                passed: true,
            }],
        }
    }

    #[test]
    fn local_primitives_rejects_malformed_hashes_and_invalid_mldsa65_signature() {
        let mut bad = sample_evidence();
        bad.content_hash = "not-a-hex-digest".into();
        let raw_bad = serde_json::to_vec(&bad).unwrap();
        assert!(verify_local_primitives_on_raw_response(&raw_bad, &bad).is_err());

        let good = sample_evidence();
        let raw_good = serde_json::to_vec(&good).unwrap();
        assert!(verify_local_primitives_on_raw_response(&raw_good, &good).is_ok());

        let tampered_pqc = serde_json::json!({
            "result": "PASS",
            "mode": "release",
            "verifier_version": "0.1.0",
            "verifier_sha256": "a".repeat(64),
            "content_hash": "b".repeat(64),
            "envelope_hash": "c".repeat(64),
            "hard_failures": 0,
            "checks": [{"id": "schema", "passed": true}],
            "mldsa65_signature_hex": "00".repeat(3309),
            "mldsa65_public_key_hex": "00".repeat(1952),
            "fips204_context": "arkhe-afir-v2"
        });
        let raw_tampered = serde_json::to_vec(&tampered_pqc).unwrap();
        assert!(
            verify_local_primitives_on_raw_response(&raw_tampered, &good).is_err(),
            "assinatura ML-DSA-65 adulterada deve falhar localmente via arkhe-verify-primitives"
        );
    }
}
