//! Wormhole NTT cross-chain royalty token bridge client, VAA verifier, and idempotent relayer.

pub mod client;
pub mod error;
#[path = "../../http_config.rs"]
pub mod http_config;
pub mod ntt_payload;
pub mod relayer;
pub mod types;
pub mod vaa;

pub use client::{VaaProvider, WormholescanClient};
pub use error::WormholeNttError;
pub use http_config::{build_bridge_http_client, send_with_transient_retries, BridgeHttpConfig};
pub use ntt_payload::{
    arkhe_ntt_payload_v1_tag, decode_arkhe_ntt_payload_v1, decode_arkhe_ntt_payload_v1_raw,
    decode_native_token_transfer, decode_ntt_manager_message, decode_transceiver_message,
    decode_wormhole_ntt_envelope, decode_wormhole_ntt_envelope_with_expected,
    encode_arkhe_ntt_payload_v1, encode_arkhe_ntt_payload_v1_with_nonce,
    encode_native_token_transfer, encode_ntt_manager_message, encode_transceiver_message,
    encode_wormhole_ntt_envelope, normalize_bytes32_id, ntt_manager_message_digest,
    NativeTokenTransfer, NttManagerMessage, TransceiverMessage, ARKHE_NTT_PAYLOAD_V1_LEN,
    DEFAULT_NTT_TRIMMED_DECIMALS, DEFAULT_SOLANA_NTT_MANAGER_ADDRESS, NATIVE_TOKEN_TRANSFER_PREFIX,
    WH_TRANSCEIVER_PAYLOAD_PREFIX,
};
#[cfg(any(test, feature = "in-memory-store"))]
pub use relayer::InMemoryVaaStore;
pub use relayer::{
    validate_executor_endpoint_url, ManagedWormholeExecutorConfig, ManagedWormholeExecutorPort,
    PostgresVaaStore, SolanaNttPort, VaaReplayStore, WormholeNttRelayer,
    EXECUTOR_HTTP_CONNECT_TIMEOUT, EXECUTOR_HTTP_REQUEST_TIMEOUT, MAX_EXECUTOR_RESPONSE_BYTES,
};
pub use types::{
    deterministic_ntt_nonce, NttMode, NttRoyaltyPayload, NttSettlementReceipt, NttTransferRequest,
    VerifiedVaa, WormholeChainId, WormholeNttConfig,
};
pub use vaa::{
    compute_vaa_digest, encode_vaa, ethereum_address_from_verifying_key,
    guardian_address_from_signing_key, parse_and_verify_vaa_async, parse_and_verify_vaa_async_at,
    parse_and_verify_vaa_with_guardian_set, parse_and_verify_vaa_with_guardian_set_at, sign_vaa,
    sign_vaa_raw_payload, GuardianAddress, GuardianSet, GuardianSetProvider, VaaEnvelopeParams,
};
#[cfg(any(test, feature = "test-utils"))]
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
