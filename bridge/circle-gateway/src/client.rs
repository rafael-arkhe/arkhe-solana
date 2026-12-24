use crate::error::CctpError;
use crate::http_config::{
    build_bridge_http_client, read_bounded_response_bytes, send_with_transient_retries,
    validate_bridge_endpoint_url, BridgeHttpConfig, DEFAULT_MAX_BRIDGE_RESPONSE_BYTES,
};
use crate::types::CircleAttestation;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use std::time::Duration;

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

#[derive(Deserialize)]
struct IrisV2MessagesResponse {
    #[serde(default)]
    messages: Vec<IrisV2MessageItem>,
}

#[derive(Deserialize)]
struct IrisV2MessageItem {
    status: String,
    #[serde(default)]
    attestation: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default, rename = "messageHash")]
    message_hash: Option<String>,
}

/// HTTP client for Circle Iris V2 API (`GET /v2/messages/{sourceDomain}?transactionHash={txHash}`).
#[derive(Clone)]
pub struct CircleIrisClient {
    base_url: String,
    http: Client,
    http_config: BridgeHttpConfig,
}

impl CircleIrisClient {
    /// Default TCP connect timeout for Circle Iris API requests.
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    /// Default total request timeout for Circle Iris API requests.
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
        let base_url = validate_bridge_endpoint_url(&base_url.into(), "iris_api_base_url")
            .map_err(CctpError::InvalidRequest)?;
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

fn normalize_hex_prefixed(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.starts_with("0x") || trimmed.starts_with("0X") {
        format!("0x{}", &trimmed[2..])
    } else {
        format!("0x{trimmed}")
    }
}

#[async_trait]
impl AttestationProvider for CircleIrisClient {
    async fn fetch_attestation(
        &self,
        source_domain: u32,
        source_tx_hash: &str,
        message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        if source_tx_hash.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "source_tx_hash must not be empty for Iris V2 lookup".into(),
            ));
        }
        let normalized_tx = normalize_hex_prefixed(source_tx_hash);
        let url = format!("{}/v2/messages/{source_domain}", self.base_url);
        let resp = send_with_transient_retries(&self.http_config, || {
            self.http
                .get(&url)
                .query(&[("transactionHash", normalized_tx.as_str())])
                .send()
        })
        .await
        .map_err(|e| CctpError::Transport(e.to_string()))?;

        if resp.status().is_redirection() {
            return Err(CctpError::AttestationFailed(format!(
                "Circle Iris V2 returned HTTP {} (redirects disallowed)",
                resp.status()
            )));
        }
        if !resp.status().is_success() {
            return Err(CctpError::AttestationFailed(format!(
                "Circle Iris V2 returned HTTP {}",
                resp.status()
            )));
        }

        let raw_body = read_bounded_response_bytes(resp, DEFAULT_MAX_BRIDGE_RESPONSE_BYTES)
            .await
            .map_err(CctpError::Transport)?;
        let body: IrisV2MessagesResponse =
            serde_json::from_slice(&raw_body).map_err(|e| CctpError::Transport(e.to_string()))?;

        if body.messages.is_empty() {
            return Ok(CircleAttestation {
                status: "pending_confirmations".into(),
                attestation: None,
                message: None,
            });
        }

        let normalized_hash = if message_hash.trim().is_empty() {
            None
        } else {
            Some(normalize_hex_prefixed(message_hash).to_ascii_lowercase())
        };

        let selected = normalized_hash
            .as_deref()
            .and_then(|target| {
                body.messages.iter().find(|item| {
                    item.message_hash
                        .as_deref()
                        .map(|h| normalize_hex_prefixed(h).to_ascii_lowercase() == target)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(&body.messages[0]);

        let attestation = selected
            .attestation
            .as_deref()
            .filter(|a| !a.eq_ignore_ascii_case("PENDING") && !a.trim().is_empty())
            .map(ToOwned::to_owned);

        Ok(CircleAttestation {
            status: selected.status.clone(),
            attestation,
            message: selected.message.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path, Query};
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn iris_v2_parses_v2_messages_endpoint() {
        let app =
            Router::new().route(
                "/v2/messages/{source_domain}",
                get(
                    |Path(source_domain): Path<u32>,
                     Query(params): Query<HashMap<String, String>>| async move {
                        assert_eq!(source_domain, 3);
                        assert_eq!(
                            params.get("transactionHash").map(String::as_str),
                            Some("0xdeadbeef")
                        );
                        Json::<Value>(json!({
                            "messages": [
                                {
                                    "status": "complete",
                                    "messageHash": "0x1111",
                                    "message": "0x01020304",
                                    "attestation": "0xabcdef0123456789"
                                }
                            ]
                        }))
                    },
                ),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = CircleIrisClient::new(format!("http://{addr}")).unwrap();
        let att = client
            .fetch_attestation(3, "deadbeef", "0x1111")
            .await
            .expect("Iris V2 fetch should succeed");

        assert_eq!(att.status, "complete");
        assert_eq!(att.attestation.as_deref(), Some("0xabcdef0123456789"));
        assert_eq!(att.message.as_deref(), Some("0x01020304"));
    }
}
