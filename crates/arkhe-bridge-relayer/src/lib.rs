//! Shared Arkhe bridge settlement relayer unifying Solana transaction submission and
//! PostgreSQL replay/outbox persistence for both Circle CCTP and Wormhole NTT.

pub mod cctp_adapter;
pub mod error;
pub mod guardian;
pub mod ntt_adapter;
pub mod outbox;
mod outbox_reconcile;
pub mod service;
pub mod solana;
pub mod store;

pub use cctp_adapter::{CctpInstructionBuilder, CctpSolanaConfig, SolanaCctpAdapter};
pub use error::BridgeRelayerError;
pub use guardian::{GuardianSyncHandle, WormholeGuardianSyncProvider};
pub use ntt_adapter::{NttInstructionBuilder, NttSolanaConfig, SolanaNttAdapter};
pub use outbox::{OutboxJob, OutboxStepOutcome, OutboxWorkerConfig, PgBridgeOutboxWorker};
pub use service::UnifiedBridgeRelayerService;
pub use solana::{
    SignatureReconciliationStatus, SolanaAccountMeta, SolanaInstruction, SolanaPubkey,
    SolanaSubmitterConfig, SolanaTxSubmitter, SubmittedSolanaTx, COMPUTE_BUDGET_PROGRAM_ID,
    SOLANA_TX_PACKET_LIMIT_BYTES,
};
pub use store::{
    BridgeProtocol, DeadLetterEntry, PgBridgeReplayStore, ReconciliationReceipt, ReplayRowState,
};
pub use wormhole_ntt::{build_bridge_http_client, BridgeHttpConfig};
