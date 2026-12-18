use crate::error::BridgeRelayerError;
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use wormhole_ntt::{GuardianAddress, GuardianSet, GuardianSetProvider, WormholeNttError};

#[derive(Debug, Deserialize)]
struct GuardianSetResponse {
    index: u32,
    keys: Vec<String>,
    #[serde(default)]
    expiration_time: Option<u32>,
}

/// Caching `GuardianSetProvider` that synchronizes active Wormhole guardian keys by
/// `guardian_set_index` from a Wormhole Core / Wormholescan JSON endpoint and refreshes
/// on guardian set rotation.
#[derive(Clone)]
pub struct WormholeGuardianSyncProvider {
    base_url: String,
    http: Client,
    cache: Arc<RwLock<HashMap<u32, GuardianSet>>>,
}

impl WormholeGuardianSyncProvider {
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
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
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| BridgeRelayerError::InvalidConfig(e.to_string()))?;
        Ok(Self {
            base_url,
            http,
            cache: Arc::new(RwLock::new(HashMap::new())),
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
