use crate::error::CctpError;
use crate::types::CircleAttestation;
use async_trait::async_trait;
use reqwest::Client;

/// Port for fetching Circle Iris V2 attestations by `(source_domain, source_tx_hash, message_hash)`.
#[async_trait]
pub trait AttestationProvider: Send + Sync {
    async fn fetch_attestation(
        &self,
        source_domain: u32,
        source_tx_hash: &str,
        message_hash: &str,
    ) -> Result<CircleAttestation, CctpError>;
}

/// HTTP client for Circle Iris V2 API (`GET /v2/messages/{sourceDomain}?transactionHash=...`).
#[derive(Clone)]
pub struct CircleIrisClient {
    base_url: String,
    http: Client,
}

impl CircleIrisClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self, CctpError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(CctpError::InvalidRequest(
                "iris_api_base_url must not be empty".into(),
            ));
        }
        let http = Client::builder()
            .build()
            .map_err(|e| CctpError::Transport(e.to_string()))?;
        Ok(Self { base_url, http })
    }
}

#[async_trait]
impl AttestationProvider for CircleIrisClient {
    async fn fetch_attestation(
        &self,
        source_domain: u32,
        source_tx_hash: &str,
        _message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        let normalized_tx = if source_tx_hash.starts_with("0x") {
            source_tx_hash.to_owned()
        } else {
            format!("0x{source_tx_hash}")
        };
        let url = format!(
            "{}/v2/messages/{source_domain}?transactionHash={normalized_tx}",
            self.base_url
        );
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(CctpError::AttestationFailed(format!(
                "Circle Iris V2 returned HTTP {}",
                resp.status()
            )));
        }

        resp.json::<CircleAttestation>()
            .await
            .map_err(|e| CctpError::Transport(e.to_string()))
    }
}
