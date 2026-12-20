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

    #[error(
        "solana settlement requires reconciliation (signature={solana_tx_signature:?}): {reason}"
    )]
    ReconciliationRequired {
        solana_tx_signature: Option<String>,
        reason: String,
    },

    #[error("database persistence error: {0}")]
    Database(String),

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("circle CCTP protocol error: {0}")]
    Cctp(#[from] circle_gateway::CctpError),

    #[error("wormhole NTT protocol error: {0}")]
    Wormhole(#[from] wormhole_ntt::WormholeNttError),
}

impl BridgeRelayerError {
    /// Returns `true` when the error represents an ambiguous post-dispatch failure
    /// requiring fail-closed `reconciliation_required` state.
    pub fn requires_reconciliation(&self) -> bool {
        match self {
            Self::ReconciliationRequired { .. } => true,
            Self::Cctp(err) => err.requires_reconciliation(),
            Self::Wormhole(err) => err.requires_reconciliation(),
            _ => false,
        }
    }

    /// Returns the known Solana transaction signature if this error requires reconciliation.
    pub fn reconciliation_signature(&self) -> Option<&str> {
        match self {
            Self::ReconciliationRequired {
                solana_tx_signature,
                ..
            } => solana_tx_signature.as_deref(),
            Self::Cctp(err) => err.reconciliation_signature(),
            Self::Wormhole(err) => err.reconciliation_signature(),
            _ => None,
        }
    }
}
