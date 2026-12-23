pub mod auth;
pub mod metering;
pub mod preflight;
pub mod royalty;
pub mod runtime_client;
pub mod server;
pub mod settlement;
pub mod settlement_codec;
pub mod settlement_rpc;
pub mod tools;

pub use auth::{
    extract_authenticated_tenant, jwt_auth_middleware, require_gateway_assertion,
    resolve_verified_tenant_id, validate_bind_addr, validate_jwks_url, AuthConfigError, AuthError,
    AuthSource, AuthenticatedTenant, GatewayAssertionClaims, GatewayAssertionVerifier,
    JwtAuthConfig, JwtAuthenticator, JwtKeySource, GATEWAY_ASSERTION_HEADER, JWKS_CONNECT_TIMEOUT,
    JWKS_REQUEST_TIMEOUT, MAX_JWKS_RESPONSE_BYTES, SCOPE_RUNTIME_EVIDENCE_READ,
};
pub use server::{
    build_router, prepare_listener_mtls, serve_router_with_mtls, ArkheMcp, ArkheMcpConfig,
    MtlsConfig,
};

use axum::{middleware, routing::get, Router};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Builds the Axum router with an unauthenticated minimal `/health` liveness route and
/// a cryptographically authenticated `/mcp` route requiring a verified gateway assertion.
pub fn build_mcp_router(
    shared: ArkheMcp,
    verifier: Arc<GatewayAssertionVerifier>,
    cancellation: CancellationToken,
) -> Router {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_cancellation_token(cancellation);

    let service = StreamableHttpService::new(
        move || Ok(shared.clone()),
        LocalSessionManager::default().into(),
        config,
    );

    let mcp_router =
        Router::new()
            .nest_service("/mcp", service)
            .route_layer(middleware::from_fn_with_state(
                verifier,
                require_gateway_assertion,
            ));

    Router::new()
        .route("/health", get(|| async { "ok" }))
        .merge(mcp_router)
}
