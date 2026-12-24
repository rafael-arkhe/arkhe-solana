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
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};

type HmacSha256 = Hmac<Sha256>;

/// Scope required to query `arkhe-runtime` evidence via `get_runtime_evidence` when using Bearer JWT auth.
pub const SCOPE_RUNTIME_EVIDENCE_READ: &str = "runtime:evidence:read";

/// Cryptographically signed gateway assertion header injected by the mTLS ingress gateway.
pub const GATEWAY_ASSERTION_HEADER: &str = "x-arkhe-gateway-assertion";
pub const DEFAULT_MAX_ASSERTION_TTL_SECS: i64 = 300;
pub const DEFAULT_MAX_CLOCK_SKEW_SECS: i64 = 30;

/// Authentication mechanism that produced an `AuthenticatedTenant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthSource {
    GatewayAssertion,
    BearerJwt,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedTenant {
    pub tenant_id: String,
    pub subject: String,
    pub scopes: BTreeSet<String>,
    pub cert_thumbprint: Option<String>,
    pub exp: i64,
    pub auth_source: AuthSource,
}

impl AuthenticatedTenant {
    pub fn new(
        tenant_id: impl Into<String>,
        scopes: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            subject: String::new(),
            scopes: scopes.into_iter().map(Into::into).collect(),
            cert_thumbprint: None,
            exp: i64::MAX,
            auth_source: AuthSource::BearerJwt,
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
            scopes: BTreeSet::new(),
            cert_thumbprint: claims
                .cert_thumbprint
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
            exp: claims.exp,
            auth_source: AuthSource::GatewayAssertion,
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

impl JwtAuthConfig {
    /// Loads JWT verification settings from environment variables.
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
    exp: i64,
}

/// Default minimum interval between outbound remote JWKS refreshes.
pub const DEFAULT_JWKS_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
/// Maximum allowed byte size for an outbound remote JWKS HTTP response body (256 KiB).
pub const MAX_JWKS_RESPONSE_BYTES: usize = 256 * 1024;
/// TCP/TLS connect timeout for remote JWKS fetches.
pub const JWKS_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// End-to-end request timeout for remote JWKS fetches.
pub const JWKS_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Upper bound for negatively cached unknown `kid` entries in remote JWKS mode.
const MAX_NEGATIVE_KID_CACHE_ENTRIES: usize = 1024;

/// Validates a remote JWKS endpoint URL before issuing any outbound HTTP request.
///
/// Enforces:
/// - `https://` scheme, or `http://` strictly for loopback hosts (`127.0.0.0/8`, `::1`, `localhost`)
/// - no embedded `user:pass@` credentials
/// - no link-local (`169.254.0.0/16`, `fe80::/10`), unspecified (`0.0.0.0`, `::`), or cloud metadata hosts
pub fn validate_jwks_url(raw_url: &str) -> Result<reqwest::Url, AuthConfigError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(AuthConfigError::InvalidKey(
            "ARKHE_JWT_JWKS_URL must not be empty".into(),
        ));
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|e| {
        AuthConfigError::InvalidKey(format!("invalid ARKHE_JWT_JWKS_URL '{trimmed}': {e}"))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AuthConfigError::InvalidKey(
            "ARKHE_JWT_JWKS_URL must not contain embedded userinfo credentials".into(),
        ));
    }
    let host = parsed.host_str().filter(|h| !h.is_empty()).ok_or_else(|| {
        AuthConfigError::InvalidKey("ARKHE_JWT_JWKS_URL must include a valid host".into())
    })?;
    let host_unbracketed = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let is_loopback = if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                if v4.is_link_local() || v4.is_unspecified() {
                    return Err(AuthConfigError::InvalidKey(format!(
                        "ARKHE_JWT_JWKS_URL host '{host}' is in a forbidden link-local/metadata range"
                    )));
                }
                v4.is_loopback()
            }
            IpAddr::V6(v6) => {
                let is_link_local_v6 = (v6.segments()[0] & 0xffc0) == 0xfe80;
                let mapped_forbidden = v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_link_local() || v4.is_unspecified());
                if is_link_local_v6 || v6.is_unspecified() || mapped_forbidden {
                    return Err(AuthConfigError::InvalidKey(format!(
                        "ARKHE_JWT_JWKS_URL host '{host}' is in a forbidden link-local/metadata range"
                    )));
                }
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        }
    } else {
        let normalized = host_unbracketed.trim_end_matches('.').to_ascii_lowercase();
        if matches!(
            normalized.as_str(),
            "metadata.google.internal"
                | "metadata.goog"
                | "metadata"
                | "instance-data"
                | "metadata.azure.internal"
        ) {
            return Err(AuthConfigError::InvalidKey(format!(
                "ARKHE_JWT_JWKS_URL host '{host}' targets a forbidden metadata endpoint"
            )));
        }
        normalized == "localhost" || normalized.ends_with(".localhost")
    };

    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if is_loopback => Ok(parsed),
        scheme => Err(AuthConfigError::InvalidKey(format!(
            "ARKHE_JWT_JWKS_URL must use https:// (or http:// only for loopback), got '{scheme}://{host}'"
        ))),
    }
}
#[derive(Clone, Copy)]
enum KeyFamily {
    Rsa,
    Ec,
    Okp,
}

impl KeyFamily {
    fn from_jwk(jwk: &Jwk) -> Option<Self> {
        match &jwk.algorithm {
            AlgorithmParameters::RSA(_) => Some(Self::Rsa),
            AlgorithmParameters::EllipticCurve(_) => Some(Self::Ec),
            AlgorithmParameters::OctetKeyPair(_) => Some(Self::Okp),
            _ => None,
        }
    }

    fn matches(self, alg: Algorithm) -> bool {
        matches!(
            (self, alg),
            (
                Self::Rsa,
                Algorithm::RS256 | Algorithm::RS384 | Algorithm::RS512
            ) | (Self::Ec, Algorithm::ES256 | Algorithm::ES384)
                | (Self::Okp, Algorithm::EdDSA)
        )
    }
}

#[derive(Clone)]
struct CachedJwkEntry {
    family: Option<KeyFamily>,
    decoding_key: Option<DecodingKey>,
}

impl CachedJwkEntry {
    fn from_jwk(jwk: &Jwk) -> Self {
        let family = KeyFamily::from_jwk(jwk);
        let decoding_key = if family.is_some() {
            DecodingKey::from_jwk(jwk).ok()
        } else {
            None
        };
        Self {
            family,
            decoding_key,
        }
    }

    fn select_for_alg(&self, alg: Algorithm) -> Result<DecodingKey, AuthError> {
        if !self.family.is_some_and(|family| family.matches(alg)) {
            return Err(AuthError::DisallowedAlgorithm);
        }
        self.decoding_key.clone().ok_or(AuthError::InvalidToken)
    }
}

struct CachedJwks {
    by_kid: HashMap<String, CachedJwkEntry>,
    single_key: Option<CachedJwkEntry>,
}

impl CachedJwks {
    fn from_jwk_set(jwks: &JwkSet) -> Self {
        let mut by_kid = HashMap::with_capacity(jwks.keys.len());
        let mut single_key = None;

        for (idx, jwk) in jwks.keys.iter().enumerate() {
            let entry = CachedJwkEntry::from_jwk(jwk);
            if jwks.keys.len() == 1 && idx == 0 {
                single_key = Some(entry.clone());
            }
            if let Some(kid) = jwk.common.key_id.as_deref() {
                by_kid.entry(kid.to_owned()).or_insert(entry);
            }
        }

        Self { by_kid, single_key }
    }

    fn select_key(&self, alg: Algorithm, kid: Option<&str>) -> Result<DecodingKey, AuthError> {
        let entry = if let Some(kid) = kid {
            self.by_kid.get(kid).ok_or(AuthError::KeyNotFound)?
        } else if let Some(single) = &self.single_key {
            single
        } else {
            return Err(AuthError::KeyNotFound);
        };
        entry.select_for_alg(alg)
    }

    fn contains_kid(&self, kid: &str) -> bool {
        self.by_kid.contains_key(kid)
    }
}

struct RemoteJwksState {
    cached: CachedJwks,
    last_refresh: Option<Instant>,
    negative_kids: HashMap<String, Instant>,
}

impl RemoteJwksState {
    fn new(cached: CachedJwks) -> Self {
        Self {
            cached,
            last_refresh: None,
            negative_kids: HashMap::new(),
        }
    }

    fn is_refresh_suppressed(&self, kid: Option<&str>, now: Instant, cooldown: Duration) -> bool {
        if let Some(last) = self.last_refresh {
            if now.saturating_duration_since(last) < cooldown {
                return true;
            }
        }
        if let Some(kid) = kid {
            if let Some(&expires_at) = self.negative_kids.get(kid) {
                if now < expires_at {
                    return true;
                }
            }
        }
        false
    }

    fn insert_negative_kid(&mut self, kid: &str, expires_at: Instant, now: Instant) {
        if let Some(existing) = self.negative_kids.get_mut(kid) {
            *existing = expires_at;
            return;
        }
        if self.negative_kids.len() >= MAX_NEGATIVE_KID_CACHE_ENTRIES {
            self.negative_kids.retain(|_, exp| *exp > now);
        }
        if self.negative_kids.len() >= MAX_NEGATIVE_KID_CACHE_ENTRIES {
            if let Some(oldest_key) = self
                .negative_kids
                .iter()
                .min_by_key(|(_, exp)| **exp)
                .map(|(k, _)| k.clone())
            {
                self.negative_kids.remove(&oldest_key);
            }
        }
        self.negative_kids.insert(kid.to_owned(), expires_at);
    }
}

enum KeyStore {
    StaticPem {
        pem_bytes: Vec<u8>,
    },
    StaticJwks {
        cached: CachedJwks,
    },
    RemoteJwks {
        url: String,
        http: reqwest::Client,
        state: RwLock<RemoteJwksState>,
        refresh_lock: Mutex<()>,
        refresh_cooldown: Duration,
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
                KeyStore::StaticJwks {
                    cached: CachedJwks::from_jwk_set(&jwks),
                }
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
                let validated_url = validate_jwks_url(url)?;
                let normalized_url = validated_url.to_string();
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(JWKS_CONNECT_TIMEOUT)
                    .timeout(JWKS_REQUEST_TIMEOUT)
                    .build()
                    .map_err(|e| AuthConfigError::JwksFetch {
                        url: normalized_url.clone(),
                        reason: e.to_string(),
                    })?;
                let jwks = fetch_jwks(&http, &normalized_url).await?;
                let cached = CachedJwks::from_jwk_set(&jwks);
                Ok(Self {
                    issuer,
                    audience,
                    leeway_secs: config.leeway_secs,
                    keys: KeyStore::RemoteJwks {
                        url: normalized_url,
                        http,
                        state: RwLock::new(RemoteJwksState::new(cached)),
                        refresh_lock: Mutex::new(()),
                        refresh_cooldown: DEFAULT_JWKS_REFRESH_COOLDOWN,
                    },
                })
            }
        }
    }

    /// Overrides the remote JWKS refresh cooldown window.
    ///
    /// Has no effect for static PEM or static JWKS authenticators.
    pub fn with_jwks_refresh_cooldown(mut self, cooldown: Duration) -> Self {
        if let KeyStore::RemoteJwks {
            refresh_cooldown, ..
        } = &mut self.keys
        {
            *refresh_cooldown = cooldown;
        }
        self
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

        let subject = token_data
            .claims
            .sub
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();

        Ok(AuthenticatedTenant {
            tenant_id,
            subject,
            scopes,
            cert_thumbprint: None,
            exp: token_data.claims.exp,
            auth_source: AuthSource::BearerJwt,
        })
    }

    async fn resolve_decoding_key(
        &self,
        alg: Algorithm,
        kid: Option<&str>,
    ) -> Result<DecodingKey, AuthError> {
        match &self.keys {
            KeyStore::StaticPem { pem_bytes } => decoding_key_from_pem(alg, pem_bytes),
            KeyStore::StaticJwks { cached } => cached.select_key(alg, kid),
            KeyStore::RemoteJwks {
                url,
                http,
                state,
                refresh_lock,
                refresh_cooldown,
            } => {
                // Fast path: pre-parsed read-lock lookup with immediate short-circuit on
                // non-KeyNotFound errors and active cooldown / negative cache hits.
                {
                    let guard = state.read().await;
                    match guard.cached.select_key(alg, kid) {
                        Ok(key) => return Ok(key),
                        Err(AuthError::KeyNotFound) => {
                            if guard.is_refresh_suppressed(kid, Instant::now(), *refresh_cooldown) {
                                return Err(AuthError::KeyNotFound);
                            }
                        }
                        Err(err) => return Err(err),
                    }
                }

                // Singleflight path: serialize outbound refreshes and re-check cache/cooldown.
                let _refresh_guard = refresh_lock.lock().await;
                {
                    let guard = state.read().await;
                    match guard.cached.select_key(alg, kid) {
                        Ok(key) => return Ok(key),
                        Err(AuthError::KeyNotFound) => {
                            if guard.is_refresh_suppressed(kid, Instant::now(), *refresh_cooldown) {
                                return Err(AuthError::KeyNotFound);
                            }
                        }
                        Err(err) => return Err(err),
                    }
                }

                // Fetch and pre-parse JWKS outside any RwLock guard so readers are never stalled.
                let fetch_result = fetch_jwks(http, url)
                    .await
                    .map(|jwks| CachedJwks::from_jwk_set(&jwks));
                let now = Instant::now();

                match fetch_result {
                    Ok(refreshed_cached) => {
                        let lookup = refreshed_cached.select_key(alg, kid);
                        {
                            let mut guard = state.write().await;
                            let state_mut = &mut *guard;
                            state_mut.cached = refreshed_cached;
                            state_mut.last_refresh = Some(now);
                            let cached = &state_mut.cached;
                            state_mut
                                .negative_kids
                                .retain(|k, exp| *exp > now && !cached.contains_kid(k));
                            if matches!(lookup, Err(AuthError::KeyNotFound)) {
                                if let Some(kid) = kid {
                                    state_mut.insert_negative_kid(
                                        kid,
                                        now + *refresh_cooldown,
                                        now,
                                    );
                                }
                            }
                        }
                        lookup
                    }
                    Err(err) => {
                        tracing::warn!(
                            url = %url,
                            reason = %err,
                            "Failed to refresh remote JWKS; keeping last known key set and applying refresh backoff"
                        );
                        let mut guard = state.write().await;
                        guard.last_refresh = Some(now);
                        if let Some(kid) = kid {
                            guard.insert_negative_kid(kid, now + *refresh_cooldown, now);
                        }
                        Err(AuthError::KeyNotFound)
                    }
                }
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

async fn fetch_jwks(http: &reqwest::Client, url: &str) -> Result<JwkSet, AuthConfigError> {
    let validated = validate_jwks_url(url)?;
    let mut resp = http
        .get(validated)
        .send()
        .await
        .map_err(|e| AuthConfigError::JwksFetch {
            url: url.to_owned(),
            reason: e.to_string(),
        })?;
    if resp.status().is_redirection() {
        return Err(AuthConfigError::JwksFetch {
            url: url.to_owned(),
            reason: format!("HTTP {} (redirects disallowed)", resp.status()),
        });
    }
    if !resp.status().is_success() {
        return Err(AuthConfigError::JwksFetch {
            url: url.to_owned(),
            reason: format!("HTTP {}", resp.status()),
        });
    }
    if let Some(content_length) = resp.content_length() {
        if content_length > MAX_JWKS_RESPONSE_BYTES as u64 {
            return Err(AuthConfigError::JwksFetch {
                url: url.to_owned(),
                reason: format!(
                    "JWKS response Content-Length ({content_length} bytes) exceeds maximum allowed ({MAX_JWKS_RESPONSE_BYTES} bytes)"
                ),
            });
        }
    }
    let initial_cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or(0)
        .min(MAX_JWKS_RESPONSE_BYTES);
    let mut body = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp.chunk().await.map_err(|e| AuthConfigError::JwksFetch {
        url: url.to_owned(),
        reason: e.to_string(),
    })? {
        if body.len().saturating_add(chunk.len()) > MAX_JWKS_RESPONSE_BYTES {
            return Err(AuthConfigError::JwksFetch {
                url: url.to_owned(),
                reason: format!(
                    "JWKS response body exceeds maximum allowed ({MAX_JWKS_RESPONSE_BYTES} bytes)"
                ),
            });
        }
        body.extend_from_slice(&chunk);
    }
    let jwks: JwkSet = serde_json::from_slice(&body).map_err(|e| AuthConfigError::JwksFetch {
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

fn unauthorized_response() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response()
}

/// Axum middleware enforcing signed Bearer JWT authentication on `/mcp`.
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
            scopes: BTreeSet::new(),
            cert_thumbprint: None,
            exp: 9999999999,
            auth_source: AuthSource::GatewayAssertion,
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

    fn test_ed25519_jwk(kid: Option<&str>, seed: u8) -> serde_json::Value {
        let x = URL_SAFE_NO_PAD.encode([seed; 32]);
        let mut obj = json!({
            "kty": "OKP",
            "crv": "Ed25519",
            "alg": "EdDSA",
            "use": "sig",
            "x": x,
        });
        if let Some(kid) = kid {
            obj["kid"] = json!(kid);
        }
        obj
    }

    #[test]
    fn cached_jwks_preserves_single_key_fallback_and_rejects_multi_key_without_kid() {
        let single_set: JwkSet =
            serde_json::from_value(json!({ "keys": [test_ed25519_jwk(None, 7)] })).unwrap();
        let cached_single = CachedJwks::from_jwk_set(&single_set);
        assert!(cached_single.select_key(Algorithm::EdDSA, None).is_ok());
        assert!(matches!(
            cached_single.select_key(Algorithm::RS256, None),
            Err(AuthError::DisallowedAlgorithm)
        ));

        let multi_set: JwkSet = serde_json::from_value(json!({
            "keys": [
                test_ed25519_jwk(Some("k1"), 1),
                test_ed25519_jwk(Some("k2"), 2),
            ]
        }))
        .unwrap();
        let cached_multi = CachedJwks::from_jwk_set(&multi_set);
        assert!(matches!(
            cached_multi.select_key(Algorithm::EdDSA, None),
            Err(AuthError::KeyNotFound)
        ));
        assert!(cached_multi
            .select_key(Algorithm::EdDSA, Some("k1"))
            .is_ok());
        assert!(cached_multi
            .select_key(Algorithm::EdDSA, Some("k2"))
            .is_ok());
    }

    #[test]
    fn negative_kid_cache_is_bounded_and_evicts_expired_or_oldest_entries() {
        let single_set: JwkSet =
            serde_json::from_value(json!({ "keys": [test_ed25519_jwk(Some("k1"), 1)] })).unwrap();
        let mut state = RemoteJwksState::new(CachedJwks::from_jwk_set(&single_set));
        let start = Instant::now();

        for i in 0..(MAX_NEGATIVE_KID_CACHE_ENTRIES + 64) {
            let expires_at = start + Duration::from_secs(10 + i as u64);
            state.insert_negative_kid(&format!("unknown-{i}"), expires_at, start);
            assert!(state.negative_kids.len() <= MAX_NEGATIVE_KID_CACHE_ENTRIES);
        }

        assert_eq!(state.negative_kids.len(), MAX_NEGATIVE_KID_CACHE_ENTRIES);
        assert!(
            !state.negative_kids.contains_key("unknown-0"),
            "oldest entry should have been evicted once cap was exceeded"
        );
        assert!(state
            .negative_kids
            .contains_key(&format!("unknown-{}", MAX_NEGATIVE_KID_CACHE_ENTRIES + 63)));
    }

    #[tokio::test]
    async fn remote_jwks_failure_sets_backoff_and_keeps_last_good_keys() {
        use axum::{routing::get, Router};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tokio::net::TcpListener;

        let hits = Arc::new(AtomicUsize::new(0));
        let fail_upstream = Arc::new(AtomicBool::new(false));
        let hits_clone = Arc::clone(&hits);
        let fail_clone = Arc::clone(&fail_upstream);
        let initial_doc = json!({ "keys": [test_ed25519_jwk(Some("k1"), 9)] });

        let app = Router::new().route(
            "/jwks",
            get(move || {
                let hits = Arc::clone(&hits_clone);
                let fail = Arc::clone(&fail_clone);
                let doc = initial_doc.clone();
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    if fail.load(Ordering::SeqCst) {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "error": "upstream down" })),
                        );
                    }
                    (StatusCode::OK, Json(doc))
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let auth = JwtAuthenticator::from_config_async(JwtAuthConfig {
            issuer: "https://issuer.test".into(),
            audience: "arkhe-test".into(),
            key_source: JwtKeySource::JwksUrl(format!("http://{addr}/jwks")),
            leeway_secs: 0,
        })
        .await
        .unwrap()
        .with_jwks_refresh_cooldown(Duration::from_secs(30));

        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Upstream starts returning 500; concurrent misses should trigger 1 failed refresh
        // and then back off without losing the cached valid key "k1".
        fail_upstream.store(true, Ordering::SeqCst);
        for _ in 0..5 {
            assert!(matches!(
                auth.resolve_decoding_key(Algorithm::EdDSA, Some("missing-kid"))
                    .await,
                Err(AuthError::KeyNotFound)
            ));
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            2,
            "failed refresh should apply cooldown backoff"
        );
        assert!(
            auth.resolve_decoding_key(Algorithm::EdDSA, Some("k1"))
                .await
                .is_ok(),
            "last known good key must remain active after upstream 5xx refresh failure"
        );

        server.abort();
    }
}
