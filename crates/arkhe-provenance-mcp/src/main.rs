use anyhow::Context;
use arkhe_provenance_mcp::{
    build_mcp_router, build_router, validate_bind_addr, ArkheMcp, ArkheMcpConfig,
    GatewayAssertionVerifier, JwtAuthConfig, JwtAuthenticator,
};
use sqlx::postgres::PgPoolOptions;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

enum StartupAuth {
    Jwt(Arc<JwtAuthenticator>),
    Gateway(Arc<GatewayAssertionVerifier>),
}

fn has_non_empty_env(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

fn resolve_bind_addr() -> anyhow::Result<SocketAddr> {
    let bind_raw = std::env::var("ARKHE_BIND_ADDR")
        .or_else(|_| std::env::var("BIND_ADDR"))
        .unwrap_or_else(|_| Ipv4Addr::LOCALHOST.to_string());
    let bind_trimmed = bind_raw.trim();
    if let Ok(sock) = bind_trimmed.parse::<SocketAddr>() {
        return Ok(sock);
    }
    let ip: IpAddr = bind_trimmed
        .parse()
        .context("ARKHE_BIND_ADDR/BIND_ADDR must be a valid IP address or IP:PORT")?;
    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse()
        .context("PORT must be u16")?;
    Ok(SocketAddr::from((ip, port)))
}

async fn resolve_startup_auth() -> anyhow::Result<StartupAuth> {
    let jwt_configured = has_non_empty_env("ARKHE_JWT_ISSUER")
        || has_non_empty_env("ARKHE_JWT_AUDIENCE")
        || has_non_empty_env("ARKHE_JWT_PUBLIC_KEY_PEM")
        || has_non_empty_env("ARKHE_JWT_JWKS_JSON")
        || has_non_empty_env("ARKHE_JWT_JWKS_URL");

    if jwt_configured {
        let auth_config = JwtAuthConfig::from_env().context(
            "JWT authentication configuration is incomplete; refusing to start unauthenticated",
        )?;
        let authenticator = Arc::new(
            JwtAuthenticator::from_config_async(auth_config)
                .await
                .context("failed to initialize JWT authenticator")?,
        );
        return Ok(StartupAuth::Jwt(authenticator));
    }

    if has_non_empty_env("ARKHE_GATEWAY_SIGNING_KEY") {
        let verifier = Arc::new(GatewayAssertionVerifier::from_env().context(
            "ARKHE_GATEWAY_SIGNING_KEY is required to verify gateway identity assertions",
        )?);
        return Ok(StartupAuth::Gateway(verifier));
    }

    anyhow::bail!(
        "authentication configuration is required (configure ARKHE_JWT_* for Bearer JWT auth or ARKHE_GATEWAY_SIGNING_KEY for mTLS gateway auth); refusing to start unauthenticated"
    );
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,arkhe_provenance_mcp=info".into()),
        )
        .init();

    // Fail closed at startup if authentication configuration is missing or invalid.
    let startup_auth = resolve_startup_auth().await?;

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL is required")?;
    let preflight_url =
        std::env::var("ARKHE_PREFLIGHT_URL").context("ARKHE_PREFLIGHT_URL is required")?;
    let price_book_version =
        std::env::var("ARKHE_PRICE_BOOK_VERSION").unwrap_or_else(|_| "phase-a-free-v1".into());
    let addr = resolve_bind_addr()?;
    let mtls_configured = has_non_empty_env("ARKHE_MTLS_CERT_PATH")
        && has_non_empty_env("ARKHE_MTLS_KEY_PATH")
        && has_non_empty_env("ARKHE_MTLS_CLIENT_CA_PATH");
    validate_bind_addr(addr, mtls_configured)?;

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
    let app = match startup_auth {
        StartupAuth::Jwt(authenticator) => {
            build_router(shared, authenticator, cancellation.child_token())
        }
        StartupAuth::Gateway(verifier) => {
            build_mcp_router(shared, verifier, cancellation.child_token())
        }
    };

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
