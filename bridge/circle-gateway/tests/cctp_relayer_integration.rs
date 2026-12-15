use async_trait::async_trait;
use circle_gateway::{
    deterministic_settlement_nonce, parse_gateway_abi, AttestationProvider, CctpBurnEvent,
    CctpBurnRequest, CctpDomain, CctpError, CctpRelayer, CircleAttestation, InMemoryNonceStore,
    RoyaltySplit, SolanaSettlementPort,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct MockAttestations {
    status: String,
    attestation: Option<String>,
}

#[async_trait]
impl AttestationProvider for MockAttestations {
    async fn fetch_attestation(&self, _message_hash: &str) -> Result<CircleAttestation, CctpError> {
        Ok(CircleAttestation {
            status: self.status.clone(),
            attestation: self.attestation.clone(),
        })
    }
}

#[derive(Default)]
struct MockSolanaPort {
    calls: AtomicUsize,
}

#[async_trait]
impl SolanaSettlementPort for MockSolanaPort {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        _attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(format!(
            "sol_sig_{}_{}",
            event.cctp_nonce,
            &deterministic_nonce[..12]
        ))
    }
}

fn sample_event() -> CctpBurnEvent {
    CctpBurnEvent {
        work_id: "arkhe:work:001".into(),
        provenance_hash: "a".repeat(64),
        source_domain: CctpDomain::Ethereum.id(),
        destination_domain: CctpDomain::Solana.id(),
        cctp_nonce: 42,
        source_tx_hash: format!("0x{}", "1".repeat(64)),
        amount_minor_units: 2_500_000,
        mint_recipient: "So11111111111111111111111111111111111111112".into(),
        message_bytes: vec![1, 2, 3, 4],
        message_hash: format!("0x{}", "b".repeat(64)),
    }
}

#[test]
fn embedded_circle_abi_is_valid_and_complete() {
    let abi = parse_gateway_abi().expect("Circle CCTP ABI must parse");
    assert!(abi.len() >= 10);
}

#[test]
fn burn_request_validates_splits_and_fields() {
    let valid = CctpBurnRequest {
        work_id: "work-1".into(),
        provenance_hash: "a".repeat(64),
        source_domain: CctpDomain::Base.id(),
        destination_domain: CctpDomain::Solana.id(),
        amount_minor_units: 1_000_000,
        mint_recipient: "0x1111".into(),
        destination_caller: None,
        splits: vec![
            RoyaltySplit {
                recipient: "creator-a".into(),
                bps: 7_000,
            },
            RoyaltySplit {
                recipient: "creator-b".into(),
                bps: 3_000,
            },
        ],
        client_nonce: "nonce-1".into(),
    };
    assert!(valid.validate().is_ok());

    let mut bad = valid.clone();
    bad.splits[0].bps = 6_000;
    assert!(matches!(bad.validate(), Err(CctpError::InvalidSplits(_))));
}

#[tokio::test]
async fn relayer_settles_once_and_rejects_duplicate_attestations() {
    let attestations = Arc::new(MockAttestations {
        status: "complete".into(),
        attestation: Some(format!("0x{}", "c".repeat(130))),
    });
    let solana = Arc::new(MockSolanaPort::default());
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(attestations, solana.clone(), store);

    let event = sample_event();
    let receipt = relayer
        .relay_burn_event(&event)
        .await
        .expect("first relay must succeed");
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        receipt.deterministic_nonce,
        deterministic_settlement_nonce(
            event.source_domain,
            event.destination_domain,
            event.cctp_nonce,
            &event.message_hash
        )
    );

    // Replaying the same attestation must fail idempotently without double-settling
    let dup = relayer.relay_burn_event(&event).await;
    assert!(matches!(dup, Err(CctpError::DuplicateNonce { .. })));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn relayer_releases_nonce_when_attestation_is_pending() {
    let attestations = Arc::new(MockAttestations {
        status: "pending_confirmations".into(),
        attestation: None,
    });
    let solana = Arc::new(MockSolanaPort::default());
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(attestations, solana.clone(), store);

    let event = sample_event();
    let err = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(err, CctpError::AttestationPending { .. }));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Retrying while still pending returns AttestationPending (not DuplicateNonce)
    let err2 = relayer.relay_burn_event(&event).await.unwrap_err();
    assert!(matches!(err2, CctpError::AttestationPending { .. }));
}
