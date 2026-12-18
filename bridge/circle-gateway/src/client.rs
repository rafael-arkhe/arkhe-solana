use crate::error::CctpError;
use crate::http_config::{build_bridge_http_client, send_with_transient_retries, BridgeHttpConfig};
use crate::types::CircleAttestation;
use async_trait::async_trait;
use reqwest::Client;
use std::time::Duration;

/// Port for fetching Circle Iris attestations by CCTP message hash.
#[async_trait]
pub trait AttestationProvider: Send + Sync {
    async fn fetch_attestation(&self, message_hash: &str) -> Result<CircleAttestation, CctpError>;
}

/// HTTP client for Circle Iris API (`GET /v1/attestations/{messageHash}`).
#[derive(Clone)]
pub struct CircleIrisClient {
    base_url: String,
    http: Client,
    http_config: BridgeHttpConfig,
}

impl CircleIrisClient {
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

    pub fn new(base_url: impl Into<String>) -> Result<Self, CctpError> {
        Self::with_http_config(base_url, BridgeHttpConfig::default())
    }

    pub fn with_timeouts(
        base_url: impl Into<String>,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, CctpError> {
        Self::with_http_config(
            base_url,
            BridgeHttpConfig {
                connect_timeout,
                request_timeout,
                max_transient_retries: 0,
            },
        )
    }

    pub fn with_http_config(
        base_url: impl Into<String>,
        http_config: BridgeHttpConfig,
    ) -> Result<Self, CctpError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(CctpError::InvalidRequest(
                "iris_api_base_url must not be empty".into(),
            ));
        }
        http_config.validate().map_err(CctpError::InvalidRequest)?;
        let http = build_bridge_http_client(&http_config).map_err(CctpError::Transport)?;
        Ok(Self {
            base_url,
            http,
            http_config,
        })
    }

    pub fn http_config(&self) -> &BridgeHttpConfig {
        &self.http_config
    }
}

#[async_trait]
impl AttestationProvider for CircleIrisClient {
    async fn fetch_attestation(&self, message_hash: &str) -> Result<CircleAttestation, CctpError> {
        let normalized = if message_hash.starts_with("0x") {
            message_hash.to_owned()
        } else {
            format!("0x{message_hash}")
        };
        let url = format!("{}/v1/attestations/{normalized}", self.base_url);
        let resp = send_with_transient_retries(&self.http_config, || self.http.get(&url).send())
            .await
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(CctpError::AttestationFailed(format!(
                "Circle Iris returned HTTP {}",
                resp.status()
            )));
        }

        resp.json::<CircleAttestation>()
            .await
            .map_err(|e| CctpError::Transport(e.to_string()))
    }
}
