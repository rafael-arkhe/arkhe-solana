use crate::error::WormholeNttError;
use crate::types::{NttSettlementReceipt, VerifiedVaa};
use crate::vaa::{parse_and_verify_vaa, GuardianSet};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::RwLock;

/// Port for completing verified Wormhole NTT royalty settlements on Solana.
#[async_trait]
pub trait SolanaNttPort: Send + Sync {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError>;
}

/// Idempotent replay guard store for consumed Wormhole VAAs.
#[async_trait]
pub trait VaaReplayStore: Send + Sync {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt>;
    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError>;
    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError>;
    async fn release(&self, vaa_hash: &str);
}

#[derive(Default)]
struct InMemoryVaaState {
    in_flight: HashSet<String>,
    settled: HashMap<String, NttSettlementReceipt>,
}

/// Thread-safe in-memory VAA replay store.
#[derive(Clone, Default)]
pub struct InMemoryVaaStore {
    state: Arc<RwLock<InMemoryVaaState>>,
}

#[async_trait]
impl VaaReplayStore for InMemoryVaaStore {
    async fn get(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        self.state.read().await.settled.get(vaa_hash).cloned()
    }

    async fn try_reserve(&self, vaa_hash: &str) -> Result<(), WormholeNttError> {
        let mut guard = self.state.write().await;
        if guard.settled.contains_key(vaa_hash) || guard.in_flight.contains(vaa_hash) {
            return Err(WormholeNttError::VaaAlreadyConsumed {
                vaa_hash: vaa_hash.to_owned(),
            });
        }
        guard.in_flight.insert(vaa_hash.to_owned());
        Ok(())
    }

    async fn record(&self, receipt: NttSettlementReceipt) -> Result<(), WormholeNttError> {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(&receipt.vaa_hash);
        guard.settled.insert(receipt.vaa_hash.clone(), receipt);
        Ok(())
    }

    async fn release(&self, vaa_hash: &str) {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(vaa_hash);
    }
}

/// Idempotent Wormhole NTT relayer verifying guardian VAAs, provenance binding, and replay protection.
///
/// Phase 1 guardrail: inbound settlement fails closed with `WormholeNttError::SettlementDisabled`
/// after cryptographic VAA verification until Phase 2 wires `nttManager` token delivery,
/// `SolanaRpcNttPort`, and `PostgresVaaStore`.
#[derive(Clone)]
pub struct WormholeNttRelayer {
    _solana: Arc<dyn SolanaNttPort>,
    store: Arc<dyn VaaReplayStore>,
    trusted_emitters: HashMap<u16, String>,
    guardian_set: GuardianSet,
    min_guardian_quorum: usize,
}

impl WormholeNttRelayer {
    pub fn new(
        solana: Arc<dyn SolanaNttPort>,
        store: Arc<dyn VaaReplayStore>,
        trusted_emitters: HashMap<u16, String>,
        guardian_set: GuardianSet,
        min_guardian_quorum: usize,
    ) -> Self {
        Self {
            _solana: solana,
            store,
            trusted_emitters,
            guardian_set,
            min_guardian_quorum,
        }
    }

    /// Verifies a raw VAA and provenance binding, then fails closed with `SettlementDisabled`
    /// until Phase 2 NTT token delivery and persistent VAA storage are audited and enabled.
    pub async fn relay_vaa(
        &self,
        raw_vaa: &[u8],
        expected_work_id: &str,
        expected_provenance_hash: &str,
    ) -> Result<NttSettlementReceipt, WormholeNttError> {
        let verified = parse_and_verify_vaa(
            raw_vaa,
            self.min_guardian_quorum,
            &self.trusted_emitters,
            &self.guardian_set,
        )?;

        if verified.payload.work_id != expected_work_id
            || verified.payload.provenance_hash != expected_provenance_hash
        {
            return Err(WormholeNttError::ProvenanceMismatch {
                expected_work_id: expected_work_id.to_owned(),
                expected_provenance_hash: expected_provenance_hash.to_owned(),
            });
        }

        Err(WormholeNttError::SettlementDisabled(
            "Wormhole NTT inbound settlement is paused on-chain and disabled in relayer until Phase 2"
                .into(),
        ))
    }

    pub async fn get_receipt(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        self.store.get(vaa_hash).await
    }
}
