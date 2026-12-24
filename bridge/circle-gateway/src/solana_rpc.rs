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
/// Enforces fail-closed anti-SSRF rules: `https://` for remote hosts, `http://` only for
/// loopback hosts, no embedded credentials, no link-local/unspecified IPs, and a valid host.
pub fn validate_endpoint_url(field_name: &str, raw_url: &str) -> Result<String, CctpError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(CctpError::InvalidRequest(format!(
            "{field_name} must not be empty"
        )));
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| CctpError::InvalidRequest(format!("{field_name} is not a valid URL: {e}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CctpError::InvalidRequest(format!(
            "{field_name} must not contain embedded credentials"
        )));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| CctpError::InvalidRequest(format!("{field_name} must include a host")))?;
    if is_forbidden_host(host) {
        return Err(CctpError::InvalidRequest(format!(
            "{field_name} points to a forbidden link-local or unspecified address"
        )));
    }
    match parsed.scheme() {
        "https" => Ok(parsed.as_str().trim_end_matches('/').to_owned()),
        "http" if is_loopback_host(host) => Ok(parsed.as_str().trim_end_matches('/').to_owned()),
        "http" => Err(CctpError::InvalidRequest(format!(
            "{field_name} must use https for non-loopback hosts"
        ))),
        scheme => Err(CctpError::InvalidRequest(format!(
            "{field_name} scheme '{scheme}' is not allowed"
        ))),
    }
}

fn parse_host_ip(host: &str) -> Option<std::net::IpAddr> {
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<std::net::IpAddr>().ok()
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    parse_host_ip(host)
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

fn is_forbidden_host(host: &str) -> bool {
    let Some(ip) = parse_host_ip(host) else {
        return false;
    };
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_unspecified() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4.is_unspecified() || v4.is_link_local();
            }
            v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

async fn read_bounded_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(content_length) = resp.content_length() {
        if content_length > max_bytes as u64 {
            return Err(format!(
                "response Content-Length ({content_length} bytes) exceeds maximum allowed ({max_bytes} bytes)"
            ));
        }
    }
    let initial_cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or(0)
        .min(max_bytes);
    let mut body = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!(
                "response body exceeds maximum allowed ({max_bytes} bytes)"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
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
        let executor_base_url =
            validate_endpoint_url("executor_base_url", &config.executor_base_url)?;
        let solana_rpc_url = validate_endpoint_url("solana_rpc_url", &config.solana_rpc_url)?;
        if config.connect_timeout.is_zero() {
            return Err(CctpError::InvalidRequest(
                "connect_timeout must be non-zero".into(),
            ));
        }
        if config.request_timeout.is_zero() {
            return Err(CctpError::InvalidRequest(
                "request_timeout must be non-zero".into(),
            ));
        }
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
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

            let body_bytes = read_bounded_body(resp, MAX_SOLANA_HTTP_RESPONSE_BYTES)
                .await
                .map_err(|e| CctpError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("Solana RPC response body error: {e}"),
                })?;

            let body: Value = serde_json::from_slice(&body_bytes).map_err(|e| {
                CctpError::ReconciliationRequired {
                    solana_tx_signature: Some(signature.to_owned()),
                    reason: format!("invalid Solana RPC JSON: {e}"),
                }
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
            let err_text = match read_bounded_body(resp, MAX_SOLANA_HTTP_RESPONSE_BYTES).await {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(reason) => format!("<error body unreadable: {reason}>"),
            };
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

        let body_bytes = read_bounded_body(resp, MAX_SOLANA_HTTP_RESPONSE_BYTES)
            .await
            .map_err(|e| CctpError::ReconciliationRequired {
                solana_tx_signature: None,
                reason: format!("managed CCTP response body error: {e}"),
            })?;

        let executed: ManagedCctpExecuteResponse =
            serde_json::from_slice(&body_bytes).map_err(|e| CctpError::ReconciliationRequired {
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
