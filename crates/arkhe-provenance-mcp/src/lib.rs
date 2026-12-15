pub mod auth;
pub mod metering;
pub mod preflight;
pub mod royalty;
pub mod runtime_client;
pub mod runtime_evidence;
pub mod server;
pub mod settlement;
pub mod tools;

pub use auth::{
    extract_authenticated_tenant, require_gateway_assertion, resolve_verified_tenant_id,
    validate_bind_addr, AuthenticatedTenant, GatewayAssertionClaims, GatewayAssertionVerifier,
    GATEWAY_ASSERTION_HEADER,
};
pub use server::{ArkheMcp, ArkheMcpConfig};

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
