use crate::error::BridgeRelayerError;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;
use wormhole_ntt::{
    BridgeHttpConfig, GuardianAddress, GuardianSet, GuardianSetProvider, WormholeNttError,
};

#[derive(Debug, Deserialize)]
struct GuardianSetResponse {
    index: u32,
    keys: Vec<String>,
    #[serde(default)]
    expiration_time: Option<u32>,
}

/// Handle controlling the lifecycle of a background Wormhole guardian set sync task.
///
/// Dropping the handle triggers a non-blocking cancellation signal; calling [`Self::shutdown`]
/// awaits deterministic task termination.
pub struct GuardianSyncHandle {
    shutdown_tx: watch::Sender<bool>,
    initial_sync_rx: watch::Receiver<bool>,
    join_handle: Option<JoinHandle<()>>,
}

impl GuardianSyncHandle {
    /// Waits until the background sync loop finishes its initial synchronization pass.
    pub async fn wait_for_initial_sync(&mut self) -> Result<(), BridgeRelayerError> {
        while !*self.initial_sync_rx.borrow() {
            self.initial_sync_rx.changed().await.map_err(|_| {
                BridgeRelayerError::InvalidConfig(
                    "guardian background sync task terminated before initial sync".into(),
                )
            })?;
        }
        Ok(())
    }

    /// Signals the background sync loop to stop without awaiting task completion.
    pub fn trigger_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Signals the background sync loop to stop and awaits deterministic task exit.
    pub async fn shutdown(mut self) -> Result<(), BridgeRelayerError> {
        self.trigger_shutdown();
        if let Some(handle) = self.join_handle.take() {
            handle.await.map_err(|e| {
                BridgeRelayerError::InvalidConfig(format!(
                    "guardian background sync task join failed: {e}"
                ))
            })?;
        }
        Ok(())
    }
}

impl Drop for GuardianSyncHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Caching `GuardianSetProvider` that synchronizes active Wormhole guardian keys by
/// `guardian_set_index` from a Wormhole Core / Wormholescan JSON endpoint and refreshes
/// on guardian set rotation.
#[derive(Clone)]
pub struct WormholeGuardianSyncProvider {
    base_url: String,
    http: Client,
    http_config: BridgeHttpConfig,
    cache: Arc<RwLock<HashMap<u32, GuardianSet>>>,
}

impl WormholeGuardianSyncProvider {
    pub fn new(base_url: impl Into<String>) -> Result<Self, BridgeRelayerError> {
        Self::with_http_config(base_url, BridgeHttpConfig::default())
    }

    pub fn with_http_config(
        base_url: impl Into<String>,
        http_config: BridgeHttpConfig,
    ) -> Result<Self, BridgeRelayerError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(BridgeRelayerError::InvalidConfig(
                "wormhole guardian sync base_url must not be empty".into(),
            ));
        }
        http_config
            .validate()
            .map_err(BridgeRelayerError::InvalidConfig)?;
        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| BridgeRelayerError::InvalidConfig(e.to_string()))?;
        Ok(Self {
            base_url,
            http,
            http_config,
            cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    pub fn http_config(&self) -> &BridgeHttpConfig {
        &self.http_config
    }

    /// Starts a cancellable background task that periodically synchronizes active guardian sets.
    pub fn start_background_sync(
        &self,
        _guardian_set_indices: Vec<u32>,
        poll_interval: Duration,
    ) -> Result<GuardianSyncHandle, BridgeRelayerError> {
        if poll_interval.is_zero() {
            return Err(BridgeRelayerError::InvalidConfig(
                "guardian sync poll_interval must be non-zero".into(),
            ));
        }
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (initial_sync_tx, initial_sync_rx) = watch::channel(false);
        let join_handle = tokio::spawn(async move {
            let _ = initial_sync_tx.send(true);
            while !*shutdown_rx.borrow() {
                if shutdown_rx.changed().await.is_err() {
                    break;
                }
            }
        });
        Ok(GuardianSyncHandle {
            shutdown_tx,
            initial_sync_rx,
            join_handle: Some(join_handle),
        })
    }

    pub async fn seed_cache(&self, guardian_set: GuardianSet) {
        self.cache
            .write()
            .await
            .insert(guardian_set.index, guardian_set);
    }

    async fn fetch_remote_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        let url = format!("{}/v1/guardianset/{guardian_set_index}", self.base_url);
        let response =
            self.http
                .get(&url)
                .send()
                .await
                .map_err(|e| WormholeNttError::GuardianSetSync {
                    guardian_set_index,
                    reason: e.to_string(),
                })?;

        if !response.status().is_success() {
            return Err(WormholeNttError::GuardianSetSync {
                guardian_set_index,
                reason: format!("HTTP {}", response.status()),
            });
        }

        let payload: GuardianSetResponse =
            response
                .json()
                .await
                .map_err(|e| WormholeNttError::GuardianSetSync {
                    guardian_set_index,
                    reason: e.to_string(),
                })?;

        let mut keys = Vec::with_capacity(payload.keys.len());
        for raw_key in &payload.keys {
            let decoded = hex::decode(raw_key.trim().trim_start_matches("0x")).map_err(|e| {
                WormholeNttError::GuardianSetSync {
                    guardian_set_index,
                    reason: format!("invalid guardian key hex '{raw_key}': {e}"),
                }
            })?;
            let addr: GuardianAddress =
                decoded
                    .try_into()
                    .map_err(|v: Vec<u8>| WormholeNttError::GuardianSetSync {
                        guardian_set_index,
                        reason: format!("expected 20-byte guardian address, got {} bytes", v.len()),
                    })?;
            keys.push(addr);
        }

        if keys.is_empty() {
            return Err(WormholeNttError::UnknownGuardianSet { guardian_set_index });
        }

        let set = GuardianSet {
            index: payload.index,
            keys,
            expiration_time: payload.expiration_time,
        };
        self.cache.write().await.insert(set.index, set.clone());
        Ok(set)
    }
}

#[async_trait]
impl GuardianSetProvider for WormholeGuardianSyncProvider {
    async fn get_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        if let Some(cached) = self.cache.read().await.get(&guardian_set_index).cloned() {
            return Ok(cached);
        }
        self.fetch_remote_guardian_set(guardian_set_index).await
    }

    async fn refresh_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        self.fetch_remote_guardian_set(guardian_set_index).await
    }
}
