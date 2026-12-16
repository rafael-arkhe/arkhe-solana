use arkhe_bridge_relayer::{
    BridgeProtocol, BridgeRelayerError, CctpSolanaConfig, NttSolanaConfig, PgBridgeReplayStore,
    SolanaPubkey, SolanaSubmitterConfig, SolanaTxSubmitter, UnifiedBridgeRelayerService,
    WormholeGuardianSyncProvider,
};
use async_trait::async_trait;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use circle_gateway::{
    AttestationProvider, CctpBurnEvent, CctpDomain, CctpError, CircleAttestation,
};
use k256::ecdsa::SigningKey;
use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Barrier, RwLock};
use wormhole_ntt::{
    guardian_address_from_signing_key, sign_vaa, GuardianSet, NttMode, NttRoyaltyPayload,
    StaticGuardianSetProvider, VaaEnvelopeParams, WormholeChainId, WormholeNttError,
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
    async fn fetch_attestation(&self, _message_hash: &str) -> Result<CircleAttestation, CctpError> {
        Ok(CircleAttestation {
            status: "complete".into(),
            attestation: Some(format!("0x{}", "ab".repeat(65))),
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
        token_messenger_minter_program_id: SolanaPubkey([2u8; 32]),
        settlement_vault_pubkey: SolanaPubkey([3u8; 32]),
    }
}

fn ntt_config() -> NttSolanaConfig {
    NttSolanaConfig {
        ntt_manager_program_id: SolanaPubkey([4u8; 32]),
        wormhole_core_program_id: SolanaPubkey([5u8; 32]),
        custody_vault_pubkey: SolanaPubkey([6u8; 32]),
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
        cctp_nonce: nonce,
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
    async fn fetch_attestation(&self, _message_hash: &str) -> Result<CircleAttestation, CctpError> {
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
        "../../../database/migrations/009_bridge_settlement_outbox.sql"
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
