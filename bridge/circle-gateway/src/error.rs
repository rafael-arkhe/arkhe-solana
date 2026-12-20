use thiserror::Error;

/// Typed errors returned by Circle CCTP client and relayer operations.
#[derive(Debug, Error)]
pub enum CctpError {
    #[error("invalid settlement request: {0}")]
    InvalidRequest(String),

    #[error("invalid royalty splits: {0}")]
    InvalidSplits(String),

    #[error("attestation pending for message hash {message_hash}")]
    AttestationPending { message_hash: String },

    #[error("attestation verification failed: {0}")]
    AttestationFailed(String),

    #[error("duplicate deterministic settlement nonce {nonce}; refusing to double-settle")]
    DuplicateNonce { nonce: String },

    #[error("replay store error: {0}")]
    Storage(String),

    #[error("http transport error: {0}")]
    Transport(String),

    #[error("solana settlement dispatch failed: {0}")]
    SolanaDispatch(String),

    #[error("solana CCTP settlement requires reconciliation (signature={solana_tx_signature:?}): {reason}")]
    ReconciliationRequired {
        solana_tx_signature: Option<String>,
        reason: String,
    },
}

impl CctpError {
    /// Returns `true` when the failure occurred after Solana dispatch (or with an ambiguous
    /// post-dispatch outcome) and the replay lock must transition fail-closed to
    /// `reconciliation_required` instead of being deleted.
    pub fn requires_reconciliation(&self) -> bool {
        matches!(self, Self::ReconciliationRequired { .. })
    }

    /// Returns the known Solana transaction signature if this error requires reconciliation.
    pub fn reconciliation_signature(&self) -> Option<&str> {
        match self {
            Self::ReconciliationRequired {
                solana_tx_signature,
                ..
            } => solana_tx_signature.as_deref(),
            _ => None,
        }
    }
}
