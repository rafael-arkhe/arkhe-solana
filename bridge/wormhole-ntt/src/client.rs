use crate::error::WormholeNttError;
use async_trait::async_trait;
use base64::Engine as _;
use reqwest::Client;
use serde::Deserialize;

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
}

impl WormholescanClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self, WormholeNttError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "wormholescan_api_base_url must not be empty".into(),
            ));
        }
        let http = Client::builder()
            .build()
            .map_err(|e| WormholeNttError::Transport(e.to_string()))?;
        Ok(Self { base_url, http })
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
        let resp = self
            .http
            .get(&url)
            .send()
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

        let raw_b64 = body.vaa_bytes.ok_or_else(|| {
            WormholeNttError::MalformedVaa("Wormholescan response missing vaaBytes".into())
        })?;

        base64::engine::general_purpose::STANDARD
            .decode(raw_b64.trim())
            .map_err(|e| WormholeNttError::MalformedVaa(format!("invalid vaaBytes base64: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Json, Router};
    use serde_json::json;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn wormholescan_decodes_base64_vaa_bytes() {
        let expected_vaa: Vec<u8> = vec![
            0x01, 0x00, 0x00, 0x00, 0x04, 0x01, 0xfe, 0xed, 0xbe, 0xef, 0x7f, 0x80, 0xff, 0x00,
        ];
        let encoded_b64 = base64::engine::general_purpose::STANDARD.encode(&expected_vaa);
        assert!(
            hex::decode(&encoded_b64).is_err(),
            "test fixture must be non-hex base64"
        );

        let b64_resp = encoded_b64.clone();
        let app = Router::new().route(
            "/api/v1/vaas/2/4444/42",
            get(move || {
                let vaa_bytes = b64_resp.clone();
                async move { Json(json!({ "vaaBytes": vaa_bytes })) }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = WormholescanClient::new(format!("http://{addr}")).unwrap();
        let decoded = client.fetch_vaa(2, "0x4444", 42).await.unwrap();
        assert_eq!(decoded, expected_vaa);

        server.abort();
    }
}
