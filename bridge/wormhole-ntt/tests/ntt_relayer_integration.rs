use async_trait::async_trait;
use k256::ecdsa::SigningKey;
use sha3::{Digest, Keccak256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use wormhole_ntt::{
    compute_vaa_digest, encode_vaa, guardian_address_from_signing_key, parse_and_verify_vaa,
    parse_gateway_abi, sign_vaa, GuardianSet, GuardianSetProvider, InMemoryVaaStore, NttMode,
    NttRoyaltyPayload, NttTransferRequest, SolanaNttPort, StaticGuardianSetProvider,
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

fn deterministic_guardian_keys(seed_offset: u8, count: usize) -> (Vec<SigningKey>, GuardianSet) {
    let mut keys = Vec::with_capacity(count);
    let mut addrs = Vec::with_capacity(count);
    for i in 0..count {
        let mut scalar = [0u8; 32];
        scalar[31] = (i as u8).wrapping_add(1);
        scalar[0] = seed_offset.wrapping_add(1);
        let sk = SigningKey::from_slice(&scalar).expect("valid non-zero secp256k1 scalar");
        addrs.push(guardian_address_from_signing_key(&sk));
        keys.push(sk);
    }
    (keys, GuardianSet::new(4, addrs))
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

fn trusted_emitters_map() -> HashMap<u16, String> {
    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));
    trusted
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

#[test]
fn canonical_vaa_verification_enforces_double_keccak_and_secp256k1_recovery() {
    // Canonical 19-guardian Wormhole set (quorum = 13)
    let (signing_keys, guardian_set) = deterministic_guardian_keys(10, 19);
    let trusted = trusted_emitters_map();
    let payload = sample_payload();
    let params = VaaEnvelopeParams {
        guardian_set_index: 4,
        signature_count: 13,
        timestamp: 1_700_000_000,
        nonce: 42,
        emitter_chain: WormholeChainId::Ethereum.id(),
        emitter_address_32: emitter_bytes(),
        sequence: 99,
        consistency_level: 15,
    };

    let signers: Vec<(u8, &SigningKey)> = signing_keys
        .iter()
        .take(13)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();

    let vaa = sign_vaa(&params, &payload, &signers).expect("sign_vaa must succeed");
    let verified = parse_and_verify_vaa(&vaa, &guardian_set, 13, &trusted)
        .expect("canonical signed VAA must verify");

    // Verify canonical double-Keccak-256 digest matches body bytes
    let sigs_end = 6 + 13 * 66;
    let body = &vaa[sigs_end..];
    let expected_digest = Keccak256::digest(Keccak256::digest(body));
    assert_eq!(compute_vaa_digest(body), expected_digest.as_slice());
    assert_eq!(verified.vaa_hash, hex::encode(expected_digest));
    assert_eq!(verified.sequence, 99);
    assert_eq!(verified.signature_count, 13);

    // 1. Forged signature (synthetic non-zero bytes) MUST be rejected
    let forged = encode_vaa(&params, &payload).unwrap();
    let forged_err = parse_and_verify_vaa(&forged, &guardian_set, 13, &trusted).unwrap_err();
    assert!(matches!(
        forged_err,
        WormholeNttError::InvalidGuardianSignature { .. }
    ));

    // 2. Tampered body (wrong hash) MUST be rejected because ecrecover produces wrong guardian address
    let mut tampered_body = vaa.clone();
    let last = tampered_body.len() - 2;
    tampered_body[last] ^= 0x01;
    let body_err = parse_and_verify_vaa(&tampered_body, &guardian_set, 13, &trusted).unwrap_err();
    assert!(matches!(
        body_err,
        WormholeNttError::InvalidGuardianSignature { .. }
    ));

    // 3. Duplicate guardian index MUST be rejected even with valid signatures
    let mut dup_signers = signers.clone();
    dup_signers[12] = dup_signers[0];
    let dup_vaa = sign_vaa(&params, &payload, &dup_signers).unwrap();
    let dup_err = parse_and_verify_vaa(&dup_vaa, &guardian_set, 13, &trusted).unwrap_err();
    assert!(matches!(dup_err, WormholeNttError::MalformedVaa(msg) if msg.contains("duplicate")));

    // 4. Wrong guardian key signing under another guardian's index MUST be rejected
    let mut impersonated_signers = signers.clone();
    impersonated_signers[0] = (0u8, &signing_keys[18]);
    let imp_vaa = sign_vaa(&params, &payload, &impersonated_signers).unwrap();
    let imp_err = parse_and_verify_vaa(&imp_vaa, &guardian_set, 13, &trusted).unwrap_err();
    assert!(matches!(
        imp_err,
        WormholeNttError::InvalidGuardianSignature {
            guardian_index: 0,
            ..
        }
    ));
}

#[tokio::test]
async fn relayer_verifies_vaa_and_prevents_replay_and_tampering() {
    let (signing_keys, guardian_set) = deterministic_guardian_keys(20, 19);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let trusted = trusted_emitters_map();

    let solana = Arc::new(MockSolanaNtt::default());
    let store = Arc::new(InMemoryVaaStore::default());
    let relayer = WormholeNttRelayer::new(solana.clone(), store, guardians, trusted, 13);

    let payload = sample_payload();
    let signers_13: Vec<(u8, &SigningKey)> = signing_keys
        .iter()
        .take(13)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();

    let vaa = sign_vaa(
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
        &signers_13,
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
    let signers_12: Vec<(u8, &SigningKey)> = signing_keys
        .iter()
        .take(12)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let low_quorum_vaa = sign_vaa(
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
        &signers_12,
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

struct RotatingGuardianProvider {
    rotated_set: GuardianSet,
    refreshes: AtomicUsize,
}

#[async_trait]
impl GuardianSetProvider for RotatingGuardianProvider {
    async fn get_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        Err(WormholeNttError::UnknownGuardianSet { guardian_set_index })
    }

    async fn refresh_guardian_set(
        &self,
        guardian_set_index: u32,
    ) -> Result<GuardianSet, WormholeNttError> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        if guardian_set_index == self.rotated_set.index {
            Ok(self.rotated_set.clone())
        } else {
            Err(WormholeNttError::UnknownGuardianSet { guardian_set_index })
        }
    }
}

#[tokio::test]
async fn relayer_refreshes_guardian_set_on_rotation() {
    let (signing_keys, mut guardian_set) = deterministic_guardian_keys(30, 4);
    guardian_set.index = 5;

    let provider = Arc::new(RotatingGuardianProvider {
        rotated_set: guardian_set,
        refreshes: AtomicUsize::new(0),
    });
    let solana = Arc::new(MockSolanaNtt::default());
    let store = Arc::new(InMemoryVaaStore::default());
    let relayer = WormholeNttRelayer::new(
        solana.clone(),
        store,
        provider.clone(),
        trusted_emitters_map(),
        3,
    );

    let payload = sample_payload();
    let signers: Vec<(u8, &SigningKey)> = signing_keys
        .iter()
        .take(3)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let vaa = sign_vaa(
        &VaaEnvelopeParams {
            guardian_set_index: 5,
            signature_count: 3,
            timestamp: 1_700_000_123,
            nonce: 9,
            emitter_chain: WormholeChainId::Ethereum.id(),
            emitter_address_32: emitter_bytes(),
            sequence: 101,
            consistency_level: 15,
        },
        &payload,
        &signers,
    )
    .unwrap();

    let receipt = relayer
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .expect("rotated guardian set should be refreshed and accepted");
    assert_eq!(receipt.sequence, 101);
    assert_eq!(provider.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
}
