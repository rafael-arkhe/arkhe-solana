use thiserror::Error;

/// Typed errors returned by the shared Arkhe bridge settlement relayer.
#[derive(Debug, Error)]
pub enum BridgeRelayerError {
    #[error("invalid relayer configuration: {0}")]
    InvalidConfig(String),

    #[error("solana RPC transport error: {0}")]
    SolanaTransport(String),

    #[error("solana RPC error: {0}")]
    SolanaRpc(String),

    #[error("solana transaction signing/encoding error: {0}")]
    SolanaEncoding(String),

    #[error("solana transaction {signature} failed on-chain: {reason}")]
    SolanaTxFailed { signature: String, reason: String },

    #[error("solana transaction confirmation exhausted after {attempts} attempts")]
    ConfirmationExhausted { attempts: u32 },

    #[error("database persistence error: {0}")]
    Database(String),

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("circle CCTP protocol error: {0}")]
    Cctp(#[from] circle_gateway::CctpError),

    #[error("wormhole NTT protocol error: {0}")]
    Wormhole(#[from] wormhole_ntt::WormholeNttError),
}
