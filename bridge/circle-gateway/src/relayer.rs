use crate::client::AttestationProvider;
use crate::error::CctpError;
use crate::types::{deterministic_settlement_nonce, CctpBurnEvent, CctpSettlementReceipt};
use async_trait::async_trait;
use chrono::Utc;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Port for minting/settling verified Circle CCTP USDC messages on Solana.
#[async_trait]
pub trait SolanaSettlementPort: Send + Sync {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError>;
}

/// Idempotent store tracking deterministic CCTP settlement nonces to prevent double-settlement.
#[async_trait]
pub trait SettlementNonceStore: Send + Sync {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt>;
    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError>;
    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError>;
    async fn release(&self, nonce: &str);
}

#[derive(Default)]
struct InMemoryState {
    in_flight: std::collections::HashSet<String>,
    settled: HashMap<String, CctpSettlementReceipt>,
}

/// Thread-safe in-memory nonce store suitable for single-instance relayers and tests.
#[derive(Clone, Default)]
pub struct InMemoryNonceStore {
    state: Arc<RwLock<InMemoryState>>,
}

#[async_trait]
impl SettlementNonceStore for InMemoryNonceStore {
    async fn get(&self, nonce: &str) -> Option<CctpSettlementReceipt> {
        self.state.read().await.settled.get(nonce).cloned()
    }

    async fn try_reserve(&self, nonce: &str) -> Result<(), CctpError> {
        let mut guard = self.state.write().await;
        if guard.settled.contains_key(nonce) || guard.in_flight.contains(nonce) {
            return Err(CctpError::DuplicateNonce {
                nonce: nonce.to_owned(),
            });
        }
        guard.in_flight.insert(nonce.to_owned());
        Ok(())
    }

    async fn record(&self, receipt: CctpSettlementReceipt) -> Result<(), CctpError> {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(&receipt.deterministic_nonce);
        guard
            .settled
            .insert(receipt.deterministic_nonce.clone(), receipt);
        Ok(())
    }

    async fn release(&self, nonce: &str) {
        let mut guard = self.state.write().await;
        guard.in_flight.remove(nonce);
    }
}

/// Idempotent Circle CCTP relayer that verifies Circle attestations and mints USDC on Solana.
#[derive(Clone)]
pub struct CctpRelayer {
    attestations: Arc<dyn AttestationProvider>,
    solana: Arc<dyn SolanaSettlementPort>,
    store: Arc<dyn SettlementNonceStore>,
}

impl CctpRelayer {
    pub fn new(
        attestations: Arc<dyn AttestationProvider>,
        solana: Arc<dyn SolanaSettlementPort>,
        store: Arc<dyn SettlementNonceStore>,
    ) -> Self {
        Self {
            attestations,
            solana,
            store,
        }
    }

    /// Relays a verified EVM CCTP burn event to Solana with strict idempotency.
    pub async fn relay_burn_event(
        &self,
        event: &CctpBurnEvent,
    ) -> Result<CctpSettlementReceipt, CctpError> {
        if event.work_id.trim().is_empty() || event.provenance_hash.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "burn event must include non-empty work_id and provenance_hash".into(),
            ));
        }
        if event.amount_minor_units == 0 {
            return Err(CctpError::InvalidRequest(
                "burn event amount must be positive".into(),
            ));
        }
        if event.message_hash.trim().is_empty() {
            return Err(CctpError::InvalidRequest(
                "burn event message_hash must not be empty".into(),
            ));
        }

        let nonce = deterministic_settlement_nonce(
            event.source_domain,
            event.destination_domain,
            event.cctp_nonce,
            &event.message_hash,
        );

        self.store.try_reserve(&nonce).await?;

        let result = self.execute_relay(event, &nonce).await;
        match result {
            Ok(receipt) => {
                self.store.record(receipt.clone()).await?;
                Ok(receipt)
            }
            Err(err) => {
                self.store.release(&nonce).await;
                Err(err)
            }
        }
    }

    async fn execute_relay(
        &self,
        event: &CctpBurnEvent,
        nonce: &str,
    ) -> Result<CctpSettlementReceipt, CctpError> {
        let att = self
            .attestations
            .fetch_attestation(&event.message_hash)
            .await?;

        if att.status != "complete" {
            return Err(CctpError::AttestationPending {
                message_hash: event.message_hash.clone(),
            });
        }

        let attestation_hex = att
            .attestation
            .filter(|a| !a.trim().is_empty())
            .ok_or_else(|| {
                CctpError::AttestationFailed("complete status missing attestation payload".into())
            })?;

        let solana_tx_signature = self
            .solana
            .mint_and_settle(event, &attestation_hex, nonce)
            .await?;

        Ok(CctpSettlementReceipt {
            deterministic_nonce: nonce.to_owned(),
            work_id: event.work_id.clone(),
            provenance_hash: event.provenance_hash.clone(),
            source_domain: event.source_domain,
            destination_domain: event.destination_domain,
            cctp_nonce: event.cctp_nonce,
            source_tx_hash: event.source_tx_hash.clone(),
            message_hash: event.message_hash.clone(),
            attestation_hex,
            solana_tx_signature,
            amount_minor_units: event.amount_minor_units,
            settled_at: Utc::now(),
        })
    }

    /// Looks up a previously settled receipt by its deterministic nonce.
    pub async fn get_receipt(&self, deterministic_nonce: &str) -> Option<CctpSettlementReceipt> {
        self.store.get(deterministic_nonce).await
    }
}
