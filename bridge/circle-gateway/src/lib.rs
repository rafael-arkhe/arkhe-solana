//! Circle CCTP cross-chain USDC royalty settlement client and idempotent relayer.

pub mod client;
pub mod error;
#[path = "../../http_config.rs"]
pub mod http_config;
pub mod postgres_store;
pub mod relayer;
pub mod solana_rpc;
pub mod types;

pub use client::{AttestationProvider, CircleIrisClient};
pub use error::CctpError;
pub use http_config::{build_bridge_http_client, send_with_transient_retries, BridgeHttpConfig};
#[cfg(any(test, feature = "in-memory-store"))]
pub use relayer::InMemoryNonceStore;
pub use relayer::{CctpRelayer, PostgresNonceStore, SettlementNonceStore, SolanaSettlementPort};
pub use solana_rpc::{
    build_signed_legacy_transaction, decode_pubkey_32, encode_receive_message_instruction,
    receive_message_discriminator, SolanaAccountMeta, SolanaRpcSettlementConfig,
    SolanaRpcSettlementPort, DEFAULT_SOLANA_CCTP_MESSAGE_TRANSMITTER_PROGRAM,
    SOLANA_TX_PACKET_LIMIT_BYTES,
};
pub use types::{
    deterministic_settlement_nonce, parse_cctp_nonce_bytes32, validate_splits, CctpBurnEvent,
    CctpBurnRequest, CctpDomain, CctpGatewayConfig, CctpSettlementReceipt, CircleAttestation,
    RoyaltySplit,
};

/// Embedded compiled ABI for `arkhe-chain/contracts/bridges/src/circle-gateway/ArkheRoyaltyGateway.sol`.
pub const GATEWAY_ABI_JSON: &str = include_str!("../abi/ArkheRoyaltyGateway.abi");

/// Parses the embedded gateway ABI and confirms it exposes royalty settlement functions/events.
pub fn parse_gateway_abi() -> Result<Vec<serde_json::Value>, CctpError> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(GATEWAY_ABI_JSON)
        .map_err(|e| CctpError::InvalidRequest(format!("corrupt Circle gateway ABI: {e}")))?;
    let has_settle = entries.iter().any(|item| {
        item.get("type").and_then(|v| v.as_str()) == Some("function")
            && item.get("name").and_then(|v| v.as_str()) == Some("settleRoyaltyViaCCTP")
    });
    if !has_settle {
        return Err(CctpError::InvalidRequest(
            "Circle gateway ABI missing settleRoyaltyViaCCTP".into(),
        ));
    }
    Ok(entries)
}
