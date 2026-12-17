use crate::cctp_adapter::{CctpSolanaConfig, SolanaCctpAdapter};
use crate::error::BridgeRelayerError;
use crate::ntt_adapter::{NttSolanaConfig, SolanaNttAdapter};
use crate::solana::SolanaTxSubmitter;
use crate::store::{BridgeProtocol, DeadLetterEntry, PgBridgeReplayStore, ReconciliationReceipt};
use circle_gateway::{
    deterministic_settlement_nonce, AttestationProvider, CctpBurnEvent, CctpError, CctpRelayer,
    CctpSettlementReceipt,
};
use std::collections::HashMap;
use std::sync::Arc;
use wormhole_ntt::{
    GuardianSetProvider, NttSettlementReceipt, WormholeNttError, WormholeNttRelayer,
};

/// Unified cross-chain bridge relayer runtime serving both Circle CCTP and Wormhole NTT
/// over one shared `SolanaTxSubmitter` and one shared `PgBridgeReplayStore`, while keeping
/// protocol-specific adapters and external API dependencies strictly isolated.
#[derive(Clone)]
pub struct UnifiedBridgeRelayerService {
    cctp: CctpRelayer,
    ntt: WormholeNttRelayer,
    store: Arc<PgBridgeReplayStore>,
    submitter: Arc<SolanaTxSubmitter>,
}

impl UnifiedBridgeRelayerService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        submitter: Arc<SolanaTxSubmitter>,
        store: Arc<PgBridgeReplayStore>,
        attestations: Arc<dyn AttestationProvider>,
        cctp_config: CctpSolanaConfig,
        guardians: Arc<dyn GuardianSetProvider>,
        ntt_config: NttSolanaConfig,
        trusted_wormhole_emitters: HashMap<u16, String>,
        min_guardian_quorum: usize,
    ) -> Result<Self, BridgeRelayerError> {
        let cctp_adapter = Arc::new(SolanaCctpAdapter::new(submitter.clone(), cctp_config)?);
        let ntt_adapter = Arc::new(SolanaNttAdapter::new(submitter.clone(), ntt_config)?);

        let cctp = CctpRelayer::new(attestations, cctp_adapter, store.clone());
        let ntt = WormholeNttRelayer::new(
            ntt_adapter,
            store.clone(),
            guardians,
            trusted_wormhole_emitters,
            min_guardian_quorum,
        )
        .with_settlement_enabled(true);

        Ok(Self {
            cctp,
            ntt,
            store,
            submitter,
        })
    }

    pub fn store(&self) -> &Arc<PgBridgeReplayStore> {
        &self.store
    }

    pub fn submitter(&self) -> &Arc<SolanaTxSubmitter> {
        &self.submitter
    }

    /// Relays a Circle CCTP burn event to Solana. Isolated from Wormhole NTT availability.
    /// Moves terminal/exhausted Solana dispatch errors to `dead_letter` status in PostgreSQL.
    pub async fn relay_cctp_burn(
        &self,
        event: &CctpBurnEvent,
    ) -> Result<CctpSettlementReceipt, BridgeRelayerError> {
        match self.cctp.relay_burn_event(event).await {
            Ok(receipt) => Ok(receipt),
            Err(err) => {
                if matches!(err, CctpError::SolanaDispatch(_)) {
                    let nonce = deterministic_settlement_nonce(
                        event.source_domain,
                        event.destination_domain,
                        &event.cctp_nonce,
                        &event.message_hash,
                    );
                    let _ = self
                        .store
                        .mark_dead_letter(
                            BridgeProtocol::CircleCctp,
                            &nonce,
                            Some(&event.work_id),
                            Some(&event.provenance_hash),
                            &err.to_string(),
                        )
                        .await;
                }
                Err(BridgeRelayerError::Cctp(err))
            }
        }
    }

    /// Relays a Wormhole NTT VAA to Solana. Isolated from Circle Iris availability.
    /// Moves terminal/exhausted Solana dispatch errors to `dead_letter` status in PostgreSQL.
    pub async fn relay_wormhole_vaa(
        &self,
        raw_vaa: &[u8],
        expected_work_id: &str,
        expected_provenance_hash: &str,
    ) -> Result<NttSettlementReceipt, BridgeRelayerError> {
        match self
            .ntt
            .relay_vaa(raw_vaa, expected_work_id, expected_provenance_hash)
            .await
        {
            Ok(receipt) => Ok(receipt),
            Err(err) => {
                if matches!(err, WormholeNttError::SolanaDispatch(_)) {
                    if let Ok(vaa_hash) = extract_vaa_hash_for_dead_letter(raw_vaa) {
                        let _ = self
                            .store
                            .mark_dead_letter(
                                BridgeProtocol::WormholeNtt,
                                &vaa_hash,
                                Some(expected_work_id),
                                Some(expected_provenance_hash),
                                &err.to_string(),
                            )
                            .await;
                    }
                }
                Err(BridgeRelayerError::Wormhole(err))
            }
        }
    }

    pub async fn reconciliation_receipts_for_work(
        &self,
        work_id: &str,
    ) -> Result<Vec<ReconciliationReceipt>, BridgeRelayerError> {
        self.store.reconciliation_receipts_for_work(work_id).await
    }

    pub async fn list_dead_letters(
        &self,
        protocol: Option<BridgeProtocol>,
        limit: i64,
    ) -> Result<Vec<DeadLetterEntry>, BridgeRelayerError> {
        self.store.list_dead_letters(protocol, limit).await
    }

    pub async fn requeue_dead_letter(
        &self,
        protocol: BridgeProtocol,
        deterministic_nonce: &str,
    ) -> Result<bool, BridgeRelayerError> {
        self.store
            .requeue_dead_letter(protocol, deterministic_nonce)
            .await
    }
}

fn extract_vaa_hash_for_dead_letter(raw_vaa: &[u8]) -> Result<String, WormholeNttError> {
    if raw_vaa.len() < 6 {
        return Err(WormholeNttError::MalformedVaa("VAA too short".into()));
    }
    let sig_count = usize::from(raw_vaa[5]);
    let sigs_end = 6 + sig_count * 66;
    if raw_vaa.len() <= sigs_end {
        return Err(WormholeNttError::MalformedVaa("VAA missing body".into()));
    }
    let digest = wormhole_ntt::compute_vaa_digest(&raw_vaa[sigs_end..]);
    Ok(hex::encode(digest))
}
