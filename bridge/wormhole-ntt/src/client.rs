use crate::error::WormholeNttError;
use crate::http_config::{build_bridge_http_client, send_with_transient_retries, BridgeHttpConfig};
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use std::time::Duration;

/// Port for fetching signed Wormhole VAAs by `(emitter_chain, emitter_address, sequence)`.
#[async_trait]
pub trait VaaProvider: Send + Sync {
    async fn fetch_vaa(
        &self,
        emitter_chain: u16,
        emitter_address: &str,
        sequence: u64,
    ) -> Result<Vec<u8>, WormholeNttError>;
}

#[derive(Deserialize)]
struct WormholescanVaaResponse {
    #[serde(rename = "vaaBytes")]
    vaa_bytes: Option<String>,
}

/// HTTP client for Wormholescan VAA API (`/api/v1/vaas/{chain}/{emitter}/{sequence}`).
#[derive(Clone)]
pub struct WormholescanClient {
    base_url: String,
    http: Client,
    http_config: BridgeHttpConfig,
}

impl WormholescanClient {
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

    pub fn new(base_url: impl Into<String>) -> Result<Self, WormholeNttError> {
        Self::with_http_config(base_url, BridgeHttpConfig::default())
    }

    pub fn with_timeouts(
        base_url: impl Into<String>,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, WormholeNttError> {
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
    ) -> Result<Self, WormholeNttError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "wormholescan_api_base_url must not be empty".into(),
            ));
        }
        http_config
            .validate()
            .map_err(WormholeNttError::InvalidRequest)?;
        let http = build_bridge_http_client(&http_config).map_err(WormholeNttError::Transport)?;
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
impl VaaProvider for WormholescanClient {
    async fn fetch_vaa(
        &self,
        emitter_chain: u16,
        emitter_address: &str,
        sequence: u64,
    ) -> Result<Vec<u8>, WormholeNttError> {
        let emitter = emitter_address.trim_start_matches("0x");
        let url = format!(
            "{}/api/v1/vaas/{emitter_chain}/{emitter}/{sequence}",
            self.base_url
        );
        let resp = send_with_transient_retries(&self.http_config, || self.http.get(&url).send())
            .await
            .map_err(|e| WormholeNttError::Transport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(WormholeNttError::Transport(format!(
                "Wormholescan returned HTTP {}",
                resp.status()
            )));
        }

        let body: WormholescanVaaResponse = resp
            .json()
            .await
            .map_err(|e| WormholeNttError::Transport(e.to_string()))?;

        let raw_hex = body.vaa_bytes.ok_or_else(|| {
            WormholeNttError::MalformedVaa("Wormholescan response missing vaaBytes".into())
        })?;

        hex::decode(raw_hex.trim_start_matches("0x"))
            .map_err(|e| WormholeNttError::MalformedVaa(format!("invalid vaaBytes hex: {e}")))
    }
}
