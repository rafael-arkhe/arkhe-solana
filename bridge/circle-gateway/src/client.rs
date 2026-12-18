use crate::error::CctpError;
use crate::types::CircleAttestation;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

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

#[derive(Debug, Deserialize)]
struct IrisV2MessagesResponse {
    #[serde(default)]
    messages: Vec<IrisV2MessageEntry>,
}

#[derive(Debug, Deserialize)]
struct IrisV2MessageEntry {
    status: String,
    #[serde(default)]
    attestation: Option<String>,
    #[serde(default, rename = "messageHash")]
    message_hash: Option<String>,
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
        message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        let trimmed_tx = source_tx_hash.trim();
        if trimmed_tx.is_empty() {
            return Err(CctpError::InvalidRequest(
                "source_tx_hash must not be empty for Iris V2 lookup".into(),
            ));
        }
        let normalized_tx = if trimmed_tx.starts_with("0x") || trimmed_tx.starts_with("0X") {
            trimmed_tx.to_owned()
        } else {
            format!("0x{trimmed_tx}")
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

        let payload = resp
            .json::<IrisV2MessagesResponse>()
            .await
            .map_err(|e| CctpError::Transport(e.to_string()))?;

        if payload.messages.is_empty() {
            return Ok(CircleAttestation {
                status: "pending".to_owned(),
                attestation: None,
            });
        }

        let target_hash = message_hash
            .trim()
            .trim_start_matches("0x")
            .trim_start_matches("0X")
            .to_ascii_lowercase();

        let matched = if target_hash.is_empty() {
            payload.messages.into_iter().next()
        } else {
            let mut fallback = None;
            let mut exact = None;
            for entry in payload.messages {
                if let Some(ref entry_hash) = entry.message_hash {
                    let norm = entry_hash
                        .trim()
                        .trim_start_matches("0x")
                        .trim_start_matches("0X")
                        .to_ascii_lowercase();
                    if norm == target_hash {
                        exact = Some(entry);
                        break;
                    }
                }
                if fallback.is_none() {
                    fallback = Some(entry);
                }
            }
            exact.or(fallback)
        };

        match matched {
            Some(entry) => Ok(CircleAttestation {
                status: entry.status,
                attestation: entry.attestation,
            }),
            None => Ok(CircleAttestation {
                status: "pending".to_owned(),
                attestation: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::{Path, Query},
        routing::get,
        Json, Router,
    };
    use serde_json::json;
    use std::collections::HashMap;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn iris_v2_fetches_attestation_by_source_domain_and_tx_hash() {
        let app =
            Router::new().route(
                "/v2/messages/{source_domain}",
                get(
                    |Path(source_domain): Path<u32>,
                     Query(params): Query<HashMap<String, String>>| async move {
                        assert_eq!(source_domain, 0);
                        assert_eq!(
                            params.get("transactionHash").map(String::as_str),
                            Some("0xdeadbeef")
                        );
                        Json(json!({
                            "messages": [
                                {
                                    "status": "complete",
                                    "messageHash": "0x1111",
                                    "attestation": "0xabcd1234"
                                }
                            ]
                        }))
                    },
                ),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = CircleIrisClient::new(format!("http://{addr}")).unwrap();
        let att = client
            .fetch_attestation(0, "deadbeef", "0x1111")
            .await
            .expect("Iris V2 fetch must succeed");
        assert_eq!(att.status, "complete");
        assert_eq!(att.attestation.as_deref(), Some("0xabcd1234"));

        server.abort();
    }
}
