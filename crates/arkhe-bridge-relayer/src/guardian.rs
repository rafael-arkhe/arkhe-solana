use crate::error::BridgeRelayerError;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use wormhole_ntt::{
    build_bridge_http_client, send_with_transient_retries, BridgeHttpConfig, GuardianAddress,
    GuardianSet, GuardianSetProvider, WormholeNttError,
};

#[derive(Debug, Deserialize)]
struct GuardianSetResponse {
    index: u32,
    keys: Vec<String>,
    #[serde(default)]
    expiration_time: Option<u32>,
}

#[derive(Clone)]
enum InflightError {
    UnknownGuardianSet(u32),
    SyncFailed {
        guardian_set_index: u32,
        reason: String,
    },
}

impl InflightError {
    fn from_ntt_error(guardian_set_index: u32, err: &WormholeNttError) -> Self {
        match err {
            WormholeNttError::UnknownGuardianSet { guardian_set_index } => {
                Self::UnknownGuardianSet(*guardian_set_index)
            }
            WormholeNttError::GuardianSetSync {
                guardian_set_index,
                reason,
            } => Self::SyncFailed {
                guardian_set_index: *guardian_set_index,
                reason: reason.clone(),
            },
            other => Self::SyncFailed {
                guardian_set_index,
                reason: other.to_string(),
            },
        }
    }

    fn into_ntt_error(self) -> WormholeNttError {
        match self {
            Self::UnknownGuardianSet(guardian_set_index) => {
                WormholeNttError::UnknownGuardianSet { guardian_set_index }
            }
            Self::SyncFailed {
                guardian_set_index,
                reason,
            } => WormholeNttError::GuardianSetSync {
                guardian_set_index,
                reason,
            },
        }
    }
}

type InflightOutcome = Result<GuardianSet, InflightError>;
type InflightMap = Arc<Mutex<HashMap<u32, watch::Receiver<Option<InflightOutcome>>>>>;

struct InflightCleanupGuard {
    inflight: InflightMap,
    guardian_set_index: u32,
    active: bool,
}

impl InflightCleanupGuard {
    fn new(inflight: InflightMap, guardian_set_index: u32) -> Self {
        Self {
            inflight,
            guardian_set_index,
            active: true,
        }
    }

    fn clear_now(&mut self) {
        if self.active {
            self.active = false;
            let mut guard = self
                .inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.remove(&self.guardian_set_index);
        }
    }
}

impl Drop for InflightCleanupGuard {
    fn drop(&mut self) {
        self.clear_now();
    }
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

/// Caching `GuardianSetProvider` that publishes active Wormhole guardian keys into an immutable
/// `tokio::sync::watch` snapshot updated by a cancellable background sync loop, with per-index
/// single-flight coalescing on cache misses for unseen rotations.
#[derive(Clone)]
pub struct WormholeGuardianSyncProvider {
    base_url: String,
    http: Client,
    http_config: BridgeHttpConfig,
    snapshot_tx: Arc<watch::Sender<Arc<HashMap<u32, GuardianSet>>>>,
    snapshot_rx: watch::Receiver<Arc<HashMap<u32, GuardianSet>>>,
    inflight: InflightMap,
}

impl WormholeGuardianSyncProvider {
    /// Default TCP connect timeout for Wormhole guardian sync requests.
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    /// Default total request timeout for Wormhole guardian sync requests.
    pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

    pub fn new(base_url: impl Into<String>) -> Result<Self, BridgeRelayerError> {
        Self::with_http_config(base_url, BridgeHttpConfig::default())
    }

    pub fn with_timeouts(
        base_url: impl Into<String>,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, BridgeRelayerError> {
        Self::with_http_config(
            base_url,
            BridgeHttpConfig {
                connect_timeout,
                request_timeout,
                max_transient_retries: 0,
            },
        )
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
        let http =
            build_bridge_http_client(&http_config).map_err(BridgeRelayerError::InvalidConfig)?;
        let (snapshot_tx, snapshot_rx) = watch::channel(Arc::new(HashMap::new()));
        Ok(Self {
            base_url,
            http,
            http_config,
            snapshot_tx: Arc::new(snapshot_tx),
            snapshot_rx,
            inflight: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn http_config(&self) -> &BridgeHttpConfig {
        &self.http_config
    }

    /// Starts a cancellable background task that periodically synchronizes active guardian sets
    /// into the lock-free `watch` snapshot read on the hot VAA verification path.
    pub fn start_background_sync(
        &self,
        guardian_set_indices: Vec<u32>,
        poll_interval: Duration,
    ) -> Result<GuardianSyncHandle, BridgeRelayerError> {
        if poll_interval.is_zero() {
            return Err(BridgeRelayerError::InvalidConfig(
                "guardian sync poll_interval must be non-zero".into(),
            ));
        }

        let provider = self.clone();
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (initial_sync_tx, initial_sync_rx) = watch::channel(false);

        let join_handle = tokio::spawn(async move {
            let mut initial_done = false;
            loop {
                if *shutdown_rx.borrow() {
                    break;
                }

                let mut tracked: BTreeSet<u32> = guardian_set_indices.iter().copied().collect();
                {
                    let snapshot = provider.snapshot_rx.borrow().clone();
                    tracked.extend(snapshot.keys().copied());
                }

                for index in tracked {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    if let Err(err) = provider.fetch_coalesced(index, false).await {
                        tracing::warn!(
                            guardian_set_index = index,
                            error = %err,
                            "background guardian set sync failed; retaining previous snapshot"
                        );
                    }
                }

                if !initial_done {
                    initial_done = true;
                    let _ = initial_sync_tx.send(true);
                }

                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(poll_interval) => {}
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
        self.publish_guardian_set(guardian_set);
    }

    fn publish_guardian_set(&self, guardian_set: GuardianSet) {
        self.snapshot_tx.send_modify(|current| {
            Arc::make_mut(current).insert(guardian_set.index, guardian_set);
        });
    }

    async fn fetch_coalesced(
        &self,
        guardian_set_index: u32,
        allow_snapshot_hit: bool,
    ) -> Result<GuardianSet, WormholeNttError> {
        enum FlightRole {
            Hit(GuardianSet),
            Leader(watch::Sender<Option<InflightOutcome>>),
            Follower(watch::Receiver<Option<InflightOutcome>>),
        }

        let role = {
            let mut inflight = self
                .inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if allow_snapshot_hit {
                if let Some(cached) = self.snapshot_rx.borrow().get(&guardian_set_index).cloned() {
                    FlightRole::Hit(cached)
                } else if let Some(rx) = inflight.get(&guardian_set_index).cloned() {
                    FlightRole::Follower(rx)
                } else {
                    let (tx, rx) = watch::channel(None);
                    inflight.insert(guardian_set_index, rx);
                    FlightRole::Leader(tx)
                }
            } else if let Some(rx) = inflight.get(&guardian_set_index).cloned() {
                FlightRole::Follower(rx)
            } else {
                let (tx, rx) = watch::channel(None);
                inflight.insert(guardian_set_index, rx);
                FlightRole::Leader(tx)
            }
        };

        match role {
            FlightRole::Hit(cached) => Ok(cached),
            FlightRole::Follower(mut rx) => loop {
                if let Some(outcome) = rx.borrow().clone() {
                    return outcome.map_err(InflightError::into_ntt_error);
                }
                if rx.changed().await.is_err() {
                    return Err(WormholeNttError::GuardianSetSync {
                        guardian_set_index,
                        reason: "in-flight guardian set fetch cancelled".into(),
                    });
                }
            },
            FlightRole::Leader(tx) => {
                let mut cleanup =
                    InflightCleanupGuard::new(self.inflight.clone(), guardian_set_index);
                let result = self.fetch_remote_guardian_set(guardian_set_index).await;
                let outcome = match &result {
                    Ok(set) => {
                        // Publish snapshot before clearing inflight so arriving callers hit snapshot.
                        self.publish_guardian_set(set.clone());
                        Ok(set.clone())
                    }
                    Err(err) => Err(InflightError::from_ntt_error(guardian_set_index, err)),
                };
                cleanup.clear_now();
                let _ = tx.send(Some(outcome));
                result
            }
        }
    }

    async fn fetch_remote_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        let url = format!("{}/v1/guardianset/{guardian_set_index}", self.base_url);
        let response =
            send_with_transient_retries(&self.http_config, || self.http.get(&url).send())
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

        Ok(GuardianSet {
            index: payload.index,
            keys,
            expiration_time: payload.expiration_time,
        })
    }
}

#[async_trait]
impl GuardianSetProvider for WormholeGuardianSyncProvider {
    async fn get_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        let snapshot = self.snapshot_rx.borrow().clone();
        if let Some(cached) = snapshot.get(&guardian_set_index) {
            return Ok(cached.clone());
        }
        self.fetch_coalesced(guardian_set_index, true).await
    }

    async fn refresh_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        self.fetch_coalesced(guardian_set_index, false).await
    }
}
