//! Biblioteca de domínio de proveniência, preflight, royalties e liquidação Solana.
//!
//! O servidor MCP duplicado (`arkhe-provenance-mcp`) foi aposentado em favor do
//! servidor canônico `arkhe-mcp` em `rafael-arkhe/arkhe`. Esta biblioteca fornece
//! [`SolanaProvenanceAdapter`] implementando `arkhe_mcp::providers::SolanaPreflightProvider`.

pub mod auth;
pub mod metering;
pub mod preflight;
pub mod provider;
pub mod royalty;
pub mod runtime_client;
pub mod runtime_evidence;
pub mod settlement;
pub mod tools;

pub use auth::{
    extract_authenticated_tenant, jwt_auth_middleware, require_gateway_assertion,
    resolve_verified_tenant_id, validate_bind_addr, AuthConfigError, AuthError, AuthSource,
    AuthenticatedTenant, GatewayAssertionClaims, GatewayAssertionVerifier, JwtAuthConfig,
    JwtAuthenticator, JwtKeySource, GATEWAY_ASSERTION_HEADER, SCOPE_RUNTIME_EVIDENCE_READ,
};
pub use provider::SolanaProvenanceAdapter;
