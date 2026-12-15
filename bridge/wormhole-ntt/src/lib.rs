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
    PostgresVaaStore, SolanaNttPort, SolanaNttRpcConfig, SolanaRpcNttPort, VaaReplayStore,
    WormholeNttRelayer,
};
pub use types::{
    deterministic_ntt_nonce, NttMode, NttRoyaltyPayload, NttSettlementReceipt, NttTransferRequest,
    VerifiedVaa, WormholeChainId, WormholeNttConfig,
};
pub use vaa::{
    compute_vaa_digest, encode_vaa, ethereum_address_from_verifying_key,
    guardian_address_from_signing_key, parse_and_verify_vaa, parse_and_verify_vaa_async, sign_vaa,
    GuardianAddress, GuardianSet, GuardianSetProvider, StaticGuardianSetProvider,
    VaaEnvelopeParams,
};

/// Embedded compiled ABI for `bridge/wormhole-ntt/contracts/ArkheRoyaltyGateway.sol`.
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
    if !has_bridge || !has_settle {
        return Err(WormholeNttError::InvalidRequest(
            "Wormhole NTT gateway ABI missing required transfer/settlement functions".into(),
        ));
    }
    Ok(entries)
}
