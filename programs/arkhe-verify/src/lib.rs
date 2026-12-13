use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, System, Transfer};
use arkhe_mmr::{
    verify_inclusion_proof_checked, InclusionProof, MmrError, MAX_INCLUSION_PROOF_HASHES,
    PROFILE_ID,
};

declare_id!("HBxaicQQ4hEUXbv4ScagBe7a9prUPUP9FpWLm2pfru5X");

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// Seed prefix for deterministic `Work` PDAs: `seeds = [b"work", record_hash]`.
pub const WORK_SEED: &[u8] = b"work";

/// Required byte length of a BLAKE3 record hash.
pub const RECORD_HASH_LEN: usize = 32;

/// Maximum UTF-8 byte length for a `Work` metadata URI.
pub const MAX_METADATA_URI_LEN: usize = 200;

/// Maximum raw byte length accepted for a serialized inclusion proof payload.
pub const MAX_PROOF_BYTES: usize = 16_384;

/// Validates inputs and authority rules for an MMR root checkpoint update.
pub fn validate_mmr_root_update(
    existing_authority: Pubkey,
    existing_leaf_count: u64,
    signer: Pubkey,
    root: [u8; 32],
    leaf_count: u64,
) -> Result<()> {
    require!(root != [0u8; 32], ArkheVerifyError::InvalidMmrRoot);
    require!(leaf_count > 0, ArkheVerifyError::InvalidLeafCount);

    if existing_authority != Pubkey::default() {
        require_keys_eq!(
            existing_authority,
            signer,
            ArkheVerifyError::UnauthorizedRootAuthority
        );
        require!(
            leaf_count >= existing_leaf_count,
            ArkheVerifyError::NonMonotonicLeafCount
        );
    }

    Ok(())
}

/// Validates inputs and recipient constraints for a direct SOL royalty settlement.
pub fn validate_royalty_settlement(
    record_hash: [u8; 32],
    amount: u64,
    recipient: Pubkey,
) -> Result<()> {
    require!(amount > 0, ArkheVerifyError::ZeroRoyaltyAmount);
    require!(
        record_hash != [0u8; 32],
        ArkheVerifyError::InvalidRecordHash
    );
    require_keys_neq!(
        recipient,
        Pubkey::default(),
        ArkheVerifyError::InvalidRecipient
    );
    require_keys_neq!(
        recipient,
        system_program::ID,
        ArkheVerifyError::InvalidRecipient
    );
    require_keys_neq!(recipient, crate::ID, ArkheVerifyError::InvalidRecipient);
    Ok(())
}

/// Borsh-serialized `AKG-MMR-v2` inclusion proof submitted to `verify_inclusion`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct SerializedInclusionProof {
    /// Committed `AKG-MMR-v2` root hash (32 bytes).
    pub expected_root: [u8; 32],
    /// Zero-based index of the proven leaf.
    pub leaf_index: u64,
    /// Total number of leaves in the MMR when this proof was generated.
    pub total_leaves: u64,
    /// Sibling hashes within the leaf's mountain followed by other mountain peaks.
    pub hashes: Vec<[u8; 32]>,
    /// Directions corresponding 1:1 with `hashes`: `"right"`, `"left"`, or `"bag_peak_<i>"`.
    pub directions: Vec<String>,
}

/// Pure helper that deserializes and verifies a Borsh-encoded `AKG-MMR-v2` proof
/// against a 32-byte leaf hash using `arkhe-mmr`.
pub fn verify_serialized_inclusion_proof(
    record_hash: &[u8],
    proof_bytes: &[u8],
) -> Result<SerializedInclusionProof> {
    let leaf: [u8; RECORD_HASH_LEN] = record_hash
        .try_into()
        .map_err(|_| error!(ArkheVerifyError::InvalidRecordHashLength))?;

    require!(!proof_bytes.is_empty(), ArkheVerifyError::EmptyProof);
    require!(
        proof_bytes.len() <= MAX_PROOF_BYTES,
        ArkheVerifyError::ProofTooLarge
    );

    let decoded = SerializedInclusionProof::try_from_slice(proof_bytes)
        .map_err(|_| error!(ArkheVerifyError::MalformedProof))?;

    require!(
        decoded.hashes.len() <= MAX_INCLUSION_PROOF_HASHES
            && decoded.directions.len() <= MAX_INCLUSION_PROOF_HASHES,
        ArkheVerifyError::ProofTooLarge
    );

    let mmr_proof = InclusionProof {
        profile: PROFILE_ID.to_string(),
        leaf_index: decoded.leaf_index,
        total_leaves: decoded.total_leaves,
        hashes: decoded.hashes.clone(),
        directions: decoded.directions.clone(),
    };

    verify_inclusion_proof_checked(&leaf, &mmr_proof, &decoded.expected_root).map_err(|err| {
        match err {
            MmrError::ProofSizeLimitExceeded { .. } => error!(ArkheVerifyError::ProofTooLarge),
            MmrError::RootMismatch => error!(ArkheVerifyError::InvalidInclusionProof),
            MmrError::EmptyTree
            | MmrError::IndexOutOfBounds { .. }
            | MmrError::InvalidConsistencyRange { .. }
            | MmrError::InvalidProfile { .. }
            | MmrError::MismatchedProofShape { .. }
            | MmrError::InvalidDirection { .. }
            | MmrError::InvalidPeakIndex { .. }
            | MmrError::IntegerOverflow => error!(ArkheVerifyError::MalformedProof),
        }
    })?;

    Ok(decoded)
}

#[program]
pub mod arkhe_verify {
    use super::*;

    /// Posts or updates the latest authorized `AKG-MMR-v2` root checkpoint PDA.
    ///
    /// On first invocation, the signing `authority` becomes the configured checkpoint
    /// authority. Subsequent updates are strictly restricted to that same `authority`
    /// and must maintain a non-decreasing `leaf_count`.
    pub fn post_mmr_root(ctx: Context<PostMmrRoot>, root: [u8; 32], leaf_count: u64) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        let signer_key = ctx.accounts.authority.key();

        validate_mmr_root_update(
            checkpoint.authority,
            checkpoint.leaf_count,
            signer_key,
            root,
            leaf_count,
        )?;

        if checkpoint.authority == Pubkey::default() {
            checkpoint.authority = signer_key;
            checkpoint.bump = ctx.bumps.checkpoint;
        }

        let slot = Clock::get()?.slot;
        checkpoint.root = root;
        checkpoint.leaf_count = leaf_count;
        checkpoint.updated_at_slot = slot;

        emit!(MmrRootPostedEvent {
            authority: signer_key,
            root,
            leaf_count,
            slot,
        });

        Ok(())
    }

    /// Settles a SOL royalty payment from `payer` to `recipient` via System Program CPI
    /// and emits a verifiable `RoyaltySettledEvent` bound to the work's 32-byte BLAKE3
    /// `record_hash`.
    pub fn settle_royalty(
        ctx: Context<SettleRoyalty>,
        record_hash: [u8; 32],
        amount: u64,
    ) -> Result<()> {
        let recipient_key = ctx.accounts.recipient.key();
        validate_royalty_settlement(record_hash, amount, recipient_key)?;

        let cpi_ctx = CpiContext::new(
            ctx.accounts.system_program.to_account_info(),
            Transfer {
                from: ctx.accounts.payer.to_account_info(),
                to: ctx.accounts.recipient.to_account_info(),
            },
        );
        system_program::transfer(cpi_ctx, amount)?;

        let slot = Clock::get()?.slot;
        emit!(RoyaltySettledEvent {
            record_hash,
            payer: ctx.accounts.payer.key(),
            recipient: recipient_key,
            amount,
            slot,
        });

        Ok(())
    }

    /// Anchors a 32-byte BLAKE3 work digest and its C2PA metadata URI into a deterministic PDA.
    pub fn anchor_record(
        ctx: Context<AnchorRecord>,
        record_hash: Vec<u8>,
        metadata_uri: String,
    ) -> Result<()> {
        require!(
            record_hash.len() == RECORD_HASH_LEN,
            ArkheVerifyError::InvalidRecordHashLength
        );
        require!(
            !metadata_uri.trim().is_empty(),
            ArkheVerifyError::EmptyMetadataUri
        );
        require!(
            metadata_uri.len() <= MAX_METADATA_URI_LEN,
            ArkheVerifyError::MetadataUriTooLong
        );

        let work = &mut ctx.accounts.work;
        work.authority = ctx.accounts.authority.key();
        work.record_hash = record_hash.clone();
        work.metadata_uri = metadata_uri.clone();
        work.bump = ctx.bumps.work;

        emit!(AnchorRecordEvent {
            work: work.key(),
            authority: work.authority,
            record_hash,
            metadata_uri,
            bump: work.bump,
        });

        Ok(())
    }

    /// Verifies a Borsh-serialized `AKG-MMR-v2` BLAKE3 inclusion proof against an anchored `Work` PDA.
    pub fn verify_inclusion(
        ctx: Context<VerifyInclusion>,
        record_hash: Vec<u8>,
        proof: Vec<u8>,
    ) -> Result<()> {
        require!(
            record_hash.len() == RECORD_HASH_LEN,
            ArkheVerifyError::InvalidRecordHashLength
        );
        require!(
            ctx.accounts.work.record_hash == record_hash,
            ArkheVerifyError::RecordHashMismatch
        );

        let decoded = verify_serialized_inclusion_proof(&ctx.accounts.work.record_hash, &proof)?;

        emit!(VerifyInclusionEvent {
            work: ctx.accounts.work.key(),
            verifier: ctx.accounts.authority.key(),
            record_hash,
            expected_root: decoded.expected_root,
            leaf_index: decoded.leaf_index,
            total_leaves: decoded.total_leaves,
        });

        Ok(())
    }

    /// Settles a SOL royalty payment via System Program CPI to an anchored `Work` PDA authority.
    pub fn settle_work_royalty(ctx: Context<SettleWorkRoyalty>, amount: u64) -> Result<()> {
        require!(amount > 0, ArkheVerifyError::InvalidRoyaltyAmount);

        let cpi_ctx = CpiContext::new(
            ctx.accounts.system_program.to_account_info(),
            Transfer {
                from: ctx.accounts.payer.to_account_info(),
                to: ctx.accounts.recipient.to_account_info(),
            },
        );
        system_program::transfer(cpi_ctx, amount)?;

        emit!(WorkRoyaltySettledEvent {
            work: ctx.accounts.work.key(),
            payer: ctx.accounts.payer.key(),
            recipient: ctx.accounts.recipient.key(),
            amount,
        });

        Ok(())
    }
}

#[derive(Accounts)]
pub struct PostMmrRoot<'info> {
    #[account(
        init_if_needed,
        payer = authority,
        space = 8 + MmrRootCheckpoint::INIT_SPACE,
        seeds = [MMR_ROOT_SEED],
        bump
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct SettleRoyalty<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(mut)]
    pub recipient: SystemAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(record_hash: Vec<u8>)]
pub struct AnchorRecord<'info> {
    #[account(
        init,
        payer = authority,
        space = Work::SPACE,
        seeds = [WORK_SEED, record_hash.as_slice()],
        bump
    )]
    pub work: Account<'info, Work>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(record_hash: Vec<u8>)]
pub struct VerifyInclusion<'info> {
    #[account(
        mut,
        seeds = [WORK_SEED, record_hash.as_slice()],
        bump = work.bump,
        constraint = work.record_hash == record_hash @ ArkheVerifyError::RecordHashMismatch
    )]
    pub work: Account<'info, Work>,
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct SettleWorkRoyalty<'info> {
    #[account(
        mut,
        seeds = [WORK_SEED, work.record_hash.as_slice()],
        bump = work.bump
    )]
    pub work: Account<'info, Work>,
    #[account(mut)]
    pub payer: Signer<'info>,
    /// CHECK: Constrained to match `work.authority` before System Program CPI transfer.
    #[account(
        mut,
        constraint = recipient.key() == work.authority @ ArkheVerifyError::UnauthorizedRecipient
    )]
    pub recipient: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

/// On-chain `AKG-MMR-v2` root checkpoint used by client-side WASM verifiers.
#[account]
#[derive(InitSpace)]
pub struct MmrRootCheckpoint {
    pub authority: Pubkey,
    pub root: [u8; 32],
    pub leaf_count: u64,
    pub updated_at_slot: u64,
    pub bump: u8,
}

#[account]
pub struct Work {
    pub authority: Pubkey,
    pub record_hash: Vec<u8>,
    pub metadata_uri: String,
    pub bump: u8,
}

impl Work {
    /// Deterministic rent-exempt account size:
    /// 8-byte discriminator + 32-byte Pubkey + (4 + 32) record_hash + (4 + 200) metadata_uri + 1-byte bump.
    pub const SPACE: usize = 8 + 32 + (4 + RECORD_HASH_LEN) + (4 + MAX_METADATA_URI_LEN) + 1;
}

#[event]
pub struct MmrRootPostedEvent {
    pub authority: Pubkey,
    pub root: [u8; 32],
    pub leaf_count: u64,
    pub slot: u64,
}

#[event]
pub struct RoyaltySettledEvent {
    pub record_hash: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub slot: u64,
}

#[event]
pub struct AnchorRecordEvent {
    pub work: Pubkey,
    pub authority: Pubkey,
    pub record_hash: Vec<u8>,
    pub metadata_uri: String,
    pub bump: u8,
}

#[event]
pub struct VerifyInclusionEvent {
    pub work: Pubkey,
    pub verifier: Pubkey,
    pub record_hash: Vec<u8>,
    pub expected_root: [u8; 32],
    pub leaf_index: u64,
    pub total_leaves: u64,
}

#[event]
pub struct WorkRoyaltySettledEvent {
    pub work: Pubkey,
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
}

#[error_code]
pub enum ArkheVerifyError {
    #[msg("Apenas a autoridade configurada pode atualizar o checkpoint MMR.")]
    UnauthorizedRootAuthority,
    #[msg("Raiz MMR inválida: o resumo BLAKE3 de 32 bytes não pode ser nulo.")]
    InvalidMmrRoot,
    #[msg("Contagem de folhas MMR deve ser maior que zero.")]
    InvalidLeafCount,
    #[msg("Contagem de folhas MMR não pode regredir em relação ao checkpoint atual.")]
    NonMonotonicLeafCount,
    #[msg("O valor do royalty deve ser maior que zero lamports.")]
    ZeroRoyaltyAmount,
    #[msg("Resumo BLAKE3 da obra inválido: não pode ser nulo.")]
    InvalidRecordHash,
    #[msg("Destinatário de royalty inválido.")]
    InvalidRecipient,
    #[msg("Record hash must be exactly 32 bytes (BLAKE3 digest).")]
    InvalidRecordHashLength,
    #[msg("Metadata URI must not be empty.")]
    EmptyMetadataUri,
    #[msg("Metadata URI exceeds the maximum allowed 200 UTF-8 bytes.")]
    MetadataUriTooLong,
    #[msg("Submitted record hash does not match the anchored Work account.")]
    RecordHashMismatch,
    #[msg("Inclusion proof payload must not be empty.")]
    EmptyProof,
    #[msg("Inclusion proof payload is malformed or structurally invalid.")]
    MalformedProof,
    #[msg("Inclusion proof exceeds maximum allowed depth or byte size.")]
    ProofTooLarge,
    #[msg("AKG-MMR-v2 inclusion proof root does not match expected root.")]
    InvalidInclusionProof,
    #[msg("Royalty settlement amount must be greater than zero.")]
    InvalidRoyaltyAmount,
    #[msg("Royalty recipient must match the anchored Work authority.")]
    UnauthorizedRecipient,
}

#[cfg(test)]
mod tests {
    use super::*;
    use anchor_lang::{AccountDeserialize, AccountSerialize, InstructionData};
    use arkhe_mmr::Mmr;

    fn serialize_proof(proof: &SerializedInclusionProof) -> Vec<u8> {
        let mut out = Vec::new();
        proof.serialize(&mut out).expect("proof serialization");
        out
    }

    #[test]
    fn program_id_and_checkpoint_layout_match_contract() {
        assert_eq!(
            crate::ID.to_string(),
            "HBxaicQQ4hEUXbv4ScagBe7a9prUPUP9FpWLm2pfru5X"
        );
        // 32 (authority) + 32 (root) + 8 (leaf_count) + 8 (updated_at_slot) + 1 (bump)
        assert_eq!(MmrRootCheckpoint::INIT_SPACE, 81);

        let (pda, bump) = Pubkey::find_program_address(&[MMR_ROOT_SEED], &crate::ID);
        assert_ne!(pda, Pubkey::default());

        let checkpoint = MmrRootCheckpoint {
            authority: Pubkey::new_unique(),
            root: [0x42u8; 32],
            leaf_count: 7,
            updated_at_slot: 123_456,
            bump,
        };
        let mut buf = Vec::new();
        checkpoint.try_serialize(&mut buf).unwrap();
        assert_eq!(buf.len(), 8 + MmrRootCheckpoint::INIT_SPACE);

        let mut slice: &[u8] = &buf;
        let decoded = MmrRootCheckpoint::try_deserialize(&mut slice).unwrap();
        assert_eq!(decoded.authority, checkpoint.authority);
        assert_eq!(decoded.root, checkpoint.root);
        assert_eq!(decoded.leaf_count, 7);
        assert_eq!(decoded.updated_at_slot, 123_456);
        assert_eq!(decoded.bump, bump);
    }

    #[test]
    fn post_mmr_root_enforces_authority_and_monotonicity() {
        let authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();
        let root_v1 = [0x11u8; 32];
        let root_v2 = [0x22u8; 32];

        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 1).is_ok());
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, [0u8; 32], 1).is_err());
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 0).is_err());
        assert!(validate_mmr_root_update(authority, 1, attacker, root_v2, 2).is_err());
        assert!(validate_mmr_root_update(authority, 1, authority, root_v2, 5).is_ok());
        assert!(validate_mmr_root_update(authority, 5, authority, root_v2, 4).is_err());
    }

    #[test]
    fn settle_royalty_enforces_amount_hash_and_recipient() {
        let recipient = Pubkey::new_unique();
        let record_hash = [0xabu8; 32];

        assert!(validate_royalty_settlement(record_hash, 100_000_000, recipient).is_ok());
        assert!(validate_royalty_settlement(record_hash, 0, recipient).is_err());
        assert!(validate_royalty_settlement([0u8; 32], 100_000, recipient).is_err());
        assert!(validate_royalty_settlement(record_hash, 100_000, Pubkey::default()).is_err());
        assert!(validate_royalty_settlement(record_hash, 100_000, system_program::ID).is_err());
        assert!(validate_royalty_settlement(record_hash, 100_000, crate::ID).is_err());
    }

    #[test]
    fn instruction_data_encoding_matches_frontend_wire_format() {
        let post_data = crate::instruction::PostMmrRoot {
            root: [0x11u8; 32],
            leaf_count: 9,
        }
        .data();
        assert_eq!(post_data.len(), 48);

        let settle_data = crate::instruction::SettleRoyalty {
            record_hash: [0x22u8; 32],
            amount: 50_000_000,
        }
        .data();
        assert_eq!(settle_data.len(), 48);
    }

    #[test]
    fn work_space_matches_exact_borsh_max_size() {
        assert_eq!(Work::SPACE, 8 + 32 + 36 + 204 + 1);
        assert_eq!(Work::SPACE, 281);
    }

    #[test]
    fn verifies_valid_akg_mmr_v2_inclusion_proof() {
        let leaves: Vec<[u8; 32]> = (1u8..=4)
            .map(|b| {
                let mut h = [0u8; 32];
                h[31] = b;
                h
            })
            .collect();
        let mmr = Mmr::from_leaves(&leaves);
        let root = mmr.root();
        let proof = mmr.generate_proof(2).expect("generate proof");

        let payload = SerializedInclusionProof {
            expected_root: root,
            leaf_index: proof.leaf_index,
            total_leaves: proof.total_leaves,
            hashes: proof.hashes,
            directions: proof.directions,
        };
        let encoded = serialize_proof(&payload);
        let verified = verify_serialized_inclusion_proof(&leaves[2], &encoded);
        assert!(verified.is_ok());
        assert_eq!(verified.unwrap().expected_root, root);
    }

    #[test]
    fn rejects_empty_malformed_and_tampered_proofs() {
        let mut leaf = [0u8; 32];
        leaf[31] = 1;
        let mmr = Mmr::from_leaves(&[leaf]);
        let root = mmr.root();
        let proof = mmr.generate_proof(0).expect("generate proof");

        assert!(verify_serialized_inclusion_proof(&leaf, &[]).is_err());
        assert!(verify_serialized_inclusion_proof(&leaf, &[0]).is_err());

        let mut bad_root = root;
        bad_root[0] ^= 0xff;
        let tampered = SerializedInclusionProof {
            expected_root: bad_root,
            leaf_index: proof.leaf_index,
            total_leaves: proof.total_leaves,
            hashes: proof.hashes,
            directions: proof.directions,
        };
        let encoded = serialize_proof(&tampered);
        assert!(verify_serialized_inclusion_proof(&leaf, &encoded).is_err());
    }

    #[test]
    fn rejects_oversized_proof_depth() {
        let leaf = [7u8; 32];
        let oversized = SerializedInclusionProof {
            expected_root: [0u8; 32],
            leaf_index: 0,
            total_leaves: 1,
            hashes: vec![[0u8; 32]; MAX_INCLUSION_PROOF_HASHES + 1],
            directions: vec!["right".to_string(); MAX_INCLUSION_PROOF_HASHES + 1],
        };
        let encoded = serialize_proof(&oversized);
        assert!(verify_serialized_inclusion_proof(&leaf, &encoded).is_err());
    }
}
