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

#[tokio::test]
async fn solana_rpc_settlement_port_submits_signed_receive_message_tx() {
    use axum::{extract::State, routing::post, Json, Router};
    use base64::Engine as _;
    use circle_gateway::{
        decode_pubkey_32, encode_receive_message_instruction, SolanaAccountMeta,
        SolanaRpcSettlementConfig, SolanaRpcSettlementPort,
        DEFAULT_SOLANA_CCTP_MESSAGE_TRANSMITTER_PROGRAM,
    };
    use ed25519_dalek::{Signature, SigningKey, Verifier};
    use serde_json::{json, Value};
    use std::time::Duration;
    use tokio::sync::Mutex;

    #[derive(Default)]
    struct MockValidatorState {
        submitted_txs: Mutex<Vec<Vec<u8>>>,
    }

    let state = Arc::new(MockValidatorState::default());
    let blockhash = bs58::encode([0x55u8; 32]).into_string();
    let expected_sig = bs58::encode([0x77u8; 64]).into_string();

    let blockhash_clone = blockhash.clone();
    let expected_sig_clone = expected_sig.clone();
    let app = Router::new()
        .route(
            "/",
            post(
                move |State(st): State<Arc<MockValidatorState>>, Json(req): Json<Value>| {
                    let bh = blockhash_clone.clone();
                    let sig = expected_sig_clone.clone();
                    async move {
                        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                        match method {
                            "getLatestBlockhash" => Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "context": { "slot": 123 },
                                    "value": { "blockhash": bh, "lastValidBlockHeight": 999 }
                                }
                            })),
                            "sendTransaction" => {
                                let tx_b64 = req
                                    .pointer("/params/0")
                                    .and_then(Value::as_str)
                                    .expect("base64 tx");
                                let tx_bytes = base64::engine::general_purpose::STANDARD
                                    .decode(tx_b64)
                                    .expect("valid base64");
                                st.submitted_txs.lock().await.push(tx_bytes);
                                Json(json!({
                                    "jsonrpc": "2.0",
                                    "id": 1,
                                    "result": sig
                                }))
                            }
                            "getSignatureStatuses" => Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "context": { "slot": 124 },
                                    "value": [{
                                        "slot": 124,
                                        "confirmations": 1,
                                        "err": null,
                                        "confirmationStatus": "confirmed"
                                    }]
                                }
                            })),
                            other => Json(json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "error": { "code": -32601, "message": format!("unexpected method {other}") }
                            })),
                        }
                    }
                },
            ),
        )
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock Solana RPC");
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let payer_secret = [0x33u8; 32];
    let payer_pubkey = SigningKey::from_bytes(&payer_secret)
        .verifying_key()
        .to_bytes();
    let program_id = decode_pubkey_32(DEFAULT_SOLANA_CCTP_MESSAGE_TRANSMITTER_PROGRAM).unwrap();
    let message_transmitter_pda = [0x11u8; 32];
    let used_nonces_pda = [0x22u8; 32];

    let port = Arc::new(
        SolanaRpcSettlementPort::new(SolanaRpcSettlementConfig {
            rpc_url: format!("http://{addr}"),
            message_transmitter_program_id: program_id,
            payer_secret_key: payer_secret,
            receive_message_accounts: vec![
                SolanaAccountMeta {
                    pubkey: payer_pubkey,
                    is_signer: true,
                    is_writable: true,
                },
                SolanaAccountMeta {
                    pubkey: message_transmitter_pda,
                    is_signer: false,
                    is_writable: false,
                },
                SolanaAccountMeta {
                    pubkey: used_nonces_pda,
                    is_signer: false,
                    is_writable: true,
                },
            ],
            commitment: "confirmed".into(),
            request_timeout: Duration::from_secs(5),
            confirm_timeout: Duration::from_secs(5),
            poll_interval: Duration::from_millis(10),
        })
        .expect("valid SolanaRpcSettlementPort config"),
    );

    let attestation_hex = format!("0x{}", "ab".repeat(65));
    let attestations = Arc::new(MockAttestations {
        status: "complete".into(),
        attestation: Some(attestation_hex.clone()),
    });
    let store = Arc::new(InMemoryNonceStore::default());
    let relayer = CctpRelayer::new(attestations, port.clone(), store);

    let event = sample_event();
    let receipt = relayer
        .relay_burn_event(&event)
        .await
        .expect("SolanaRpcSettlementPort relay must succeed");
    assert_eq!(receipt.solana_tx_signature, expected_sig);

    // Inspect the raw Solana transaction submitted to the validator
    let submitted = state.submitted_txs.lock().await;
    assert_eq!(submitted.len(), 1);
    let tx = &submitted[0];
    assert_eq!(tx[0], 1, "expected 1 signature");
    let sig_bytes: [u8; 64] = tx[1..65].try_into().unwrap();
    let message_bytes = &tx[65..];

    let verifying_key = SigningKey::from_bytes(&payer_secret).verifying_key();
    verifying_key
        .verify(message_bytes, &Signature::from_bytes(&sig_bytes))
        .expect("Ed25519 signature over Solana message must verify");

    let expected_ix_data = encode_receive_message_instruction(
        &event.message_bytes,
        &hex::decode("ab".repeat(65)).unwrap(),
    )
    .unwrap();
    assert!(
        message_bytes
            .windows(expected_ix_data.len())
            .any(|w| w == expected_ix_data.as_slice()),
        "Solana transaction must contain Anchor receive_message instruction payload"
    );

    server.abort();
}

#[tokio::test]
async fn postgres_nonce_store_blocks_duplicate_nonces_across_restarts() {
    use circle_gateway::PostgresNonceStore;
    use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};
    use sqlx::postgres::PgPoolOptions;
    use std::time::Duration;

    let settings = SettingsBuilder::new()
        .version(VersionReq::parse("=16.4.0").expect("valid pg version"))
        .host("127.0.0.1")
        .port(0)
        .username("postgres")
        .password("arkhe-test")
        .timeout(Some(Duration::from_secs(60)))
        .temporary(true)
        .build();
    let mut pg = PostgreSQL::new(settings);
    pg.setup().await.expect("setup embedded postgres");
    pg.start().await.expect("start embedded postgres");

    let db_name = "cctp_nonce_restart_test";
    pg.create_database(db_name)
        .await
        .expect("create test database");
    let db_url = pg.settings().url(db_name);

    let event = sample_event();
    let attestation_hex = format!("0x{}", "cd".repeat(65));

    // Process 1: apply migration, settle event, and persist receipt to PostgreSQL
    let settled_receipt = {
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&db_url)
            .await
            .expect("connect pool 1");
        sqlx::raw_sql(include_str!(
            "../../../database/migrations/004_cctp_settlement_nonces.sql"
        ))
        .execute(&pool)
        .await
        .expect("apply 004_cctp_settlement_nonces.sql migration");

        let store = Arc::new(PostgresNonceStore::new(pool.clone()));
        store.ensure_schema().await.expect("ensure schema");

        // Verify pending attestation releases reservation so retry can succeed
        let pending_relayer = CctpRelayer::new(
            Arc::new(MockAttestations {
                status: "pending_confirmations".into(),
                attestation: None,
            }),
            Arc::new(MockSolanaPort::default()),
            store.clone(),
        );
        let pending_err = pending_relayer.relay_burn_event(&event).await.unwrap_err();
        assert!(matches!(pending_err, CctpError::AttestationPending { .. }));

        let solana = Arc::new(MockSolanaPort::default());
        let relayer = CctpRelayer::new(
            Arc::new(MockAttestations {
                status: "complete".into(),
                attestation: Some(attestation_hex.clone()),
            }),
            solana.clone(),
            store,
        );
        let receipt = relayer
            .relay_burn_event(&event)
            .await
            .expect("first relay must settle and persist");
        assert_eq!(solana.calls.load(Ordering::SeqCst), 1);

        pool.close().await;
        receipt
    };

    // Process 2 (simulated restart with brand-new PgPool, PostgresNonceStore, and CctpRelayer)
    {
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&db_url)
            .await
            .expect("connect pool 2");
        let store = Arc::new(PostgresNonceStore::new(pool.clone()));
        let solana = Arc::new(MockSolanaPort::default());
        let relayer = CctpRelayer::new(
            Arc::new(MockAttestations {
                status: "complete".into(),
                attestation: Some(attestation_hex),
            }),
            solana.clone(),
            store,
        );

        let dup = relayer.relay_burn_event(&event).await;
        assert!(matches!(dup, Err(CctpError::DuplicateNonce { .. })));
        assert_eq!(
            solana.calls.load(Ordering::SeqCst),
            0,
            "restarted relayer must not double-settle on Solana"
        );

        let persisted = relayer
            .get_receipt(&settled_receipt.deterministic_nonce)
            .await
            .expect("persisted receipt must survive restart");
        assert_eq!(
            persisted.solana_tx_signature,
            settled_receipt.solana_tx_signature
        );
        assert_eq!(persisted.work_id, event.work_id);
        assert_eq!(persisted.provenance_hash, event.provenance_hash);

        pool.close().await;
    }

    pg.stop().await.expect("stop embedded postgres");
}
