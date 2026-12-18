use crate::error::BridgeRelayerError;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::watch;
use wormhole_ntt::{GuardianAddress, GuardianSet, GuardianSetProvider, WormholeNttError};

#[derive(Debug, Deserialize)]
struct GuardianSetResponse {
    index: u32,
    keys: Vec<String>,
    #[serde(default)]
    expiration_time: Option<u32>,
}

#[derive(Clone)]
enum CoalescedFetchError {
    UnknownGuardianSet,
    Sync(String),
}

impl CoalescedFetchError {
    fn into_ntt_error(self, guardian_set_index: u32) -> WormholeNttError {
        match self {
            Self::UnknownGuardianSet => WormholeNttError::UnknownGuardianSet { guardian_set_index },
            Self::Sync(reason) => WormholeNttError::GuardianSetSync {
                guardian_set_index,
                reason,
            },
        }
    }
}

type CoalescedResult = Result<GuardianSet, CoalescedFetchError>;
type InFlightMap = HashMap<u32, watch::Receiver<Option<CoalescedResult>>>;

struct InFlightGuard {
    in_flight: Arc<Mutex<InFlightMap>>,
    guardian_set_index: u32,
    active: bool,
}

impl InFlightGuard {
    fn remove_now(&mut self) {
        if self.active {
            self.active = false;
            self.in_flight
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.guardian_set_index);
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.remove_now();
    }
}

/// Caching `GuardianSetProvider` that synchronizes active Wormhole guardian keys by
/// `guardian_set_index` from a Wormhole Core / Wormholescan JSON endpoint and refreshes
/// on guardian set rotation with per-index single-flight coalescing.
#[derive(Clone)]
pub struct WormholeGuardianSyncProvider {
    base_url: String,
    http: Client,
    cache: Arc<RwLock<HashMap<u32, GuardianSet>>>,
    in_flight: Arc<Mutex<InFlightMap>>,
}

impl WormholeGuardianSyncProvider {
    /// Default TCP connect timeout for Wormhole guardian sync requests.
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    /// Default total request timeout for Wormhole guardian sync requests.
    pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

    pub fn new(base_url: impl Into<String>) -> Result<Self, BridgeRelayerError> {
        Self::with_timeouts(
            base_url,
            Self::DEFAULT_CONNECT_TIMEOUT,
            Self::DEFAULT_REQUEST_TIMEOUT,
        )
    }

    pub fn with_timeouts(
        base_url: impl Into<String>,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, BridgeRelayerError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        if base_url.is_empty() {
            return Err(BridgeRelayerError::InvalidConfig(
                "wormhole guardian sync base_url must not be empty".into(),
            ));
        }
        if connect_timeout.is_zero() {
            return Err(BridgeRelayerError::InvalidConfig(
                "wormhole guardian sync connect_timeout must be greater than zero".into(),
            ));
        }
        if request_timeout.is_zero() {
            return Err(BridgeRelayerError::InvalidConfig(
                "wormhole guardian sync request_timeout must be greater than zero".into(),
            ));
        }
        let http = Client::builder()
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .build()
            .map_err(|e| BridgeRelayerError::InvalidConfig(e.to_string()))?;
        Ok(Self {
            base_url,
            http,
            cache: Arc::new(RwLock::new(HashMap::new())),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn seed_cache(&self, guardian_set: GuardianSet) {
        self.cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(guardian_set.index, guardian_set);
    }

    async fn fetch_remote_guardian_set(&self, guardian_set_index: u32) -> CoalescedResult {
        let url = format!("{}/v1/guardianset/{guardian_set_index}", self.base_url);
        let response = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| CoalescedFetchError::Sync(e.to_string()))?;

        if !response.status().is_success() {
            return Err(CoalescedFetchError::Sync(format!(
                "HTTP {}",
                response.status()
            )));
        }

        let payload: GuardianSetResponse = response
            .json()
            .await
            .map_err(|e| CoalescedFetchError::Sync(e.to_string()))?;

        let mut keys = Vec::with_capacity(payload.keys.len());
        for raw_key in &payload.keys {
            let decoded = hex::decode(raw_key.trim().trim_start_matches("0x")).map_err(|e| {
                CoalescedFetchError::Sync(format!("invalid guardian key hex '{raw_key}': {e}"))
            })?;
            let addr: GuardianAddress = decoded.try_into().map_err(|v: Vec<u8>| {
                CoalescedFetchError::Sync(format!(
                    "expected 20-byte guardian address, got {} bytes",
                    v.len()
                ))
            })?;
            keys.push(addr);
        }

        if keys.is_empty() {
            return Err(CoalescedFetchError::UnknownGuardianSet);
        }

        let set = GuardianSet {
            index: payload.index,
            keys,
            expiration_time: payload.expiration_time,
        };
        let mut cache = self.cache.write().unwrap_or_else(|e| e.into_inner());
        cache.insert(set.index, set.clone());
        if guardian_set_index != set.index {
            cache.insert(guardian_set_index, set.clone());
        }
        Ok(set)
    }

    async fn coalesced_fetch(
        &self,
        guardian_set_index: u32,
        check_cache: bool,
    ) -> Result<GuardianSet, WormholeNttError> {
        loop {
            enum FlightRole {
                Cached(GuardianSet),
                Follower(watch::Receiver<Option<CoalescedResult>>),
                Leader(watch::Sender<Option<CoalescedResult>>, InFlightGuard),
            }

            let role = {
                let mut in_flight = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                if check_cache {
                    if let Some(cached) = self
                        .cache
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&guardian_set_index)
                        .cloned()
                    {
                        FlightRole::Cached(cached)
                    } else if let Some(rx) = in_flight.get(&guardian_set_index).cloned() {
                        FlightRole::Follower(rx)
                    } else {
                        let (tx, rx) = watch::channel(None);
                        in_flight.insert(guardian_set_index, rx);
                        FlightRole::Leader(
                            tx,
                            InFlightGuard {
                                in_flight: Arc::clone(&self.in_flight),
                                guardian_set_index,
                                active: true,
                            },
                        )
                    }
                } else if let Some(rx) = in_flight.get(&guardian_set_index).cloned() {
                    FlightRole::Follower(rx)
                } else {
                    let (tx, rx) = watch::channel(None);
                    in_flight.insert(guardian_set_index, rx);
                    FlightRole::Leader(
                        tx,
                        InFlightGuard {
                            in_flight: Arc::clone(&self.in_flight),
                            guardian_set_index,
                            active: true,
                        },
                    )
                }
            };

            match role {
                FlightRole::Cached(cached) => return Ok(cached),
                FlightRole::Follower(mut rx) => loop {
                    if let Some(result) = rx.borrow_and_update().clone() {
                        return result.map_err(|err| err.into_ntt_error(guardian_set_index));
                    }
                    if rx.changed().await.is_err() {
                        // Leader was dropped/cancelled before publishing a result; retry.
                        break;
                    }
                },
                FlightRole::Leader(tx, mut guard) => {
                    let result = self.fetch_remote_guardian_set(guardian_set_index).await;
                    guard.remove_now();
                    let _ = tx.send(Some(result.clone()));
                    return result.map_err(|err| err.into_ntt_error(guardian_set_index));
                }
            }
        }
    }
}

#[async_trait]
impl GuardianSetProvider for WormholeGuardianSyncProvider {
    async fn get_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        if let Some(cached) = self
            .cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&guardian_set_index)
            .cloned()
        {
            return Ok(cached);
        }
        self.coalesced_fetch(guardian_set_index, true).await
    }

    async fn refresh_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        self.coalesced_fetch(guardian_set_index, false).await
    }
}
