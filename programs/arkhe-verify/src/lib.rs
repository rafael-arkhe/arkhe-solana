#![allow(unexpected_cfgs)]

use anchor_lang::prelude::*;
use anchor_lang::system_program;

use crate::program::ArkheVerify;

declare_id!("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY");

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// PDA seed prefix for anchored `Work` accounts: `[b"work", record_hash]`.
pub const WORK_SEED: &[u8] = b"work";

/// PDA seed prefix for `RoyaltyReceipt` accounts: `[b"receipt", record_hash, settlement_id]`.
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Maximum UTF-8 byte length allowed for `Work::metadata_uri`.
pub const MAX_METADATA_URI_LEN: usize = 200;

/// Validates that `program_data` matches the program's `ProgramData` account and that
/// `signer` matches the configured BPF Upgradeable Loader `upgrade_authority_address`.
pub fn validate_upgrade_authority(
    expected_program_data: Option<Pubkey>,
    provided_program_data: Pubkey,
    upgrade_authority: Option<Pubkey>,
    signer: Pubkey,
) -> Result<()> {
    require!(
        expected_program_data == Some(provided_program_data),
        ArkheError::InvalidProgramData
    );
    require!(
        upgrade_authority == Some(signer),
        ArkheError::UnauthorizedUpgradeAuthority
    );
    Ok(())
}

/// Validates inputs and authority rules for an MMR root checkpoint update.
pub fn validate_mmr_root_update(
    existing_authority: Pubkey,
    existing_leaf_count: u64,
    signer: Pubkey,
    root: [u8; 32],
    leaf_count: u64,
) -> Result<()> {
    require_keys_neq!(
        existing_authority,
        Pubkey::default(),
        ArkheError::UnauthorizedRootAuthority
    );
    require_keys_eq!(
        existing_authority,
        signer,
        ArkheError::UnauthorizedRootAuthority
    );
    require!(root != [0u8; 32], ArkheError::InvalidMmrRoot);
    require!(leaf_count > 0, ArkheError::InvalidLeafCount);
    require!(
        leaf_count >= existing_leaf_count,
        ArkheError::NonMonotonicLeafCount
    );
    Ok(())
}

/// Validates inputs for proposing a new checkpoint authority.
pub fn validate_authority_proposal(
    current_authority: Pubkey,
    signer: Pubkey,
    new_authority: Pubkey,
) -> Result<()> {
    require_keys_eq!(
        current_authority,
        signer,
        ArkheError::UnauthorizedRootAuthority
    );
    require_keys_neq!(
        new_authority,
        Pubkey::default(),
        ArkheError::InvalidPendingAuthority
    );
    require_keys_neq!(
        new_authority,
        current_authority,
        ArkheError::InvalidPendingAuthority
    );
    Ok(())
}

/// Validates inputs for accepting a pending checkpoint authority transfer.
pub fn validate_authority_acceptance(pending_authority: Pubkey, signer: Pubkey) -> Result<()> {
    require_keys_neq!(
        pending_authority,
        Pubkey::default(),
        ArkheError::NoPendingAuthority
    );
    require_keys_eq!(
        pending_authority,
        signer,
        ArkheError::UnauthorizedPendingAuthority
    );
    Ok(())
}

/// Validates inputs for anchoring a `Work` PDA on-chain.
pub fn validate_anchor_record(record_hash: [u8; 32], metadata_uri: &str) -> Result<String> {
    require!(record_hash != [0u8; 32], ArkheError::InvalidRecordHash);
    require!(
        metadata_uri.len() <= MAX_METADATA_URI_LEN,
        ArkheError::MetadataUriTooLong
    );
    let trimmed = metadata_uri.trim();
    require!(!trimmed.is_empty(), ArkheError::EmptyMetadataUri);
    require!(
        !trimmed.chars().any(|c| c.is_control()),
        ArkheError::InvalidMetadataUri
    );
    Ok(trimmed.to_string())
}

/// Validates inputs and recipient constraints for a SOL royalty settlement.
pub fn validate_royalty_settlement(
    record_hash: [u8; 32],
    settlement_id: [u8; 32],
    amount: u64,
    recipient: Pubkey,
    work_authority: Pubkey,
) -> Result<()> {
    require!(amount > 0, ArkheError::ZeroRoyaltyAmount);
    require!(record_hash != [0u8; 32], ArkheError::InvalidRecordHash);
    require!(settlement_id != [0u8; 32], ArkheError::InvalidSettlementId);
    require_keys_neq!(recipient, Pubkey::default(), ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, system_program::ID, ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, crate::ID, ArkheError::InvalidRecipient);
    require_keys_eq!(recipient, work_authority, ArkheError::UnauthorizedRecipient);
    Ok(())
}

#[program]
pub mod arkhe_verify {
    use super::*;

    /// Initializes the singleton `MmrRootCheckpoint` PDA.
    ///
    /// Strictly restricted to the `arkhe_verify` program's BPF Upgradeable Loader
    /// `upgrade_authority_address`.
    pub fn initialize_checkpoint(ctx: Context<InitializeCheckpoint>) -> Result<()> {
        let authority_key = ctx.accounts.authority.key();
        validate_upgrade_authority(
            ctx.accounts.program.programdata_address()?,
            ctx.accounts.program_data.key(),
            ctx.accounts.program_data.upgrade_authority_address,
            authority_key,
        )?;

        let slot = Clock::get()?.slot;
        let checkpoint = &mut ctx.accounts.checkpoint;
        checkpoint.authority = authority_key;
        checkpoint.pending_authority = Pubkey::default();
        checkpoint.root = [0u8; 32];
        checkpoint.leaf_count = 0;
        checkpoint.updated_at_slot = slot;
        checkpoint.bump = ctx.bumps.checkpoint;

        emit!(CheckpointInitializedEvent {
            authority: authority_key,
            slot,
        });

        Ok(())
    }

    /// Proposes a new `pending_authority` for the `MmrRootCheckpoint` PDA.
    ///
    /// Must be signed by the active `checkpoint.authority`. Ownership does not transfer
    /// until the proposed key confirms by invoking `accept_authority`.
    pub fn propose_authority(ctx: Context<ProposeAuthority>, new_authority: Pubkey) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        let signer_key = ctx.accounts.authority.key();

        validate_authority_proposal(checkpoint.authority, signer_key, new_authority)?;

        let slot = Clock::get()?.slot;
        checkpoint.pending_authority = new_authority;
        checkpoint.updated_at_slot = slot;

        emit!(AuthorityProposedEvent {
            current_authority: signer_key,
            pending_authority: new_authority,
            slot,
        });

        Ok(())
    }

    /// Completes the two-step authority rotation by transferring `checkpoint.authority`
    /// to the signing `pending_authority` and clearing `pending_authority`.
    pub fn accept_authority(ctx: Context<AcceptAuthority>) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        let new_authority_key = ctx.accounts.new_authority.key();

        validate_authority_acceptance(checkpoint.pending_authority, new_authority_key)?;

        let previous_authority = checkpoint.authority;
        let slot = Clock::get()?.slot;
        checkpoint.authority = new_authority_key;
        checkpoint.pending_authority = Pubkey::default();
        checkpoint.updated_at_slot = slot;

        emit!(AuthorityAcceptedEvent {
            previous_authority,
            new_authority: new_authority_key,
            slot,
        });

        Ok(())
    }

    /// Updates the latest authorized `AKG-MMR-v2` root checkpoint PDA.
    ///
    /// Requires `MmrRootCheckpoint` to be initialized beforehand via `initialize_checkpoint`,
    /// restricts updates to `checkpoint.authority`, and enforces a non-decreasing `leaf_count`.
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

    /// Anchors a 32-byte BLAKE3 work `record_hash` and C2PA `metadata_uri` into a
    /// deterministic `Work` PDA bound to the signing creator `authority`.
    pub fn anchor_record(
        ctx: Context<AnchorRecord>,
        record_hash: [u8; 32],
        metadata_uri: String,
    ) -> Result<()> {
        let normalized_uri = validate_anchor_record(record_hash, &metadata_uri)?;
        let authority_key = ctx.accounts.authority.key();
        let slot = Clock::get()?.slot;

        let work = &mut ctx.accounts.work;
        work.authority = authority_key;
        work.record_hash = record_hash;
        work.metadata_uri = normalized_uri.clone();
        work.anchored_at_slot = slot;
        work.bump = ctx.bumps.work;

        emit!(WorkAnchoredEvent {
            authority: authority_key,
            record_hash,
            metadata_uri: normalized_uri,
            slot,
        });

        Ok(())
    }

    /// Settles a SOL royalty payment from `payer` to `work.authority` via System Program CPI,
    /// writes a unique `RoyaltyReceipt` PDA to prevent replay, and emits `RoyaltySettledEvent`.
    pub fn settle_royalty(
        ctx: Context<SettleRoyalty>,
        record_hash: [u8; 32],
        settlement_id: [u8; 32],
        amount: u64,
    ) -> Result<()> {
        let recipient_key = ctx.accounts.recipient.key();
        let work_authority = ctx.accounts.work.authority;
        validate_royalty_settlement(
            record_hash,
            settlement_id,
            amount,
            recipient_key,
            work_authority,
        )?;

        let cpi_ctx = CpiContext::new(
            ctx.accounts.system_program.to_account_info(),
            system_program::Transfer {
                from: ctx.accounts.payer.to_account_info(),
                to: ctx.accounts.recipient.to_account_info(),
            },
        );
        system_program::transfer(cpi_ctx, amount)?;

        let slot = Clock::get()?.slot;
        let receipt = &mut ctx.accounts.receipt;
        receipt.record_hash = record_hash;
        receipt.settlement_id = settlement_id;
        receipt.payer = ctx.accounts.payer.key();
        receipt.recipient = recipient_key;
        receipt.amount = amount;
        receipt.settled_at_slot = slot;
        receipt.bump = ctx.bumps.receipt;

        emit!(RoyaltySettledEvent {
            record_hash,
            settlement_id,
            payer: receipt.payer,
            recipient: recipient_key,
            amount,
            slot,
        });

        Ok(())
    }
}

#[derive(Accounts)]
pub struct InitializeCheckpoint<'info> {
    #[account(
        init,
        payer = authority,
        space = 8 + MmrRootCheckpoint::INIT_SPACE,
        seeds = [MMR_ROOT_SEED],
        bump
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        constraint = program.programdata_address()? == Some(program_data.key()) @ ArkheError::InvalidProgramData
    )]
    pub program: Program<'info, ArkheVerify>,
    #[account(
        constraint = program_data.upgrade_authority_address == Some(authority.key()) @ ArkheError::UnauthorizedUpgradeAuthority
    )]
    pub program_data: Account<'info, ProgramData>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct ProposeAuthority<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
        has_one = authority @ ArkheError::UnauthorizedRootAuthority,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct AcceptAuthority<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
        constraint = checkpoint.pending_authority != Pubkey::default() @ ArkheError::NoPendingAuthority,
        constraint = checkpoint.pending_authority == new_authority.key() @ ArkheError::UnauthorizedPendingAuthority,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub new_authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct PostMmrRoot<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
        has_one = authority @ ArkheError::UnauthorizedRootAuthority,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
#[instruction(record_hash: [u8; 32])]
pub struct AnchorRecord<'info> {
    #[account(
        init,
        payer = authority,
        space = 8 + Work::INIT_SPACE,
        seeds = [WORK_SEED, record_hash.as_ref()],
        bump
    )]
    pub work: Account<'info, Work>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(record_hash: [u8; 32], settlement_id: [u8; 32])]
pub struct SettleRoyalty<'info> {
    #[account(
        seeds = [WORK_SEED, record_hash.as_ref()],
        bump = work.bump,
        constraint = work.record_hash == record_hash @ ArkheError::InvalidRecordHash,
    )]
    pub work: Account<'info, Work>,
    #[account(
        init,
        payer = payer,
        space = 8 + RoyaltyReceipt::INIT_SPACE,
        seeds = [RECEIPT_SEED, record_hash.as_ref(), settlement_id.as_ref()],
        bump
    )]
    pub receipt: Account<'info, RoyaltyReceipt>,
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(
        mut,
        constraint = recipient.key() == work.authority @ ArkheError::UnauthorizedRecipient,
    )]
    pub recipient: SystemAccount<'info>,
    pub system_program: Program<'info, System>,
}

/// On-chain `AKG-MMR-v2` root checkpoint used by client-side WASM verifiers.
#[account]
#[derive(InitSpace)]
pub struct MmrRootCheckpoint {
    pub authority: Pubkey,
    pub pending_authority: Pubkey,
    pub root: [u8; 32],
    pub leaf_count: u64,
    pub updated_at_slot: u64,
    pub bump: u8,
}

/// Deterministic on-chain provenance record binding a BLAKE3 work hash to its creator wallet.
#[account]
#[derive(InitSpace)]
pub struct Work {
    pub authority: Pubkey,
    pub record_hash: [u8; 32],
    #[max_len(MAX_METADATA_URI_LEN)]
    pub metadata_uri: String,
    pub anchored_at_slot: u64,
    pub bump: u8,
}

/// Deterministic settlement receipt PDA preventing duplicate royalty payouts per `(record_hash, settlement_id)`.
#[account]
#[derive(InitSpace)]
pub struct RoyaltyReceipt {
    pub record_hash: [u8; 32],
    pub settlement_id: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub settled_at_slot: u64,
    pub bump: u8,
}

#[event]
pub struct CheckpointInitializedEvent {
    pub authority: Pubkey,
    pub slot: u64,
}

#[event]
pub struct AuthorityProposedEvent {
    pub current_authority: Pubkey,
    pub pending_authority: Pubkey,
    pub slot: u64,
}

#[event]
pub struct AuthorityAcceptedEvent {
    pub previous_authority: Pubkey,
    pub new_authority: Pubkey,
    pub slot: u64,
}

#[event]
pub struct MmrRootPostedEvent {
    pub authority: Pubkey,
    pub root: [u8; 32],
    pub leaf_count: u64,
    pub slot: u64,
}

#[event]
pub struct WorkAnchoredEvent {
    pub authority: Pubkey,
    pub record_hash: [u8; 32],
    pub metadata_uri: String,
    pub slot: u64,
}

#[event]
pub struct RoyaltySettledEvent {
    pub record_hash: [u8; 32],
    pub settlement_id: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub slot: u64,
}

#[error_code]
pub enum ArkheError {
    #[msg("Apenas a autoridade configurada pode atualizar o checkpoint MMR.")]
    UnauthorizedRootAuthority,
    #[msg("Apenas a autoridade de atualização do programa pode inicializar o checkpoint MMR.")]
    UnauthorizedUpgradeAuthority,
    #[msg("Conta ProgramData inválida para o programa arkhe_verify.")]
    InvalidProgramData,
    #[msg("Nova autoridade pendente inválida para rotação do checkpoint MMR.")]
    InvalidPendingAuthority,
    #[msg("Nenhuma autoridade pendente foi proposta para este checkpoint MMR.")]
    NoPendingAuthority,
    #[msg("Apenas a autoridade pendente proposta pode aceitar a transferência.")]
    UnauthorizedPendingAuthority,
    #[msg("Raiz MMR inválida: o resumo BLAKE3 de 32 bytes não pode ser nulo.")]
    InvalidMmrRoot,
    #[msg("Contagem de folhas MMR deve ser maior que zero.")]
    InvalidLeafCount,
    #[msg("Contagem de folhas MMR não pode regredir em relação ao checkpoint atual.")]
    NonMonotonicLeafCount,
    #[msg("A URI de metadados C2PA não pode estar vazia.")]
    EmptyMetadataUri,
    #[msg("A URI de metadados C2PA excede o limite máximo de 200 bytes UTF-8.")]
    MetadataUriTooLong,
    #[msg("A URI de metadados C2PA contém caracteres de controle inválidos.")]
    InvalidMetadataUri,
    #[msg("O valor do royalty deve ser maior que zero lamports.")]
    ZeroRoyaltyAmount,
    #[msg("Resumo BLAKE3 da obra inválido: não pode ser nulo.")]
    InvalidRecordHash,
    #[msg("Identificador de liquidação inválido: não pode ser nulo.")]
    InvalidSettlementId,
    #[msg("Destinatário de royalty inválido.")]
    InvalidRecipient,
    #[msg("O destinatário do royalty deve corresponder à autoridade registrada da obra.")]
    UnauthorizedRecipient,
}

#[cfg(test)]
mod tests {
    use super::*;
    use anchor_lang::{AccountDeserialize, AccountSerialize, InstructionData};

    #[test]
    fn program_id_and_account_layouts_match_contract() {
        assert_eq!(
            crate::ID.to_string(),
            "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY"
        );
        // 32 (authority) + 32 (pending_authority) + 32 (root) + 8 (leaf_count) + 8 (updated_at_slot) + 1 (bump)
        assert_eq!(MmrRootCheckpoint::INIT_SPACE, 113);
        // 32 (authority) + 32 (record_hash) + (4 + 200) (metadata_uri) + 8 (anchored_at_slot) + 1 (bump)
        assert_eq!(Work::INIT_SPACE, 277);
        // 32 (record_hash) + 32 (settlement_id) + 32 (payer) + 32 (recipient) + 8 (amount) + 8 (settled_at_slot) + 1 (bump)
        assert_eq!(RoyaltyReceipt::INIT_SPACE, 145);

        let (pda, bump) = Pubkey::find_program_address(&[MMR_ROOT_SEED], &crate::ID);
        assert_ne!(pda, Pubkey::default());

        let checkpoint = MmrRootCheckpoint {
            authority: Pubkey::new_unique(),
            pending_authority: Pubkey::new_unique(),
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
        assert_eq!(decoded.pending_authority, checkpoint.pending_authority);
        assert_eq!(decoded.root, checkpoint.root);
        assert_eq!(decoded.leaf_count, 7);
        assert_eq!(decoded.updated_at_slot, 123_456);
        assert_eq!(decoded.bump, bump);

        let record_hash = [0x12u8; 32];
        let (work_pda, work_bump) =
            Pubkey::find_program_address(&[WORK_SEED, record_hash.as_ref()], &crate::ID);
        assert_ne!(work_pda, Pubkey::default());
        let work = Work {
            authority: Pubkey::new_unique(),
            record_hash,
            metadata_uri: "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi"
                .to_string(),
            anchored_at_slot: 456_789,
            bump: work_bump,
        };
        let mut work_buf = Vec::new();
        work.try_serialize(&mut work_buf).unwrap();
        let mut work_slice: &[u8] = &work_buf;
        let decoded_work = Work::try_deserialize(&mut work_slice).unwrap();
        assert_eq!(decoded_work.authority, work.authority);
        assert_eq!(decoded_work.record_hash, record_hash);
        assert_eq!(decoded_work.metadata_uri, work.metadata_uri);
        assert_eq!(decoded_work.anchored_at_slot, 456_789);
        assert_eq!(decoded_work.bump, work_bump);

        let settlement_id = [0x34u8; 32];
        let (receipt_pda, receipt_bump) = Pubkey::find_program_address(
            &[RECEIPT_SEED, record_hash.as_ref(), settlement_id.as_ref()],
            &crate::ID,
        );
        assert_ne!(receipt_pda, Pubkey::default());
        let receipt = RoyaltyReceipt {
            record_hash,
            settlement_id,
            payer: Pubkey::new_unique(),
            recipient: work.authority,
            amount: 50_000_000,
            settled_at_slot: 456_790,
            bump: receipt_bump,
        };
        let mut receipt_buf = Vec::new();
        receipt.try_serialize(&mut receipt_buf).unwrap();
        assert_eq!(receipt_buf.len(), 8 + RoyaltyReceipt::INIT_SPACE);
        let mut receipt_slice: &[u8] = &receipt_buf;
        let decoded_receipt = RoyaltyReceipt::try_deserialize(&mut receipt_slice).unwrap();
        assert_eq!(decoded_receipt.record_hash, record_hash);
        assert_eq!(decoded_receipt.settlement_id, settlement_id);
        assert_eq!(decoded_receipt.amount, 50_000_000);
        assert_eq!(decoded_receipt.bump, receipt_bump);
    }

    #[test]
    fn initialize_checkpoint_enforces_upgrade_authority() {
        let program_data = Pubkey::new_unique();
        let wrong_program_data = Pubkey::new_unique();
        let upgrade_authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();

        assert!(validate_upgrade_authority(
            Some(program_data),
            program_data,
            Some(upgrade_authority),
            upgrade_authority,
        )
        .is_ok());

        // Non-upgrade-authority signer rejected
        assert!(validate_upgrade_authority(
            Some(program_data),
            program_data,
            Some(upgrade_authority),
            attacker,
        )
        .is_err());

        // Immutable program (no upgrade authority) rejected
        assert!(validate_upgrade_authority(
            Some(program_data),
            program_data,
            None,
            upgrade_authority,
        )
        .is_err());

        // Mismatched ProgramData account rejected
        assert!(validate_upgrade_authority(
            Some(program_data),
            wrong_program_data,
            Some(upgrade_authority),
            upgrade_authority,
        )
        .is_err());
    }

    #[test]
    fn two_step_authority_rotation_rules_are_enforced() {
        let authority = Pubkey::new_unique();
        let new_authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();

        // Only current authority can propose a valid non-default, distinct new authority
        assert!(validate_authority_proposal(authority, authority, new_authority).is_ok());
        assert!(validate_authority_proposal(authority, attacker, new_authority).is_err());
        assert!(validate_authority_proposal(authority, authority, Pubkey::default()).is_err());
        assert!(validate_authority_proposal(authority, authority, authority).is_err());

        // Only the proposed pending_authority can accept
        assert!(validate_authority_acceptance(new_authority, new_authority).is_ok());
        assert!(validate_authority_acceptance(new_authority, attacker).is_err());
        assert!(validate_authority_acceptance(Pubkey::default(), new_authority).is_err());
    }

    #[test]
    fn post_mmr_root_enforces_initialized_authority_and_monotonicity() {
        let authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();
        let root_v1 = [0x11u8; 32];
        let root_v2 = [0x22u8; 32];

        // Uninitialized checkpoint (Pubkey::default()) is rejected
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 1).is_err());

        // First post after initialize_checkpoint succeeds for authorized signer
        assert!(validate_mmr_root_update(authority, 0, authority, root_v1, 1).is_ok());

        // Zero root or zero leaf count fails
        assert!(validate_mmr_root_update(authority, 0, authority, [0u8; 32], 1).is_err());
        assert!(validate_mmr_root_update(authority, 0, authority, root_v1, 0).is_err());

        // Untrusted authority cannot overwrite checkpoint
        assert!(validate_mmr_root_update(authority, 1, attacker, root_v2, 2).is_err());

        // Authorized signer can advance monotonically
        assert!(validate_mmr_root_update(authority, 1, authority, root_v2, 5).is_ok());

        // Leaf count rollback is rejected
        assert!(validate_mmr_root_update(authority, 5, authority, root_v2, 4).is_err());
    }

    #[test]
    fn anchor_record_validates_hash_and_metadata_uri() {
        let record_hash = [0x55u8; 32];
        assert_eq!(
            validate_anchor_record(record_hash, "  ipfs://bafy-valid  ").unwrap(),
            "ipfs://bafy-valid"
        );
        assert!(validate_anchor_record([0u8; 32], "ipfs://bafy-valid").is_err());
        assert!(validate_anchor_record(record_hash, "").is_err());
        assert!(validate_anchor_record(record_hash, "   ").is_err());
        assert!(validate_anchor_record(record_hash, "ipfs://bad\0uri").is_err());
        let oversized = format!("https://arkhe.dev/{}", "a".repeat(MAX_METADATA_URI_LEN));
        assert!(validate_anchor_record(record_hash, &oversized).is_err());
    }

    #[test]
    fn settle_royalty_enforces_amount_hash_settlement_id_and_work_authority() {
        let creator = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();
        let record_hash = [0xabu8; 32];
        let settlement_id = [0xcdu8; 32];

        // Valid settlement passes
        assert!(validate_royalty_settlement(
            record_hash,
            settlement_id,
            100_000_000,
            creator,
            creator
        )
        .is_ok());

        // Recipient mismatch rejected
        assert!(validate_royalty_settlement(
            record_hash,
            settlement_id,
            100_000_000,
            attacker,
            creator
        )
        .is_err());

        // Zero-amount rejected
        assert!(
            validate_royalty_settlement(record_hash, settlement_id, 0, creator, creator).is_err()
        );

        // All-zero record hash or settlement_id rejected
        assert!(
            validate_royalty_settlement([0u8; 32], settlement_id, 100_000, creator, creator)
                .is_err()
        );
        assert!(
            validate_royalty_settlement(record_hash, [0u8; 32], 100_000, creator, creator).is_err()
        );

        // Invalid recipients rejected
        assert!(validate_royalty_settlement(
            record_hash,
            settlement_id,
            100_000,
            Pubkey::default(),
            Pubkey::default()
        )
        .is_err());
        assert!(validate_royalty_settlement(
            record_hash,
            settlement_id,
            100_000,
            system_program::ID,
            system_program::ID
        )
        .is_err());
        assert!(validate_royalty_settlement(
            record_hash,
            settlement_id,
            100_000,
            crate::ID,
            crate::ID
        )
        .is_err());
    }

    #[test]
    fn instruction_data_encoding_matches_frontend_wire_format() {
        let init_data = crate::instruction::InitializeCheckpoint {}.data();
        // 8-byte discriminator
        assert_eq!(init_data.len(), 8);

        let propose_data = crate::instruction::ProposeAuthority {
            new_authority: Pubkey::new_unique(),
        }
        .data();
        // 8-byte discriminator + 32-byte Pubkey
        assert_eq!(propose_data.len(), 40);

        let accept_data = crate::instruction::AcceptAuthority {}.data();
        // 8-byte discriminator
        assert_eq!(accept_data.len(), 8);

        let post_data = crate::instruction::PostMmrRoot {
            root: [0x11u8; 32],
            leaf_count: 9,
        }
        .data();
        // 8-byte discriminator + 32-byte root + 8-byte u64 leaf_count
        assert_eq!(post_data.len(), 48);

        let uri = "ipfs://bafy-test".to_string();
        let anchor_data = crate::instruction::AnchorRecord {
            record_hash: [0x33u8; 32],
            metadata_uri: uri.clone(),
        }
        .data();
        // 8-byte discriminator + 32-byte record_hash + 4-byte len + uri bytes
        assert_eq!(anchor_data.len(), 8 + 32 + 4 + uri.len());

        let settle_data = crate::instruction::SettleRoyalty {
            record_hash: [0x22u8; 32],
            settlement_id: [0x44u8; 32],
            amount: 50_000_000,
        }
        .data();
        // 8-byte discriminator + 32-byte record_hash + 32-byte settlement_id + 8-byte u64 amount
        assert_eq!(settle_data.len(), 80);
    }
}
