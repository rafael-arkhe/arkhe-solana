use arkhe_bridge_relayer::{
    BridgeRelayerError, CctpSolanaConfig, NttSolanaConfig, OutboxWorkerConfig,
    PgBridgeOutboxWorker, PgBridgeReplayStore, SolanaAccountMeta, SolanaPubkey,
    SolanaSubmitterConfig, SolanaTxSubmitter, UnifiedBridgeRelayerService,
    WormholeGuardianSyncProvider,
};
use circle_gateway::CircleIrisClient;
use ed25519_dalek::SigningKey;
use sqlx::postgres::PgPoolOptions;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tracing::{error, info};

fn require_env(name: &str) -> Result<String, BridgeRelayerError> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            BridgeRelayerError::InvalidConfig(format!(
                "missing required environment variable {name}"
            ))
        })
}

fn require_pubkey_env(name: &str) -> Result<SolanaPubkey, BridgeRelayerError> {
    let raw = require_env(name)?;
    SolanaPubkey::from_base58(&raw)
}

fn optional_pubkey_env(
    name: &str,
    default: SolanaPubkey,
) -> Result<SolanaPubkey, BridgeRelayerError> {
    match env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    {
        Some(raw) => SolanaPubkey::from_base58(&raw),
        None => Ok(default),
    }
}

fn parse_account_metas(raw: &str) -> Result<Vec<SolanaAccountMeta>, BridgeRelayerError> {
    let mut accounts = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let mut parts = entry.split(':').map(str::trim);
        let pubkey_str = parts.next().unwrap_or_default();
        let pubkey = SolanaPubkey::from_base58(pubkey_str)?;
        let mut is_writable = false;
        let mut is_signer = false;
        for flag in parts {
            match flag.to_ascii_lowercase().as_str() {
                "" | "r" | "ro" | "readonly" => {}
                "w" | "rw" | "writable" => is_writable = true,
                "s" | "signer" => is_signer = true,
                "ws" | "sw" => {
                    is_writable = true;
                    is_signer = true;
                }
                other => {
                    return Err(BridgeRelayerError::InvalidConfig(format!(
                        "invalid account meta flag '{other}' in CCTP_RECEIVE_MESSAGE_ACCOUNTS"
                    )));
                }
            }
        }
        accounts.push(if is_writable {
            SolanaAccountMeta::writable(pubkey, is_signer)
        } else {
            SolanaAccountMeta::readonly(pubkey, is_signer)
        });
    }
    if accounts.is_empty() {
        return Err(BridgeRelayerError::InvalidConfig(
            "CCTP_RECEIVE_MESSAGE_ACCOUNTS must contain at least one account".into(),
        ));
    }
    Ok(accounts)
}

fn parse_signing_key(raw: &str) -> Result<SigningKey, BridgeRelayerError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BridgeRelayerError::InvalidConfig(
            "Solana signer keypair must not be empty".into(),
        ));
    }

    let content = if Path::new(trimmed).is_file() {
        fs::read_to_string(trimmed).map_err(|e| {
            BridgeRelayerError::InvalidConfig(format!("failed to read signer keypair file: {e}"))
        })?
    } else {
        trimmed.to_owned()
    };
    let candidate = content.trim();

    if candidate.starts_with('[') {
        let bytes: Vec<u8> = serde_json::from_str(candidate).map_err(|_| {
            BridgeRelayerError::InvalidConfig("invalid JSON array Solana signer keypair".into())
        })?;
        return signing_key_from_bytes(&bytes);
    }

    let decoded = bs58::decode(candidate).into_vec().map_err(|_| {
        BridgeRelayerError::InvalidConfig("invalid base58 Solana signer keypair".into())
    })?;
    signing_key_from_bytes(&decoded)
}

fn signing_key_from_bytes(bytes: &[u8]) -> Result<SigningKey, BridgeRelayerError> {
    let secret: [u8; 32] = match bytes.len() {
        32 => bytes.try_into().expect("32-byte slice"),
        64 => bytes[..32].try_into().expect("64-byte keypair prefix"),
        other => {
            return Err(BridgeRelayerError::InvalidConfig(format!(
                "expected 32- or 64-byte Solana signer keypair, got {other} bytes"
            )));
        }
    };
    Ok(SigningKey::from_bytes(&secret))
}

fn parse_trusted_emitters(raw: &str) -> Result<HashMap<u16, String>, BridgeRelayerError> {
    let mut map = HashMap::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (chain_str, addr) = entry.split_once('=').ok_or_else(|| {
            BridgeRelayerError::InvalidConfig(format!(
                "invalid WORMHOLE_TRUSTED_EMITTERS entry '{entry}' (expected chain_id=hex_emitter)"
            ))
        })?;
        let chain_id: u16 = chain_str.trim().parse().map_err(|e| {
            BridgeRelayerError::InvalidConfig(format!("invalid Wormhole chain_id: {e}"))
        })?;
        let emitter = addr.trim().trim_start_matches("0x").to_lowercase();
        if emitter.len() != 64 || !emitter.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BridgeRelayerError::InvalidConfig(format!(
                "invalid 32-byte hex Wormhole emitter address for chain {chain_id}"
            )));
        }
        map.insert(chain_id, emitter);
    }
    Ok(map)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Err(err) = run().await {
        error!(error = %err, "arkhe-bridge-relayer daemon exited with error");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), BridgeRelayerError> {
    let database_url = require_env("DATABASE_URL")?;
    let solana_rpc_url = require_env("SOLANA_RPC_URL")?;
    let signer_raw = env::var("ARKHE_BRIDGE_SIGNER_KEYPAIR")
        .or_else(|_| env::var("SOLANA_SIGNER_KEYPAIR"))
        .map_err(|_| {
            BridgeRelayerError::InvalidConfig(
                "missing required ARKHE_BRIDGE_SIGNER_KEYPAIR or SOLANA_SIGNER_KEYPAIR".into(),
            )
        })?;
    let signer_key = parse_signing_key(&signer_raw)?;

    let circle_iris_url = env::var("CIRCLE_IRIS_BASE_URL")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://iris-api.circle.com".to_owned());
    let wormhole_api_url = env::var("WORMHOLE_API_BASE_URL")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://api.wormholescan.io".to_owned());

    let cctp_config = CctpSolanaConfig {
        message_transmitter_program_id: require_pubkey_env("CCTP_MESSAGE_TRANSMITTER_PROGRAM_ID")?,
        receive_message_accounts: parse_account_metas(&require_env(
            "CCTP_RECEIVE_MESSAGE_ACCOUNTS",
        )?)?,
    };

    let ntt_config = NttSolanaConfig {
        ntt_manager_program_id: require_pubkey_env("WORMHOLE_NTT_MANAGER_PROGRAM_ID")?,
        wormhole_core_program_id: require_pubkey_env("WORMHOLE_CORE_PROGRAM_ID")?,
        wormhole_transceiver_program_id: require_pubkey_env("WORMHOLE_TRANSCEIVER_PROGRAM_ID")?,
        posted_vaa_account: require_pubkey_env("WORMHOLE_POSTED_VAA_ACCOUNT")?,
        ntt_config_pda: require_pubkey_env("WORMHOLE_NTT_CONFIG_PDA")?,
        ntt_peer_pda: require_pubkey_env("WORMHOLE_NTT_PEER_PDA")?,
        transceiver_message_pda: require_pubkey_env("WORMHOLE_TRANSCEIVER_MESSAGE_PDA")?,
        inbox_item_pda: require_pubkey_env("WORMHOLE_INBOX_ITEM_PDA")?,
        custody_vault_pubkey: require_pubkey_env("WORMHOLE_CUSTODY_VAULT")?,
        system_program_id: optional_pubkey_env(
            "SOLANA_SYSTEM_PROGRAM_ID",
            SolanaPubkey([0u8; 32]),
        )?,
    };

    let trusted_emitters_raw = env::var("WORMHOLE_TRUSTED_EMITTERS").unwrap_or_default();
    let trusted_emitters = parse_trusted_emitters(&trusted_emitters_raw)?;
    let min_guardian_quorum: usize = env::var("WORMHOLE_MIN_GUARDIAN_QUORUM")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(13);

    let poll_interval_ms: u64 = env::var("RELAYER_POLL_INTERVAL_MS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(500);
    let retry_backoff_secs: u64 = env::var("RELAYER_RETRY_BACKOFF_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(5);
    let reconcile_poll_interval_ms: u64 = env::var("RELAYER_RECONCILE_POLL_INTERVAL_MS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .map(|v: u64| v.max(1))
        .unwrap_or(2_000);
    let reconcile_backoff_secs: u64 = env::var("RELAYER_RECONCILE_BACKOFF_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .map(|v: u64| v.max(1))
        .unwrap_or(10);
    let reconcile_every_n_ticks: usize = env::var("RELAYER_RECONCILE_EVERY_N_TICKS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .map(|v: usize| v.max(1))
        .unwrap_or(4);
    let in_flight_lease_secs: u64 = env::var("BRIDGE_OUTBOX_IN_FLIGHT_LEASE_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .map(|v: u64| v.max(1))
        .unwrap_or(PgBridgeReplayStore::DEFAULT_IN_FLIGHT_LEASE_TTL.as_secs());
    let in_flight_lease_ttl = Duration::from_secs(in_flight_lease_secs);

    let pool = PgPoolOptions::new()
        .max_connections(16)
        .connect(&database_url)
        .await
        .map_err(|e| BridgeRelayerError::Database(e.to_string()))?;

    let submitter_config = SolanaSubmitterConfig {
        rpc_url: solana_rpc_url,
        ..SolanaSubmitterConfig::default()
    };
    let submitter = Arc::new(SolanaTxSubmitter::new(
        submitter_config,
        signer_key.to_bytes(),
    )?);
    let replay_store = Arc::new(
        PgBridgeReplayStore::new(pool.clone()).with_in_flight_lease_ttl(in_flight_lease_ttl),
    );
    let iris_client = Arc::new(
        CircleIrisClient::new(&circle_iris_url)
            .map_err(|e| BridgeRelayerError::InvalidConfig(e.to_string()))?,
    );
    let guardian_provider = Arc::new(WormholeGuardianSyncProvider::new(&wormhole_api_url)?);

    let relayer = UnifiedBridgeRelayerService::new(
        submitter,
        replay_store,
        iris_client,
        cctp_config,
        guardian_provider,
        ntt_config,
        trusted_emitters,
        min_guardian_quorum,
    )?;

    let worker = PgBridgeOutboxWorker::new(
        pool,
        relayer,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(poll_interval_ms),
            retry_backoff: Duration::from_secs(retry_backoff_secs),
            reconcile_poll_interval: Duration::from_millis(reconcile_poll_interval_ms),
            reconcile_backoff: Duration::from_secs(reconcile_backoff_secs),
            reconcile_every_n_ticks,
            in_flight_lease_ttl,
        },
    );

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let signal_task = tokio::spawn(async move {
        if let Err(err) = tokio::signal::ctrl_c().await {
            error!(error = %err, "failed to listen for shutdown signal");
        }
        info!("shutdown signal received; stopping bridge relayer workers");
        let _ = shutdown_tx.send(true);
    });

    worker.run_isolated_workers(shutdown_rx).await;
    signal_task.abort();
    Ok(())
}
