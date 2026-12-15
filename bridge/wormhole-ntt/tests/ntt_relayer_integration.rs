use async_trait::async_trait;
use axum::{routing::post, Json, Router};
use base64::Engine as _;
use ed25519_dalek::{
    Signature as Ed25519Signature, Verifier as _, VerifyingKey as Ed25519VerifyingKey,
};
use k256::ecdsa::SigningKey;
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use serde_json::{json, Value};
use sha3::{Digest, Keccak256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use wormhole_ntt::{
    compute_vaa_digest, encode_vaa, ethereum_address_from_verifying_key, parse_and_verify_vaa,
    parse_gateway_abi, sign_vaa, GuardianSet, InMemoryVaaStore, NttMode, NttRoyaltyPayload,
    NttTransferRequest, PostgresVaaStore, SolanaNttPort, SolanaNttRpcConfig, SolanaRpcNttPort,
    StaticGuardianSetProvider, VaaEnvelopeParams, VaaReplayStore, VerifiedVaa, WormholeChainId,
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
}

#[tokio::test]
async fn relayer_verifies_vaa_and_prevents_replay_and_tampering() {
    let (keys, guardian_set) = deterministic_guardian_keys(19);
    let provider = Arc::new(StaticGuardianSetProvider::new([guardian_set]));

    let mut trusted = HashMap::new();
    trusted.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));

    let (guardian_keys, guardian_set) = make_guardian_set(4, 13);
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

    // Replaying VAA fails idempotently
    let replay = relayer
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await;
    assert!(matches!(
        replay,
        Err(WormholeNttError::VaaAlreadyConsumed { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    // Synthetic unsigned VAA rejected before Solana dispatch
    let synthetic = encode_vaa(&params, &payload).unwrap();
    let err = relayer
        .relay_vaa(&synthetic, &payload.work_id, &payload.provenance_hash)
        .await
        .unwrap_err();
    assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);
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

    // Relayer A settles the VAA
    let receipt = relayer_a
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await
        .expect("first relay must succeed");
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

    // Relayer B (separate store instance / restart) rejects duplicate and reads persisted receipt
    let dup = relayer_b
        .relay_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await;
    assert!(matches!(
        dup,
        Err(WormholeNttError::VaaAlreadyConsumed { .. })
    ));
    assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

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
