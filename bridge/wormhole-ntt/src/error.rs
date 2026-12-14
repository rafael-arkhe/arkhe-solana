use thiserror::Error;

/// Typed errors returned by Wormhole NTT client, VAA verification, and relayer operations.
#[derive(Debug, Error)]
pub enum WormholeNttError {
    #[error("invalid transfer request: {0}")]
    InvalidRequest(String),

    #[error("malformed VAA: {0}")]
    MalformedVaa(String),

    #[error("insufficient guardian quorum: got {actual} signatures, need at least {required}")]
    InsufficientQuorum { actual: usize, required: usize },

    #[error("guardian set index mismatch: expected {expected}, got {actual}")]
    InvalidGuardianSet { expected: u32, actual: u32 },

    #[error("invalid guardian signature at index {guardian_index}: {reason}")]
    InvalidSignature { guardian_index: u8, reason: String },

    #[error("untrusted emitter chain {chain_id} address {emitter}")]
    UntrustedEmitter { chain_id: u16, emitter: String },

    #[error("provenance binding mismatch: expected work={expected_work_id} hash={expected_provenance_hash}")]
    ProvenanceMismatch {
        expected_work_id: String,
        expected_provenance_hash: String,
    },

    #[error("VAA {vaa_hash} already consumed; refusing to double-settle")]
    VaaAlreadyConsumed { vaa_hash: String },

    #[error("wormhole NTT settlement is disabled until Phase 2 audit completes: {0}")]
    SettlementDisabled(String),

    #[error("http transport error: {0}")]
    Transport(String),

    #[error("solana NTT settlement failed: {0}")]
    SolanaDispatch(String),
}
