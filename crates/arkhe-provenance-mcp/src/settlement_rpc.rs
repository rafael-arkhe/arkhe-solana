//! Solana JSON-RPC settlement adapter (`RpcSolanaSettlement`), program ID validation,
//! and `SolanaSettlementPort` implementation.
//!
//! Public contract surface frozen prior to implementation extraction from `settlement.rs`.

pub use crate::settlement::{
    validate_solana_program_id, RpcSolanaSettlement, SolanaSettlementPort,
    DEFAULT_SOLANA_PROGRAM_ID,
};
