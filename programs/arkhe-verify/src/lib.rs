use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, System, Transfer};
use arkhe_mmr::{
    verify_inclusion_proof_checked, InclusionProof, MmrError, MAX_INCLUSION_PROOF_HASHES,
    PROFILE_ID,
};

declare_id!("HBxaicQQ4hEUXbv4ScagBe7a9prUPUP9FpWLm2pfru5X");

/// Seed prefix for deterministic `Work` PDAs: `seeds = [b"work", record_hash]`.
pub const WORK_SEED: &[u8] = b"work";

/// Required byte length of a BLAKE3 record hash.
pub const RECORD_HASH_LEN: usize = 32;

/// Maximum UTF-8 byte length for a `Work` metadata URI.
pub const MAX_METADATA_URI_LEN: usize = 200;

/// Maximum raw byte length accepted for a serialized inclusion proof payload.
pub const MAX_PROOF_BYTES: usize = 16_384;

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

    /// Settles a SOL royalty payment via System Program CPI to the anchored `Work` authority.
    pub fn settle_royalty(ctx: Context<SettleRoyalty>, amount: u64) -> Result<()> {
        require!(amount > 0, ArkheVerifyError::InvalidRoyaltyAmount);

        let cpi_ctx = CpiContext::new(
            ctx.accounts.system_program.to_account_info(),
            Transfer {
                from: ctx.accounts.payer.to_account_info(),
                to: ctx.accounts.recipient.to_account_info(),
            },
        );
        system_program::transfer(cpi_ctx, amount)?;

        emit!(RoyaltySettledEvent {
            work: ctx.accounts.work.key(),
            payer: ctx.accounts.payer.key(),
            recipient: ctx.accounts.recipient.key(),
            amount,
        });

        Ok(())
    }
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
pub struct SettleRoyalty<'info> {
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
pub struct RoyaltySettledEvent {
    pub work: Pubkey,
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
}

#[error_code]
pub enum ArkheVerifyError {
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
    use arkhe_mmr::Mmr;

    fn serialize_proof(proof: &SerializedInclusionProof) -> Vec<u8> {
        let mut out = Vec::new();
        proof.serialize(&mut out).expect("proof serialization");
        out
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
