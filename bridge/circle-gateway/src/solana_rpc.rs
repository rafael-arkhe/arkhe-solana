use crate::error::CctpError;
use crate::relayer::SolanaSettlementPort;
use crate::types::CctpBurnEvent;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// Default TCP/TLS connect timeout for managed CCTP executor and Solana RPC HTTP calls.
pub const DEFAULT_SOLANA_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Default end-to-end request timeout for managed CCTP executor and Solana RPC HTTP calls.
pub const DEFAULT_SOLANA_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum response body size (2 MiB) accepted from managed CCTP executor and Solana RPC endpoints.
pub const MAX_SOLANA_HTTP_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// Validates an outbound HTTP endpoint URL for managed CCTP executor or Solana RPC calls.
pub fn validate_endpoint_url(field_name: &str, raw_url: &str) -> Result<String, CctpError> {
    let trimmed = raw_url.trim().trim_end_matches('/').to_owned();
    if trimmed.is_empty() {
        return Err(CctpError::InvalidRequest(format!(
            "{field_name} must not be empty"
        )));
    }
    Ok(trimmed)
}

/// Decodes a 32-byte base58 Solana public key or blockhash.
pub fn decode_pubkey_32(encoded: &str) -> Result<[u8; 32], CctpError> {
    let bytes = bs58::decode(encoded.trim())
        .into_vec()
        .map_err(|e| CctpError::InvalidRequest(format!("invalid base58 pubkey/hash: {e}")))?;
    if bytes.len() != 32 {
        return Err(CctpError::InvalidRequest(format!(
            "expected 32-byte base58 value, got {} bytes",
            bytes.len()
        )));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Configuration for delegating CCTP V2 Solana `receiveMessage` execution to a managed relayer
/// / executor service and confirming the resulting Solana transaction signature via RPC.
#[derive(Debug, Clone)]
pub struct ManagedCctpSolanaConfig {
    pub executor_base_url: String,
    pub solana_rpc_url: String,
    pub api_key: Option<String>,
    pub poll_interval: Duration,
    pub max_confirm_polls: u32,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl ManagedCctpSolanaConfig {
    pub fn new(executor_base_url: impl Into<String>, solana_rpc_url: impl Into<String>) -> Self {
        Self {
            executor_base_url: executor_base_url.into(),
            solana_rpc_url: solana_rpc_url.into(),
            api_key: None,
            poll_interval: Duration::from_millis(250),
            max_confirm_polls: 40,
            connect_timeout: DEFAULT_SOLANA_HTTP_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_SOLANA_HTTP_REQUEST_TIMEOUT,
        }
    }

    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub fn with_polling(mut self, poll_interval: Duration, max_confirm_polls: u32) -> Self {
        self.poll_interval = poll_interval;
        self.max_confirm_polls = max_confirm_polls;
        self
    }

    pub fn with_timeouts(mut self, connect_timeout: Duration, request_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self.request_timeout = request_timeout;
        self
    }
}

#[derive(Deserialize)]
struct ManagedCctpExecuteResponse {
    #[serde(alias = "tx_signature", alias = "signature")]
    solana_tx_signature: String,
}

/// Production `SolanaSettlementPort` that delegates CCTP V2 Solana `receive_message` transaction
/// construction (including dynamic PDAs, ALTs, and fee-payer signing) to a managed executor API,
/// then confirms on-chain finality via Solana JSON-RPC `getSignatureStatuses`.
#[derive(Clone)]
pub struct ManagedCctpSolanaPort {
    executor_base_url: String,
    solana_rpc_url: String,
    api_key: Option<String>,
    poll_interval: Duration,
    max_confirm_polls: u32,
    http: Client,
}

impl ManagedCctpSolanaPort {
    pub fn new(config: ManagedCctpSolanaConfig) -> Result<Self, CctpError> {
        let executor_base_url = config.executor_base_url.trim_end_matches('/').to_owned();
        if executor_base_url.is_empty() {
            return Err(CctpError::InvalidRequest(
                "executor_base_url must not be empty".into(),
            ));
        }
        let solana_rpc_url = config.solana_rpc_url.trim_end_matches('/').to_owned();
        if solana_rpc_url.is_empty() {
            return Err(CctpError::InvalidRequest(
                "solana_rpc_url must not be empty".into(),
            ));
        }
        let http = Client::builder()
            .build()
            .map_err(|e| CctpError::Transport(e.to_string()))?;
        Ok(Self {
            executor_base_url,
            solana_rpc_url,
            api_key: config.api_key,
            poll_interval: config.poll_interval,
            max_confirm_polls: config.max_confirm_polls.max(1),
            http,
        })
    }

    async fn confirm_signature(&self, signature: &str) -> Result<(), CctpError> {
        for attempt in 0..self.max_confirm_polls {
            let rpc_body = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "getSignatureStatuses",
                "params": [[signature], { "searchTransactionHistory": true }]
            });
            let resp = self
                .http
                .post(&self.solana_rpc_url)
                .json(&rpc_body)
                .send()
                .await
                .map_err(|e| CctpError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("Solana RPC confirmation error: {e}"),
                })?;

            if !resp.status().is_success() {
                return Err(CctpError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!(
                        "Solana RPC getSignatureStatuses returned HTTP {}",
                        resp.status()
                    ),
                });
            }

            let body: Value = resp
                .json()
                .await
                .map_err(|e| CctpError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("invalid Solana RPC JSON: {e}"),
                })?;

            if let Some(err) = body.get("error") {
                return Err(CctpError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("Solana RPC error confirming {signature}: {err}"),
                });
            }

            if let Some(status_entry) = body.pointer("/result/value/0") {
                if !status_entry.is_null() {
                    if let Some(tx_err) = status_entry.get("err") {
                        if !tx_err.is_null() {
                            return Err(CctpError::SolanaDispatch(format!(
                                "Solana CCTP transaction {signature} failed on-chain: {tx_err}"
                            )));
                        }
                    }
                    let confirmed = matches!(
                        status_entry
                            .get("confirmationStatus")
                            .and_then(Value::as_str),
                        Some("confirmed" | "finalized")
                    );
                    if confirmed {
                        return Ok(());
                    }
                }
            }

            if attempt + 1 < self.max_confirm_polls {
                tokio::time::sleep(self.poll_interval).await;
            }
        }

        Err(CctpError::ReconciliationRequired {
            solana_tx_signature: Some(signature.to_owned()),
            reason: format!(
                "timed out waiting for Solana confirmation of CCTP signature {signature}"
            ),
        })
    }
}

#[async_trait]
impl SolanaSettlementPort for ManagedCctpSolanaPort {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        let url = format!("{}/v2/cctp/execute", self.executor_base_url);
        let payload = json!({
            "source_domain": event.source_domain,
            "destination_domain": event.destination_domain,
            "source_tx_hash": event.source_tx_hash,
            "cctp_nonce": event.cctp_nonce,
            "message_hex": format!("0x{}", hex::encode(&event.message_bytes)),
            "message_hash": event.message_hash,
            "attestation_hex": attestation_hex,
            "deterministic_nonce": deterministic_nonce,
            "mint_recipient": event.mint_recipient,
            "amount_minor_units": event.amount_minor_units,
            "work_id": event.work_id,
            "provenance_hash": event.provenance_hash,
        });

        let mut req = self.http.post(&url).json(&payload);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| CctpError::ReconciliationRequired {
                solana_tx_signature: None,
                reason: format!("managed CCTP executor transport error: {e}"),
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            if status.is_server_error() {
                return Err(CctpError::ReconciliationRequired {
                    solana_tx_signature: None,
                    reason: format!("managed CCTP executor returned HTTP {status}: {err_text}"),
                });
            }
            return Err(CctpError::SolanaDispatch(format!(
                "managed CCTP executor returned HTTP {status}: {err_text}"
            )));
        }

        let executed: ManagedCctpExecuteResponse =
            resp.json()
                .await
                .map_err(|e| CctpError::ReconciliationRequired {
                    solana_tx_signature: None,
                    reason: format!("invalid managed CCTP response: {e}"),
                })?;

        if executed.solana_tx_signature.trim().is_empty() {
            return Err(CctpError::ReconciliationRequired {
                solana_tx_signature: None,
                reason: "managed CCTP executor returned empty solana_tx_signature".into(),
            });
        }

        self.confirm_signature(&executed.solana_tx_signature)
            .await?;
        Ok(executed.solana_tx_signature)
    }
}
