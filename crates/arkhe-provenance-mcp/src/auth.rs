use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use std::net::SocketAddr;
use std::sync::Arc;
use thiserror::Error;

type HmacSha256 = Hmac<Sha256>;

/// Cryptographically signed gateway assertion header injected by the mTLS ingress gateway.
pub const GATEWAY_ASSERTION_HEADER: &str = "x-arkhe-gateway-assertion";
pub const DEFAULT_MAX_ASSERTION_TTL_SECS: i64 = 300;
pub const DEFAULT_MAX_CLOCK_SKEW_SECS: i64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GatewayAssertionClaims {
    pub tenant_id: String,
    pub sub: String,
    pub iat: i64,
    pub exp: i64,
    #[serde(default)]
    pub jti: Option<String>,
    #[serde(default)]
    pub cert_thumbprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedTenant {
    pub tenant_id: String,
    pub subject: String,
    pub cert_thumbprint: Option<String>,
    pub exp: i64,
}

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("gateway signing key is missing or empty")]
    MissingSigningKey,
    #[error("missing gateway identity assertion header")]
    MissingHeader,
    #[error("malformed gateway identity assertion")]
    MalformedAssertion,
    #[error("invalid gateway assertion signature")]
    InvalidSignature,
    #[error("gateway assertion expired")]
    Expired,
    #[error("gateway assertion issued in the future")]
    IssuedInFuture,
    #[error("gateway assertion lifetime exceeds maximum allowed TTL")]
    LifetimeExceeded,
    #[error("gateway assertion missing required tenant_id or subject")]
    MissingClaims,
    #[error("missing verified gateway tenant context on request")]
    MissingAuthenticatedContext,
    #[error("tenant_id mismatch: request supplied '{supplied}' but verified assertion belongs to '{verified}'")]
    TenantMismatch { verified: String, supplied: String },
    #[error("refusing to bind non-loopback address {0} without mTLS listener configuration")]
    InsecureBindAddress(SocketAddr),
}

#[derive(Clone)]
pub struct GatewayAssertionVerifier {
    signing_key: Vec<u8>,
    max_ttl_secs: i64,
    max_clock_skew_secs: i64,
}

impl std::fmt::Debug for GatewayAssertionVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayAssertionVerifier")
            .field("signing_key", &"[REDACTED]")
            .field("max_ttl_secs", &self.max_ttl_secs)
            .field("max_clock_skew_secs", &self.max_clock_skew_secs)
            .finish()
    }
}

impl GatewayAssertionVerifier {
    pub fn new(signing_key: impl Into<Vec<u8>>) -> Result<Self, AuthError> {
        let signing_key = signing_key.into();
        if signing_key.is_empty() || signing_key.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(AuthError::MissingSigningKey);
        }
        Ok(Self {
            signing_key,
            max_ttl_secs: DEFAULT_MAX_ASSERTION_TTL_SECS,
            max_clock_skew_secs: DEFAULT_MAX_CLOCK_SKEW_SECS,
        })
    }

    pub fn from_env() -> Result<Self, AuthError> {
        let key =
            std::env::var("ARKHE_GATEWAY_SIGNING_KEY").map_err(|_| AuthError::MissingSigningKey)?;
        Self::new(key.into_bytes())
    }

    pub fn with_max_ttl_secs(mut self, max_ttl_secs: i64) -> Self {
        self.max_ttl_secs = max_ttl_secs.max(1);
        self
    }

    /// Signs a `GatewayAssertionClaims` payload into `<base64url(claims)>.<base64url(hmac_sha256)>`.
    pub fn sign(&self, claims: &GatewayAssertionClaims) -> Result<String, AuthError> {
        let payload_bytes =
            serde_json::to_vec(claims).map_err(|_| AuthError::MalformedAssertion)?;
        let encoded_payload = URL_SAFE_NO_PAD.encode(&payload_bytes);
        let mut mac = HmacSha256::new_from_slice(&self.signing_key)
            .map_err(|_| AuthError::MissingSigningKey)?;
        mac.update(encoded_payload.as_bytes());
        let signature = mac.finalize().into_bytes();
        let encoded_sig = URL_SAFE_NO_PAD.encode(signature);
        Ok(format!("{encoded_payload}.{encoded_sig}"))
    }

    pub fn verify(&self, header_value: &str) -> Result<AuthenticatedTenant, AuthError> {
        self.verify_at(header_value, Utc::now().timestamp())
    }

    pub fn verify_at(
        &self,
        header_value: &str,
        now_unix: i64,
    ) -> Result<AuthenticatedTenant, AuthError> {
        let trimmed = header_value.trim();
        let mut parts = trimmed.split('.');
        let encoded_payload = parts.next().ok_or(AuthError::MalformedAssertion)?;
        let encoded_sig = parts.next().ok_or(AuthError::MalformedAssertion)?;
        if parts.next().is_some() || encoded_payload.is_empty() || encoded_sig.is_empty() {
            return Err(AuthError::MalformedAssertion);
        }

        let provided_sig = URL_SAFE_NO_PAD
            .decode(encoded_sig)
            .map_err(|_| AuthError::MalformedAssertion)?;

        let mut mac = HmacSha256::new_from_slice(&self.signing_key)
            .map_err(|_| AuthError::MissingSigningKey)?;
        mac.update(encoded_payload.as_bytes());
        mac.verify_slice(&provided_sig)
            .map_err(|_| AuthError::InvalidSignature)?;

        let payload_bytes = URL_SAFE_NO_PAD
            .decode(encoded_payload)
            .map_err(|_| AuthError::MalformedAssertion)?;
        let claims: GatewayAssertionClaims =
            serde_json::from_slice(&payload_bytes).map_err(|_| AuthError::MalformedAssertion)?;

        let tenant_id = claims.tenant_id.trim();
        let subject = claims.sub.trim();
        if tenant_id.is_empty() || subject.is_empty() {
            return Err(AuthError::MissingClaims);
        }

        if claims.exp <= now_unix {
            return Err(AuthError::Expired);
        }
        if claims.iat > now_unix + self.max_clock_skew_secs {
            return Err(AuthError::IssuedInFuture);
        }
        if claims.exp <= claims.iat || (claims.exp - claims.iat) > self.max_ttl_secs {
            return Err(AuthError::LifetimeExceeded);
        }

        Ok(AuthenticatedTenant {
            tenant_id: tenant_id.to_owned(),
            subject: subject.to_owned(),
            cert_thumbprint: claims
                .cert_thumbprint
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
            exp: claims.exp,
        })
    }
}

/// Axum middleware enforcing a cryptographically verified gateway assertion on every `/mcp` request.
pub async fn require_gateway_assertion(
    State(verifier): State<Arc<GatewayAssertionVerifier>>,
    mut request: Request,
    next: Next,
) -> Response {
    let header_value = match request
        .headers()
        .get(GATEWAY_ASSERTION_HEADER)
        .and_then(|v| v.to_str().ok())
    {
        Some(value) if !value.trim().is_empty() => value,
        _ => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "unauthorized",
                    "reason": AuthError::MissingHeader.to_string(),
                })),
            )
                .into_response();
        }
    };

    match verifier.verify(header_value) {
        Ok(authenticated) => {
            request.extensions_mut().insert(authenticated);
            next.run(request).await
        }
        Err(err) => {
            tracing::warn!(reason = %err, "Rejected unauthenticated /mcp request");
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "unauthorized",
                    "reason": err.to_string(),
                })),
            )
                .into_response()
        }
    }
}

/// Extracts the verified `AuthenticatedTenant` inserted by `require_gateway_assertion`.
pub fn extract_authenticated_tenant(
    parts: &http::request::Parts,
) -> Result<&AuthenticatedTenant, AuthError> {
    parts
        .extensions
        .get::<AuthenticatedTenant>()
        .ok_or(AuthError::MissingAuthenticatedContext)
}

/// Derives `tenant_id` exclusively from the verified gateway assertion, failing closed if the
/// caller supplied a conflicting `tenant_id` in the JSON-RPC body.
pub fn resolve_verified_tenant_id(
    auth: &AuthenticatedTenant,
    caller_supplied: Option<&str>,
) -> Result<String, AuthError> {
    if let Some(supplied) = caller_supplied.map(str::trim).filter(|s| !s.is_empty()) {
        if supplied != auth.tenant_id {
            return Err(AuthError::TenantMismatch {
                verified: auth.tenant_id.clone(),
                supplied: supplied.to_owned(),
            });
        }
    }
    Ok(auth.tenant_id.clone())
}

/// Enforces loopback-only binding unless mTLS client certificate termination is explicitly configured.
pub fn validate_bind_addr(addr: SocketAddr, mtls_configured: bool) -> Result<(), AuthError> {
    if !addr.ip().is_loopback() && !mtls_configured {
        return Err(AuthError::InsecureBindAddress(addr));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn verifier_accepts_valid_signed_assertion_and_rejects_tampering() {
        let verifier = GatewayAssertionVerifier::new(b"gateway-signing-secret-32-bytes!").unwrap();
        let now = 1_760_000_000;
        let claims = GatewayAssertionClaims {
            tenant_id: "tenant-alpha".into(),
            sub: "spiffe://arkhe.internal/ns/prod/sa/tenant-alpha".into(),
            iat: now - 5,
            exp: now + 60,
            jti: Some("jti-1".into()),
            cert_thumbprint: Some("ab".repeat(32)),
        };

        let token = verifier.sign(&claims).unwrap();
        let verified = verifier.verify_at(&token, now).unwrap();
        assert_eq!(verified.tenant_id, "tenant-alpha");
        assert_eq!(verified.subject, claims.sub);

        // Tamper signature
        let tampered = format!("{token}x");
        assert!(matches!(
            verifier.verify_at(&tampered, now),
            Err(AuthError::MalformedAssertion | AuthError::InvalidSignature)
        ));

        // Expired
        assert!(matches!(
            verifier.verify_at(&token, now + 61),
            Err(AuthError::Expired)
        ));

        // Wrong key
        let other = GatewayAssertionVerifier::new(b"different-secret").unwrap();
        assert!(matches!(
            other.verify_at(&token, now),
            Err(AuthError::InvalidSignature)
        ));
    }

    #[test]
    fn resolve_verified_tenant_blocks_body_spoofing() {
        let auth = AuthenticatedTenant {
            tenant_id: "tenant-alpha".into(),
            subject: "spiffe://arkhe/alpha".into(),
            cert_thumbprint: None,
            exp: 9999999999,
        };
        assert_eq!(
            resolve_verified_tenant_id(&auth, None).unwrap(),
            "tenant-alpha"
        );
        assert_eq!(
            resolve_verified_tenant_id(&auth, Some("")).unwrap(),
            "tenant-alpha"
        );
        assert_eq!(
            resolve_verified_tenant_id(&auth, Some("tenant-alpha")).unwrap(),
            "tenant-alpha"
        );
        assert!(matches!(
            resolve_verified_tenant_id(&auth, Some("tenant-beta")),
            Err(AuthError::TenantMismatch { .. })
        ));
    }

    #[test]
    fn validate_bind_addr_enforces_loopback_without_mtls() {
        let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);
        let wildcard = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080);
        assert!(validate_bind_addr(loopback, false).is_ok());
        assert!(validate_bind_addr(wildcard, false).is_err());
        assert!(validate_bind_addr(wildcard, true).is_ok());
    }
}
