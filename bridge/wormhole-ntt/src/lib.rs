//! Wormhole NTT cross-chain royalty token bridge client, VAA verifier, and idempotent relayer.

pub mod client;
pub mod error;
pub mod relayer;
pub mod types;
pub mod vaa;

pub use client::{VaaProvider, WormholescanClient};
pub use error::WormholeNttError;
#[cfg(any(test, feature = "in-memory-store"))]
pub use relayer::InMemoryVaaStore;
pub use relayer::{
    derive_ntt_inbound_pdas, encode_receive_wormhole_message_instruction,
    encode_redeem_instruction, encode_release_inbound_mint_instruction,
    encode_release_inbound_unlock_instruction, receive_wormhole_message_discriminator,
    redeem_discriminator, release_inbound_mint_discriminator, release_inbound_unlock_discriminator,
    NttAddressLookupTableAccount, NttInboundPdas, PostgresVaaStore, SolanaNttPort,
    SolanaNttRpcConfig, SolanaRpcNttPort, VaaReplayStore, WormholeNttRelayer,
    ASSOCIATED_TOKEN_PROGRAM_ID, SOLANA_TX_PACKET_LIMIT_BYTES, SPL_TOKEN_PROGRAM_ID,
};
pub use types::{
    deterministic_ntt_nonce, NttMode, NttRoyaltyPayload, NttSettlementReceipt, NttTransferRequest,
    VerifiedVaa, WormholeChainId, WormholeNttConfig,
};
pub use vaa::{
    arkhe_ntt_payload_v1_tag, compute_vaa_digest, decode_arkhe_ntt_payload_v1,
    decode_arkhe_ntt_payload_v1_raw, decode_native_token_transfer, decode_ntt_manager_message,
    decode_transceiver_message, decode_wormhole_guardian_set_account, decode_wormhole_ntt_envelope,
    derive_wormhole_guardian_set_pda, encode_arkhe_ntt_payload_v1,
    encode_arkhe_ntt_payload_v1_with_nonce, encode_native_token_transfer,
    encode_ntt_manager_message, encode_transceiver_message, encode_vaa,
    encode_wormhole_ntt_envelope, ethereum_address_from_verifying_key,
    guardian_address_from_signing_key, normalize_bytes32_id, ntt_manager_message_digest,
    parse_and_verify_vaa_async, parse_and_verify_vaa_async_at,
    parse_and_verify_vaa_async_for_manager, parse_and_verify_vaa_with_guardian_set,
    parse_and_verify_vaa_with_guardian_set_at, sign_vaa, sign_vaa_raw_payload,
    validate_destination_ntt_manager, GuardianAddress, GuardianSet, GuardianSetProvider,
    NativeTokenTransfer, NttManagerMessage, SolanaWormholeGuardianSetProvider, TransceiverMessage,
    VaaEnvelopeParams, ARKHE_NTT_PAYLOAD_V1_LEN, DEFAULT_NTT_TRIMMED_DECIMALS,
    NATIVE_TOKEN_TRANSFER_PREFIX, WH_TRANSCEIVER_PAYLOAD_PREFIX,
};
#[cfg(any(test, feature = "in-memory-store"))]
pub use vaa::{parse_and_verify_vaa, parse_and_verify_vaa_at, StaticGuardianSetProvider};

/// Embedded compiled ABI for `arkhe-chain/contracts/bridges/src/wormhole-ntt/ArkheRoyaltyGateway.sol`.
pub const GATEWAY_ABI_JSON: &str = include_str!("../abi/ArkheRoyaltyGateway.abi");

/// Parses the embedded Wormhole NTT gateway ABI and confirms it exposes transfer & settlement functions.
pub fn parse_gateway_abi() -> Result<Vec<serde_json::Value>, WormholeNttError> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(GATEWAY_ABI_JSON).map_err(|e| {
        WormholeNttError::InvalidRequest(format!("corrupt Wormhole NTT gateway ABI: {e}"))
    })?;
    let has_bridge = entries.iter().any(|item| {
        item.get("type").and_then(|v| v.as_str()) == Some("function")
            && item.get("name").and_then(|v| v.as_str()) == Some("bridgeRoyaltyTokens")
    });
    let has_settle = entries.iter().any(|item| {
        item.get("type").and_then(|v| v.as_str()) == Some("function")
            && item.get("name").and_then(|v| v.as_str()) == Some("verifyAndCompleteSettlement")
    });
    let has_complete_queued = entries.iter().any(|item| {
        item.get("type").and_then(|v| v.as_str()) == Some("function")
            && item.get("name").and_then(|v| v.as_str()) == Some("completeQueuedSettlement")
    });
    if !has_bridge || !has_settle || !has_complete_queued {
        return Err(WormholeNttError::InvalidRequest(
            "Wormhole NTT gateway ABI missing required transfer/settlement functions".into(),
        ));
    }
    Ok(entries)
}
