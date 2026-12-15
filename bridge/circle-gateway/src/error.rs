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

    #[error("settlement nonce storage error: {0}")]
    Storage(String),
}
