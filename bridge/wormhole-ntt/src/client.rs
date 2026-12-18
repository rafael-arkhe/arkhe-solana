use crate::error::WormholeNttError;
use crate::http_config::{build_bridge_http_client, send_with_transient_retries, BridgeHttpConfig};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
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
struct WormholescanVaaData {
    vaa: Option<String>,
}

#[derive(Deserialize)]
struct WormholescanVaaResponse {
    #[serde(rename = "vaaBytes")]
    vaa_bytes: Option<String>,
    data: Option<WormholescanVaaData>,
}

/// HTTP client for Wormholescan VAA API (`/api/v1/vaas/{chain}/{emitter}/{sequence}`).
#[derive(Clone)]
pub struct WormholescanClient {
    base_url: String,
    http: Client,
    http_config: BridgeHttpConfig,
}

impl WormholescanClient {
    /// Default TCP connect timeout for Wormholescan API requests.
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    /// Default total request timeout for Wormholescan API requests.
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

        let raw_b64 = body
            .vaa_bytes
            .or_else(|| body.data.and_then(|d| d.vaa))
            .ok_or_else(|| {
                WormholeNttError::MalformedVaa("Wormholescan response missing vaaBytes".into())
            })?;

        BASE64_STANDARD
            .decode(raw_b64.trim())
            .map_err(|e| WormholeNttError::MalformedVaa(format!("invalid vaaBytes base64: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Path;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn wormholescan_decodes_base64_vaa_bytes() {
        let expected_vaa = vec![0x01, 0x00, 0x00, 0x00, 0x04, 0x0d, 0xde, 0xad, 0xbe, 0xef];
        let encoded_b64 = BASE64_STANDARD.encode(&expected_vaa);
        let encoded_for_route = encoded_b64.clone();

        let app = Router::new().route(
            "/api/v1/vaas/{chain}/{emitter}/{sequence}",
            get(
                move |Path((chain, emitter, sequence)): Path<(u16, String, u64)>| {
                    let b64 = encoded_for_route.clone();
                    async move {
                        assert_eq!(chain, 23);
                        assert_eq!(emitter, "aa".repeat(32));
                        assert_eq!(sequence, 7);
                        Json::<Value>(json!({
                            "vaaBytes": b64
                        }))
                    }
                },
            ),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = WormholescanClient::new(format!("http://{addr}")).unwrap();
        let decoded = client
            .fetch_vaa(23, &format!("0x{}", "aa".repeat(32)), 7)
            .await
            .expect("base64 vaaBytes should decode");

        assert_eq!(decoded, expected_vaa);
    }
}
