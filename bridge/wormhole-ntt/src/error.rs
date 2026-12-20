use thiserror::Error;

/// Typed errors returned by Wormhole NTT client, VAA verification, and relayer operations.
#[derive(Debug, Error)]
pub enum WormholeNttError {
    #[error("invalid transfer request: {0}")]
    InvalidRequest(String),

    #[error("malformed VAA: {0}")]
    MalformedVaa(String),

    #[error("unknown guardian set index {guardian_set_index}")]
    UnknownGuardianSet { guardian_set_index: u32 },

    #[error("guardian set {guardian_set_index} expired at {expiration_time} (now={now_unix})")]
    ExpiredGuardianSet {
        guardian_set_index: u32,
        expiration_time: u32,
        now_unix: u64,
    },

    #[error("invalid guardian signature for index {guardian_index}: {reason}")]
    InvalidSignature { guardian_index: u8, reason: String },

    #[error("insufficient guardian quorum: got {actual} signatures, need at least {required}")]
    InsufficientQuorum { actual: usize, required: usize },

    #[error("invalid guardian signature at index {guardian_index}: {reason}")]
    InvalidGuardianSignature { guardian_index: u8, reason: String },

    #[error("failed to synchronize guardian set {guardian_set_index}: {reason}")]
    GuardianSetSync {
        guardian_set_index: u32,
        reason: String,
    },

    #[error("untrusted emitter chain {chain_id} address {emitter}")]
    UntrustedEmitter { chain_id: u16, emitter: String },

    #[error("provenance binding mismatch: expected work={expected_work_id} hash={expected_provenance_hash}")]
    ProvenanceMismatch {
        expected_work_id: String,
        expected_provenance_hash: String,
    },

    #[error("VAA {vaa_hash} already consumed; refusing to double-settle")]
    VaaAlreadyConsumed { vaa_hash: String },

    #[error("replay store error: {0}")]
    Storage(String),

    #[error("http transport error: {0}")]
    Transport(String),

    #[error("solana NTT settlement failed: {0}")]
    SolanaDispatch(String),

    #[error("solana NTT settlement requires reconciliation (signature={solana_tx_signature:?}): {reason}")]
    ReconciliationRequired {
        solana_tx_signature: Option<String>,
        reason: String,
    },

    #[error("wormhole NTT settlement disabled: {0}")]
    SettlementDisabled(String),
}

impl WormholeNttError {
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
