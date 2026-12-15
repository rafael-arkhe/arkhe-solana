use axum::{
    extract::{Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use hmac::{Hmac, Mac};
use jsonwebtoken::{
    decode, decode_header,
    jwk::{AlgorithmParameters, Jwk, JwkSet},
    Algorithm, DecodingKey, Validation,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;

type HmacSha256 = Hmac<Sha256>;

/// Scope required to query `arkhe-runtime` evidence via `get_runtime_evidence` under Bearer JWT auth.
pub const SCOPE_RUNTIME_EVIDENCE_READ: &str = "runtime:evidence:read";

/// Cryptographically signed gateway assertion header injected by the mTLS ingress gateway.
pub const GATEWAY_ASSERTION_HEADER: &str = "x-arkhe-gateway-assertion";
pub const DEFAULT_MAX_ASSERTION_TTL_SECS: i64 = 300;
pub const DEFAULT_MAX_CLOCK_SKEW_SECS: i64 = 30;

/// Authentication mechanism that produced an `AuthenticatedTenant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    BearerJwt,
    GatewayAssertion,
}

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

/// Immutable caller identity extracted from a verified Bearer JWT or mTLS gateway assertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedTenant {
    pub tenant_id: String,
    pub scopes: BTreeSet<String>,
    pub subject: Option<String>,
    pub cert_thumbprint: Option<String>,
    pub exp: Option<i64>,
    pub method: AuthMethod,
}

impl AuthenticatedTenant {
    pub fn new(
        tenant_id: impl Into<String>,
        scopes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            scopes: scopes.into_iter().map(Into::into).collect(),
            subject: None,
            cert_thumbprint: None,
            exp: None,
            method: AuthMethod::BearerJwt,
        }
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.contains(scope)
    }
}

/// Source of cryptographic verification keys for JWT validation.
#[derive(Debug, Clone)]
pub enum JwtKeySource {
    /// Static PEM-encoded asymmetric public key (RSA, EC, or Ed25519).
    PublicKeyPem(String),
    /// Static JWKS JSON document.
    JwksJson(String),
    /// Remote JWKS endpoint URL fetched at startup and refreshed on unknown `kid`.
    JwksUrl(String),
}

/// Fail-closed JWT verification configuration.
#[derive(Debug, Clone)]
pub struct JwtAuthConfig {
    pub issuer: String,
    pub audience: String,
    pub key_source: JwtKeySource,
    pub leeway_secs: u64,
}

#[derive(Debug, Error)]
pub enum AuthConfigError {
    #[error("missing required JWT configuration: {0}")]
    Missing(&'static str),
    #[error("invalid JWT key configuration: {0}")]
    InvalidKey(String),
    #[error("failed to fetch JWKS from {url}: {reason}")]
    JwksFetch { url: String, reason: String },
}

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("missing or malformed Authorization Bearer header")]
    MissingBearerToken,
    #[error("unsupported or disallowed JWT signing algorithm")]
    DisallowedAlgorithm,
    #[error("no matching verification key for JWT")]
    KeyNotFound,
    #[error("invalid or expired JWT")]
    InvalidToken,
    #[error("JWT missing required non-empty tenant_id claim")]
    MissingTenantClaim,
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
    #[error("missing verified tenant context on request")]
    MissingAuthenticatedContext,
    #[error("tenant_id mismatch: request supplied '{supplied}' but verified assertion belongs to '{verified}'")]
    TenantMismatch { verified: String, supplied: String },
    #[error("refusing to bind non-loopback address {0} without mTLS listener configuration")]
    InsecureBindAddress(SocketAddr),
}

impl JwtAuthConfig {
    /// Loads JWT verification settings from environment variables.
    ///
    /// Fails closed if `ARKHE_JWT_ISSUER`, `ARKHE_JWT_AUDIENCE`, or a key source
    /// (`ARKHE_JWT_PUBLIC_KEY_PEM`, `ARKHE_JWT_JWKS_JSON`, or `ARKHE_JWT_JWKS_URL`)
    /// is missing or empty.
    pub fn from_env() -> Result<Self, AuthConfigError> {
        let issuer = non_empty_env("ARKHE_JWT_ISSUER")
            .ok_or(AuthConfigError::Missing("ARKHE_JWT_ISSUER"))?;
        let audience = non_empty_env("ARKHE_JWT_AUDIENCE")
            .ok_or(AuthConfigError::Missing("ARKHE_JWT_AUDIENCE"))?;

        let key_source = if let Some(pem) = non_empty_env("ARKHE_JWT_PUBLIC_KEY_PEM") {
            JwtKeySource::PublicKeyPem(pem)
        } else if let Some(jwks_json) = non_empty_env("ARKHE_JWT_JWKS_JSON") {
            JwtKeySource::JwksJson(jwks_json)
        } else if let Some(jwks_url) = non_empty_env("ARKHE_JWT_JWKS_URL") {
            JwtKeySource::JwksUrl(jwks_url)
        } else {
            return Err(AuthConfigError::Missing(
                "one of ARKHE_JWT_PUBLIC_KEY_PEM, ARKHE_JWT_JWKS_JSON, or ARKHE_JWT_JWKS_URL",
            ));
        };

        let leeway_secs = non_empty_env("ARKHE_JWT_LEEWAY_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);

        Ok(Self {
            issuer,
            audience,
            key_source,
            leeway_secs,
        })
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

#[derive(Debug, Deserialize)]
struct JwtClaims {
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    tenant_id: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    scp: Option<Vec<String>>,
    #[serde(default)]
    exp: Option<i64>,
}

enum KeyStore {
    StaticPem {
        pem_bytes: Vec<u8>,
    },
    StaticJwks {
        jwks: JwkSet,
    },
    RemoteJwks {
        url: String,
        http: reqwest::Client,
        jwks: RwLock<JwkSet>,
    },
}

/// Validates signed Bearer JWTs and extracts immutable `AuthenticatedTenant` identities.
pub struct JwtAuthenticator {
    issuer: String,
    audience: String,
    leeway_secs: u64,
    keys: KeyStore,
}

impl JwtAuthenticator {
    /// Builds an authenticator from static PEM or JWKS JSON configuration.
    pub fn from_static_config(config: JwtAuthConfig) -> Result<Self, AuthConfigError> {
        let issuer = config.issuer.trim().to_owned();
        let audience = config.audience.trim().to_owned();
        if issuer.is_empty() {
            return Err(AuthConfigError::Missing("ARKHE_JWT_ISSUER"));
        }
        if audience.is_empty() {
            return Err(AuthConfigError::Missing("ARKHE_JWT_AUDIENCE"));
        }

        let keys = match config.key_source {
            JwtKeySource::PublicKeyPem(pem) => {
                validate_pem_key(pem.as_bytes())?;
                KeyStore::StaticPem {
                    pem_bytes: pem.into_bytes(),
                }
            }
            JwtKeySource::JwksJson(json) => {
                let jwks: JwkSet = serde_json::from_str(&json)
                    .map_err(|e| AuthConfigError::InvalidKey(format!("invalid JWKS JSON: {e}")))?;
                if jwks.keys.is_empty() {
                    return Err(AuthConfigError::InvalidKey("JWKS contains no keys".into()));
                }
                KeyStore::StaticJwks { jwks }
            }
            JwtKeySource::JwksUrl(_) => {
                return Err(AuthConfigError::InvalidKey(
                    "use JwtAuthenticator::from_config_async for ARKHE_JWT_JWKS_URL".into(),
                ));
            }
        };

        Ok(Self {
            issuer,
            audience,
            leeway_secs: config.leeway_secs,
            keys,
        })
    }

    /// Builds an authenticator from any `JwtAuthConfig`, fetching initial JWKS if configured by URL.
    pub async fn from_config_async(config: JwtAuthConfig) -> Result<Self, AuthConfigError> {
        match &config.key_source {
            JwtKeySource::PublicKeyPem(_) | JwtKeySource::JwksJson(_) => {
                Self::from_static_config(config)
            }
            JwtKeySource::JwksUrl(url) => {
                let issuer = config.issuer.trim().to_owned();
                let audience = config.audience.trim().to_owned();
                if issuer.is_empty() {
                    return Err(AuthConfigError::Missing("ARKHE_JWT_ISSUER"));
                }
                if audience.is_empty() {
                    return Err(AuthConfigError::Missing("ARKHE_JWT_AUDIENCE"));
                }
                let http = reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(5))
                    .timeout(Duration::from_secs(10))
                    .build()
                    .map_err(|e| AuthConfigError::JwksFetch {
                        url: url.clone(),
                        reason: e.to_string(),
                    })?;
                let jwks = fetch_jwks(&http, url).await?;
                Ok(Self {
                    issuer,
                    audience,
                    leeway_secs: config.leeway_secs,
                    keys: KeyStore::RemoteJwks {
                        url: url.clone(),
                        http,
                        jwks: RwLock::new(jwks),
                    },
                })
            }
        }
    }

    /// Verifies signature, `exp`, `iss`, and `aud` of a raw JWT and extracts `AuthenticatedTenant`.
    pub async fn authenticate(&self, token: &str) -> Result<AuthenticatedTenant, AuthError> {
        let header = decode_header(token).map_err(|_| AuthError::InvalidToken)?;
        if !is_allowed_asymmetric_alg(header.alg) {
            return Err(AuthError::DisallowedAlgorithm);
        }

        let decoding_key = self
            .resolve_decoding_key(header.alg, header.kid.as_deref())
            .await?;

        let mut validation = Validation::new(header.alg);
        validation.validate_exp = true;
        validation.leeway = self.leeway_secs;
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&[&self.audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);

        let token_data = decode::<JwtClaims>(token, &decoding_key, &validation)
            .map_err(|_| AuthError::InvalidToken)?;

        let tenant_id = token_data
            .claims
            .tenant_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(AuthError::MissingTenantClaim)?
            .to_owned();

        let mut scopes = BTreeSet::new();
        if let Some(scope_str) = token_data.claims.scope.as_deref() {
            for s in scope_str.split_whitespace() {
                if !s.is_empty() {
                    scopes.insert(s.to_owned());
                }
            }
        }
        if let Some(scp_list) = token_data.claims.scp {
            for s in scp_list {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    scopes.insert(trimmed.to_owned());
                }
            }
        }

        Ok(AuthenticatedTenant {
            tenant_id,
            scopes,
            subject: token_data
                .claims
                .sub
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            cert_thumbprint: None,
            exp: token_data.claims.exp,
            method: AuthMethod::BearerJwt,
        })
    }

    async fn resolve_decoding_key(
        &self,
        alg: Algorithm,
        kid: Option<&str>,
    ) -> Result<DecodingKey, AuthError> {
        match &self.keys {
            KeyStore::StaticPem { pem_bytes } => decoding_key_from_pem(alg, pem_bytes),
            KeyStore::StaticJwks { jwks } => select_jwk_key(jwks, alg, kid),
            KeyStore::RemoteJwks { url, http, jwks } => {
                {
                    let guard = jwks.read().await;
                    if let Ok(key) = select_jwk_key(&guard, alg, kid) {
                        return Ok(key);
                    }
                }
                let refreshed = fetch_jwks(http, url)
                    .await
                    .map_err(|_| AuthError::KeyNotFound)?;
                let key = select_jwk_key(&refreshed, alg, kid)?;
                *jwks.write().await = refreshed;
                Ok(key)
            }
        }
    }
}

fn is_allowed_asymmetric_alg(alg: Algorithm) -> bool {
    matches!(
        alg,
        Algorithm::RS256
            | Algorithm::RS384
            | Algorithm::RS512
            | Algorithm::ES256
            | Algorithm::ES384
            | Algorithm::EdDSA
    )
}

fn validate_pem_key(pem: &[u8]) -> Result<(), AuthConfigError> {
    if DecodingKey::from_rsa_pem(pem).is_ok()
        || DecodingKey::from_ec_pem(pem).is_ok()
        || DecodingKey::from_ed_pem(pem).is_ok()
    {
        return Ok(());
    }
    Err(AuthConfigError::InvalidKey(
        "ARKHE_JWT_PUBLIC_KEY_PEM must be a valid RSA, EC, or Ed25519 PEM public key".into(),
    ))
}

fn decoding_key_from_pem(alg: Algorithm, pem: &[u8]) -> Result<DecodingKey, AuthError> {
    match alg {
        Algorithm::RS256 | Algorithm::RS384 | Algorithm::RS512 => {
            DecodingKey::from_rsa_pem(pem).map_err(|_| AuthError::InvalidToken)
        }
        Algorithm::ES256 | Algorithm::ES384 => {
            DecodingKey::from_ec_pem(pem).map_err(|_| AuthError::InvalidToken)
        }
        Algorithm::EdDSA => DecodingKey::from_ed_pem(pem).map_err(|_| AuthError::InvalidToken),
        _ => Err(AuthError::DisallowedAlgorithm),
    }
}

fn select_jwk_key(
    jwks: &JwkSet,
    alg: Algorithm,
    kid: Option<&str>,
) -> Result<DecodingKey, AuthError> {
    let jwk: &Jwk = if let Some(kid) = kid {
        jwks.find(kid).ok_or(AuthError::KeyNotFound)?
    } else if jwks.keys.len() == 1 {
        &jwks.keys[0]
    } else {
        return Err(AuthError::KeyNotFound);
    };

    // Ensure key family matches the requested asymmetric algorithm to prevent key confusion.
    let family_matches = matches!(
        (&jwk.algorithm, alg),
        (
            AlgorithmParameters::RSA(_),
            Algorithm::RS256 | Algorithm::RS384 | Algorithm::RS512
        ) | (
            AlgorithmParameters::EllipticCurve(_),
            Algorithm::ES256 | Algorithm::ES384
        ) | (AlgorithmParameters::OctetKeyPair(_), Algorithm::EdDSA)
    );
    if !family_matches {
        return Err(AuthError::DisallowedAlgorithm);
    }

    DecodingKey::from_jwk(jwk).map_err(|_| AuthError::InvalidToken)
}

async fn fetch_jwks(http: &reqwest::Client, url: &str) -> Result<JwkSet, AuthConfigError> {
    let resp = http
        .get(url)
        .send()
        .await
        .map_err(|e| AuthConfigError::JwksFetch {
            url: url.to_owned(),
            reason: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(AuthConfigError::JwksFetch {
            url: url.to_owned(),
            reason: format!("HTTP {}", resp.status()),
        });
    }
    let jwks: JwkSet = resp.json().await.map_err(|e| AuthConfigError::JwksFetch {
        url: url.to_owned(),
        reason: e.to_string(),
    })?;
    if jwks.keys.is_empty() {
        return Err(AuthConfigError::InvalidKey("JWKS contains no keys".into()));
    }
    Ok(jwks)
}

fn extract_bearer_token(req: &Request) -> Result<&str, AuthError> {
    let header_value = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or(AuthError::MissingBearerToken)?;
    let token = header_value
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(AuthError::MissingBearerToken)?;
    Ok(token)
}

/// Axum middleware enforcing signed Bearer JWT authentication on `/mcp`.
///
/// Inserts `AuthenticatedTenant` into request extensions on success and returns
/// HTTP 401 Unauthorized on any missing or invalid token without logging raw tokens.
pub async fn jwt_auth_middleware(
    State(authenticator): State<Arc<JwtAuthenticator>>,
    mut req: Request,
    next: Next,
) -> Response {
    let token = match extract_bearer_token(&req) {
        Ok(token) => token,
        Err(err) => {
            tracing::warn!(reason = %err, "Rejected unauthenticated MCP request");
            return unauthorized_response();
        }
    };

    match authenticator.authenticate(token).await {
        Ok(tenant) => {
            req.extensions_mut().insert(tenant);
            next.run(req).await
        }
        Err(err) => {
            tracing::warn!(reason = %err, "Rejected invalid Bearer JWT on MCP request");
            unauthorized_response()
        }
    }
}

fn unauthorized_response() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response()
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
            scopes: BTreeSet::new(),
            subject: Some(subject.to_owned()),
            cert_thumbprint: claims
                .cert_thumbprint
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
            exp: Some(claims.exp),
            method: AuthMethod::GatewayAssertion,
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

/// Extracts the verified `AuthenticatedTenant` inserted by `jwt_auth_middleware` or
/// `require_gateway_assertion`.
pub fn extract_authenticated_tenant(
    parts: &http::request::Parts,
) -> Result<&AuthenticatedTenant, AuthError> {
    parts
        .extensions
        .get::<AuthenticatedTenant>()
        .filter(|auth| !auth.tenant_id.trim().is_empty())
        .ok_or(AuthError::MissingAuthenticatedContext)
}

/// Derives `tenant_id` exclusively from the verified credential, failing closed if the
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
    use jsonwebtoken::{encode, EncodingKey, Header};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::net::{IpAddr, Ipv4Addr};

    #[derive(Serialize)]
    struct TestClaims {
        sub: String,
        iss: String,
        aud: String,
        exp: usize,
        tenant_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    }

    fn ed25519_keypair_pems() -> (String, String) {
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();

        let priv_pem = pem_encode("PRIVATE KEY", pkcs8.as_ref());

        // SPKI DER prefix for Ed25519 (OID 1.3.101.112) + 32-byte public key.
        let mut spki = vec![
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        spki.extend_from_slice(keypair.public_key().as_ref());
        let pub_pem = pem_encode("PUBLIC KEY", &spki);

        (priv_pem, pub_pem)
    }

    fn pem_encode(label: &str, der: &[u8]) -> String {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        let mut out = format!("-----BEGIN {label}-----\n");
        for chunk in b64.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(chunk).unwrap());
            out.push('\n');
        }
        out.push_str(&format!("-----END {label}-----\n"));
        out
    }

    fn now_secs() -> usize {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as usize
    }

    #[tokio::test]
    async fn authenticates_valid_eddsa_jwt_and_extracts_tenant_and_scopes() {
        let (priv_pem, pub_pem) = ed25519_keypair_pems();
        let auth = JwtAuthenticator::from_static_config(JwtAuthConfig {
            issuer: "https://auth.arkhe.example".into(),
            audience: "arkhe-provenance-mcp".into(),
            key_source: JwtKeySource::PublicKeyPem(pub_pem),
            leeway_secs: 0,
        })
        .unwrap();

        let token = encode(
            &Header::new(Algorithm::EdDSA),
            &TestClaims {
                sub: "user-1".into(),
                iss: "https://auth.arkhe.example".into(),
                aud: "arkhe-provenance-mcp".into(),
                exp: now_secs() + 300,
                tenant_id: "tenant-alpha".into(),
                scope: Some("provenance:verify runtime:evidence:read".into()),
            },
            &EncodingKey::from_ed_pem(priv_pem.as_bytes()).unwrap(),
        )
        .unwrap();

        let tenant = auth.authenticate(&token).await.unwrap();
        assert_eq!(tenant.tenant_id, "tenant-alpha");
        assert_eq!(tenant.subject.as_deref(), Some("user-1"));
        assert!(tenant.has_scope(SCOPE_RUNTIME_EVIDENCE_READ));
        assert!(tenant.has_scope("provenance:verify"));
    }

    #[tokio::test]
    async fn rejects_expired_wrong_aud_wrong_iss_and_hs256_tokens() {
        let (priv_pem, pub_pem) = ed25519_keypair_pems();
        let auth = JwtAuthenticator::from_static_config(JwtAuthConfig {
            issuer: "https://auth.arkhe.example".into(),
            audience: "arkhe-provenance-mcp".into(),
            key_source: JwtKeySource::PublicKeyPem(pub_pem.clone()),
            leeway_secs: 0,
        })
        .unwrap();

        let enc = EncodingKey::from_ed_pem(priv_pem.as_bytes()).unwrap();

        // Expired token
        let expired = encode(
            &Header::new(Algorithm::EdDSA),
            &TestClaims {
                sub: "user-1".into(),
                iss: "https://auth.arkhe.example".into(),
                aud: "arkhe-provenance-mcp".into(),
                exp: now_secs() - 10,
                tenant_id: "tenant-alpha".into(),
                scope: None,
            },
            &enc,
        )
        .unwrap();
        assert!(auth.authenticate(&expired).await.is_err());

        // Wrong audience
        let wrong_aud = encode(
            &Header::new(Algorithm::EdDSA),
            &TestClaims {
                sub: "user-1".into(),
                iss: "https://auth.arkhe.example".into(),
                aud: "other-service".into(),
                exp: now_secs() + 300,
                tenant_id: "tenant-alpha".into(),
                scope: None,
            },
            &enc,
        )
        .unwrap();
        assert!(auth.authenticate(&wrong_aud).await.is_err());

        // Wrong issuer
        let wrong_iss = encode(
            &Header::new(Algorithm::EdDSA),
            &TestClaims {
                sub: "user-1".into(),
                iss: "https://evil.example".into(),
                aud: "arkhe-provenance-mcp".into(),
                exp: now_secs() + 300,
                tenant_id: "tenant-alpha".into(),
                scope: None,
            },
            &enc,
        )
        .unwrap();
        assert!(auth.authenticate(&wrong_iss).await.is_err());

        // Algorithm confusion (HS256 signed with public key PEM)
        let hs256_confusion = encode(
            &Header::new(Algorithm::HS256),
            &TestClaims {
                sub: "user-1".into(),
                iss: "https://auth.arkhe.example".into(),
                aud: "arkhe-provenance-mcp".into(),
                exp: now_secs() + 300,
                tenant_id: "tenant-alpha".into(),
                scope: None,
            },
            &EncodingKey::from_secret(pub_pem.as_bytes()),
        )
        .unwrap();
        assert!(matches!(
            auth.authenticate(&hs256_confusion).await,
            Err(AuthError::DisallowedAlgorithm)
        ));
    }

    #[test]
    fn static_config_fails_closed_when_empty() {
        let res = JwtAuthenticator::from_static_config(JwtAuthConfig {
            issuer: "".into(),
            audience: "aud".into(),
            key_source: JwtKeySource::PublicKeyPem("invalid".into()),
            leeway_secs: 0,
        });
        assert!(res.is_err());
    }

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
        assert_eq!(verified.subject.as_deref(), Some(claims.sub.as_str()));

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
            scopes: BTreeSet::new(),
            subject: Some("spiffe://arkhe/alpha".into()),
            cert_thumbprint: None,
            exp: Some(9999999999),
            method: AuthMethod::GatewayAssertion,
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
