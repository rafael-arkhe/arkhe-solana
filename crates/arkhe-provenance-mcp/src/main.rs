use anyhow::Context;
use arkhe_provenance_mcp::{
    build_mcp_router, validate_bind_addr, ArkheMcp, ArkheMcpConfig, GatewayAssertionVerifier,
};
use sqlx::postgres::PgPoolOptions;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn resolve_bind_addr() -> anyhow::Result<SocketAddr> {
    let bind_raw = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1".into());
    let bind_trimmed = bind_raw.trim();
    if let Ok(sock) = bind_trimmed.parse::<SocketAddr>() {
        return Ok(sock);
    }
    let ip: IpAddr = bind_trimmed
        .parse()
        .context("BIND_ADDR must be a valid IP address or IP:PORT")?;
    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse()
        .context("PORT must be u16")?;
    Ok(SocketAddr::from((ip, port)))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,arkhe_provenance_mcp=info".into()),
        )
        .init();

    // Fail closed at startup if JWT verification configuration is missing or invalid.
    let auth_config = JwtAuthConfig::from_env().context(
        "JWT authentication configuration is required; refusing to start unauthenticated",
    )?;
    let authenticator = Arc::new(
        JwtAuthenticator::from_config_async(auth_config)
            .await
            .context("failed to initialize JWT authenticator")?,
    );

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL is required")?;
    let preflight_url =
        std::env::var("ARKHE_PREFLIGHT_URL").context("ARKHE_PREFLIGHT_URL is required")?;
    let price_book_version =
        std::env::var("ARKHE_PRICE_BOOK_VERSION").unwrap_or_else(|_| "phase-a-free-v1".into());
    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse()
        .context("PORT must be u16")?;
    let bind_ip: IpAddr = std::env::var("ARKHE_BIND_ADDR")
        .unwrap_or_else(|_| Ipv4Addr::LOCALHOST.to_string())
        .parse()
        .context("ARKHE_BIND_ADDR must be a valid IP address")?;
    let mtls_configured = std::env::var("ARKHE_MTLS_CERT_PATH")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
        && std::env::var("ARKHE_MTLS_KEY_PATH")
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
        && std::env::var("ARKHE_MTLS_CLIENT_CA_PATH")
            .ok()
            .is_some_and(|v| !v.trim().is_empty());

    let addr = SocketAddr::new(bind_ip, port);
    validate_bind_addr(addr, mtls_configured)?;

    let verifier =
        Arc::new(GatewayAssertionVerifier::from_env().context(
            "ARKHE_GATEWAY_SIGNING_KEY is required to verify gateway identity assertions",
        )?);

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await
        .context("failed to connect to PostgreSQL")?;

    // Startup invariant: metering schema must exist before accepting tool calls.
    sqlx::query("SELECT 1 FROM usage_events LIMIT 1")
        .fetch_optional(&pool)
        .await
        .context("usage_events missing; run database migrations first")?;

    let mcp_config = ArkheMcpConfig::from_env();
    let runtime_configured = mcp_config
        .runtime_url
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty());
    let shared = ArkheMcp::new(pool, preflight_url, price_book_version, mcp_config)?;
    let runtime_evidence_configured = shared.runtime_evidence_configured();
    tracing::info!(
        runtime_evidence_enabled = runtime_configured,
        "Initialized Arkhe provenance MCP service"
    );

    let cancellation = CancellationToken::new();
    let app = build_mcp_router(shared.clone(), verifier, cancellation.child_token());

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(
        %addr,
        runtime_client_configured = runtime_evidence_configured,
        "Arkhe metered MCP server listening"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            cancellation.cancel();
        })
        .await?;

    Ok(())
}
