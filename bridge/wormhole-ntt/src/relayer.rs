use crate::error::WormholeNttError;
use crate::types::{deterministic_ntt_nonce, NttSettlementReceipt, VerifiedVaa};
use crate::vaa::{parse_and_verify_vaa, peek_guardian_set_index, GuardianSetProvider};
use async_trait::async_trait;
use chrono::Utc;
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
#[derive(Clone)]
pub struct WormholeNttRelayer {
    solana: Arc<dyn SolanaNttPort>,
    store: Arc<dyn VaaReplayStore>,
    guardians: Arc<dyn GuardianSetProvider>,
    trusted_emitters: HashMap<u16, String>,
    min_guardian_quorum: usize,
}

impl WormholeNttRelayer {
    pub fn new(
        solana: Arc<dyn SolanaNttPort>,
        store: Arc<dyn VaaReplayStore>,
        guardians: Arc<dyn GuardianSetProvider>,
        trusted_emitters: HashMap<u16, String>,
        min_guardian_quorum: usize,
    ) -> Self {
        Self {
            solana,
            store,
            guardians,
            trusted_emitters,
            min_guardian_quorum,
        }
    }

    async fn verify_with_guardian_refresh(
        &self,
        raw_vaa: &[u8],
    ) -> Result<VerifiedVaa, WormholeNttError> {
        let guardian_set_index = peek_guardian_set_index(raw_vaa)?;
        let initial_set = match self.guardians.get_guardian_set(guardian_set_index).await {
            Ok(set) => set,
            Err(WormholeNttError::UnknownGuardianSet { .. }) => {
                self.guardians
                    .refresh_guardian_set(guardian_set_index)
                    .await?
            }
            Err(err) => return Err(err),
        };

        match parse_and_verify_vaa(
            raw_vaa,
            &initial_set,
            self.min_guardian_quorum,
            &self.trusted_emitters,
        ) {
            Ok(verified) => Ok(verified),
            Err(
                WormholeNttError::InvalidGuardianSignature { .. }
                | WormholeNttError::UnknownGuardianSet { .. },
            ) => {
                let refreshed = self
                    .guardians
                    .refresh_guardian_set(guardian_set_index)
                    .await?;
                parse_and_verify_vaa(
                    raw_vaa,
                    &refreshed,
                    self.min_guardian_quorum,
                    &self.trusted_emitters,
                )
            }
            Err(err) => Err(err),
        }
    }

    /// Verifies a raw VAA, checks provenance binding against expected work ID & provenance hash,
    /// enforces idempotent replay protection, and dispatches Solana NTT settlement.
    pub async fn relay_vaa(
        &self,
        raw_vaa: &[u8],
        expected_work_id: &str,
        expected_provenance_hash: &str,
    ) -> Result<NttSettlementReceipt, WormholeNttError> {
        let verified = self.verify_with_guardian_refresh(raw_vaa).await?;

        if verified.payload.work_id != expected_work_id
            || verified.payload.provenance_hash != expected_provenance_hash
        {
            return Err(WormholeNttError::ProvenanceMismatch {
                expected_work_id: expected_work_id.to_owned(),
                expected_provenance_hash: expected_provenance_hash.to_owned(),
            });
        }

        self.store.try_reserve(&verified.vaa_hash).await?;

        let deterministic_nonce = deterministic_ntt_nonce(
            verified.emitter_chain,
            &verified.emitter_address,
            verified.sequence,
            &verified.vaa_hash,
        );

        match self
            .solana
            .complete_ntt_settlement(&verified, &deterministic_nonce)
            .await
        {
            Ok(solana_tx_signature) => {
                let receipt = NttSettlementReceipt {
                    deterministic_nonce,
                    vaa_hash: verified.vaa_hash,
                    work_id: verified.payload.work_id,
                    provenance_hash: verified.payload.provenance_hash,
                    emitter_chain: verified.emitter_chain,
                    emitter_address: verified.emitter_address,
                    sequence: verified.sequence,
                    amount_minor_units: verified.payload.amount_minor_units,
                    recipient: verified.payload.recipient,
                    mode: verified.payload.mode,
                    solana_tx_signature,
                    settled_at: Utc::now(),
                };
                self.store.record(receipt.clone()).await?;
                Ok(receipt)
            }
            Err(err) => {
                self.store.release(&verified.vaa_hash).await;
                Err(err)
            }
        }
    }

    pub async fn get_receipt(&self, vaa_hash: &str) -> Option<NttSettlementReceipt> {
        self.store.get(vaa_hash).await
    }
}
