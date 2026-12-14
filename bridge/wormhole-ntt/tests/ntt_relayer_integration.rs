use async_trait::async_trait;
use k256::ecdsa::SigningKey;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use wormhole_ntt::{
    encode_signed_vaa, encode_vaa, guardian_address_from_verifying_key, parse_gateway_abi,
    GuardianSet, InMemoryVaaStore, NttMode, NttRoyaltyPayload, NttTransferRequest, SolanaNttPort,
    VaaEnvelopeParams, VerifiedVaa, WormholeChainId, WormholeNttError, WormholeNttRelayer,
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

fn make_guardian_set(index: u32, count: usize) -> (Vec<SigningKey>, GuardianSet) {
    let mut keys = Vec::with_capacity(count);
    let mut addrs = Vec::with_capacity(count);
    for i in 0..count {
        let mut seed = [0u8; 32];
        seed[0] = 0x22;
        seed[31] = (i as u8).wrapping_add(1);
        let sk = SigningKey::from_bytes(&seed.into()).expect("valid guardian key");
        addrs.push(guardian_address_from_verifying_key(sk.verifying_key()));
        keys.push(sk);
    }
    (keys, GuardianSet::new(index, addrs))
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
async fn relayer_rejects_forged_vaas_and_fails_closed_until_phase_2() {
    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

    let (guardian_keys, guardian_set) = make_guardian_set(4, 13);
    let solana = Arc::new(MockSolanaNtt::default());
    let store = Arc::new(InMemoryVaaStore::default());
    let relayer = WormholeNttRelayer::new(solana.clone(), store, trusted, guardian_set, 13);

    let payload = sample_payload();
    let params = VaaEnvelopeParams {
        guardian_set_index: 4,
        signature_count: 13,
        timestamp: 1_700_000_000,
        nonce: 1,
        emitter_chain: WormholeChainId::Ethereum.id(),
        emitter_address_32: emitter_bytes(),
        sequence: 77,
        consistency_level: 15,
    };

    // Forged/stub VAA must be rejected by cryptographic signature verification
    let forged_vaa = encode_vaa(&params, &payload).unwrap();
    let forged_err = relayer
        .relay_vaa(&forged_vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(
        forged_err,
        WormholeNttError::InvalidSignature { .. }
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Cryptographically signed VAA with provenance mismatch is rejected before SettlementDisabled
    let signers: Vec<(u8, &SigningKey)> = guardian_keys
        .iter()
        .enumerate()
        .map(|(i, k)| (i as u8, k))
        .collect();
    let signed_vaa = encode_signed_vaa(&params, &payload, &signers).unwrap();

    let mismatch = relayer
        .relay_vaa(&signed_vaa, &payload.work_id, &"f".repeat(64))
        .await;
    assert!(matches!(
        mismatch,
        Err(WormholeNttError::ProvenanceMismatch { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Valid cryptographically signed VAA fails closed with SettlementDisabled until Phase 2
    let disabled = relayer
        .relay_vaa(&signed_vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(disabled, WormholeNttError::SettlementDisabled(_)));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Insufficient guardian quorum is rejected
    let low_quorum_signers = &signers[..12];
    let mut low_params = params;
    low_params.signature_count = 12;
    low_params.sequence = 78;
    let low_quorum_vaa = encode_signed_vaa(&low_params, &payload, low_quorum_signers).unwrap();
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
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);
}
