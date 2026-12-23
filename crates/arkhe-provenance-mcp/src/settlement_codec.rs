//! Solana settlement Borsh/Anchor codecs, discriminators, PDA derivations,
//! instruction builders, keypair parsing, and legacy transaction serialization.
//!
//! Public contract surface frozen prior to implementation extraction from `settlement.rs`.

pub use crate::settlement::{
    anchor_account_discriminator, anchor_discriminator, anchor_instruction_discriminator,
    build_anchor_record_instruction, build_ed25519_voucher_instruction,
    build_settle_royalty_instruction, build_settle_royalty_with_mmr_proof_instruction,
    build_settlement_voucher_message, build_verify_mmr_inclusion_instruction,
    decode_anchor_account, decode_work_account_data, derive_checkpoint_pda, derive_receipt_pda,
    derive_record_hash, derive_work_pda, deserialize_legacy_transaction, parse_record_hash_hex,
    parse_signer_keypair, serialize_unsigned_legacy_transaction,
    sign_and_serialize_legacy_transaction, validate_creator_wallet, validate_metadata_uri,
    validate_solana_tx_packet_size, MmrInclusionProofArgs, MmrRootCheckpointAccountLayout,
    OnChainWorkAccount, MAX_METADATA_URI_LEN, MAX_MMR_PEAKS, MAX_MMR_PROOF_DEPTH,
    MAX_MMR_SINGLE_TX_HASHES, MMR_ROOT_CHECKPOINT_ACCOUNT_LEN, MMR_ROOT_CHECKPOINT_INIT_SPACE,
    MMR_ROOT_HISTORY_LEN, MMR_ROOT_SEED, RECEIPT_SEED, ROYALTY_VOUCHER_DOMAIN,
    ROYALTY_VOUCHER_MESSAGE_LEN, SOLANA_TX_PACKET_LIMIT_BYTES, SYSTEM_PROGRAM_ID, WORK_SEED,
};
