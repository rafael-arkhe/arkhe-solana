use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use wormhole_ntt::{
    encode_vaa, parse_gateway_abi, InMemoryVaaStore, NttMode, NttRoyaltyPayload,
    NttTransferRequest, SolanaNttPort, VaaEnvelopeParams, VerifiedVaa, WormholeChainId,
    WormholeNttError, WormholeNttRelayer,
};

#[derive(Default)]
struct MockSolanaNtt {
    calls: AtomicUsize,
}

#[async_trait]
impl SolanaNttPort for MockSolanaNtt {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(format!(
            "sol_ntt_sig_{}_{}",
            vaa.sequence,
            &deterministic_nonce[..12]
        ))
    }
}

fn emitter_bytes() -> [u8; 32] {
    [0x44u8; 32]
}

fn sample_payload() -> NttRoyaltyPayload {
    NttRoyaltyPayload {
        work_id: "arkhe:work:ntt-001".into(),
        provenance_hash: "d".repeat(64),
        amount_minor_units: 5_000_000_000,
        recipient: "So11111111111111111111111111111111111111112".into(),
        mode: NttMode::Burning,
    }
}

#[test]
fn embedded_wormhole_ntt_abi_is_valid_and_complete() {
    let abi = parse_gateway_abi().expect("Wormhole NTT ABI must parse");
    assert!(abi.len() >= 10);
}

#[test]
fn transfer_request_validation() {
    let req = NttTransferRequest {
        work_id: "work-ntt-1".into(),
        provenance_hash: "e".repeat(64),
        source_chain: WormholeChainId::Ethereum.id(),
        destination_chain: WormholeChainId::Solana.id(),
        amount_minor_units: 1_000_000,
        recipient: "So11111111111111111111111111111111111111112".into(),
        mode: NttMode::Locking,
        should_queue: false,
        client_nonce: "ntt-nonce-1".into(),
    };
    assert!(req.validate().is_ok());

    let mut invalid = req;
    invalid.amount_minor_units = 0;
    assert!(matches!(
        invalid.validate(),
        Err(WormholeNttError::InvalidRequest(_))
    ));
}

#[tokio::test]
async fn relayer_verifies_vaa_and_prevents_replay_and_tampering() {
    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

    let solana = Arc::new(MockSolanaNtt::default());
    let store = Arc::new(InMemoryVaaStore::default());
    let relayer = WormholeNttRelayer::new(solana.clone(), store, trusted, 13);

    let payload = sample_payload();
    let vaa = encode_vaa(
        &VaaEnvelopeParams {
            guardian_set_index: 4,
            signature_count: 13,
            timestamp: 1_700_000_000,
            nonce: 1,
            emitter_chain: WormholeChainId::Ethereum.id(),
            emitter_address_32: emitter_bytes(),
            sequence: 77,
            consistency_level: 15,
        },
        &payload,
    )
    .unwrap();

    // Provenance mismatch rejected
    let mismatch = relayer
        .relay_vaa(&vaa, &payload.work_id, &"f".repeat(64))
        .await;
    assert!(matches!(
        mismatch,
        Err(WormholeNttError::ProvenanceMismatch { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Valid VAA succeeds
    let receipt = relayer
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .expect("valid VAA must settle");
    assert_eq!(receipt.sequence, 77);
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    // Replaying VAA fails idempotently
    let replay = relayer
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await;
    assert!(matches!(
        replay,
        Err(WormholeNttError::VaaAlreadyConsumed { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    // Insufficient guardian quorum rejected
    let low_quorum_vaa = encode_vaa(
        &VaaEnvelopeParams {
            guardian_set_index: 4,
            signature_count: 12,
            timestamp: 1_700_000_000,
            nonce: 2,
            emitter_chain: WormholeChainId::Ethereum.id(),
            emitter_address_32: emitter_bytes(),
            sequence: 78,
            consistency_level: 15,
        },
        &payload,
    )
    .unwrap();
    let err = relayer
        .relay_vaa(&low_quorum_vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        WormholeNttError::InsufficientQuorum {
            actual: 12,
            required: 13
        }
    ));
}
