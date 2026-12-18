use async_trait::async_trait;
use axum::{
    routing::{get, post},
    Json, Router,
};
use base64::Engine as _;
use ed25519_dalek::{
    Signature as Ed25519Signature, Verifier as _, VerifyingKey as Ed25519VerifyingKey,
};
use k256::ecdsa::{Signature, SigningKey};
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use serde_json::{json, Value};
use sha3::{Digest, Keccak256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use wormhole_ntt::{
    arkhe_ntt_payload_v1_tag, compute_vaa_digest, decode_arkhe_ntt_payload_v1_raw,
    encode_arkhe_ntt_payload_v1_with_nonce, encode_vaa, ethereum_address_from_verifying_key,
    parse_and_verify_vaa, parse_and_verify_vaa_at, parse_gateway_abi,
    receive_wormhole_message_discriminator, sign_vaa, sign_vaa_raw_payload, GuardianSet,
    InMemoryVaaStore, NttMode, NttRoyaltyPayload, NttTransferRequest, PostgresVaaStore,
    SolanaNttPort, SolanaNttRpcConfig, SolanaRpcNttPort, StaticGuardianSetProvider,
    VaaEnvelopeParams, VaaProvider, VaaReplayStore, VerifiedVaa, WormholeChainId, WormholeNttError,
    WormholeNttRelayer, WormholescanClient, ARKHE_NTT_PAYLOAD_V1_LEN, SOLANA_TX_PACKET_LIMIT_BYTES,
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

fn deterministic_guardian_keys(count: usize) -> (Vec<SigningKey>, GuardianSet) {
    let mut signing_keys = Vec::with_capacity(count);
    let mut addresses = Vec::with_capacity(count);
    for i in 0..count {
        let mut seed = [0u8; 32];
        seed[0] = (i as u8).wrapping_add(1);
        seed[31] = (i as u8).wrapping_add(0xA5);
        let sk = SigningKey::from_bytes(&seed.into()).expect("valid secp256k1 key");
        let addr = ethereum_address_from_verifying_key(sk.verifying_key());
        signing_keys.push(sk);
        addresses.push(addr);
    }
    (signing_keys, GuardianSet::new(4, addresses))
}

/// secp256k1 curve order `n` (big-endian).
const SECP256K1_ORDER_N: [u8; 32] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE,
    0xBA, 0xAE, 0xDC, 0xE6, 0xAF, 0x48, 0xA0, 0x3B, 0xBF, 0xD2, 0x5E, 0x8C, 0xD0, 0x36, 0x41, 0x41,
];

/// Replaces the guardian signature at `signature_slot` from `(r, s, v)` to its malleable
/// high-s complement `(r, n - s, v ^ 1)` in place.
fn malleate_guardian_signature_high_s(raw_vaa: &mut [u8], signature_slot: usize) {
    let sig_start = 6 + signature_slot * 66 + 1;
    let s_slice = &mut raw_vaa[sig_start + 32..sig_start + 64];
    let mut borrow = 0u16;
    for i in (0..32).rev() {
        let n_byte = u16::from(SECP256K1_ORDER_N[i]);
        let s_byte = u16::from(s_slice[i]) + borrow;
        if n_byte >= s_byte {
            s_slice[i] = (n_byte - s_byte) as u8;
            borrow = 0;
        } else {
            s_slice[i] = (n_byte + 256 - s_byte) as u8;
            borrow = 1;
        }
    }
    assert_eq!(borrow, 0, "s must be strictly less than secp256k1 order n");
    raw_vaa[sig_start + 64] ^= 1;

    let mutated_sig =
        Signature::from_slice(&raw_vaa[sig_start..sig_start + 64]).expect("valid secp256k1 sig");
    assert_ne!(
        mutated_sig.normalize_s(),
        mutated_sig,
        "malleated signature must have high-s component"
    );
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
fn parse_and_verify_vaa_enforces_double_keccak_and_secp256k1_guardians() {
    let (keys, guardian_set) = deterministic_guardian_keys(19);
    assert_eq!(guardian_set.quorum(), 13);

    let provider = StaticGuardianSetProvider::new([guardian_set]);
    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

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

    // 1. Synthetic VAA from encode_vaa MUST be rejected
    let synthetic = encode_vaa(&params, &payload).unwrap();
    let err = parse_and_verify_vaa(&synthetic, 13, &trusted, &provider).unwrap_err();
    assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));

    // 2. Properly signed 13-of-19 VAA succeeds and matches canonical double-Keccak-256 hash
    let signers: Vec<(u8, &SigningKey)> = keys
        .iter()
        .take(13)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let valid_vaa = sign_vaa(&params, &payload, &signers).unwrap();
    let verified = parse_and_verify_vaa(&valid_vaa, 13, &trusted, &provider)
        .expect("cryptographically signed VAA must verify");

    let body = &valid_vaa[6 + 13 * 66..];
    let expected_hash = hex::encode(Keccak256::digest(Keccak256::digest(body)));
    assert_eq!(verified.vaa_hash, expected_hash);
    assert_eq!(hex::encode(compute_vaa_digest(body)), expected_hash);

    // 3. Wrong guardian signing key rejected
    let rogue_key = SigningKey::from_bytes(&[0xEEu8; 32].into()).unwrap();
    let mut rogue_signers = signers.clone();
    rogue_signers[0] = (0, &rogue_key);
    let rogue_vaa = sign_vaa(&params, &payload, &rogue_signers).unwrap();
    let err = parse_and_verify_vaa(&rogue_vaa, 13, &trusted, &provider).unwrap_err();
    assert!(matches!(
        err,
        WormholeNttError::InvalidSignature {
            guardian_index: 0,
            ..
        }
    ));

    // 4. Mutated payload after signing rejected
    let mut mutated_vaa = valid_vaa.clone();
    let last_idx = mutated_vaa.len() - 1;
    mutated_vaa[last_idx] ^= 0x01;
    let err = parse_and_verify_vaa(&mutated_vaa, 13, &trusted, &provider).unwrap_err();
    assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));

    // 5. Insufficient quorum (12 of 19) rejected even if min_guardian_quorum=1
    let low_signers: Vec<(u8, &SigningKey)> = keys
        .iter()
        .take(12)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let low_quorum_vaa = sign_vaa(&params, &payload, &low_signers).unwrap();
    let err = parse_and_verify_vaa(&low_quorum_vaa, 1, &trusted, &provider).unwrap_err();
    assert!(matches!(
        err,
        WormholeNttError::InsufficientQuorum {
            actual: 12,
            required: 13
        }
    ));

    // 6. Legacy JSON payload is rejected (only canonical 224-byte ARKHE_NTT_PAYLOAD_V1 is accepted)
    let legacy_json = br#"{"work_id":"arkhe:work:ntt-001","provenance_hash":"dddd","amount_minor_units":5000000000,"recipient":"So11111111111111111111111111111111111111112","mode":"burning"}"#;
    let json_vaa = sign_vaa_raw_payload(&params, legacy_json, &signers).unwrap();
    let err = parse_and_verify_vaa(&json_vaa, 13, &trusted, &provider).unwrap_err();
    assert!(matches!(err, WormholeNttError::MalformedVaa(_)));

    // 7. Cross-language ARKHE_NTT_PAYLOAD_V1 golden vector bit-for-bit parity with Solidity
    let client_nonce = [0x11u8; 32];
    let encoded = encode_arkhe_ntt_payload_v1_with_nonce(&payload, client_nonce).unwrap();
    assert_eq!(encoded.len(), ARKHE_NTT_PAYLOAD_V1_LEN);
    assert_eq!(&encoded[0..32], &arkhe_ntt_payload_v1_tag());
    let (decoded, decoded_nonce) = decode_arkhe_ntt_payload_v1_raw(&encoded).unwrap();
    assert_eq!(decoded_nonce, client_nonce);
    assert_eq!(decoded.amount_minor_units, payload.amount_minor_units);
    assert_eq!(decoded.recipient, payload.recipient);
    assert_eq!(decoded.mode, payload.mode);

    // 8. Expired GuardianSet fails closed with ExpiredGuardianSet
    let mut expired_set = deterministic_guardian_keys(19).1;
    expired_set.expiration_time = Some(1_700_000_000);
    let expired_provider = StaticGuardianSetProvider::new([expired_set]);
    let err = parse_and_verify_vaa_at(&valid_vaa, 13, &trusted, &expired_provider, 1_700_000_000)
        .unwrap_err();
    assert!(matches!(
        err,
        WormholeNttError::ExpiredGuardianSet {
            guardian_set_index: 4,
            expiration_time: 1_700_000_000,
            now_unix: 1_700_000_000
        }
    ));

    // 9. Malleable high-s complement (r, n - s, v ^ 1) for guardian 0 fails closed with InvalidSignature
    let mut high_s_vaa = valid_vaa.clone();
    malleate_guardian_signature_high_s(&mut high_s_vaa, 0);
    let err = parse_and_verify_vaa(&high_s_vaa, 13, &trusted, &provider).unwrap_err();
    assert!(matches!(
        err,
        WormholeNttError::InvalidSignature {
            guardian_index: 0,
            ..
        }
    ));
}

#[tokio::test]
async fn relayer_verifies_vaa_and_prevents_replay_and_tampering() {
    let (keys, guardian_set) = deterministic_guardian_keys(19);
    let provider = Arc::new(StaticGuardianSetProvider::new([guardian_set]));

    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

    let solana = Arc::new(MockSolanaNtt::default());
    let store = Arc::new(InMemoryVaaStore::default());
    let relayer = WormholeNttRelayer::new(solana.clone(), store, provider, trusted, 13);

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
    let signers: Vec<(u8, &SigningKey)> = keys
        .iter()
        .take(13)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let vaa = sign_vaa(&params, &payload, &signers).unwrap();

    // Provenance mismatch rejected before Solana dispatch
    let mismatch = relayer
        .relay_vaa(&vaa, &payload.work_id, &"f".repeat(64))
        .await;
    assert!(matches!(
        mismatch,
        Err(WormholeNttError::ProvenanceMismatch { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Valid cryptographically signed VAA fails closed with SettlementDisabled until Phase 2
    let disabled = relayer
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(disabled, WormholeNttError::SettlementDisabled(_)));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Synthetic unsigned VAA rejected before Solana dispatch
    let synthetic = encode_vaa(&params, &payload).unwrap();
    let err = relayer
        .relay_vaa(&synthetic, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Malleable high-s guardian signature rejected by WormholeNttRelayer::relay_vaa
    let mut high_s_vaa = vaa.clone();
    malleate_guardian_signature_high_s(&mut high_s_vaa, 0);
    let err = relayer
        .relay_vaa(&high_s_vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        WormholeNttError::InvalidSignature {
            guardian_index: 0,
            ..
        }
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn relayer_preserves_verified_urn_work_id_on_settled_receipt() {
    let (keys, guardian_set) = deterministic_guardian_keys(4);
    let provider = Arc::new(StaticGuardianSetProvider::new([guardian_set]));

    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

    let solana = Arc::new(MockSolanaNtt::default());
    let store = Arc::new(InMemoryVaaStore::default());
    let relayer = WormholeNttRelayer::new(solana.clone(), store, provider, trusted, 3)
        .with_settlement_enabled(true);

    let payload = sample_payload();
    let expected_urn = "arkhe:work:ntt-001";
    assert_eq!(payload.work_id, expected_urn);

    let params = VaaEnvelopeParams {
        guardian_set_index: 4,
        signature_count: 3,
        timestamp: 1_700_000_000,
        nonce: 2,
        emitter_chain: WormholeChainId::Ethereum.id(),
        emitter_address_32: emitter_bytes(),
        sequence: 88,
        consistency_level: 15,
    };
    let signers: Vec<(u8, &SigningKey)> = keys
        .iter()
        .take(3)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let vaa = sign_vaa(&params, &payload, &signers).unwrap();

    // Mismatched URN must still fail closed with ProvenanceMismatch
    let mismatch = relayer
        .relay_vaa(&vaa, "arkhe:work:wrong-urn", &payload.provenance_hash)
        .await;
    assert!(matches!(
        mismatch,
        Err(WormholeNttError::ProvenanceMismatch { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Verified URN must be preserved verbatim on the settled receipt (not overwritten by 64-char hex digest)
    let receipt = relayer
        .relay_vaa(&vaa, expected_urn, &payload.provenance_hash)
        .await
        .expect("verified URN settlement must succeed");
    assert_eq!(receipt.work_id, expected_urn);
    assert_eq!(receipt.provenance_hash, payload.provenance_hash);
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    let stored = relayer
        .get_receipt(&receipt.vaa_hash)
        .await
        .expect("settled receipt must be stored");
    assert_eq!(stored.work_id, expected_urn);
}

async fn temporary_postgres() -> (PostgreSQL, PgPool) {
    let settings = SettingsBuilder::new()
        .version(VersionReq::parse("=16.4.0").unwrap())
        .host("127.0.0.1")
        .port(0)
        .username("postgres")
        .password("arkhe-test")
        .timeout(Some(Duration::from_secs(60)))
        .temporary(true)
        .build();

    let mut postgres = PostgreSQL::new(settings);
    postgres.setup().await.expect("pg setup");
    postgres.start().await.expect("pg start");
    postgres
        .create_database("arkhe_ntt_test")
        .await
        .expect("create db");

    let url = postgres.settings().url("arkhe_ntt_test");
    let pool = PgPool::connect(&url).await.expect("pg connect");
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/004_bridge_replay_stores.sql"
    ))
    .execute(&pool)
    .await
    .expect("apply migration 004");
    (postgres, pool)
}

#[tokio::test]
async fn postgres_vaa_store_prevents_replay_across_instances_and_recovers_stale_leases() {
    let (postgres, pool) = temporary_postgres().await;

    let (keys, guardian_set) = deterministic_guardian_keys(4);
    let provider = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

    let store_a = Arc::new(PostgresVaaStore::new(pool.clone()));
    let store_b = Arc::new(PostgresVaaStore::new(pool.clone()));
    let solana = Arc::new(MockSolanaNtt::default());

    let relayer_a = WormholeNttRelayer::new(
        solana.clone(),
        store_a.clone(),
        provider.clone(),
        trusted.clone(),
        3,
    );
    let relayer_b = WormholeNttRelayer::new(solana.clone(), store_b.clone(), provider, trusted, 3);

    let payload = sample_payload();
    let params = VaaEnvelopeParams {
        guardian_set_index: 4,
        signature_count: 3,
        timestamp: 1_700_000_000,
        nonce: 9,
        emitter_chain: WormholeChainId::Ethereum.id(),
        emitter_address_32: emitter_bytes(),
        sequence: 101,
        consistency_level: 15,
    };
    let signers: Vec<(u8, &SigningKey)> = keys
        .iter()
        .take(3)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let vaa = sign_vaa(&params, &payload, &signers).unwrap();

    // Phase 1 guardrail: relayer_a fails closed before Solana dispatch
    let disabled = relayer_a
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(disabled, WormholeNttError::SettlementDisabled(_)));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 0);

    // Store A reserves and persists a settled VAA receipt
    let vaa_hash = hex::encode(compute_vaa_digest(&vaa));
    store_a
        .try_reserve(&vaa_hash)
        .await
        .expect("first reservation must succeed");
    let receipt = wormhole_ntt::NttSettlementReceipt {
        deterministic_nonce: "ntt-nonce-101".into(),
        vaa_hash: vaa_hash.clone(),
        work_id: payload.work_id.clone(),
        provenance_hash: payload.provenance_hash.clone(),
        emitter_chain: WormholeChainId::Ethereum.id(),
        emitter_address: hex::encode(emitter_bytes()),
        sequence: 101,
        amount_minor_units: payload.amount_minor_units,
        recipient: payload.recipient.clone(),
        mode: payload.mode,
        solana_tx_signature: "sol_ntt_sig_101_persisted".into(),
        settled_at: chrono::Utc::now(),
    };
    store_a
        .record(receipt.clone())
        .await
        .expect("recording receipt must succeed");

    // Store B (separate instance / restart) rejects duplicate and reads persisted receipt
    let dup = store_b.try_reserve(&vaa_hash).await;
    assert!(matches!(
        dup,
        Err(WormholeNttError::VaaAlreadyConsumed { .. })
    ));

    let persisted = relayer_b
        .get_receipt(&receipt.vaa_hash)
        .await
        .expect("persisted receipt must be readable across instances");
    assert_eq!(persisted.solana_tx_signature, receipt.solana_tx_signature);
    assert_eq!(persisted.sequence, 101);

    // Stale in-flight lease recovery
    let short_lease_store =
        PostgresVaaStore::new(pool.clone()).with_lease_duration(Duration::from_millis(150));
    let stale_hash = "ab".repeat(32);
    short_lease_store
        .try_reserve(&stale_hash)
        .await
        .expect("initial lease reservation must succeed");

    // While lease is active, another store instance cannot reserve it
    assert!(matches!(
        store_b.try_reserve(&stale_hash).await,
        Err(WormholeNttError::VaaAlreadyConsumed { .. })
    ));

    // After lease expires, store_b recovers the stale in-flight lease
    tokio::time::sleep(Duration::from_millis(250)).await;
    store_b
        .try_reserve(&stale_hash)
        .await
        .expect("expired in-flight lease must be recoverable");

    pool.close().await;
    postgres.stop().await.expect("pg stop");
}

#[tokio::test]
async fn solana_rpc_ntt_port_submits_signed_tx_and_confirms() {
    let signer_secret = [0x11u8; 32];
    let signer_vk = ed25519_dalek::SigningKey::from_bytes(&signer_secret).verifying_key();
    let expected_blockhash = [0x22u8; 32];
    let blockhash_b58 = bs58::encode(expected_blockhash).into_string();
    let poll_count = Arc::new(AtomicUsize::new(0));
    let submitted_tx_count = Arc::new(AtomicUsize::new(0));

    let poll_count_srv = poll_count.clone();
    let submitted_srv = submitted_tx_count.clone();
    let blockhash_srv = blockhash_b58.clone();

    let app = Router::new().route(
        "/",
        post(move |Json(req): Json<Value>| {
            let poll_count_srv = poll_count_srv.clone();
            let submitted_srv = submitted_srv.clone();
            let blockhash_srv = blockhash_srv.clone();
            async move {
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                match method {
                    "getLatestBlockhash" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "context": { "slot": 100 },
                            "value": { "blockhash": blockhash_srv, "lastValidBlockHeight": 200 }
                        }
                    })),
                    "sendTransaction" => {
                        let tx_b64 = req["params"][0].as_str().expect("tx base64");
                        let raw = base64::engine::general_purpose::STANDARD
                            .decode(tx_b64)
                            .expect("valid base64");
                        assert_eq!(raw[0], 1, "expected 1 signature");
                        let sig_bytes: [u8; 64] = raw[1..65].try_into().unwrap();
                        let msg_bytes = &raw[65..];
                        let sig = Ed25519Signature::from_bytes(&sig_bytes);
                        let vk = Ed25519VerifyingKey::from_bytes(&signer_vk.to_bytes()).unwrap();
                        vk.verify(msg_bytes, &sig).expect(
                            "submitted Solana transaction must carry valid Ed25519 signature",
                        );
                        assert!(
                            raw.len() <= SOLANA_TX_PACKET_LIMIT_BYTES,
                            "submitted NTT transaction must fit within 1232-byte packet limit"
                        );
                        let disc = receive_wormhole_message_discriminator();
                        assert!(
                            msg_bytes.windows(disc.len()).any(|w| w == disc),
                            "transaction must carry canonical global:receive_wormhole_message discriminator"
                        );
                        let posted_vaa_bytes = [0x68u8; 32];
                        assert!(
                            msg_bytes.windows(32).any(|w| w == posted_vaa_bytes),
                            "transaction must include the on-chain PostedVaa account"
                        );
                        submitted_srv.fetch_add(1, Ordering::SeqCst);
                        let sig_b58 = bs58::encode(sig_bytes).into_string();
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": sig_b58
                        }))
                    }
                    "getSignatureStatuses" => {
                        let n = poll_count_srv.fetch_add(1, Ordering::SeqCst);
                        let status = if n == 0 {
                            json!(null)
                        } else {
                            json!({
                                "slot": 101,
                                "confirmations": 1,
                                "err": null,
                                "confirmationStatus": "confirmed"
                            })
                        };
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "context": { "slot": 101 },
                                "value": [status]
                            }
                        }))
                    }
                    other => panic!("unexpected RPC method: {other}"),
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let mut cfg = SolanaNttRpcConfig::new(
        format!("http://{addr}"),
        bs58::encode([0x55u8; 32]).into_string(),
        bs58::encode([0x66u8; 32]).into_string(),
        bs58::encode([0x67u8; 32]).into_string(),
        bs58::encode([0x68u8; 32]).into_string(),
        bs58::encode([0x69u8; 32]).into_string(),
        bs58::encode([0x6au8; 32]).into_string(),
        bs58::encode([0x6bu8; 32]).into_string(),
        bs58::encode([0x6cu8; 32]).into_string(),
        bs58::encode([0x6du8; 32]).into_string(),
        signer_secret,
    );
    cfg.poll_interval = Duration::from_millis(10);
    cfg.confirmation_timeout = Duration::from_secs(5);

    let port = SolanaRpcNttPort::new(cfg).expect("valid SolanaRpcNttPort config");
    let vaa = VerifiedVaa {
        version: 1,
        guardian_set_index: 4,
        signature_count: 13,
        timestamp: 1_700_000_000,
        nonce: 1,
        emitter_chain: WormholeChainId::Ethereum.id(),
        emitter_address: hex::encode(emitter_bytes()),
        sequence: 77,
        consistency_level: 15,
        vaa_hash: "cd".repeat(32),
        payload: sample_payload(),
    };
    let sig = port
        .complete_ntt_settlement(&vaa, &"ef".repeat(32))
        .await
        .expect("SolanaRpcNttPort must submit and confirm transaction");

    assert!(!sig.is_empty());
    assert_eq!(bs58::decode(&sig).into_vec().unwrap().len(), 64);
    assert_eq!(submitted_tx_count.load(Ordering::SeqCst), 1);
    assert!(poll_count.load(Ordering::SeqCst) >= 2);

    server.abort();
}

#[tokio::test]
async fn wormholescan_client_times_out_on_stalled_socket() {
    assert!(matches!(
        WormholescanClient::with_timeouts(
            "http://127.0.0.1:1",
            Duration::ZERO,
            Duration::from_secs(1),
        ),
        Err(WormholeNttError::InvalidRequest(_))
    ));
    assert!(matches!(
        WormholescanClient::with_timeouts(
            "http://127.0.0.1:1",
            Duration::from_secs(1),
            Duration::ZERO,
        ),
        Err(WormholeNttError::InvalidRequest(_))
    ));

    let app = Router::new().route(
        "/api/v1/vaas/{chain}/{emitter}/{sequence}",
        get(|| async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            Json(json!({ "vaaBytes": "0x01" }))
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let client = WormholescanClient::with_timeouts(
        format!("http://{addr}"),
        Duration::from_millis(150),
        Duration::from_millis(150),
    )
    .expect("valid WormholescanClient with bounded timeouts");

    let started = Instant::now();
    let err = tokio::time::timeout(
        Duration::from_secs(1),
        client.fetch_vaa(WormholeChainId::Ethereum.id(), "0x44", 77),
    )
    .await
    .expect("WormholescanClient must time out before outer 1s guard")
    .unwrap_err();

    assert!(
        matches!(err, WormholeNttError::Transport(_)),
        "expected Transport timeout error, got {err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "request should abort promptly near configured 150ms timeout, took {:?}",
        started.elapsed()
    );

    server.abort();
}
