use arkhe_bridge_relayer::{
    BridgeHttpConfig, BridgeProtocol, BridgeRelayerError, CctpInstructionBuilder, CctpSolanaConfig,
    NttInstructionBuilder, NttSolanaConfig, PgBridgeReplayStore, SolanaAccountMeta,
    SolanaInstruction, SolanaPubkey, SolanaSubmitterConfig, SolanaTxSubmitter,
    UnifiedBridgeRelayerService, WormholeGuardianSyncProvider, SOLANA_TX_PACKET_LIMIT_BYTES,
};
use async_trait::async_trait;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use circle_gateway::{
    AttestationProvider, CctpBurnEvent, CctpDomain, CctpError, CircleAttestation, CircleIrisClient,
    SettlementNonceStore,
};
use k256::ecdsa::SigningKey;
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{Barrier, RwLock};
use wormhole_ntt::{
    guardian_address_from_signing_key, parse_and_verify_vaa_async_at, sign_vaa, GuardianSet,
    GuardianSetProvider, NttMode, NttRoyaltyPayload, StaticGuardianSetProvider, VaaEnvelopeParams,
    VaaProvider, VaaReplayStore, WormholeChainId, WormholeNttError, WormholescanClient,
};

struct MockSolanaRpcState {
    blockhash_counter: AtomicU64,
    send_calls: AtomicUsize,
    /// Number of initial `sendTransaction` calls to "drop" (never confirm) to simulate congestion.
    drop_first_n_sends: AtomicUsize,
    /// When true, `sendTransaction` immediately returns an RPC error.
    fail_all_sends: AtomicUsize,
    confirmed_signatures: RwLock<HashSet<String>>,
    submitted_tx_b64: RwLock<Vec<String>>,
}

impl MockSolanaRpcState {
    fn new(drop_first_n_sends: usize) -> Arc<Self> {
        Arc::new(Self {
            blockhash_counter: AtomicU64::new(1),
            send_calls: AtomicUsize::new(0),
            drop_first_n_sends: AtomicUsize::new(drop_first_n_sends),
            fail_all_sends: AtomicUsize::new(0),
            confirmed_signatures: RwLock::new(HashSet::new()),
            submitted_tx_b64: RwLock::new(Vec::new()),
        })
    }
}

async fn handle_solana_rpc(
    State(state): State<Arc<MockSolanaRpcState>>,
    Json(req): Json<Value>,
) -> Json<Value> {
    let id = req.get("id").cloned().unwrap_or(json!(1));
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");

    match method {
        "getLatestBlockhash" => {
            let n = state.blockhash_counter.fetch_add(1, Ordering::SeqCst);
            let mut bh = [0u8; 32];
            bh[..8].copy_from_slice(&n.to_be_bytes());
            bh[31] = 0xAA;
            let blockhash = bs58::encode(bh).into_string();
            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "context": { "slot": 1000 + n },
                    "value": {
                        "blockhash": blockhash,
                        "lastValidBlockHeight": 2000 + n
                    }
                }
            }))
        }
        "getRecentPrioritizationFees" => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": [
                { "slot": 1000, "prioritizationFee": 10_000 },
                { "slot": 1001, "prioritizationFee": 20_000 },
                { "slot": 1002, "prioritizationFee": 30_000 }
            ]
        })),
        "sendTransaction" => {
            let call_idx = state.send_calls.fetch_add(1, Ordering::SeqCst);
            if state.fail_all_sends.load(Ordering::SeqCst) > 0 {
                return Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32002, "message": "validator RPC unavailable" }
                }));
            }

            let tx_b64 = req
                .pointer("/params/0")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let raw = BASE64_STANDARD
                .decode(&tx_b64)
                .expect("sendTransaction payload must be valid base64");
            // Wire format: [1 (short_u16 sig count), 64-byte signature, message...]
            assert!(raw.len() > 65, "wire tx must include signature + message");
            assert_eq!(raw[0], 1, "expected 1 signature");
            let sig_b58 = bs58::encode(&raw[1..65]).into_string();
            state.submitted_tx_b64.write().await.push(tx_b64);

            let drop_n = state.drop_first_n_sends.load(Ordering::SeqCst);
            if call_idx >= drop_n {
                state
                    .confirmed_signatures
                    .write()
                    .await
                    .insert(sig_b58.clone());
            }

            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": sig_b58
            }))
        }
        "getSignatureStatuses" => {
            let sig = req
                .pointer("/params/0/0")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let confirmed = state.confirmed_signatures.read().await.contains(sig);
            let value = if confirmed {
                json!([{
                    "slot": 1234,
                    "confirmations": 1,
                    "err": null,
                    "confirmationStatus": "confirmed"
                }])
            } else {
                json!([null])
            };
            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "context": { "slot": 1234 },
                    "value": value
                }
            }))
        }
        other => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("unsupported method {other}") }
        })),
    }
}

async fn start_mock_solana_validator(
    drop_first_n_sends: usize,
) -> (String, Arc<MockSolanaRpcState>) {
    let state = MockSolanaRpcState::new(drop_first_n_sends);
    let app = Router::new()
        .route("/", post(handle_solana_rpc))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), state)
}

async fn temporary_postgres() -> anyhow::Result<(PostgreSQL, PgPool)> {
    let settings = SettingsBuilder::new()
        .version(VersionReq::parse("=16.4.0")?)
        .host("127.0.0.1")
        .port(0)
        .username("postgres")
        .password("arkhe-test")
        .timeout(Some(Duration::from_secs(60)))
        .temporary(true)
        .build();

    let mut postgres = PostgreSQL::new(settings);
    postgres.setup().await?;
    postgres.start().await?;
    postgres.create_database("arkhe_bridge_test").await?;

    let database_url = postgres.settings().url("arkhe_bridge_test");
    let pool = PgPool::connect(&database_url).await?;

    sqlx::raw_sql(include_str!(
        "../../../database/migrations/006_bridge_settlement_replay.sql"
    ))
    .execute(&pool)
    .await?;

    Ok((postgres, pool))
}

struct ReadyAttestations;

#[async_trait]
impl AttestationProvider for ReadyAttestations {
    async fn fetch_attestation(
        &self,
        _source_domain: u32,
        _source_tx_hash: &str,
        _message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        Ok(CircleAttestation {
            status: "complete".into(),
            attestation: Some(format!("0x{}", "ab".repeat(65))),
            message: None,
        })
    }
}

fn deterministic_guardian_set(
    index: u32,
    seed: u8,
    count: usize,
) -> (Vec<SigningKey>, GuardianSet) {
    let mut keys = Vec::with_capacity(count);
    let mut addrs = Vec::with_capacity(count);
    for i in 0..count {
        let mut scalar = [0u8; 32];
        scalar[0] = seed.wrapping_add(1);
        scalar[31] = (i as u8).wrapping_add(1);
        let sk = SigningKey::from_slice(&scalar).unwrap();
        addrs.push(guardian_address_from_signing_key(&sk));
        keys.push(sk);
    }
    (keys, GuardianSet::new(index, addrs))
}

fn cctp_config() -> CctpSolanaConfig {
    CctpSolanaConfig {
        message_transmitter_program_id: SolanaPubkey([1u8; 32]),
        receive_message_accounts: vec![
            SolanaAccountMeta::readonly(SolanaPubkey([2u8; 32]), false),
            SolanaAccountMeta::readonly(SolanaPubkey([3u8; 32]), false),
            SolanaAccountMeta::writable(SolanaPubkey([4u8; 32]), false),
            SolanaAccountMeta::writable(SolanaPubkey([5u8; 32]), false),
            SolanaAccountMeta::readonly(SolanaPubkey([6u8; 32]), false),
            SolanaAccountMeta::readonly(SolanaPubkey([0u8; 32]), false),
        ],
    }
}

fn ntt_config() -> NttSolanaConfig {
    NttSolanaConfig {
        ntt_manager_program_id: SolanaPubkey([14u8; 32]),
        wormhole_core_program_id: SolanaPubkey([15u8; 32]),
        wormhole_transceiver_program_id: SolanaPubkey([16u8; 32]),
        posted_vaa_account: SolanaPubkey([17u8; 32]),
        ntt_config_pda: SolanaPubkey([18u8; 32]),
        ntt_peer_pda: SolanaPubkey([19u8; 32]),
        transceiver_message_pda: SolanaPubkey([20u8; 32]),
        inbox_item_pda: SolanaPubkey([21u8; 32]),
        custody_vault_pubkey: SolanaPubkey([22u8; 32]),
        system_program_id: SolanaPubkey([0u8; 32]),
    }
}

fn emitter_bytes() -> [u8; 32] {
    [0x44u8; 32]
}

fn trusted_emitters() -> HashMap<u16, String> {
    let mut map = HashMap::new();
    map.insert(WormholeChainId::Ethereum.id(), hex::encode(emitter_bytes()));
    map
}

fn sample_cctp_event(nonce: u64, work_id: &str) -> CctpBurnEvent {
    CctpBurnEvent {
        work_id: work_id.to_owned(),
        provenance_hash: "a".repeat(64),
        source_domain: CctpDomain::Ethereum.id(),
        destination_domain: CctpDomain::Solana.id(),
        cctp_nonce: format!("0x{:064x}", u128::from(u64::MAX) + u128::from(nonce)),
        source_tx_hash: format!("0x{}", "1".repeat(64)),
        amount_minor_units: 2_500_000,
        mint_recipient: SolanaPubkey([9u8; 32]).to_base58(),
        message_bytes: vec![1, 2, 3, 4, 5, 6],
        message_hash: format!("0x{:064x}", nonce + 100),
    }
}

fn build_signed_vaa(
    guardian_set_index: u32,
    signing_keys: &[SigningKey],
    quorum: usize,
    sequence: u64,
    work_id: &str,
) -> (Vec<u8>, NttRoyaltyPayload) {
    let payload = NttRoyaltyPayload {
        work_id: work_id.to_owned(),
        provenance_hash: "d".repeat(64),
        amount_minor_units: 5_000_000_000,
        recipient: SolanaPubkey([8u8; 32]).to_base58(),
        mode: NttMode::Burning,
    };
    let signers: Vec<(u8, &SigningKey)> = signing_keys
        .iter()
        .take(quorum)
        .enumerate()
        .map(|(idx, sk)| (idx as u8, sk))
        .collect();
    let vaa = sign_vaa(
        &VaaEnvelopeParams {
            guardian_set_index,
            signature_count: quorum as u8,
            timestamp: 1_700_000_000,
            nonce: 7,
            emitter_chain: WormholeChainId::Ethereum.id(),
            emitter_address_32: emitter_bytes(),
            sequence,
            consistency_level: 15,
        },
        &payload,
        &signers,
    )
    .unwrap();
    (vaa, payload)
}

fn fast_submitter(rpc_url: String, secret_seed: u8) -> Arc<SolanaTxSubmitter> {
    let cfg = SolanaSubmitterConfig {
        rpc_url,
        commitment: "confirmed".into(),
        compute_unit_limit: 250_000,
        min_priority_fee_microlamports: 5_000,
        max_priority_fee_microlamports: 200_000,
        priority_fee_escalation_step: 20_000,
        max_submit_attempts: 3,
        confirmation_poll_interval: Duration::from_millis(25),
        confirmation_timeout_per_attempt: Duration::from_millis(90),
        request_timeout: Duration::from_secs(5),
        skip_preflight: false,
    };
    Arc::new(SolanaTxSubmitter::new(cfg, [secret_seed; 32]).unwrap())
}

#[tokio::test]
async fn unified_relayer_settles_cctp_and_ntt_with_postgres_reconciliation_and_congestion_retry(
) -> anyhow::Result<()> {
    let (pg, pool) = temporary_postgres().await?;
    // Drop the very first Solana tx to verify blockhash refresh + priority fee escalation retry!
    let (rpc_url, rpc_state) = start_mock_solana_validator(1).await;

    let (signing_keys, guardian_set) = deterministic_guardian_set(4, 10, 4);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let store = Arc::new(PgBridgeReplayStore::new(pool.clone()));
    let submitter = fast_submitter(rpc_url, 7);

    let service = UnifiedBridgeRelayerService::new(
        submitter,
        store.clone(),
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;

    let work_id = "arkhe:work:unified-e2e-001";

    // 1. Circle CCTP settlement (hits simulated RPC drop on attempt 1, succeeds on attempt 2)
    let cctp_event = sample_cctp_event(42, work_id);
    let cctp_receipt = service.relay_cctp_burn(&cctp_event).await?;
    assert_eq!(cctp_receipt.work_id, work_id);
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        2,
        "first dropped tx must be retried with fresh blockhash"
    );

    // 2. Wormhole NTT settlement (canonical secp256k1 VAA)
    let (vaa, payload) = build_signed_vaa(4, &signing_keys, 3, 101, work_id);
    let ntt_receipt = service
        .relay_wormhole_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await?;
    assert_eq!(ntt_receipt.work_id, work_id);
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 3);

    // 3. Reconciliation hooks return both receipts and are wire-compatible with MCP CrossChainReceipt
    let reconciled = service.reconciliation_receipts_for_work(work_id).await?;
    assert_eq!(reconciled.len(), 2);

    let mut seen_protocols = HashSet::new();
    for item in &reconciled {
        let json_val = serde_json::to_value(item)?;
        let obj = json_val
            .as_object()
            .expect("receipt must serialize as JSON object");
        // Verify exact CrossChainReceipt fields (crates/arkhe-provenance-mcp/src/settlement.rs:L107-L117)
        for field in [
            "receipt_id",
            "work_id",
            "protocol",
            "status",
            "amount_minor_units",
            "currency",
            "solana_tx_signature",
            "source_tx_hash",
            "recorded_at",
        ] {
            assert!(
                obj.contains_key(field),
                "missing CrossChainReceipt field {field}"
            );
        }
        assert_eq!(obj["work_id"], json!(work_id));
        assert_eq!(obj["status"], json!("settled"));
        seen_protocols.insert(obj["protocol"].as_str().unwrap().to_owned());
    }
    assert!(seen_protocols.contains("circle_cctp"));
    assert!(seen_protocols.contains("wormhole_ntt"));

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn concurrent_workers_execute_at_most_one_solana_tx_for_cctp_and_ntt() -> anyhow::Result<()> {
    let (pg, pool) = temporary_postgres().await?;
    let (rpc_url, rpc_state) = start_mock_solana_validator(0).await;

    let (signing_keys, guardian_set) = deterministic_guardian_set(4, 20, 4);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));

    // Two distinct relayer service instances sharing the same PostgreSQL replay ledger
    let worker_a = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url.clone(), 11),
        Arc::new(PgBridgeReplayStore::new(pool.clone())),
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians.clone(),
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let worker_b = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url, 12),
        Arc::new(PgBridgeReplayStore::new(pool.clone())),
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;

    // Race on identical Circle CCTP burn event
    let event = sample_cctp_event(777, "arkhe:work:concurrent-cctp");
    let barrier = Arc::new(Barrier::new(2));
    let (res_a, res_b) = tokio::join!(
        {
            let w = worker_a.clone();
            let ev = event.clone();
            let b = barrier.clone();
            async move {
                b.wait().await;
                w.relay_cctp_burn(&ev).await
            }
        },
        {
            let w = worker_b.clone();
            let ev = event.clone();
            let b = barrier.clone();
            async move {
                b.wait().await;
                w.relay_cctp_burn(&ev).await
            }
        }
    );

    let cctp_ok_count = usize::from(res_a.is_ok()) + usize::from(res_b.is_ok());
    let cctp_dup_count = usize::from(matches!(
        res_a,
        Err(BridgeRelayerError::Cctp(CctpError::DuplicateNonce { .. }))
    )) + usize::from(matches!(
        res_b,
        Err(BridgeRelayerError::Cctp(CctpError::DuplicateNonce { .. }))
    ));
    assert_eq!(cctp_ok_count, 1, "exactly one worker must settle CCTP");
    assert_eq!(cctp_dup_count, 1, "losing worker must see DuplicateNonce");
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        1,
        "at most one Solana transaction for concurrent CCTP"
    );

    // Race on identical Wormhole NTT VAA
    let (vaa, payload) = build_signed_vaa(4, &signing_keys, 3, 555, "arkhe:work:concurrent-ntt");
    let barrier_ntt = Arc::new(Barrier::new(2));
    let (ntt_a, ntt_b) = tokio::join!(
        {
            let w = worker_a.clone();
            let v = vaa.clone();
            let p = payload.clone();
            let b = barrier_ntt.clone();
            async move {
                b.wait().await;
                w.relay_wormhole_vaa(&v, &p.work_id, &p.provenance_hash)
                    .await
            }
        },
        {
            let w = worker_b.clone();
            let v = vaa.clone();
            let p = payload.clone();
            let b = barrier_ntt.clone();
            async move {
                b.wait().await;
                w.relay_wormhole_vaa(&v, &p.work_id, &p.provenance_hash)
                    .await
            }
        }
    );

    let ntt_ok_count = usize::from(ntt_a.is_ok()) + usize::from(ntt_b.is_ok());
    let ntt_dup_count = usize::from(matches!(
        ntt_a,
        Err(BridgeRelayerError::Wormhole(
            WormholeNttError::VaaAlreadyConsumed { .. }
        ))
    )) + usize::from(matches!(
        ntt_b,
        Err(BridgeRelayerError::Wormhole(
            WormholeNttError::VaaAlreadyConsumed { .. }
        ))
    ));
    assert_eq!(ntt_ok_count, 1, "exactly one worker must settle NTT");
    assert_eq!(
        ntt_dup_count, 1,
        "losing worker must see VaaAlreadyConsumed"
    );
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        2,
        "at most one additional Solana transaction for concurrent NTT"
    );

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn guardian_rotation_dead_letter_requeue_and_protocol_isolation() -> anyhow::Result<()> {
    let (pg, pool) = temporary_postgres().await?;
    let (rpc_url, rpc_state) = start_mock_solana_validator(0).await;

    // Spin up a mock Wormhole Guardian Sync HTTP server serving rotated guardian set 5
    let (rotated_keys, rotated_set) = deterministic_guardian_set(5, 33, 4);
    let keys_hex: Vec<String> = rotated_set
        .keys
        .iter()
        .map(|k| format!("0x{}", hex::encode(k)))
        .collect();
    let guardian_app = Router::new().route(
        "/v1/guardianset/{idx}",
        get(move |Path(idx): Path<u32>| {
            let keys_hex = keys_hex.clone();
            async move {
                Json(json!({
                    "index": idx,
                    "keys": keys_hex,
                    "expiration_time": null
                }))
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let guardian_addr = listener.local_addr()?;
    tokio::spawn(async move {
        axum::serve(listener, guardian_app).await.unwrap();
    });

    let guardian_provider = Arc::new(WormholeGuardianSyncProvider::new(format!(
        "http://{guardian_addr}"
    ))?);
    let store = Arc::new(PgBridgeReplayStore::new(pool.clone()));

    let service = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url.clone(), 21),
        store.clone(),
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardian_provider,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;

    // 1. Guardian set rotation: set 5 is not cached yet, fetched dynamically from Wormhole sync endpoint
    let (vaa, payload) = build_signed_vaa(5, &rotated_keys, 3, 900, "arkhe:work:rotated-001");
    let receipt = service
        .relay_wormhole_vaa(&vaa, &payload.work_id, &payload.provenance_hash)
        .await?;
    assert_eq!(receipt.sequence, 900);

    // 2. Dead-letter and requeue: force RPC failure -> CCTP row moves to dead_letter -> requeue -> settles
    rpc_state.fail_all_sends.store(1, Ordering::SeqCst);
    let dl_event = sample_cctp_event(901, "arkhe:work:dead-letter-001");
    let err = service.relay_cctp_burn(&dl_event).await.unwrap_err();
    assert!(matches!(
        err,
        BridgeRelayerError::Cctp(CctpError::SolanaDispatch(_))
    ));

    let dead_letters = service
        .list_dead_letters(Some(BridgeProtocol::CircleCctp), 10)
        .await?;
    assert_eq!(dead_letters.len(), 1);
    assert_eq!(
        dead_letters[0].work_id.as_deref(),
        Some("arkhe:work:dead-letter-001")
    );

    // While dead-lettered, replay is blocked
    let blocked = service.relay_cctp_burn(&dl_event).await.unwrap_err();
    assert!(matches!(
        blocked,
        BridgeRelayerError::Cctp(CctpError::DuplicateNonce { .. })
    ));

    // Requeue after RPC recovery
    rpc_state.fail_all_sends.store(0, Ordering::SeqCst);
    let requeued = service
        .requeue_dead_letter(
            BridgeProtocol::CircleCctp,
            &dead_letters[0].deterministic_nonce,
        )
        .await?;
    assert!(requeued);
    let settled = service.relay_cctp_burn(&dl_event).await?;
    assert_eq!(settled.work_id, "arkhe:work:dead-letter-001");

    // 3. Protocol isolation: a broken Wormhole guardian provider does NOT block Circle CCTP
    let broken_wormhole = Arc::new(WormholeGuardianSyncProvider::new("http://127.0.0.1:1")?);
    let isolated_service = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url, 22),
        store,
        Arc::new(ReadyAttestations),
        cctp_config(),
        broken_wormhole,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let cctp_ok = isolated_service
        .relay_cctp_burn(&sample_cctp_event(902, "arkhe:work:isolated-cctp"))
        .await?;
    assert_eq!(cctp_ok.work_id, "arkhe:work:isolated-cctp");

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[derive(Clone)]
struct PassingPreflight {
    content_hash: String,
}

#[async_trait]
impl arkhe_provenance_mcp::preflight::PreflightPort for PassingPreflight {
    async fn verify(
        &self,
        _request: arkhe_provenance_mcp::preflight::PreflightRequest,
    ) -> Result<
        arkhe_provenance_mcp::preflight::VerifiedPreflight,
        arkhe_provenance_mcp::preflight::PreflightError,
    > {
        let evidence = arkhe_provenance_mcp::preflight::PreflightEvidence {
            result: "PASS".into(),
            mode: "release".into(),
            verifier_version: "1.0.0".into(),
            verifier_sha256: "b".repeat(64),
            content_hash: self.content_hash.clone(),
            envelope_hash: None,
            hard_failures: 0,
            checks: Vec::new(),
        };
        let raw_response = serde_json::to_vec(&evidence).unwrap();
        Ok(arkhe_provenance_mcp::preflight::VerifiedPreflight {
            evidence,
            raw_response,
        })
    }
}

struct FailingAttestations;

#[async_trait]
impl AttestationProvider for FailingAttestations {
    async fn fetch_attestation(
        &self,
        _source_domain: u32,
        _source_tx_hash: &str,
        _message_hash: &str,
    ) -> Result<CircleAttestation, CctpError> {
        Err(CctpError::AttestationFailed(
            "simulated Circle Iris outage".into(),
        ))
    }
}

#[tokio::test]
async fn provenance_verify_outbox_to_relayer_daemon_and_cross_chain_receipts_e2e(
) -> anyhow::Result<()> {
    use arkhe_bridge_relayer::{OutboxStepOutcome, OutboxWorkerConfig, PgBridgeOutboxWorker};
    use arkhe_provenance_mcp::auth::{AuthSource, AuthenticatedTenant};
    use arkhe_provenance_mcp::metering::UsageLedger;
    use arkhe_provenance_mcp::settlement::DurableBridgeSettlementDispatcher;
    use arkhe_provenance_mcp::tools::provenance::{ProvenanceService, VerifyProvenanceRequest};
    use sqlx::Row;

    let (pg, pool) = temporary_postgres().await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/003_phase_a_metering.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/010_bridge_settlement_outbox.sql"
    ))
    .execute(&pool)
    .await?;

    let (rpc_url, _rpc_state) = start_mock_solana_validator(0).await;
    let (guardian_keys, guardian_set) = deterministic_guardian_set(7, 0x30, 4);
    let mut guardians = StaticGuardianSetProvider::default();
    guardians.insert(guardian_set);
    let guardians = Arc::new(guardians);

    let store = Arc::new(PgBridgeReplayStore::new(pool.clone()));
    let relayer = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url.clone(), 42),
        store.clone(),
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians.clone(),
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        relayer,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_millis(10),
            ..OutboxWorkerConfig::default()
        },
    );

    // Non-custodial MCP ProvenanceService wired to DurableBridgeSettlementDispatcher (zero signing keys).
    let content_hash = "ab".repeat(32);
    let dispatcher = Arc::new(DurableBridgeSettlementDispatcher::new_outbox(pool.clone()));
    assert!(!dispatcher.cctp_enabled());
    assert!(!dispatcher.wormhole_ntt_enabled());

    let provenance_service = ProvenanceService::with_bridge_settlement(
        Arc::new(UsageLedger::new(pool.clone())),
        Arc::new(PassingPreflight {
            content_hash: content_hash.clone(),
        }),
        dispatcher,
        "phase-b-outbox-v1",
        None,
    );
    let auth = AuthenticatedTenant {
        tenant_id: "tenant-e2e".into(),
        subject: "sub-e2e".into(),
        scopes: std::collections::BTreeSet::from(["provenance:verify".to_string()]),
        cert_thumbprint: None,
        exp: 4_102_444_800,
        auth_source: AuthSource::GatewayAssertion,
    };

    // 1. Enqueue a Circle CCTP job through ProvenanceService::verify.
    let cctp_work_id = "arkhe:work:e2e-outbox-cctp";
    let cctp_resp = provenance_service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-e2e".into(),
                idempotency_key: "idem-e2e-cctp-1".into(),
                report: serde_json::json!({
                    "content_hash": content_hash,
                    "bridge_settlement": {
                        "protocol": "circle_cctp",
                        "work_id": cctp_work_id,
                        "amount_minor_units": 1_500_000,
                        "currency": "USDC",
                        "source_chain_id": CctpDomain::Ethereum.id(),
                        "destination_chain_id": CctpDomain::Solana.id(),
                        "recipient": SolanaPubkey([0x55; 32]).to_base58(),
                        "source_tx_hash": "0xfeedface001",
                        "bridge_nonce": 501,
                        "message_hash": format!("0x{}", "12".repeat(32)),
                        "message_bytes_hex": hex::encode(b"cctp-e2e-msg"),
                        "provenance_hash": content_hash
                    }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;
    assert_eq!(
        cctp_resp
            .bridge_settlement
            .as_ref()
            .and_then(|b| b.bridge_status.as_deref()),
        Some("queued")
    );

    // 2. Enqueue a Wormhole NTT job through ProvenanceService::verify.
    let ntt_work_id = "arkhe:work:e2e-outbox-ntt";
    let (vaa_bytes, vaa_payload) = build_signed_vaa(7, &guardian_keys, 3, 502, ntt_work_id);
    let ntt_resp = provenance_service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-e2e".into(),
                idempotency_key: "idem-e2e-ntt-1".into(),
                report: serde_json::json!({
                    "content_hash": vaa_payload.provenance_hash,
                    "bridge_settlement": {
                        "protocol": "wormhole_ntt",
                        "work_id": ntt_work_id,
                        "amount_minor_units": vaa_payload.amount_minor_units,
                        "currency": "ARKHE",
                        "source_chain_id": WormholeChainId::Ethereum.id() as u32,
                        "destination_chain_id": WormholeChainId::Solana.id() as u32,
                        "recipient": vaa_payload.recipient,
                        "bridge_nonce": 502,
                        "raw_vaa_base64": BASE64_STANDARD.encode(&vaa_bytes),
                        "provenance_hash": vaa_payload.provenance_hash
                    }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;
    assert_eq!(
        ntt_resp
            .bridge_settlement
            .as_ref()
            .and_then(|b| b.bridge_status.as_deref()),
        Some("queued")
    );

    // 3. Relayer daemon claims and settles both jobs via FOR UPDATE SKIP LOCKED.
    let cctp_step = worker.process_one(BridgeProtocol::CircleCctp).await?;
    assert!(matches!(
        cctp_step,
        OutboxStepOutcome::Settled {
            protocol: BridgeProtocol::CircleCctp,
            ..
        }
    ));

    let ntt_step = worker.process_one(BridgeProtocol::WormholeNtt).await?;
    assert!(
        matches!(
            ntt_step,
            OutboxStepOutcome::Settled {
                protocol: BridgeProtocol::WormholeNtt,
                ..
            }
        ),
        "expected Settled for Wormhole NTT, got {ntt_step:?}"
    );

    // 4. Verify both settled receipts are persisted in cross_chain_receipts and outbox is marked settled.
    let cctp_receipts: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM cross_chain_receipts WHERE work_id = $1 AND protocol = 'circle_cctp' AND status = 'settled'",
    )
    .bind(cctp_work_id)
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(cctp_receipts, 1);

    let ntt_receipts: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM cross_chain_receipts WHERE work_id = $1 AND protocol = 'wormhole_ntt' AND status = 'settled'",
    )
    .bind(ntt_work_id)
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(ntt_receipts, 1);

    let settled_outbox: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM bridge_settlement_outbox WHERE status = 'settled'",
    )
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(settled_outbox, 2);

    // 5. Protocol isolation & dead-letter: Circle Iris outage moves exhausted CCTP job to dead_letter
    //    without blocking Wormhole NTT outbox processing.
    let broken_cctp_relayer = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url, 43),
        store,
        Arc::new(FailingAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let isolated_worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        broken_cctp_relayer,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_millis(1),
            ..OutboxWorkerConfig::default()
        },
    );

    let (ntt_iso_vaa, ntt_iso_payload) =
        build_signed_vaa(7, &guardian_keys, 3, 503, "arkhe:work:e2e-iso-ntt");
    let _ = provenance_service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-e2e".into(),
                idempotency_key: "idem-e2e-cctp-dl".into(),
                report: serde_json::json!({
                    "content_hash": content_hash,
                    "bridge_settlement": {
                        "protocol": "circle_cctp",
                        "work_id": "arkhe:work:e2e-cctp-dl",
                        "amount_minor_units": 100_000,
                        "currency": "USDC",
                        "source_chain_id": CctpDomain::Ethereum.id(),
                        "destination_chain_id": CctpDomain::Solana.id(),
                        "recipient": SolanaPubkey([0x55; 32]).to_base58(),
                        "source_tx_hash": "0xfeedface002",
                        "bridge_nonce": 504,
                        "message_hash": format!("0x{}", "34".repeat(32)),
                        "provenance_hash": content_hash
                    }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;
    // Cap max_attempts=1 so first failure transitions directly to dead_letter.
    sqlx::query(
        "UPDATE bridge_settlement_outbox SET max_attempts = 1 WHERE idempotency_key = 'idem-e2e-cctp-dl'",
    )
    .execute(&pool)
    .await?;

    let _ = provenance_service
        .verify(
            &auth,
            VerifyProvenanceRequest {
                tenant_id: "tenant-e2e".into(),
                idempotency_key: "idem-e2e-ntt-iso".into(),
                report: serde_json::json!({
                    "content_hash": ntt_iso_payload.provenance_hash,
                    "bridge_settlement": {
                        "protocol": "wormhole_ntt",
                        "work_id": "arkhe:work:e2e-iso-ntt",
                        "amount_minor_units": ntt_iso_payload.amount_minor_units,
                        "currency": "ARKHE",
                        "source_chain_id": WormholeChainId::Ethereum.id() as u32,
                        "destination_chain_id": WormholeChainId::Solana.id() as u32,
                        "recipient": ntt_iso_payload.recipient,
                        "bridge_nonce": 503,
                        "raw_vaa_base64": BASE64_STANDARD.encode(&ntt_iso_vaa),
                        "provenance_hash": ntt_iso_payload.provenance_hash
                    }
                }),
                mode: "release".into(),
                online: true,
                c2pa_a: Some("c2pa-a".into()),
                c2pa_b: Some("c2pa-b".into()),
                runtime_evidence_digest: None,
                runtime_object_kind: None,
                creator_wallet: None,
                metadata_uri: None,
            },
        )
        .await?;

    let dl_step = isolated_worker
        .process_one(BridgeProtocol::CircleCctp)
        .await?;
    assert!(matches!(dl_step, OutboxStepOutcome::DeadLettered { .. }));

    // Wormhole NTT worker settles unimpeded despite Circle Iris outage.
    let iso_ntt_step = isolated_worker
        .process_one(BridgeProtocol::WormholeNtt)
        .await?;
    assert!(matches!(iso_ntt_step, OutboxStepOutcome::Settled { .. }));

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn canonical_cctp_and_ntt_instruction_builders_and_packet_size_guard() -> anyhow::Result<()> {
    let (rpc_url, rpc_state) = start_mock_solana_validator(0).await;
    let submitter = fast_submitter(rpc_url, 55);
    let payer = submitter.payer_pubkey();

    // 1. Canonical Circle CCTP V2 receive_message instruction (no nonce_32 suffix, full accounts)
    let cctp_builder = CctpInstructionBuilder::new(cctp_config())?;
    let event = sample_cctp_event(42, "arkhe:work:parity-cctp");
    let attestation_hex = format!("0x{}", "ab".repeat(65));
    let attestation_bytes = hex::decode("ab".repeat(65))?;
    let cctp_ix = cctp_builder.build_mint_and_settle_instruction(
        payer,
        &event,
        &attestation_hex,
        &"cc".repeat(32),
    )?;
    let expected_cctp_disc = {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"global:receive_message");
        let digest = h.finalize();
        let mut disc = [0u8; 8];
        disc.copy_from_slice(&digest[..8]);
        disc
    };
    assert_eq!(cctp_ix.data[..8], expected_cctp_disc);
    let mut expected_cctp_data = Vec::new();
    expected_cctp_data.extend_from_slice(&expected_cctp_disc);
    expected_cctp_data.extend_from_slice(&(event.message_bytes.len() as u32).to_le_bytes());
    expected_cctp_data.extend_from_slice(&event.message_bytes);
    expected_cctp_data.extend_from_slice(&(attestation_bytes.len() as u32).to_le_bytes());
    expected_cctp_data.extend_from_slice(&attestation_bytes);
    assert_eq!(cctp_ix.data, expected_cctp_data);
    assert_eq!(
        cctp_ix.accounts.len(),
        1 + cctp_config().receive_message_accounts.len()
    );

    // 2. Canonical Wormhole NTT receive_wormhole_message instruction with PostedVaa & official PDAs
    let (signing_keys, guardian_set) = deterministic_guardian_set(4, 77, 4);
    let (vaa_bytes, _payload) = build_signed_vaa(4, &signing_keys, 3, 202, "arkhe:work:parity-ntt");
    let verified = wormhole_ntt::parse_and_verify_vaa(
        &vaa_bytes,
        3,
        &trusted_emitters(),
        &StaticGuardianSetProvider::new([guardian_set.clone()]),
    )?;
    let ntt_builder = NttInstructionBuilder::new(ntt_config())?;
    let ntt_ix =
        ntt_builder.build_complete_settlement_instruction(payer, &verified, &"dd".repeat(32))?;
    let expected_ntt_disc = {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"global:receive_wormhole_message");
        let digest = h.finalize();
        let mut disc = [0u8; 8];
        disc.copy_from_slice(&digest[..8]);
        disc
    };
    assert_eq!(ntt_ix.data, expected_ntt_disc);
    assert!(
        ntt_ix
            .accounts
            .iter()
            .any(|meta| meta.pubkey == ntt_config().posted_vaa_account),
        "NTT instruction must include PostedVaa account"
    );
    assert_eq!(ntt_ix.accounts.len(), 11);

    // 3. Expired GuardianSet fails closed with ExpiredGuardianSet (even via async provider)
    let mut expired = guardian_set;
    expired.expiration_time = Some(1_700_000_000);
    let expired_provider = StaticGuardianSetProvider::new([expired]);
    let expired_err = parse_and_verify_vaa_async_at(
        &vaa_bytes,
        3,
        &trusted_emitters(),
        &expired_provider,
        1_700_000_500,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        expired_err,
        WormholeNttError::ExpiredGuardianSet {
            guardian_set_index: 4,
            expiration_time: 1_700_000_000,
            now_unix: 1_700_000_500
        }
    ));

    // 4. Oversized (>1232 bytes) Solana legacy transaction is rejected locally before sendTransaction
    let oversized_ix = SolanaInstruction {
        program_id: SolanaPubkey([1u8; 32]),
        accounts: vec![SolanaAccountMeta::writable(payer, true)],
        data: vec![0xEEu8; SOLANA_TX_PACKET_LIMIT_BYTES],
    };
    let submit_err = submitter
        .submit_instructions(vec![oversized_ix])
        .await
        .unwrap_err();
    assert!(
        matches!(submit_err, BridgeRelayerError::SolanaEncoding(ref msg) if msg.contains("1232")),
        "expected 1232-byte packet limit rejection, got {submit_err:?}"
    );
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        0,
        "oversized transaction must be rejected locally before sendTransaction"
    );

    // 5. Valid canonical CCTP & NTT instructions submit and fit within 1232 bytes
    let cctp_submitted = submitter.submit_instructions(vec![cctp_ix]).await?;
    assert!(!cctp_submitted.signature.is_empty());
    let ntt_submitted = submitter.submit_instructions(vec![ntt_ix]).await?;
    assert!(!ntt_submitted.signature.is_empty());
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 2);
    for tx_b64 in rpc_state.submitted_tx_b64.read().await.iter() {
        let raw = BASE64_STANDARD.decode(tx_b64)?;
        assert!(raw.len() <= SOLANA_TX_PACKET_LIMIT_BYTES);
    }

    Ok(())
}

#[tokio::test]
async fn background_guardian_sync_serves_hot_path_without_duplicate_fetches() -> anyhow::Result<()>
{
    let (_keys_4, set_4) = deterministic_guardian_set(4, 41, 4);
    let (_keys_5, set_5) = deterministic_guardian_set(5, 51, 4);

    let keys_by_index: Arc<HashMap<u32, Vec<String>>> = Arc::new(HashMap::from([
        (
            4,
            set_4
                .keys
                .iter()
                .map(|k| format!("0x{}", hex::encode(k)))
                .collect(),
        ),
        (
            5,
            set_5
                .keys
                .iter()
                .map(|k| format!("0x{}", hex::encode(k)))
                .collect(),
        ),
    ]));
    let fetch_counts: Arc<RwLock<HashMap<u32, usize>>> = Arc::new(RwLock::new(HashMap::new()));

    let app = Router::new().route(
        "/v1/guardianset/{idx}",
        get({
            let keys_by_index = keys_by_index.clone();
            let fetch_counts = fetch_counts.clone();
            move |Path(idx): Path<u32>| {
                let keys_by_index = keys_by_index.clone();
                let fetch_counts = fetch_counts.clone();
                async move {
                    *fetch_counts.write().await.entry(idx).or_insert(0) += 1;
                    if idx == 5 {
                        // Hold the rotation fetch briefly so all 16 concurrent callers overlap.
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    let keys = keys_by_index.get(&idx).cloned().unwrap_or_default();
                    Json(json!({
                        "index": idx,
                        "keys": keys,
                        "expiration_time": null
                    }))
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let provider = Arc::new(WormholeGuardianSyncProvider::with_http_config(
        format!("http://{addr}"),
        BridgeHttpConfig {
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(2),
            max_transient_retries: 1,
        },
    )?);

    // Start background sync for active guardian set 4 and wait for initial snapshot publication.
    let mut sync_handle = provider.start_background_sync(vec![4], Duration::from_secs(60))?;
    sync_handle.wait_for_initial_sync().await?;

    let initial_fetches_4 = fetch_counts.read().await.get(&4).copied().unwrap_or(0);
    assert_eq!(
        initial_fetches_4, 1,
        "background sync must proactively populate guardian set 4 before hot-path traffic"
    );

    // Fire 16 concurrent hot-path reads for synced guardian set 4 -> zero additional HTTP fetches.
    let barrier_hot = Arc::new(Barrier::new(16));
    let mut hot_tasks = Vec::with_capacity(16);
    for _ in 0..16 {
        let provider = provider.clone();
        let barrier = barrier_hot.clone();
        hot_tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            provider.get_guardian_set(4).await
        }));
    }
    for task in hot_tasks {
        let fetched = task.await??;
        assert_eq!(fetched.index, 4);
        assert_eq!(fetched.keys, set_4.keys);
    }

    let hot_path_fetches_4 = fetch_counts.read().await.get(&4).copied().unwrap_or(0);
    assert_eq!(
        hot_path_fetches_4, initial_fetches_4,
        "hot-path get_guardian_set must serve synced sets from watch snapshot with zero HTTP fetches"
    );

    // Fire 16 concurrent reads for unseen rotation index 5 -> single coalesced HTTP fetch.
    let barrier_rotation = Arc::new(Barrier::new(16));
    let mut rotation_tasks = Vec::with_capacity(16);
    for _ in 0..16 {
        let provider = provider.clone();
        let barrier = barrier_rotation.clone();
        rotation_tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            provider.get_guardian_set(5).await
        }));
    }
    for task in rotation_tasks {
        let fetched = task.await??;
        assert_eq!(fetched.index, 5);
        assert_eq!(fetched.keys, set_5.keys);
    }

    let fetches_5 = fetch_counts.read().await.get(&5).copied().unwrap_or(0);
    assert_eq!(
        fetches_5, 1,
        "16 concurrent calls for unseen rotation index 5 must coalesce into exactly 1 HTTP fetch"
    );

    // Deterministic clean shutdown of the background sync task.
    sync_handle.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn stalled_attestation_endpoints_fail_within_timeout_budget() -> anyhow::Result<()> {
    let wormholescan_hits = Arc::new(AtomicUsize::new(0));
    let circle_iris_hits = Arc::new(AtomicUsize::new(0));

    let stalled_app = Router::new()
        .route(
            "/api/v1/vaas/{chain}/{emitter}/{sequence}",
            get({
                let hits = wormholescan_hits.clone();
                move || {
                    let hits = hits.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        std::future::pending::<()>().await;
                        Json(json!({}))
                    }
                }
            }),
        )
        .route(
            "/v2/messages/{source_domain}",
            get({
                let hits = circle_iris_hits.clone();
                move || {
                    let hits = hits.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        std::future::pending::<()>().await;
                        Json(json!({}))
                    }
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        axum::serve(listener, stalled_app).await.unwrap();
    });

    let base_url = format!("http://{addr}");

    // Validate zero-timeout rejection on both clients.
    assert!(WormholescanClient::with_http_config(
        &base_url,
        wormhole_ntt::BridgeHttpConfig {
            connect_timeout: Duration::ZERO,
            request_timeout: Duration::from_millis(150),
            max_transient_retries: 0,
        },
    )
    .is_err());
    assert!(CircleIrisClient::with_http_config(
        &base_url,
        circle_gateway::BridgeHttpConfig {
            connect_timeout: Duration::from_millis(100),
            request_timeout: Duration::ZERO,
            max_transient_retries: 0,
        },
    )
    .is_err());

    let request_timeout = Duration::from_millis(150);
    let max_transient_retries = 1;
    let budget = Duration::from_secs(2);

    let wormholescan = WormholescanClient::with_http_config(
        &base_url,
        wormhole_ntt::BridgeHttpConfig {
            connect_timeout: Duration::from_millis(100),
            request_timeout,
            max_transient_retries,
        },
    )?;
    let circle_iris = CircleIrisClient::with_http_config(
        &base_url,
        circle_gateway::BridgeHttpConfig {
            connect_timeout: Duration::from_millis(100),
            request_timeout,
            max_transient_retries,
        },
    )?;

    let wh_start = Instant::now();
    let wh_res = tokio::time::timeout(
        Duration::from_secs(3),
        wormholescan.fetch_vaa(WormholeChainId::Ethereum.id(), &"44".repeat(32), 1),
    )
    .await
    .expect("WormholescanClient must abort stalled socket instead of hanging");
    let wh_elapsed = wh_start.elapsed();
    assert!(
        matches!(wh_res, Err(WormholeNttError::Transport(_))),
        "expected transport timeout error from WormholescanClient, got {wh_res:?}"
    );
    assert!(
        wh_elapsed < budget,
        "WormholescanClient exceeded timeout budget: {wh_elapsed:?} >= {budget:?}"
    );
    assert_eq!(
        wormholescan_hits.load(Ordering::SeqCst),
        usize::try_from(max_transient_retries + 1)?,
        "WormholescanClient must perform initial attempt plus bounded transient retries"
    );

    let iris_start = Instant::now();
    let iris_res = tokio::time::timeout(
        Duration::from_secs(3),
        circle_iris.fetch_attestation(
            CctpDomain::Ethereum.id(),
            &format!("0x{}", "11".repeat(32)),
            &format!("0x{}", "aa".repeat(32)),
        ),
    )
    .await
    .expect("CircleIrisClient must abort stalled socket instead of hanging");
    let iris_elapsed = iris_start.elapsed();
    assert!(
        matches!(iris_res, Err(CctpError::Transport(_))),
        "expected transport timeout error from CircleIrisClient, got {iris_res:?}"
    );
    assert!(
        iris_elapsed < budget,
        "CircleIrisClient exceeded timeout budget: {iris_elapsed:?} >= {budget:?}"
    );
    assert_eq!(
        circle_iris_hits.load(Ordering::SeqCst),
        usize::try_from(max_transient_retries + 1)?,
        "CircleIrisClient must perform initial attempt plus bounded transient retries"
    );

    Ok(())
}

#[tokio::test]
async fn concurrent_guardian_set_misses_coalesce_to_single_http_fetch() -> anyhow::Result<()> {
    assert!(matches!(
        WormholeGuardianSyncProvider::with_timeouts(
            "http://127.0.0.1:1",
            Duration::ZERO,
            Duration::from_secs(1),
        ),
        Err(BridgeRelayerError::InvalidConfig(_))
    ));
    assert!(matches!(
        WormholeGuardianSyncProvider::with_timeouts(
            "http://127.0.0.1:1",
            Duration::from_secs(1),
            Duration::ZERO,
        ),
        Err(BridgeRelayerError::InvalidConfig(_))
    ));

    let (_keys, expected_set) = deterministic_guardian_set(9, 44, 4);
    let keys_hex: Vec<String> = expected_set
        .keys
        .iter()
        .map(|k| format!("0x{}", hex::encode(k)))
        .collect();
    let hit_counter = Arc::new(AtomicUsize::new(0));
    let retry_counter = Arc::new(AtomicUsize::new(0));

    let hits_srv = hit_counter.clone();
    let retry_srv = retry_counter.clone();
    let keys_srv = keys_hex.clone();

    let app = Router::new().route(
        "/v1/guardianset/{idx}",
        get(move |Path(idx): Path<u32>| {
            let hits_srv = hits_srv.clone();
            let retry_srv = retry_srv.clone();
            let keys_srv = keys_srv.clone();
            async move {
                if idx == 10 {
                    let attempt = retry_srv.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    if attempt == 0 {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({ "error": "temporary upstream outage" })),
                        );
                    }
                    return (
                        StatusCode::OK,
                        Json(json!({
                            "index": idx,
                            "keys": keys_srv,
                            "expiration_time": null
                        })),
                    );
                }
                hits_srv.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(120)).await;
                (
                    StatusCode::OK,
                    Json(json!({
                        "index": idx,
                        "keys": keys_srv,
                        "expiration_time": null
                    })),
                )
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let provider = Arc::new(WormholeGuardianSyncProvider::with_timeouts(
        format!("http://{addr}"),
        Duration::from_secs(2),
        Duration::from_secs(5),
    )?);

    // 1. 16 concurrent misses for the same guardian_set_index coalesce to 1 HTTP GET
    let barrier = Arc::new(Barrier::new(16));
    let mut handles = Vec::with_capacity(16);
    for _ in 0..16 {
        let p = provider.clone();
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            p.get_guardian_set(9).await
        }));
    }

    for handle in handles {
        let set = handle.await??;
        assert_eq!(set.index, 9);
        assert_eq!(set.keys, expected_set.keys);
    }
    assert_eq!(
        hit_counter.load(Ordering::SeqCst),
        1,
        "16 concurrent guardian set misses must coalesce to a single HTTP fetch"
    );

    // 2. Concurrent explicit refreshes on guardian set 9 also coalesce to 1 additional HTTP GET
    let refresh_barrier = Arc::new(Barrier::new(8));
    let mut refresh_handles = Vec::with_capacity(8);
    for _ in 0..8 {
        let p = provider.clone();
        let b = refresh_barrier.clone();
        refresh_handles.push(tokio::spawn(async move {
            b.wait().await;
            p.refresh_guardian_set(9).await
        }));
    }
    for handle in refresh_handles {
        let refreshed = handle.await??;
        assert_eq!(refreshed.index, 9);
        assert_eq!(refreshed.keys, expected_set.keys);
    }
    assert_eq!(
        hit_counter.load(Ordering::SeqCst),
        2,
        "concurrent refresh_guardian_set calls for the same index must coalesce into 1 HTTP request"
    );

    // 3. Failed single-flight fetch removes the in-flight slot cleanly so subsequent callers retry
    let fail_barrier = Arc::new(Barrier::new(4));
    let mut fail_handles = Vec::with_capacity(4);
    for _ in 0..4 {
        let p = provider.clone();
        let b = fail_barrier.clone();
        fail_handles.push(tokio::spawn(async move {
            b.wait().await;
            p.get_guardian_set(10).await
        }));
    }
    for handle in fail_handles {
        let err = handle.await?.unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::GuardianSetSync {
                guardian_set_index: 10,
                ..
            }
        ));
    }
    assert_eq!(retry_counter.load(Ordering::SeqCst), 1);

    let recovered = provider.get_guardian_set(10).await?;
    assert_eq!(recovered.index, 10);
    assert_eq!(recovered.keys, expected_set.keys);
    assert_eq!(retry_counter.load(Ordering::SeqCst), 2);

    server.abort();
    Ok(())
}

#[tokio::test]
async fn stale_in_flight_replay_row_is_reclaimed_after_lease_expiry() -> anyhow::Result<()> {
    let (pg, pool) = temporary_postgres().await?;
    let store =
        PgBridgeReplayStore::new(pool.clone()).with_in_flight_lease_ttl(Duration::from_secs(30));

    // 1. Insert an expired in_flight CCTP row simulating a crashed worker
    let expired_cctp_nonce = "stale-cctp-nonce-001";
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, attempt_count, updated_at
        )
        VALUES ('circle_cctp', $1, 'in_flight', 1, NOW() - INTERVAL '60 seconds')
        "#,
    )
    .bind(expired_cctp_nonce)
    .execute(&pool)
    .await?;

    // Reclaiming the expired in_flight row succeeds and increments attempt_count
    SettlementNonceStore::try_reserve(&store, expired_cctp_nonce)
        .await
        .expect("expired in_flight row must be atomically reclaimed");

    let reclaimed_row = sqlx::query(
        r#"
        SELECT status, attempt_count, (updated_at > NOW() - INTERVAL '10 seconds') AS refreshed
        FROM bridge_settlement_replay
        WHERE protocol = 'circle_cctp' AND deterministic_nonce = $1
        "#,
    )
    .bind(expired_cctp_nonce)
    .fetch_one(&pool)
    .await?;
    assert_eq!(reclaimed_row.try_get::<String, _>("status")?, "in_flight");
    assert_eq!(reclaimed_row.try_get::<i32, _>("attempt_count")?, 2);
    assert!(
        reclaimed_row.try_get::<bool, _>("refreshed")?,
        "updated_at must be refreshed to NOW() on lease takeover"
    );

    // While the refreshed lease is still active, a second attempt is rejected
    let active_conflict = SettlementNonceStore::try_reserve(&store, expired_cctp_nonce)
        .await
        .unwrap_err();
    assert!(
        matches!(active_conflict, CctpError::DuplicateNonce { .. }),
        "active in_flight lease must not be reclaimed early, got {active_conflict:?}"
    );

    // 2. Expired in_flight Wormhole NTT row is also atomically reclaimed
    let expired_ntt_hash = "stale-ntt-vaa-hash-001";
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, attempt_count, updated_at
        )
        VALUES ('wormhole_ntt', $1, 'in_flight', 1, NOW() - INTERVAL '60 seconds')
        "#,
    )
    .bind(expired_ntt_hash)
    .execute(&pool)
    .await?;

    VaaReplayStore::try_reserve(&store, expired_ntt_hash)
        .await
        .expect("expired wormhole_ntt in_flight row must be reclaimed");
    let ntt_attempts: i32 = sqlx::query(
        r#"
        SELECT attempt_count
        FROM bridge_settlement_replay
        WHERE protocol = 'wormhole_ntt' AND deterministic_nonce = $1
        "#,
    )
    .bind(expired_ntt_hash)
    .fetch_one(&pool)
    .await?
    .try_get("attempt_count")?;
    assert_eq!(ntt_attempts, 2);

    // 3. Replay safety invariant: old settled rows are NEVER overwritten or reclaimed
    let settled_nonce = "settled-cctp-nonce-001";
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, attempt_count, updated_at, settled_at
        )
        VALUES (
            'circle_cctp', $1, 'settled', 1,
            NOW() - INTERVAL '1 hour', NOW() - INTERVAL '1 hour'
        )
        "#,
    )
    .bind(settled_nonce)
    .execute(&pool)
    .await?;

    let settled_err = SettlementNonceStore::try_reserve(&store, settled_nonce)
        .await
        .unwrap_err();
    assert!(matches!(settled_err, CctpError::DuplicateNonce { .. }));
    let settled_row = sqlx::query(
        r#"
        SELECT status, attempt_count
        FROM bridge_settlement_replay
        WHERE protocol = 'circle_cctp' AND deterministic_nonce = $1
        "#,
    )
    .bind(settled_nonce)
    .fetch_one(&pool)
    .await?;
    assert_eq!(settled_row.try_get::<String, _>("status")?, "settled");
    assert_eq!(settled_row.try_get::<i32, _>("attempt_count")?, 1);

    // 4. Replay safety invariant: old dead_letter rows are NEVER overwritten or reclaimed
    let dead_letter_nonce = "dead-letter-cctp-nonce-001";
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, attempt_count, updated_at, dead_lettered_at
        )
        VALUES (
            'circle_cctp', $1, 'dead_letter', 1,
            NOW() - INTERVAL '1 hour', NOW() - INTERVAL '1 hour'
        )
        "#,
    )
    .bind(dead_letter_nonce)
    .execute(&pool)
    .await?;

    let dead_letter_err = SettlementNonceStore::try_reserve(&store, dead_letter_nonce)
        .await
        .unwrap_err();
    assert!(matches!(dead_letter_err, CctpError::DuplicateNonce { .. }));
    let dl_row = sqlx::query(
        r#"
        SELECT status, attempt_count
        FROM bridge_settlement_replay
        WHERE protocol = 'circle_cctp' AND deterministic_nonce = $1
        "#,
    )
    .bind(dead_letter_nonce)
    .fetch_one(&pool)
    .await?;
    assert_eq!(dl_row.try_get::<String, _>("status")?, "dead_letter");
    assert_eq!(dl_row.try_get::<i32, _>("attempt_count")?, 1);

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn outbox_timeout_after_dispatch_enters_reconciliation_required_and_blocks_duplicate_submit(
) -> anyhow::Result<()> {
    use arkhe_bridge_relayer::{OutboxStepOutcome, OutboxWorkerConfig, PgBridgeOutboxWorker};

    let (pg, pool) = temporary_postgres().await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/010_bridge_settlement_outbox.sql"
    ))
    .execute(&pool)
    .await?;

    // Drop confirmation on the first 2 sends (1 CCTP + 1 Wormhole NTT) so sendTransaction succeeds
    // and emits a signature, while getSignatureStatuses times out before confirmation.
    let (rpc_url, rpc_state) = start_mock_solana_validator(2).await;

    let (guardian_keys, guardian_set) = deterministic_guardian_set(7, 0x55, 4);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let store = Arc::new(PgBridgeReplayStore::new(pool.clone()));

    let submitter = Arc::new(
        SolanaTxSubmitter::new(
            SolanaSubmitterConfig {
                rpc_url,
                commitment: "confirmed".into(),
                compute_unit_limit: 250_000,
                min_priority_fee_microlamports: 5_000,
                max_priority_fee_microlamports: 200_000,
                priority_fee_escalation_step: 20_000,
                max_submit_attempts: 1,
                confirmation_poll_interval: Duration::from_millis(20),
                confirmation_timeout_per_attempt: Duration::from_millis(60),
                request_timeout: Duration::from_secs(5),
                skip_preflight: false,
            },
            [99u8; 32],
        )
        .unwrap(),
    );

    let service = UnifiedBridgeRelayerService::new(
        submitter.clone(),
        store.clone(),
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians.clone(),
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        service,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_millis(5),
            reconcile_backoff: Duration::ZERO,
            ..OutboxWorkerConfig::default()
        },
    );

    // 1. Circle CCTP: enqueue outbox job with max_attempts = 3
    let cctp_work_id = "arkhe:work:reconcile-cctp-001";
    let cctp_prov = "a".repeat(64);
    let cctp_msg_hash = format!("0x{}", "2".repeat(64));
    let cctp_payload = json!({
        "work_id": cctp_work_id,
        "amount_minor_units": 2_500_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "1".repeat(64)),
        "bridge_nonce": 404u64,
        "message_hash": cctp_msg_hash,
        "message_bytes_hex": "0x010203040506",
        "provenance_hash": cctp_prov,
    });
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts
        )
        VALUES ('idem-reconcile-cctp', 'circle_cctp', 'queued', $1, $2, $2, $2, $3, 0, 3)
        "#,
    )
    .bind(cctp_work_id)
    .bind(&cctp_prov)
    .bind(&cctp_payload)
    .execute(&pool)
    .await?;

    let cctp_step = worker.process_one(BridgeProtocol::CircleCctp).await?;
    let cctp_sig = match cctp_step {
        OutboxStepOutcome::ReconciliationRequired {
            solana_tx_signature: Some(sig),
            ..
        } => sig,
        other => panic!("expected ReconciliationRequired with signature for CCTP, got {other:?}"),
    };
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 1);

    // Verify replay row and outbox row are both persisted in reconciliation_required with signature
    let cctp_replay_row = sqlx::query(
        r#"
        SELECT status, solana_tx_signature
        FROM bridge_settlement_replay
        WHERE protocol = 'circle_cctp'
        "#,
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        cctp_replay_row.try_get::<String, _>("status")?,
        "reconciliation_required"
    );
    assert_eq!(
        cctp_replay_row
            .try_get::<Option<String>, _>("solana_tx_signature")?
            .as_deref(),
        Some(cctp_sig.as_str())
    );

    let cctp_outbox_row = sqlx::query(
        "SELECT status, solana_tx_signature FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-reconcile-cctp'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        cctp_outbox_row.try_get::<String, _>("status")?,
        "reconciliation_required"
    );
    assert_eq!(
        cctp_outbox_row
            .try_get::<Option<String>, _>("solana_tx_signature")?
            .as_deref(),
        Some(cctp_sig.as_str())
    );

    // Next outbox poll must NOT claim or re-dispatch the job
    assert_eq!(
        worker.process_one(BridgeProtocol::CircleCctp).await?,
        OutboxStepOutcome::Empty
    );
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 1);

    // Even if the outbox row is forcefully reset to 'queued', replay lock MUST block duplicate submit
    sqlx::query(
        "UPDATE bridge_settlement_outbox SET status = 'queued', next_attempt_at = NOW() WHERE idempotency_key = 'idem-reconcile-cctp'",
    )
    .execute(&pool)
    .await?;
    let blocked_cctp = worker.process_one(BridgeProtocol::CircleCctp).await?;
    assert!(matches!(
        blocked_cctp,
        OutboxStepOutcome::ReconciliationRequired { .. }
    ));
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        1,
        "reconciliation_required lock must block duplicate Solana sendTransaction"
    );

    // Reconciliation via getSignatureStatuses while still unconfirmed stays fail-closed
    let pending_reconcile = worker.reconcile_one(BridgeProtocol::CircleCctp).await?;
    assert!(matches!(
        pending_reconcile,
        OutboxStepOutcome::ReconciliationRequired { .. }
    ));
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 1);

    // Once the original signature confirms on-chain, reconcile_one settles WITHOUT a second submit
    rpc_state
        .confirmed_signatures
        .write()
        .await
        .insert(cctp_sig.clone());
    let settled_cctp = worker.reconcile_one(BridgeProtocol::CircleCctp).await?;
    match settled_cctp {
        OutboxStepOutcome::Settled {
            solana_tx_signature,
            ..
        } => assert_eq!(solana_tx_signature, cctp_sig),
        other => panic!("expected Settled after getSignatureStatuses confirmation, got {other:?}"),
    }
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        1,
        "reconciliation must finalize settled state with zero duplicate Solana submissions"
    );

    // 2. Wormhole NTT: same fail-closed reconciliation_required behavior after dispatch timeout
    let ntt_work_id = "arkhe:work:reconcile-ntt-001";
    let (raw_vaa, ntt_payload_obj) = build_signed_vaa(7, &guardian_keys, 3, 707, ntt_work_id);
    let ntt_payload = json!({
        "work_id": ntt_work_id,
        "amount_minor_units": ntt_payload_obj.amount_minor_units,
        "currency": "ARKHE",
        "source_chain_id": u32::from(WormholeChainId::Ethereum.id()),
        "destination_chain_id": u32::from(WormholeChainId::Solana.id()),
        "recipient": ntt_payload_obj.recipient,
        "raw_vaa_base64": BASE64_STANDARD.encode(&raw_vaa),
        "provenance_hash": ntt_payload_obj.provenance_hash,
    });
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts
        )
        VALUES ('idem-reconcile-ntt', 'wormhole_ntt', 'queued', $1, $2, $2, $2, $3, 0, 3)
        "#,
    )
    .bind(ntt_work_id)
    .bind(&ntt_payload_obj.provenance_hash)
    .bind(&ntt_payload)
    .execute(&pool)
    .await?;

    let ntt_step = worker.process_one(BridgeProtocol::WormholeNtt).await?;
    let ntt_sig = match ntt_step {
        OutboxStepOutcome::ReconciliationRequired {
            solana_tx_signature: Some(sig),
            ..
        } => sig,
        other => panic!("expected ReconciliationRequired with signature for NTT, got {other:?}"),
    };
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 2);

    // Force requeue to verify replay table blocks duplicate Wormhole NTT submit
    sqlx::query(
        "UPDATE bridge_settlement_outbox SET status = 'queued', next_attempt_at = NOW() WHERE idempotency_key = 'idem-reconcile-ntt'",
    )
    .execute(&pool)
    .await?;
    let blocked_ntt = worker.process_one(BridgeProtocol::WormholeNtt).await?;
    assert!(matches!(
        blocked_ntt,
        OutboxStepOutcome::ReconciliationRequired { .. }
    ));
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        2,
        "Wormhole NTT reconciliation_required lock must block duplicate Solana sendTransaction"
    );

    // Delayed confirmation settles via getSignatureStatuses without duplicate submit
    rpc_state
        .confirmed_signatures
        .write()
        .await
        .insert(ntt_sig.clone());
    let settled_ntt = worker.reconcile_one(BridgeProtocol::WormholeNtt).await?;
    match settled_ntt {
        OutboxStepOutcome::Settled {
            solana_tx_signature,
            ..
        } => assert_eq!(solana_tx_signature, ntt_sig),
        other => panic!("expected Settled for reconciled NTT job, got {other:?}"),
    }
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 2);

    // 3. Pre-dispatch failure (Circle Iris attestation failure) MUST still release in_flight for retry
    let pre_dispatch_service = UnifiedBridgeRelayerService::new(
        submitter,
        store,
        Arc::new(FailingAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let pre_dispatch_worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        pre_dispatch_service,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_millis(5),
            ..OutboxWorkerConfig::default()
        },
    );
    let pre_payload = json!({
        "work_id": "arkhe:work:pre-dispatch-retry",
        "amount_minor_units": 1_000_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "3".repeat(64)),
        "bridge_nonce": 405u64,
        "message_hash": format!("0x{}", "4".repeat(64)),
        "message_bytes_hex": "0x01020304",
        "provenance_hash": cctp_prov,
    });
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts
        )
        VALUES ('idem-pre-dispatch', 'circle_cctp', 'queued', 'arkhe:work:pre-dispatch-retry', $1, $1, $1, $2, 0, 3)
        "#,
    )
    .bind(&cctp_prov)
    .bind(&pre_payload)
    .execute(&pool)
    .await?;

    let pre_step = pre_dispatch_worker
        .process_one(BridgeProtocol::CircleCctp)
        .await?;
    assert!(
        matches!(pre_step, OutboxStepOutcome::Retried { .. }),
        "pre-dispatch attestation error must requeue for normal retry, got {pre_step:?}"
    );
    let stuck_count: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM bridge_settlement_replay WHERE status = 'reconciliation_required'",
    )
    .fetch_one(&pool)
    .await?
    .try_get("count")?;
    assert_eq!(stuck_count, 0);

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn isolated_workers_auto_reconcile_post_dispatch_timeout_and_skip_pending_hol(
) -> anyhow::Result<()> {
    use arkhe_bridge_relayer::{OutboxWorkerConfig, PgBridgeOutboxWorker};
    use tokio::sync::watch;

    let (pg, pool) = temporary_postgres().await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/010_bridge_settlement_outbox.sql"
    ))
    .execute(&pool)
    .await?;

    // Drop confirmation on the first 3 sends (2 CCTP + 1 Wormhole NTT) so they all enter
    // `reconciliation_required`. The 4th send (a fresh queued CCTP job) confirms immediately.
    let (rpc_url, rpc_state) = start_mock_solana_validator(3).await;

    let (guardian_keys, guardian_set) = deterministic_guardian_set(7, 0x66, 4);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let store = Arc::new(PgBridgeReplayStore::new(pool.clone()));

    let submitter = Arc::new(
        SolanaTxSubmitter::new(
            SolanaSubmitterConfig {
                rpc_url,
                commitment: "confirmed".into(),
                compute_unit_limit: 250_000,
                min_priority_fee_microlamports: 5_000,
                max_priority_fee_microlamports: 200_000,
                priority_fee_escalation_step: 20_000,
                max_submit_attempts: 1,
                confirmation_poll_interval: Duration::from_millis(15),
                confirmation_timeout_per_attempt: Duration::from_millis(50),
                request_timeout: Duration::from_secs(5),
                skip_preflight: false,
            },
            [77u8; 32],
        )
        .unwrap(),
    );

    let service = UnifiedBridgeRelayerService::new(
        submitter,
        store,
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;
    let worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        service,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_millis(20),
            reconcile_poll_interval: Duration::from_millis(20),
            reconcile_backoff: Duration::from_millis(150),
            reconcile_every_n_ticks: 4,
            ..OutboxWorkerConfig::default()
        },
    );

    let prov = "b".repeat(64);

    // Enqueue CCTP Job A (will remain pending at head of reconciliation queue),
    // CCTP Job B (will confirm behind Job A), and Wormhole NTT Job C (will confirm).
    let cctp_a_payload = json!({
        "work_id": "arkhe:work:auto-reconcile-cctp-a",
        "amount_minor_units": 1_100_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "a".repeat(64)),
        "bridge_nonce": 801u64,
        "message_hash": format!("0x{}", "1".repeat(64)),
        "message_bytes_hex": "0x01020304",
        "provenance_hash": prov,
    });
    let cctp_b_payload = json!({
        "work_id": "arkhe:work:auto-reconcile-cctp-b",
        "amount_minor_units": 1_200_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "b".repeat(64)),
        "bridge_nonce": 802u64,
        "message_hash": format!("0x{}", "2".repeat(64)),
        "message_bytes_hex": "0x05060708",
        "provenance_hash": prov,
    });
    let (raw_vaa, ntt_payload_obj) =
        build_signed_vaa(7, &guardian_keys, 3, 803, "arkhe:work:auto-reconcile-ntt-c");
    let ntt_c_payload = json!({
        "work_id": ntt_payload_obj.work_id,
        "amount_minor_units": ntt_payload_obj.amount_minor_units,
        "currency": "ARKHE",
        "source_chain_id": u32::from(WormholeChainId::Ethereum.id()),
        "destination_chain_id": u32::from(WormholeChainId::Solana.id()),
        "recipient": ntt_payload_obj.recipient,
        "raw_vaa_base64": BASE64_STANDARD.encode(&raw_vaa),
        "provenance_hash": ntt_payload_obj.provenance_hash,
    });

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, created_at
        )
        VALUES
            ('idem-auto-cctp-a', 'circle_cctp', 'queued', 'arkhe:work:auto-reconcile-cctp-a', $1, $1, $1, $2, 0, 3, NOW() - INTERVAL '2 seconds'),
            ('idem-auto-cctp-b', 'circle_cctp', 'queued', 'arkhe:work:auto-reconcile-cctp-b', $1, $1, $1, $3, 0, 3, NOW() - INTERVAL '1 second'),
            ('idem-auto-ntt-c', 'wormhole_ntt', 'queued', 'arkhe:work:auto-reconcile-ntt-c', $4, $4, $4, $5, 0, 3, NOW())
        "#,
    )
    .bind(&prov)
    .bind(&cctp_a_payload)
    .bind(&cctp_b_payload)
    .bind(&ntt_payload_obj.provenance_hash)
    .bind(&ntt_c_payload)
    .execute(&pool)
    .await?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let workers_handle = tokio::spawn({
        let worker = worker.clone();
        async move {
            worker.run_isolated_workers(shutdown_rx).await;
        }
    });

    // Phase 1: Wait until all 3 initial jobs hit post-dispatch timeout and enter reconciliation_required.
    let deadline = Instant::now() + Duration::from_secs(5);
    let (sig_a, sig_b, sig_c) = loop {
        let rows = sqlx::query(
            r#"
            SELECT idempotency_key, status, solana_tx_signature
            FROM bridge_settlement_outbox
            WHERE idempotency_key IN ('idem-auto-cctp-a', 'idem-auto-cctp-b', 'idem-auto-ntt-c')
            "#,
        )
        .fetch_all(&pool)
        .await?;

        let mut by_key: HashMap<String, (String, Option<String>)> = HashMap::new();
        for row in rows {
            by_key.insert(
                row.try_get("idempotency_key")?,
                (row.try_get("status")?, row.try_get("solana_tx_signature")?),
            );
        }

        let ready = ["idem-auto-cctp-a", "idem-auto-cctp-b", "idem-auto-ntt-c"]
            .iter()
            .all(|k| {
                matches!(
                    by_key.get(*k),
                    Some((status, Some(sig))) if status == "reconciliation_required" && !sig.is_empty()
                )
            });
        if ready {
            break (
                by_key["idem-auto-cctp-a"].1.clone().unwrap(),
                by_key["idem-auto-cctp-b"].1.clone().unwrap(),
                by_key["idem-auto-ntt-c"].1.clone().unwrap(),
            );
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for initial jobs to enter reconciliation_required: {by_key:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(rpc_state.send_calls.load(Ordering::SeqCst), 3);

    // Phase 2: Confirm Job B (behind pending HoL Job A) and Job C (NTT), while leaving Job A pending.
    // Also enqueue a fresh queued CCTP Job D to verify queued dispatch is never blocked.
    {
        let mut confirmed = rpc_state.confirmed_signatures.write().await;
        confirmed.insert(sig_b.clone());
        confirmed.insert(sig_c.clone());
    }

    let cctp_d_payload = json!({
        "work_id": "arkhe:work:auto-reconcile-cctp-d",
        "amount_minor_units": 1_300_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "d".repeat(64)),
        "bridge_nonce": 804u64,
        "message_hash": format!("0x{}", "4".repeat(64)),
        "message_bytes_hex": "0x090a0b0c",
        "provenance_hash": prov,
    });
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts
        )
        VALUES ('idem-auto-cctp-d', 'circle_cctp', 'queued', 'arkhe:work:auto-reconcile-cctp-d', $1, $1, $1, $2, 0, 3)
        "#,
    )
    .bind(&prov)
    .bind(&cctp_d_payload)
    .execute(&pool)
    .await?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let rows = sqlx::query(
            r#"
            SELECT idempotency_key, status, solana_tx_signature
            FROM bridge_settlement_outbox
            WHERE idempotency_key IN (
                'idem-auto-cctp-a', 'idem-auto-cctp-b', 'idem-auto-ntt-c', 'idem-auto-cctp-d'
            )
            "#,
        )
        .fetch_all(&pool)
        .await?;

        let mut by_key: HashMap<String, (String, Option<String>)> = HashMap::new();
        for row in rows {
            by_key.insert(
                row.try_get("idempotency_key")?,
                (row.try_get("status")?, row.try_get("solana_tx_signature")?),
            );
        }

        let b_settled = by_key.get("idem-auto-cctp-b").map(|(s, _)| s.as_str()) == Some("settled");
        let c_settled = by_key.get("idem-auto-ntt-c").map(|(s, _)| s.as_str()) == Some("settled");
        let d_settled = by_key.get("idem-auto-cctp-d").map(|(s, _)| s.as_str()) == Some("settled");
        if b_settled && c_settled && d_settled {
            assert_eq!(
                by_key["idem-auto-cctp-a"].0, "reconciliation_required",
                "unconfirmed HoL job A must remain in reconciliation_required"
            );
            assert_eq!(
                by_key["idem-auto-cctp-b"].1.as_deref(),
                Some(sig_b.as_str()),
                "job B must settle with its original signature without re-dispatch"
            );
            assert_eq!(
                by_key["idem-auto-ntt-c"].1.as_deref(),
                Some(sig_c.as_str()),
                "job C must settle with its original signature without re-dispatch"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for auto-reconciliation (B, C) and fresh queued dispatch (D): {by_key:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        4,
        "exactly 4 sendTransaction calls (1 per job) with zero duplicate submissions"
    );

    // Phase 3: Confirm HoL Job A and verify it also drains automatically without duplicate submit.
    rpc_state
        .confirmed_signatures
        .write()
        .await
        .insert(sig_a.clone());

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let row = sqlx::query(
            "SELECT status, solana_tx_signature FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-auto-cctp-a'",
        )
        .fetch_one(&pool)
        .await?;
        let status: String = row.try_get("status")?;
        if status == "settled" {
            assert_eq!(
                row.try_get::<Option<String>, _>("solana_tx_signature")?
                    .as_deref(),
                Some(sig_a.as_str())
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for HoL job A to auto-reconcile after confirmation"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        4,
        "auto-reconciliation of HoL job A must not duplicate sendTransaction"
    );

    let settled_receipts: i64 =
        sqlx::query("SELECT COUNT(*) AS count FROM cross_chain_receipts WHERE status = 'settled'")
            .fetch_one(&pool)
            .await?
            .try_get("count")?;
    assert_eq!(settled_receipts, 4);

    let _ = shutdown_tx.send(true);
    tokio::time::timeout(Duration::from_secs(2), workers_handle)
        .await
        .expect("run_isolated_workers must stop cleanly on shutdown")?;

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn isolated_workers_auto_reconcile_preexisting_rows_skip_pending_hol_and_reschedule_backoff(
) -> anyhow::Result<()> {
    use arkhe_bridge_relayer::{OutboxWorkerConfig, PgBridgeOutboxWorker};
    use circle_gateway::deterministic_settlement_nonce;
    use tokio::sync::watch;

    let (pg, pool) = temporary_postgres().await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/010_bridge_settlement_outbox.sql"
    ))
    .execute(&pool)
    .await?;

    let (rpc_url, rpc_state) = start_mock_solana_validator(0).await;
    let (_guardian_keys, guardian_set) = deterministic_guardian_set(7, 0x66, 4);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let store = Arc::new(PgBridgeReplayStore::new(pool.clone()));

    let service = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url, 101),
        store,
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;

    let worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        service,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_millis(20),
            reconcile_poll_interval: Duration::from_millis(20),
            reconcile_backoff: Duration::from_millis(350),
            reconcile_every_n_ticks: 2,
            ..OutboxWorkerConfig::default()
        },
    );

    let prov_hash = "c".repeat(64);
    let sig_pending =
        "5PendingHolSig1111111111111111111111111111111111111111111111111111111111111111";
    let sig_confirmed =
        "5ConfirmedHolSig22222222222222222222222222222222222222222222222222222222222222";

    // Mark only the second job's signature as confirmed on-chain initially.
    rpc_state
        .confirmed_signatures
        .write()
        .await
        .insert(sig_confirmed.to_owned());

    // Job 1 (head of queue): returns PendingOrUnknown initially.
    let work_1 = "arkhe:work:hol-pending-001";
    let msg_hash_1 = format!("0x{}", "a1".repeat(32));
    let nonce_1 = deterministic_settlement_nonce(
        CctpDomain::Ethereum.id(),
        CctpDomain::Solana.id(),
        &format!("0x{:064x}", 801u64),
        &msg_hash_1,
    );
    let payload_1 = json!({
        "work_id": work_1,
        "amount_minor_units": 1_100_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "1".repeat(64)),
        "bridge_nonce": 801u64,
        "message_hash": msg_hash_1,
        "message_bytes_hex": "0x010203",
        "provenance_hash": prov_hash,
    });

    // Job 2 (behind Job 1): already confirmed on-chain and must NOT be HoL-blocked.
    let work_2 = "arkhe:work:hol-confirmed-002";
    let msg_hash_2 = format!("0x{}", "b2".repeat(32));
    let nonce_2 = deterministic_settlement_nonce(
        CctpDomain::Ethereum.id(),
        CctpDomain::Solana.id(),
        &format!("0x{:064x}", 802u64),
        &msg_hash_2,
    );
    let payload_2 = json!({
        "work_id": work_2,
        "amount_minor_units": 2_200_000u64,
        "currency": "USDC",
        "source_chain_id": CctpDomain::Ethereum.id(),
        "destination_chain_id": CctpDomain::Solana.id(),
        "recipient": SolanaPubkey([9u8; 32]).to_base58(),
        "source_tx_hash": format!("0x{}", "2".repeat(64)),
        "bridge_nonce": 802u64,
        "message_hash": msg_hash_2,
        "message_bytes_hex": "0x040506",
        "provenance_hash": prov_hash,
    });

    for (nonce, sig, work_id) in [
        (&nonce_1, sig_pending, work_1),
        (&nonce_2, sig_confirmed, work_2),
    ] {
        sqlx::query(
            r#"
            INSERT INTO bridge_settlement_replay (
                protocol, deterministic_nonce, status, work_id, provenance_hash,
                solana_tx_signature, attempt_count, last_error
            )
            VALUES (
                'circle_cctp', $1, 'reconciliation_required', $2, $3,
                $4, 1, 'simulated post-dispatch confirmation timeout'
            )
            "#,
        )
        .bind(nonce)
        .bind(work_id)
        .bind(&prov_hash)
        .bind(sig)
        .execute(&pool)
        .await?;
    }

    // Insert Job 1 with an older next_attempt_at/updated_at so it is strictly selected first.
    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, solana_tx_signature,
            receipt_id, last_error, next_attempt_at, updated_at
        )
        VALUES (
            'idem-hol-pending', 'circle_cctp', 'reconciliation_required', $1, $2, $2,
            $2, $3, 1, 3, $4, $5, 'simulated post-dispatch confirmation timeout',
            NOW() - INTERVAL '20 seconds', NOW() - INTERVAL '20 seconds'
        )
        "#,
    )
    .bind(work_1)
    .bind(&prov_hash)
    .bind(&payload_1)
    .bind(sig_pending)
    .bind(&nonce_1)
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, solana_tx_signature,
            receipt_id, last_error, next_attempt_at, updated_at
        )
        VALUES (
            'idem-hol-confirmed', 'circle_cctp', 'reconciliation_required', $1, $2, $2,
            $2, $3, 1, 3, $4, $5, 'simulated post-dispatch confirmation timeout',
            NOW() - INTERVAL '5 seconds', NOW() - INTERVAL '5 seconds'
        )
        "#,
    )
    .bind(work_2)
    .bind(&prov_hash)
    .bind(&payload_2)
    .bind(sig_confirmed)
    .bind(&nonce_2)
    .execute(&pool)
    .await?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let worker_handle = tokio::spawn({
        let worker = worker.clone();
        async move {
            worker.run_isolated_workers(shutdown_rx).await;
        }
    });

    // 1. Job 2 must auto-reconcile to `settled` without being HoL-blocked by pending Job 1.
    let deadline_2 = Instant::now() + Duration::from_secs(5);
    loop {
        let status: String = sqlx::query(
            "SELECT status FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-hol-confirmed'",
        )
        .fetch_one(&pool)
        .await?
        .try_get("status")?;
        if status == "settled" {
            break;
        }
        assert!(
            Instant::now() < deadline_2,
            "confirmed Job 2 was not auto-reconciled (status={status}); likely HoL-blocked or reconcile loop disconnected"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let job1_state = sqlx::query(
        r#"
        SELECT status, (next_attempt_at > NOW() - INTERVAL '1 second') AS rescheduled
        FROM bridge_settlement_outbox
        WHERE idempotency_key = 'idem-hol-pending'
        "#,
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        job1_state.try_get::<String, _>("status")?,
        "reconciliation_required"
    );
    assert!(
        job1_state.try_get::<bool, _>("rescheduled")?,
        "pending Job 1 must have next_attempt_at rescheduled with backoff"
    );

    let receipt_2_count: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM cross_chain_receipts WHERE work_id = $1 AND status = 'settled'",
    )
    .bind(work_2)
    .fetch_one(&pool)
    .await?
    .try_get("count")?;
    assert_eq!(receipt_2_count, 1);
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        0,
        "auto-reconciliation must never dispatch duplicate sendTransaction calls"
    );

    // 2. Once Job 1's signature confirms on-chain, it also auto-reconciles after backoff expires.
    rpc_state
        .confirmed_signatures
        .write()
        .await
        .insert(sig_pending.to_owned());

    let deadline_1 = Instant::now() + Duration::from_secs(5);
    loop {
        let status: String = sqlx::query(
            "SELECT status FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-hol-pending'",
        )
        .fetch_one(&pool)
        .await?
        .try_get("status")?;
        if status == "settled" {
            break;
        }
        assert!(
            Instant::now() < deadline_1,
            "Job 1 did not auto-reconcile after signature confirmation (status={status})"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let receipt_1_count: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM cross_chain_receipts WHERE work_id = $1 AND status = 'settled'",
    )
    .bind(work_1)
    .fetch_one(&pool)
    .await?
    .try_get("count")?;
    assert_eq!(receipt_1_count, 1);
    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        0,
        "auto-reconciliation of Job 1 must finalize without incrementing sendTransaction"
    );

    let _ = shutdown_tx.send(true);
    tokio::time::timeout(Duration::from_secs(3), worker_handle)
        .await
        .expect("isolated workers must shut down cleanly")?;

    pool.close().await;
    pg.stop().await?;
    Ok(())
}

#[tokio::test]
async fn stale_in_flight_outbox_row_is_recovered_fail_closed_across_settled_reconcile_and_pre_dispatch_states(
) -> anyhow::Result<()> {
    use arkhe_bridge_relayer::{OutboxStepOutcome, OutboxWorkerConfig, PgBridgeOutboxWorker};
    use circle_gateway::deterministic_settlement_nonce;
    use tokio::sync::watch;

    let (pg, pool) = temporary_postgres().await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/005_durable_bridge_settlement.sql"
    ))
    .execute(&pool)
    .await?;
    sqlx::raw_sql(include_str!(
        "../../../database/migrations/010_bridge_settlement_outbox.sql"
    ))
    .execute(&pool)
    .await?;

    let (rpc_url, rpc_state) = start_mock_solana_validator(0).await;
    let (_guardian_keys, guardian_set) = deterministic_guardian_set(7, 0x77, 4);
    let guardians = Arc::new(StaticGuardianSetProvider::new([guardian_set]));
    let lease_ttl = Duration::from_secs(60);
    let store =
        Arc::new(PgBridgeReplayStore::new(pool.clone()).with_in_flight_lease_ttl(lease_ttl));

    let service = UnifiedBridgeRelayerService::new(
        fast_submitter(rpc_url, 102),
        store,
        Arc::new(ReadyAttestations),
        cctp_config(),
        guardians,
        ntt_config(),
        trusted_emitters(),
        3,
    )?;

    let worker = PgBridgeOutboxWorker::new(
        pool.clone(),
        service,
        OutboxWorkerConfig {
            poll_interval: Duration::from_millis(20),
            retry_backoff: Duration::from_secs(15),
            reconcile_poll_interval: Duration::from_millis(20),
            reconcile_backoff: Duration::from_millis(50),
            reconcile_every_n_ticks: 2,
            in_flight_lease_ttl: lease_ttl,
        },
    );

    let prov_hash = "d".repeat(64);
    let make_payload = |work_id: &str, bridge_nonce: u64, msg_byte: u8| -> (String, Value) {
        let msg_hash = format!("0x{}", hex::encode([msg_byte; 32]));
        let nonce = deterministic_settlement_nonce(
            CctpDomain::Ethereum.id(),
            CctpDomain::Solana.id(),
            &format!("0x{:064x}", bridge_nonce),
            &msg_hash,
        );
        let payload = json!({
            "work_id": work_id,
            "amount_minor_units": 1_500_000u64,
            "currency": "USDC",
            "source_chain_id": CctpDomain::Ethereum.id(),
            "destination_chain_id": CctpDomain::Solana.id(),
            "recipient": SolanaPubkey([9u8; 32]).to_base58(),
            "source_tx_hash": format!("0x{}", hex::encode([msg_byte.wrapping_add(1); 32])),
            "bridge_nonce": bridge_nonce,
            "message_hash": msg_hash,
            "message_bytes_hex": "0x010203",
            "provenance_hash": prov_hash,
        });
        (nonce, payload)
    };

    // (a) Stale in_flight + replay status = 'settled'
    let work_a = "arkhe:work:stale-settled-a";
    let (nonce_a, payload_a) = make_payload(work_a, 901, 0x11);
    let sig_a = "5StaleSettledSig111111111111111111111111111111111111111111111111111111111111111";

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, work_id, provenance_hash,
            amount_minor_units, currency, solana_tx_signature, settled_at, updated_at
        )
        VALUES (
            'circle_cctp', $1, 'settled', $2, $3,
            1500000, 'USDC', $4, NOW() - INTERVAL '5 minutes', NOW() - INTERVAL '5 minutes'
        )
        "#,
    )
    .bind(&nonce_a)
    .bind(work_a)
    .bind(&prov_hash)
    .bind(sig_a)
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-stale-a-settled', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 1, 3, NOW() - INTERVAL '10 minutes', NOW() - INTERVAL '10 minutes'
        )
        "#,
    )
    .bind(work_a)
    .bind(&prov_hash)
    .bind(&payload_a)
    .execute(&pool)
    .await?;

    // (b1) Stale in_flight + replay status = 'reconciliation_required'
    let work_b1 = "arkhe:work:stale-reconcile-b1";
    let (nonce_b1, payload_b1) = make_payload(work_b1, 902, 0x22);
    let sig_b1 = "5StaleReconcileSig2222222222222222222222222222222222222222222222222222222222222";

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, work_id, provenance_hash,
            solana_tx_signature, attempt_count, last_error, updated_at
        )
        VALUES (
            'circle_cctp', $1, 'reconciliation_required', $2, $3,
            $4, 1, 'post-dispatch confirmation timeout', NOW() - INTERVAL '4 minutes'
        )
        "#,
    )
    .bind(&nonce_b1)
    .bind(work_b1)
    .bind(&prov_hash)
    .bind(sig_b1)
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-stale-b1-reconcile', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 1, 3, NOW() - INTERVAL '9 minutes', NOW() - INTERVAL '9 minutes'
        )
        "#,
    )
    .bind(work_b1)
    .bind(&prov_hash)
    .bind(&payload_b1)
    .execute(&pool)
    .await?;

    // (b2) Stale in_flight + replay status = 'in_flight' with solana_tx_signature IS NOT NULL
    let work_b2 = "arkhe:work:stale-inflight-sig-b2";
    let (nonce_b2, payload_b2) = make_payload(work_b2, 903, 0x33);
    let sig_b2 = "5StaleInFlightSig33333333333333333333333333333333333333333333333333333333333333";

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, work_id, provenance_hash,
            solana_tx_signature, attempt_count, updated_at
        )
        VALUES (
            'circle_cctp', $1, 'in_flight', $2, $3,
            $4, 1, NOW() - INTERVAL '4 minutes'
        )
        "#,
    )
    .bind(&nonce_b2)
    .bind(work_b2)
    .bind(&prov_hash)
    .bind(sig_b2)
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-stale-b2-inflight-sig', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 1, 3, NOW() - INTERVAL '8 minutes', NOW() - INTERVAL '8 minutes'
        )
        "#,
    )
    .bind(work_b2)
    .bind(&prov_hash)
    .bind(&payload_b2)
    .execute(&pool)
    .await?;

    // (c1) Stale in_flight + no replay row (pre-dispatch crash, retryable)
    let work_c1 = "arkhe:work:stale-missing-c1";
    let (_nonce_c1, payload_c1) = make_payload(work_c1, 904, 0x44);

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-stale-c1-missing', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 1, 3, NOW() - INTERVAL '7 minutes', NOW() - INTERVAL '7 minutes'
        )
        "#,
    )
    .bind(work_c1)
    .bind(&prov_hash)
    .bind(&payload_c1)
    .execute(&pool)
    .await?;

    // (c2) Stale in_flight + replay status = 'in_flight' without signature and expired lease
    let work_c2 = "arkhe:work:stale-unsigned-replay-c2";
    let (nonce_c2, payload_c2) = make_payload(work_c2, 905, 0x55);

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_replay (
            protocol, deterministic_nonce, status, work_id, provenance_hash,
            solana_tx_signature, attempt_count, updated_at
        )
        VALUES (
            'circle_cctp', $1, 'in_flight', $2, $3,
            NULL, 1, NOW() - INTERVAL '5 minutes'
        )
        "#,
    )
    .bind(&nonce_c2)
    .bind(work_c2)
    .bind(&prov_hash)
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-stale-c2-unsigned-expired', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 1, 3, NOW() - INTERVAL '6 minutes', NOW() - INTERVAL '6 minutes'
        )
        "#,
    )
    .bind(work_c2)
    .bind(&prov_hash)
    .bind(&payload_c2)
    .execute(&pool)
    .await?;

    // (c3) Stale in_flight + no replay row with attempt_count >= max_attempts -> dead_letter
    let work_c3 = "arkhe:work:stale-exhausted-c3";
    let (_nonce_c3, payload_c3) = make_payload(work_c3, 906, 0x66);

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-stale-c3-exhausted', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 3, 3, NOW() - INTERVAL '5 minutes', NOW() - INTERVAL '5 minutes'
        )
        "#,
    )
    .bind(work_c3)
    .bind(&prov_hash)
    .bind(&payload_c3)
    .execute(&pool)
    .await?;

    // (d) Recent in_flight within in_flight_lease_ttl -> must remain untouched
    let work_d = "arkhe:work:fresh-inflight-d";
    let (_nonce_d, payload_d) = make_payload(work_d, 907, 0x77);

    sqlx::query(
        r#"
        INSERT INTO bridge_settlement_outbox (
            idempotency_key, protocol, status, work_id, content_hash, evidence_hash,
            provenance_hash, payload, attempt_count, max_attempts, claimed_at, updated_at
        )
        VALUES (
            'idem-fresh-d-inflight', 'circle_cctp', 'in_flight', $1, $2, $2,
            $2, $3, 1, 3, NOW(), NOW()
        )
        "#,
    )
    .bind(work_d)
    .bind(&prov_hash)
    .bind(&payload_d)
    .execute(&pool)
    .await?;

    // Recover in oldest-first order: (a), (b1), (b2), (c1), (c2), (c3), then Empty for (d).
    let out_a = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    assert_eq!(
        out_a,
        OutboxStepOutcome::Settled {
            idempotency_key: "idem-stale-a-settled".into(),
            protocol: BridgeProtocol::CircleCctp,
            receipt_id: nonce_a.clone(),
            solana_tx_signature: sig_a.into(),
        }
    );
    let receipt_a_count: i64 = sqlx::query(
        "SELECT COUNT(*) AS count FROM cross_chain_receipts WHERE receipt_id = $1 AND status = 'settled'",
    )
    .bind(&nonce_a)
    .fetch_one(&pool)
    .await?
    .try_get("count")?;
    assert_eq!(
        receipt_a_count, 1,
        "scenario (a) must backfill cross_chain_receipts when replay is already settled"
    );

    let out_b1 = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    match out_b1 {
        OutboxStepOutcome::ReconciliationRequired {
            idempotency_key,
            solana_tx_signature,
            ..
        } => {
            assert_eq!(idempotency_key, "idem-stale-b1-reconcile");
            assert_eq!(solana_tx_signature.as_deref(), Some(sig_b1));
        }
        other => panic!("expected ReconciliationRequired for (b1), got {other:?}"),
    }

    let out_b2 = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    match out_b2 {
        OutboxStepOutcome::ReconciliationRequired {
            idempotency_key,
            solana_tx_signature,
            ..
        } => {
            assert_eq!(idempotency_key, "idem-stale-b2-inflight-sig");
            assert_eq!(solana_tx_signature.as_deref(), Some(sig_b2));
        }
        other => panic!("expected ReconciliationRequired for (b2), got {other:?}"),
    }
    let replay_b2_status: String = sqlx::query(
        "SELECT status FROM bridge_settlement_replay WHERE protocol = 'circle_cctp' AND deterministic_nonce = $1",
    )
    .bind(&nonce_b2)
    .fetch_one(&pool)
    .await?
    .try_get("status")?;
    assert_eq!(
        replay_b2_status, "reconciliation_required",
        "scenario (b2) must lock replay ledger fail-closed in reconciliation_required"
    );

    let out_c1 = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    match out_c1 {
        OutboxStepOutcome::Retried {
            idempotency_key,
            attempt_count,
            ..
        } => {
            assert_eq!(idempotency_key, "idem-stale-c1-missing");
            assert_eq!(attempt_count, 1);
        }
        other => panic!("expected Retried for (c1), got {other:?}"),
    }
    let c1_row = sqlx::query(
        "SELECT status, (next_attempt_at > NOW() + INTERVAL '1 second') AS has_backoff FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-stale-c1-missing'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(c1_row.try_get::<String, _>("status")?, "queued");
    assert!(
        c1_row.try_get::<bool, _>("has_backoff")?,
        "scenario (c1) must requeue with retry_backoff"
    );

    let out_c2 = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    match out_c2 {
        OutboxStepOutcome::Retried {
            idempotency_key, ..
        } => assert_eq!(idempotency_key, "idem-stale-c2-unsigned-expired"),
        other => panic!("expected Retried for (c2), got {other:?}"),
    }

    let out_c3 = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    match out_c3 {
        OutboxStepOutcome::DeadLettered {
            idempotency_key,
            attempt_count,
            ..
        } => {
            assert_eq!(idempotency_key, "idem-stale-c3-exhausted");
            assert_eq!(attempt_count, 3);
        }
        other => panic!("expected DeadLettered for (c3), got {other:?}"),
    }

    // (d) Fresh in_flight row must not be touched.
    let out_d = worker
        .recover_stale_in_flight_one(BridgeProtocol::CircleCctp)
        .await?;
    assert_eq!(
        out_d,
        OutboxStepOutcome::Empty,
        "scenario (d) recent in_flight row within lease TTL must remain untouched"
    );
    let fresh_status: String = sqlx::query(
        "SELECT status FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-fresh-d-inflight'",
    )
    .fetch_one(&pool)
    .await?
    .try_get("status")?;
    assert_eq!(fresh_status, "in_flight");

    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        0,
        "stale in_flight recovery must never dispatch sendTransaction"
    );

    // Verify (b1) and (b2) can now be finalized end-to-end by run_isolated_workers without re-dispatch.
    {
        let mut confirmed = rpc_state.confirmed_signatures.write().await;
        confirmed.insert(sig_b1.to_owned());
        confirmed.insert(sig_b2.to_owned());
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let workers_handle = tokio::spawn({
        let worker = worker.clone();
        async move {
            worker.run_isolated_workers(shutdown_rx).await;
        }
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let settled_b: i64 = sqlx::query(
            r#"
            SELECT COUNT(*) AS count
            FROM bridge_settlement_outbox
            WHERE idempotency_key IN ('idem-stale-b1-reconcile', 'idem-stale-b2-inflight-sig')
              AND status = 'settled'
            "#,
        )
        .fetch_one(&pool)
        .await?
        .try_get("count")?;
        if settled_b == 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for recovered reconciliation_required rows (b1, b2) to settle"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert_eq!(
        rpc_state.send_calls.load(Ordering::SeqCst),
        0,
        "reconciling recovered (b1, b2) must finalize without sendTransaction"
    );

    let fresh_status_after: String = sqlx::query(
        "SELECT status FROM bridge_settlement_outbox WHERE idempotency_key = 'idem-fresh-d-inflight'",
    )
    .fetch_one(&pool)
    .await?
    .try_get("status")?;
    assert_eq!(
        fresh_status_after, "in_flight",
        "scenario (d) must still be untouched while workers run within lease TTL"
    );

    let _ = shutdown_tx.send(true);
    tokio::time::timeout(Duration::from_secs(3), workers_handle)
        .await
        .expect("isolated workers must shut down cleanly")?;

    pool.close().await;
    pg.stop().await?;
    Ok(())
}
