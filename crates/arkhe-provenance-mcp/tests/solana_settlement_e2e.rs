use arkhe_provenance_mcp::settlement::{
    anchor_discriminator, anchor_instruction_discriminator, build_anchor_authorization_message,
    build_ed25519_voucher_instruction, build_settlement_voucher_message, decode_anchor_account,
    derive_checkpoint_pda, derive_receipt_pda, derive_record_hash, derive_work_pda,
    deserialize_legacy_transaction, parse_signer_keypair, verify_ed25519_voucher_instruction,
    OnChainRoyaltyReceiptAccount, OnChainWorkAccount, RoyaltySettlementMode, RpcSolanaSettlement,
    SettlementError, SolanaAnchorRequest, SolanaRoyaltySettlementRequest, SolanaSettlementPort,
    ANCHOR_AUTH_DOMAIN, ANCHOR_AUTH_MESSAGE_LEN, DEFAULT_SOLANA_PROGRAM_ID,
    ROYALTY_VOUCHER_DOMAIN_V2, ROYALTY_VOUCHER_MESSAGE_LEN, SOLANA_TX_PACKET_LIMIT_BYTES,
    SYSTEM_PROGRAM_ID,
};
use arkhe_provenance_mcp::ArkheMcpConfig;
use axum::{routing::post, Json, Router};
use base64::Engine as _;
use borsh::{BorshDeserialize, BorshSerialize};
use ed25519_dalek::{Signer, SigningKey, Verifier};
use serde_json::{json, Value};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(BorshDeserialize)]
struct DecodedAnchorRecordArgs {
    record_hash: [u8; 32],
    metadata_uri: String,
    expiry_slot: u64,
}

#[derive(BorshSerialize)]
struct MockWorkAccount {
    authority: [u8; 32],
    record_hash: [u8; 32],
    metadata_uri: String,
    anchored_at_slot: u64,
    bump: u8,
}

#[derive(BorshSerialize)]
struct MockRoyaltyReceiptAccount {
    settlement_id: [u8; 32],
    record_hash: [u8; 32],
    payer: [u8; 32],
    recipient: [u8; 32],
    amount: u64,
    settled_at_slot: u64,
    bump: u8,
}

#[derive(Default)]
struct MockRpcState {
    submitted_txs: Vec<(String, Vec<u8>)>,
    accounts: HashMap<String, (String, Vec<u8>)>,
    signatures: HashMap<String, Vec<String>>,
    slot: u64,
}

async fn spawn_mock_solana_rpc(state: Arc<Mutex<MockRpcState>>) -> String {
    let app = Router::new().route(
        "/",
        post(move |Json(req): Json<Value>| {
            let state = Arc::clone(&state);
            async move {
                let id = req.get("id").cloned().unwrap_or(json!(1));
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                let params = req.get("params").cloned().unwrap_or(json!([]));

                let result = match method {
                    "getSlot" => {
                        let slot = state.lock().unwrap().slot;
                        json!(slot)
                    }
                    "getLatestBlockhash" => {
                        let slot = state.lock().unwrap().slot;
                        json!({
                            "context": { "slot": slot },
                            "value": {
                                "blockhash": "11111111111111111111111111111111",
                                "lastValidBlockHeight": 1000
                            }
                        })
                    }
                    "sendTransaction" => {
                        let b64 = params.get(0).and_then(Value::as_str).unwrap_or("");
                        let bytes = base64::engine::general_purpose::STANDARD
                            .decode(b64)
                            .expect("valid base64 tx");
                        assert!(bytes.len() > 65, "tx must contain signature and message");
                        assert_eq!(bytes[0], 1, "expected 1 signature");
                        let sig = bs58::encode(&bytes[1..65]).into_string();
                        state
                            .lock()
                            .unwrap()
                            .submitted_txs
                            .push((sig.clone(), bytes));
                        json!(sig)
                    }
                    "getSignatureStatuses" => {
                        let slot = state.lock().unwrap().slot;
                        json!({
                            "context": { "slot": slot },
                            "value": [{
                                "slot": slot,
                                "confirmations": null,
                                "err": null,
                                "confirmationStatus": "finalized"
                            }]
                        })
                    }
                    "getAccountInfo" => {
                        let pubkey = params.get(0).and_then(Value::as_str).unwrap_or("");
                        let encoding = params
                            .pointer("/1/encoding")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        assert_eq!(
                            encoding, "base64",
                            "getAccountInfo must request base64 encoding, never jsonParsed"
                        );
                        let guard = state.lock().unwrap();
                        let value = match guard.accounts.get(pubkey) {
                            Some((owner, data)) => {
                                let encoded =
                                    base64::engine::general_purpose::STANDARD.encode(data);
                                json!({
                                    "data": [encoded, "base64"],
                                    "executable": false,
                                    "lamports": 1_000_000,
                                    "owner": owner,
                                    "rentEpoch": 0
                                })
                            }
                            None => Value::Null,
                        };
                        json!({
                            "context": { "slot": guard.slot },
                            "value": value
                        })
                    }
                    "getSignaturesForAddress" => {
                        let pubkey = params.get(0).and_then(Value::as_str).unwrap_or("");
                        let guard = state.lock().unwrap();
                        let entries: Vec<Value> = guard
                            .signatures
                            .get(pubkey)
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .map(|sig| json!({ "signature": sig, "slot": guard.slot, "err": null }))
                            .collect();
                        json!(entries)
                    }
                    other => panic!("unexpected RPC method: {other}"),
                };

                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result
                }))
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

fn encode_anchor_work(account: &MockWorkAccount) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&anchor_discriminator("account", "Work"));
    account.serialize(&mut buf).unwrap();
    // Simulate Anchor fixed INIT_SPACE zero-padding after variable-length metadata_uri.
    buf.resize(8 + 277, 0);
    buf
}

fn encode_anchor_receipt(account: &MockRoyaltyReceiptAccount) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&anchor_discriminator("account", "RoyaltyReceipt"));
    account.serialize(&mut buf).unwrap();
    buf
}

#[tokio::test]
async fn rpc_solana_settlement_submits_signed_anchor_and_settle_royalty_and_decodes_borsh_pdas() {
    let state = Arc::new(Mutex::new(MockRpcState {
        slot: 420_000,
        ..Default::default()
    }));
    let rpc_url = spawn_mock_solana_rpc(Arc::clone(&state)).await;

    let payer_seed = [7u8; 32];
    let voucher_seed = [9u8; 32];
    let payer = Arc::new(SigningKey::from_bytes(&payer_seed));
    let voucher_authority = Arc::new(SigningKey::from_bytes(&voucher_seed));

    let rpc = RpcSolanaSettlement::with_signers(
        &rpc_url,
        DEFAULT_SOLANA_PROGRAM_ID,
        Some(Arc::clone(&payer)),
        Some(Arc::clone(&voucher_authority)),
    )
    .unwrap();

    let content_hash = "ab".repeat(32);
    let evidence_hash = "cd".repeat(32);
    let record_hash = derive_record_hash(&content_hash).unwrap();

    // 1. Submit real signed `anchor_record` transaction.
    let anchor_receipt = rpc
        .anchor_evidence(SolanaAnchorRequest {
            request_id: Uuid::new_v4(),
            tenant_id: "tenant-1".into(),
            evidence_hash: evidence_hash.clone(),
            content_hash: content_hash.clone(),
            envelope_hash: None,
            creator_wallet: String::new(),
            metadata_uri: String::new(),
        })
        .await
        .unwrap()
        .expect("anchor receipt");

    assert_eq!(anchor_receipt.program_id, DEFAULT_SOLANA_PROGRAM_ID);
    assert_eq!(anchor_receipt.slot, 420_000);
    assert_eq!(anchor_receipt.commitment, "finalized");
    assert!(!anchor_receipt.tx_signature.starts_with("sol_"));

    // Verify the submitted transaction signature cryptographically against the payer's public key
    // AND assert the on-chain `arkhe-verify::anchor_record` contract (2 instructions: Ed25519SigVerify
    // with 120 B `ARKHE-ANCHOR-V1\0` + 5-account `anchor_record` with `expiry_slot`).
    let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
    let payer_pubkey = Pubkey::new_from_array(payer.verifying_key().to_bytes());
    let voucher_authority_pubkey =
        Pubkey::new_from_array(voucher_authority.verifying_key().to_bytes());
    let (expected_checkpoint_pda, _) = derive_checkpoint_pda(&program_id);
    let (expected_work_pda, _) = derive_work_pda(&program_id, &record_hash);
    let instructions_sysvar =
        Pubkey::from_str("Sysvar1nstructions1111111111111111111111111").unwrap();
    let ed25519_program_id =
        Pubkey::from_str("Ed25519SigVerify111111111111111111111111111").unwrap();
    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.submitted_txs.len(), 1);
        let (sig_b58, tx_bytes) = &guard.submitted_txs[0];
        assert_eq!(sig_b58, &anchor_receipt.tx_signature);
        assert!(tx_bytes.len() <= SOLANA_TX_PACKET_LIMIT_BYTES);
        let sig = ed25519_dalek::Signature::from_slice(&tx_bytes[1..65]).unwrap();
        let msg_bytes = &tx_bytes[65..];
        payer
            .verifying_key()
            .verify(msg_bytes, &sig)
            .expect("anchor_record tx signature must verify under payer pubkey");

        let (_, message) = deserialize_legacy_transaction(tx_bytes).unwrap();
        assert_eq!(
            message.instructions.len(),
            2,
            "anchor_record tx must include preceding Ed25519SigVerify pre-authorization"
        );

        let ed25519_compiled = &message.instructions[0];
        assert_eq!(
            message.account_keys[usize::from(ed25519_compiled.program_id_index)],
            ed25519_program_id
        );
        assert!(ed25519_compiled.accounts.is_empty());
        assert_eq!(ed25519_compiled.data.len(), 112 + ANCHOR_AUTH_MESSAGE_LEN);
        assert_eq!(&ed25519_compiled.data[112..128], ANCHOR_AUTH_DOMAIN);

        let expected_expiry_slot = 420_000 + 150;
        let expected_auth_msg = build_anchor_authorization_message(
            &program_id,
            &record_hash,
            &payer_pubkey,
            expected_expiry_slot,
        );
        let ed25519_ix = Instruction {
            program_id: ed25519_program_id,
            accounts: vec![],
            data: ed25519_compiled.data.clone(),
        };
        verify_ed25519_voucher_instruction(
            &ed25519_ix,
            &voucher_authority_pubkey,
            &expected_auth_msg,
        )
        .expect("anchor_record Ed25519 pre-authorization must verify under voucher_authority");

        let anchor_compiled = &message.instructions[1];
        assert_eq!(
            message.account_keys[usize::from(anchor_compiled.program_id_index)],
            program_id
        );
        assert_eq!(
            anchor_compiled.accounts.len(),
            5,
            "anchor_record must pass 5 accounts (checkpoint, work, authority, instructions_sysvar, system_program)"
        );
        assert_eq!(
            message.account_keys[usize::from(anchor_compiled.accounts[0])],
            expected_checkpoint_pda
        );
        assert_eq!(
            message.account_keys[usize::from(anchor_compiled.accounts[1])],
            expected_work_pda
        );
        assert_eq!(
            message.account_keys[usize::from(anchor_compiled.accounts[2])],
            payer_pubkey
        );
        assert_eq!(
            message.account_keys[usize::from(anchor_compiled.accounts[3])],
            instructions_sysvar
        );
        assert_eq!(
            message.account_keys[usize::from(anchor_compiled.accounts[4])],
            SYSTEM_PROGRAM_ID
        );
        assert_eq!(
            &anchor_compiled.data[..8],
            &anchor_instruction_discriminator("anchor_record")
        );
        let decoded_args =
            DecodedAnchorRecordArgs::try_from_slice(&anchor_compiled.data[8..]).unwrap();
        assert_eq!(decoded_args.record_hash, record_hash);
        assert_eq!(
            decoded_args.metadata_uri,
            format!("arkhe://evidence/{evidence_hash}")
        );
        assert_eq!(decoded_args.expiry_slot, expected_expiry_slot);
    }

    // 2. Submit real signed `settle_royalty` transaction with preceding `Ed25519SigVerify` V2 voucher.
    let recipient = payer_pubkey;
    let settlement_id = [0x55u8; 32];
    let settle_receipt = rpc
        .settle_royalty(SolanaRoyaltySettlementRequest {
            record_hash,
            amount_lamports: 1_500_000,
            recipient,
            settlement_id,
            expiry_slot_window: Some(150),
        })
        .await
        .unwrap();

    assert_eq!(settle_receipt.program_id, DEFAULT_SOLANA_PROGRAM_ID);
    assert!(!settle_receipt.tx_signature.starts_with("sol_"));

    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.submitted_txs.len(), 2);
        let (sig_b58, tx_bytes) = &guard.submitted_txs[1];
        assert_eq!(sig_b58, &settle_receipt.tx_signature);
        assert!(tx_bytes.len() <= SOLANA_TX_PACKET_LIMIT_BYTES);
        let sig = ed25519_dalek::Signature::from_slice(&tx_bytes[1..65]).unwrap();
        payer
            .verifying_key()
            .verify(&tx_bytes[65..], &sig)
            .expect("settle_royalty tx signature must verify under payer pubkey");

        let (_, message) = deserialize_legacy_transaction(tx_bytes).unwrap();
        assert_eq!(message.instructions.len(), 2);
        let ed25519_compiled = &message.instructions[0];
        assert_eq!(
            message.account_keys[usize::from(ed25519_compiled.program_id_index)],
            ed25519_program_id
        );
        assert_eq!(ed25519_compiled.data.len(), 273);
        let expected_voucher_msg = build_settlement_voucher_message(
            &program_id,
            &record_hash,
            &recipient,
            1_500_000,
            &settlement_id,
            420_000 + 150,
            RoyaltySettlementMode::Direct,
        );
        let ed25519_ix = Instruction {
            program_id: ed25519_program_id,
            accounts: vec![],
            data: ed25519_compiled.data.clone(),
        };
        verify_ed25519_voucher_instruction(
            &ed25519_ix,
            &voucher_authority_pubkey,
            &expected_voucher_msg,
        )
        .expect("settle_royalty Ed25519 V2 Direct voucher must verify under voucher_authority");
    }

    // 3. Populate mock RPC with Anchor Borsh-serialized Work & RoyaltyReceipt PDAs and decode strictly.
    let (work_pda, work_bump) = derive_work_pda(&program_id, &record_hash);
    let (receipt_pda, receipt_bump) = derive_receipt_pda(&program_id, &settlement_id);

    let work_bytes = encode_anchor_work(&MockWorkAccount {
        authority: recipient.to_bytes(),
        record_hash,
        metadata_uri: format!("arkhe://evidence/{evidence_hash}"),
        anchored_at_slot: 420_000,
        bump: work_bump,
    });
    let receipt_bytes = encode_anchor_receipt(&MockRoyaltyReceiptAccount {
        settlement_id,
        record_hash,
        payer: recipient.to_bytes(),
        recipient: recipient.to_bytes(),
        amount: 1_500_000,
        settled_at_slot: 420_001,
        bump: receipt_bump,
    });

    {
        let mut guard = state.lock().unwrap();
        guard
            .accounts
            .insert(work_pda.to_string(), (program_id.to_string(), work_bytes));
        guard.accounts.insert(
            receipt_pda.to_string(),
            (program_id.to_string(), receipt_bytes),
        );
        guard.signatures.insert(
            work_pda.to_string(),
            vec![anchor_receipt.tx_signature.clone()],
        );
    }

    let onchain = rpc
        .get_royalty_settlement(&content_hash)
        .await
        .unwrap()
        .expect("anchored Work PDA");
    assert_eq!(onchain.account_address, work_pda.to_string());
    assert_eq!(onchain.state, "anchored");
    assert_eq!(onchain.currency, None);
    assert_eq!(onchain.tx_signature, None);
    assert_eq!(onchain.slot, 420_000);

    let (decoded_receipt_pda, decoded_receipt, _) = rpc
        .get_royalty_receipt(&settlement_id)
        .await
        .unwrap()
        .expect("decoded RoyaltyReceipt PDA");
    assert_eq!(decoded_receipt_pda, receipt_pda);
    assert_eq!(decoded_receipt.settlement_id, settlement_id);
    assert_eq!(decoded_receipt.record_hash, record_hash);
    assert_eq!(decoded_receipt.amount, 1_500_000);
    assert_eq!(decoded_receipt.bump, receipt_bump);

    // 4. Tampered owner or discriminator must fail closed, never default to "settled".
    {
        let mut guard = state.lock().unwrap();
        guard.accounts.insert(
            work_pda.to_string(),
            ("11111111111111111111111111111111".to_owned(), vec![0u8; 32]),
        );
    }
    let err = rpc.get_royalty_settlement(&content_hash).await.unwrap_err();
    assert!(matches!(
        err,
        SettlementError::InvalidAccount(_) | SettlementError::Rpc(_)
    ));
}

#[test]
fn ed25519_voucher_instruction_matches_arkhe_verify_contract() {
    let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
    let authority = SigningKey::from_bytes(&[42u8; 32]);
    let authority_pubkey = Pubkey::new_from_array(authority.verifying_key().to_bytes());
    let record_hash = [0x11u8; 32];
    let recipient = Pubkey::new_from_array([0x22u8; 32]);
    let settlement_id = [0x33u8; 32];
    let amount = 500_000u64;
    let expiry_slot = 999_999u64;

    for (mode, expected_byte) in [
        (RoyaltySettlementMode::Direct, 0x00u8),
        (RoyaltySettlementMode::MmrProof, 0x01u8),
    ] {
        let msg = build_settlement_voucher_message(
            &program_id,
            &record_hash,
            &recipient,
            amount,
            &settlement_id,
            expiry_slot,
            mode,
        );
        assert_eq!(&msg[0..16], ROYALTY_VOUCHER_DOMAIN_V2);
        assert_eq!(&msg[0..16], b"ARKHE-ROYALTY-V2");
        assert_eq!(msg.len(), ROYALTY_VOUCHER_MESSAGE_LEN);
        assert_eq!(msg.len(), 161);
        assert_eq!(msg[160], expected_byte);

        let sig = authority.sign(&msg).to_bytes();
        let ix = build_ed25519_voucher_instruction(&authority_pubkey, &sig, &msg).unwrap();
        assert!(ix.accounts.is_empty());
        assert_eq!(ix.data.len(), 273);
        assert_eq!(ix.data[0], 1);
        assert_eq!(ix.data[1], 0);
        assert_eq!(u16::from_le_bytes([ix.data[4], ix.data[5]]), u16::MAX);
        assert_eq!(u16::from_le_bytes([ix.data[8], ix.data[9]]), u16::MAX);
        assert_eq!(u16::from_le_bytes([ix.data[14], ix.data[15]]), u16::MAX);
        assert_eq!(&ix.data[16..48], authority_pubkey.as_ref());
        assert_eq!(&ix.data[48..112], &sig);
        assert_eq!(&ix.data[112..273], &msg);
        verify_ed25519_voucher_instruction(&ix, &authority_pubkey, &msg).unwrap();
    }
}

#[test]
fn ed25519_voucher_rejects_legacy_v1_and_cross_mode_replay() {
    let program_id = Pubkey::from_str(DEFAULT_SOLANA_PROGRAM_ID).unwrap();
    let authority = SigningKey::from_bytes(&[42u8; 32]);
    let authority_pubkey = Pubkey::new_from_array(authority.verifying_key().to_bytes());
    let record_hash = [0x11u8; 32];
    let recipient = Pubkey::new_from_array([0x22u8; 32]);
    let settlement_id = [0x33u8; 32];
    let amount = 500_000u64;
    let expiry_slot = 999_999u64;

    let direct_msg = build_settlement_voucher_message(
        &program_id,
        &record_hash,
        &recipient,
        amount,
        &settlement_id,
        expiry_slot,
        RoyaltySettlementMode::Direct,
    );
    let mmr_msg = build_settlement_voucher_message(
        &program_id,
        &record_hash,
        &recipient,
        amount,
        &settlement_id,
        expiry_slot,
        RoyaltySettlementMode::MmrProof,
    );

    // 1. Legacy 160-byte ARKHE-ROYALTY-V1 voucher must be rejected against V2 Direct and MmrProof.
    let mut legacy_v1_msg = [0u8; 160];
    legacy_v1_msg[0..16].copy_from_slice(b"ARKHE-ROYALTY-V1");
    legacy_v1_msg[16..160].copy_from_slice(&direct_msg[16..160]);
    let legacy_sig = authority.sign(&legacy_v1_msg).to_bytes();
    let legacy_ix =
        build_ed25519_voucher_instruction(&authority_pubkey, &legacy_sig, &legacy_v1_msg).unwrap();
    assert_eq!(legacy_ix.data.len(), 272);
    assert!(
        verify_ed25519_voucher_instruction(&legacy_ix, &authority_pubkey, &direct_msg).is_err()
    );
    assert!(verify_ed25519_voucher_instruction(&legacy_ix, &authority_pubkey, &mmr_msg).is_err());

    // 2. Cross-mode replay (Direct <-> MmrProof) must fail closed.
    let direct_ix = build_ed25519_voucher_instruction(
        &authority_pubkey,
        &authority.sign(&direct_msg).to_bytes(),
        &direct_msg,
    )
    .unwrap();
    let mmr_ix = build_ed25519_voucher_instruction(
        &authority_pubkey,
        &authority.sign(&mmr_msg).to_bytes(),
        &mmr_msg,
    )
    .unwrap();
    assert!(verify_ed25519_voucher_instruction(&direct_ix, &authority_pubkey, &mmr_msg).is_err());
    assert!(verify_ed25519_voucher_instruction(&mmr_ix, &authority_pubkey, &direct_msg).is_err());
}

#[test]
fn anchor_account_decoder_rejects_bad_discriminator_and_truncated_data() {
    let err = decode_anchor_account::<OnChainWorkAccount>(&[0u8; 4], "Work").unwrap_err();
    assert!(matches!(err, SettlementError::Rpc(_)));

    let err = decode_anchor_account::<OnChainRoyaltyReceiptAccount>(&[0u8; 160], "RoyaltyReceipt")
        .unwrap_err();
    assert!(matches!(err, SettlementError::Rpc(_)));
}

#[test]
fn signer_keypair_parser_and_config_debug_never_leak_secrets() {
    let seed = [13u8; 32];
    let sk = SigningKey::from_bytes(&seed);
    let mut kp64 = Vec::with_capacity(64);
    kp64.extend_from_slice(&seed);
    kp64.extend_from_slice(sk.verifying_key().as_bytes());

    let json_kp = serde_json::to_string(&kp64).unwrap();
    let parsed_json = parse_signer_keypair(&json_kp).unwrap();
    assert_eq!(parsed_json.verifying_key(), sk.verifying_key());

    let b58_kp = bs58::encode(&kp64).into_string();
    let parsed_b58 = parse_signer_keypair(&b58_kp).unwrap();
    assert_eq!(parsed_b58.verifying_key(), sk.verifying_key());

    let cfg = ArkheMcpConfig {
        solana_signer_keypair: Some(b58_kp.clone()),
        solana_voucher_authority_keypair: Some(json_kp.clone()),
        runtime_delegation_key: Some("super-secret-token".into()),
        ..Default::default()
    };
    let debug_str = format!("{cfg:?}");
    assert!(!debug_str.contains(&b58_kp));
    assert!(!debug_str.contains(&json_kp));
    assert!(!debug_str.contains("super-secret-token"));
    assert!(debug_str.contains("[REDACTED]"));
}

#[tokio::test]
async fn rpc_solana_settlement_without_signer_fails_closed() {
    let rpc = RpcSolanaSettlement::new("http://127.0.0.1:8899", DEFAULT_SOLANA_PROGRAM_ID).unwrap();
    let err = rpc
        .anchor_evidence(SolanaAnchorRequest {
            request_id: Uuid::new_v4(),
            tenant_id: "tenant".into(),
            evidence_hash: "aa".repeat(32),
            content_hash: "bb".repeat(32),
            envelope_hash: None,
            creator_wallet: String::new(),
            metadata_uri: String::new(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SettlementError::InvalidConfig(_)));
}

/// Live `solana-test-validator` end-to-end test.
/// Run with:
/// `ARKHE_LIVE_SOLANA_RPC_URL=http://127.0.0.1:8899 ARKHE_LIVE_SOLANA_SIGNER_KEYPAIR=~/.config/solana/id.json cargo test -p arkhe-provenance-mcp --test solana_settlement_e2e live_validator_anchor_and_decode -- --ignored`
#[tokio::test]
#[ignore = "requires running solana-test-validator with 85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY deployed"]
async fn live_validator_anchor_and_decode() {
    let rpc_url = std::env::var("ARKHE_LIVE_SOLANA_RPC_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8899".into());
    let keypair_raw = std::env::var("ARKHE_LIVE_SOLANA_SIGNER_KEYPAIR")
        .expect("ARKHE_LIVE_SOLANA_SIGNER_KEYPAIR must be set");
    let signer = Arc::new(parse_signer_keypair(&keypair_raw).unwrap());

    let rpc =
        RpcSolanaSettlement::with_signers(rpc_url, DEFAULT_SOLANA_PROGRAM_ID, Some(signer), None)
            .unwrap();

    let unique_content = format!("live-work-{}", Uuid::new_v4());
    let evidence_hash = blake3::hash(unique_content.as_bytes()).to_hex().to_string();
    let receipt = rpc
        .anchor_evidence(SolanaAnchorRequest {
            request_id: Uuid::new_v4(),
            tenant_id: "live-validator-test".into(),
            evidence_hash,
            content_hash: unique_content.clone(),
            envelope_hash: None,
            creator_wallet: String::new(),
            metadata_uri: String::new(),
        })
        .await
        .unwrap()
        .expect("live anchor receipt");

    assert!(!receipt.tx_signature.is_empty());
    let onchain = rpc
        .get_royalty_settlement(&unique_content)
        .await
        .unwrap()
        .expect("Work PDA must exist on validator");
    assert_eq!(onchain.state, "anchored");
}
