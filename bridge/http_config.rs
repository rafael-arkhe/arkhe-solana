use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

/// Default TCP/TLS connect timeout for outbound bridge HTTP clients.
pub const DEFAULT_BRIDGE_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Default end-to-end request timeout for outbound bridge HTTP clients.
pub const DEFAULT_BRIDGE_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Default maximum number of transient retry attempts for outbound bridge HTTP calls.
pub const DEFAULT_BRIDGE_HTTP_MAX_TRANSIENT_RETRIES: u32 = 2;

/// Upper bound on configured transient retries to keep outbound retry budgets bounded.
pub const MAX_BRIDGE_HTTP_TRANSIENT_RETRIES: u32 = 10;

/// Default maximum response body size (1 MiB) accepted from outbound bridge HTTP endpoints.
pub const DEFAULT_MAX_BRIDGE_RESPONSE_BYTES: usize = 1024 * 1024;

const BASE_RETRY_BACKOFF: Duration = Duration::from_millis(50);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(1);

const BLOCKED_CLOUD_METADATA_HOSTS: &[&str] = &[
    "metadata.google.internal",
    "metadata.goog",
    "metadata",
    "instance-data",
    "instance-data.ec2.internal",
];
const ALIBABA_CLOUD_METADATA_IP: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);
const AWS_IMDS_IPV6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);

/// Validates an outbound bridge endpoint URL fail-closed:
/// - rejects empty or malformed URLs
/// - allows only `http` and `https` schemes
/// - rejects embedded credentials (`user:pass@host`)
/// - rejects cloud metadata, link-local, and unspecified hosts (e.g. `169.254.169.254`)
///
/// Returns the trimmed URL without trailing slashes.
pub fn validate_bridge_endpoint_url(raw_url: &str, field_name: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(format!("{field_name} must not be empty"));
    }

    let parsed =
        Url::parse(trimmed).map_err(|e| format!("{field_name} is not a valid HTTP(S) URL: {e}"))?;

    match parsed.scheme() {
        "http" | "https" => {}
        scheme => {
            return Err(format!(
                "{field_name} scheme '{scheme}' is not allowed (only http/https)"
            ));
        }
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!(
            "{field_name} must not contain embedded credentials"
        ));
    }

    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| format!("{field_name} must include a valid host"))?;

    if is_blocked_endpoint_host(host) {
        return Err(format!(
            "{field_name} host '{host}' is disallowed (cloud metadata, link-local, or unspecified address)"
        ));
    }

    Ok(trimmed.trim_end_matches('/').to_owned())
}

fn is_blocked_endpoint_host(host: &str) -> bool {
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if BLOCKED_CLOUD_METADATA_HOSTS.contains(&normalized.as_str()) {
        return true;
    }

    let bare = normalized
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&normalized);

    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => is_blocked_ipv4(v4),
        Ok(IpAddr::V6(v6)) => is_blocked_ipv6(v6),
        Err(_) => false,
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_link_local() || ip.is_unspecified() || ip == ALIBABA_CLOUD_METADATA_IP
}

fn is_blocked_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip == AWS_IMDS_IPV6 {
        return true;
    }
    if (ip.segments()[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    if let Some(mapped_v4) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(mapped_v4);
    }
    false
}

/// Reads an HTTP response body into memory while enforcing a hard upper bound of `max_bytes`.
pub async fn read_bounded_response_bytes(
    mut resp: Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if max_bytes == 0 {
        return Err("bridge HTTP max_bytes must be non-zero".into());
    }
    if let Some(content_length) = resp.content_length() {
        if content_length > max_bytes as u64 {
            return Err(format!(
                "bridge HTTP response Content-Length ({content_length} bytes) exceeds maximum allowed ({max_bytes} bytes)"
            ));
        }
    }

    let initial_cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or(0)
        .min(max_bytes);
    let mut body = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("failed to read bridge HTTP response body: {e}"))?
    {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!(
                "bridge HTTP response body exceeds maximum allowed ({max_bytes} bytes)"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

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

/// Validates `config` and constructs a `reqwest::Client` with explicit connect/request timeouts
/// and `redirect::Policy::none()` to prevent SSRF/credential leakage across redirects.
pub fn build_bridge_http_client(config: &BridgeHttpConfig) -> Result<Client, String> {
    config.validate()?;
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(config.connect_timeout)
        .timeout(config.request_timeout)
        .build()
        .map_err(|e| format!("failed to build bridge HTTP client: {e}"))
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

    #[test]
    fn validate_bridge_endpoint_url_rejects_invalid_schemes_credentials_and_metadata_hosts() {
        for valid in [
            "https://iris-api.circle.com/",
            "https://api.mainnet-beta.solana.com",
            "http://127.0.0.1:8899/",
            "http://localhost:8080",
            "http://[::1]:8080",
            "http://cctp-executor.internal:8080/",
        ] {
            let normalized = validate_bridge_endpoint_url(valid, "endpoint")
                .unwrap_or_else(|e| panic!("expected valid endpoint URL '{valid}' to pass: {e}"));
            assert!(!normalized.ends_with('/'));
        }

        for invalid in [
            "",
            "   ",
            "not-a-url",
            "file:///etc/passwd",
            "ftp://iris-api.circle.com/v2",
            "gopher://127.0.0.1:70/",
            "https://user:pass@iris-api.circle.com",
            "https://user@iris-api.circle.com",
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.170.2/v2/credentials",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://[fd00:ec2::254]/latest/meta-data/",
            "http://[fe80::1]/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://metadata.google.internal./computeMetadata/v1/",
            "http://metadata.goog/",
            "http://100.100.100.200/latest/meta-data/",
            "http://0.0.0.0:8899",
            "http://[::]:8899",
        ] {
            assert!(
                validate_bridge_endpoint_url(invalid, "endpoint").is_err(),
                "expected endpoint URL to be rejected: {invalid}"
            );
        }
    }
}
