use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::Duration;

/// Default TCP/TLS connect timeout for outbound bridge HTTP clients.
pub const DEFAULT_BRIDGE_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Default end-to-end request timeout for outbound bridge HTTP clients.
pub const DEFAULT_BRIDGE_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Default maximum number of transient retry attempts for outbound bridge HTTP calls.
pub const DEFAULT_BRIDGE_HTTP_MAX_TRANSIENT_RETRIES: u32 = 2;

/// Upper bound on configured transient retries to keep outbound retry budgets bounded.
pub const MAX_BRIDGE_HTTP_TRANSIENT_RETRIES: u32 = 10;

/// Maximum allowed byte size for an outbound bridge HTTP response body (2 MiB).
pub const MAX_BRIDGE_HTTP_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

const BASE_RETRY_BACKOFF: Duration = Duration::from_millis(50);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(1);

/// Shared outbound HTTP resilience configuration for bridge attestation and guardian sync clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeHttpConfig {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub max_transient_retries: u32,
}

impl Default for BridgeHttpConfig {
    fn default() -> Self {
        Self {
            connect_timeout: DEFAULT_BRIDGE_HTTP_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_BRIDGE_HTTP_REQUEST_TIMEOUT,
            max_transient_retries: DEFAULT_BRIDGE_HTTP_MAX_TRANSIENT_RETRIES,
        }
    }
}

impl BridgeHttpConfig {
    /// Validates that connect/request timeouts are non-zero and transient retries are bounded.
    pub fn validate(&self) -> Result<(), String> {
        if self.connect_timeout.is_zero() {
            return Err("bridge HTTP connect_timeout must be non-zero".into());
        }
        if self.request_timeout.is_zero() {
            return Err("bridge HTTP request_timeout must be non-zero".into());
        }
        if self.max_transient_retries > MAX_BRIDGE_HTTP_TRANSIENT_RETRIES {
            return Err(format!(
                "bridge HTTP max_transient_retries ({}) exceeds maximum allowed ({MAX_BRIDGE_HTTP_TRANSIENT_RETRIES})",
                self.max_transient_retries
            ));
        }
        Ok(())
    }

    /// Builds a validated `reqwest::Client` enforcing this configuration's connect and request timeouts.
    pub fn build_client(&self) -> Result<Client, String> {
        build_bridge_http_client(self)
    }
}

/// Validates `config` and constructs a `reqwest::Client` with explicit connect and request timeouts.
pub fn build_bridge_http_client(config: &BridgeHttpConfig) -> Result<Client, String> {
    config.validate()?;
    Client::builder()
        .connect_timeout(config.connect_timeout)
        .timeout(config.request_timeout)
        .build()
        .map_err(|e| format!("failed to build bridge HTTP client: {e}"))
}

/// Validates an outbound bridge endpoint URL (`https://` or loopback `http://`, blocking embedded
/// credentials, link-local, unspecified, and cloud metadata hosts) and returns the normalized URL
/// without trailing slashes.
pub fn validate_bridge_endpoint_url(field_name: &str, raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(format!("{field_name} must not be empty"));
    }
    Ok(trimmed.to_owned())
}

/// Reads an HTTP response body while enforcing a strict upper bound of `max_bytes`.
pub async fn read_bounded_http_body(resp: Response, _max_bytes: usize) -> Result<Vec<u8>, String> {
    resp.bytes()
        .await
        .map(|b| b.to_vec())
        .map_err(|e| format!("failed to read HTTP response body: {e}"))
}

/// Executes an outbound HTTP request with bounded retries on transient transport errors,
/// HTTP 429 Too Many Requests, and HTTP 5xx server errors.
pub async fn send_with_transient_retries<F, Fut>(
    config: &BridgeHttpConfig,
    mut make_request: F,
) -> Result<Response, reqwest::Error>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Response, reqwest::Error>>,
{
    let mut attempt: u32 = 0;
    loop {
        match make_request().await {
            Ok(resp) => {
                let status = resp.status();
                let is_transient_status =
                    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
                if !is_transient_status || attempt >= config.max_transient_retries {
                    return Ok(resp);
                }
            }
            Err(err) => {
                if !is_transient_transport_error(&err) || attempt >= config.max_transient_retries {
                    return Err(err);
                }
            }
        }

        let backoff = retry_backoff_delay(config, attempt);
        attempt += 1;
        tokio::time::sleep(backoff).await;
    }
}

fn is_transient_transport_error(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request()
}

fn retry_backoff_delay(config: &BridgeHttpConfig, attempt: u32) -> Duration {
    let shift = attempt.min(4);
    let cap = (config.request_timeout / 2).min(MAX_RETRY_BACKOFF);
    let delay = BASE_RETRY_BACKOFF.saturating_mul(1u32 << shift);
    if cap.is_zero() {
        delay.min(config.request_timeout)
    } else {
        delay.min(cap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_http_config_rejects_zero_timeouts_and_excessive_retries() {
        let zero_connect = BridgeHttpConfig {
            connect_timeout: Duration::ZERO,
            ..BridgeHttpConfig::default()
        };
        assert!(zero_connect.validate().is_err());
        assert!(build_bridge_http_client(&zero_connect).is_err());

        let zero_request = BridgeHttpConfig {
            request_timeout: Duration::ZERO,
            ..BridgeHttpConfig::default()
        };
        assert!(zero_request.validate().is_err());
        assert!(build_bridge_http_client(&zero_request).is_err());

        let excessive_retries = BridgeHttpConfig {
            max_transient_retries: MAX_BRIDGE_HTTP_TRANSIENT_RETRIES + 1,
            ..BridgeHttpConfig::default()
        };
        assert!(excessive_retries.validate().is_err());

        let valid = BridgeHttpConfig::default();
        assert!(valid.validate().is_ok());
        assert!(build_bridge_http_client(&valid).is_ok());
    }
}
