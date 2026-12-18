//! Circle CCTP cross-chain USDC royalty settlement client and idempotent relayer.

pub mod client;
pub mod error;
pub mod postgres_store;
pub mod relayer;
pub mod solana_rpc;
pub mod types;

pub use client::{AttestationProvider, CircleIrisClient};
pub use error::CctpError;
#[cfg(any(test, feature = "in-memory-store"))]
pub use relayer::InMemoryNonceStore;
pub use relayer::{CctpRelayer, PostgresNonceStore, SettlementNonceStore, SolanaSettlementPort};
pub use solana_rpc::{
    build_signed_legacy_transaction, build_signed_v0_transaction, decode_pubkey_32,
    derive_cctp_v2_receive_message_accounts, encode_receive_message_instruction,
    find_program_address, receive_message_discriminator, AddressLookupTableAccount,
    SolanaAccountMeta, SolanaRpcSettlementConfig, SolanaRpcSettlementPort,
    DEFAULT_SOLANA_CCTP_V2_MESSAGE_TRANSMITTER_PROGRAM,
    DEFAULT_SOLANA_CCTP_V2_TOKEN_MESSENGER_MINTER_PROGRAM, SOLANA_TX_PACKET_LIMIT_BYTES,
    SOLANA_V0_MESSAGE_PREFIX,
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
