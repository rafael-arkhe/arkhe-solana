#![allow(unexpected_cfgs, deprecated)]

use anchor_lang::prelude::*;
use anchor_lang::system_program;

declare_id!("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY");

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// Validates inputs and authority rules for an MMR root checkpoint update.
pub fn validate_mmr_root_update(
    existing_authority: Pubkey,
    existing_leaf_count: u64,
    signer: Pubkey,
    root: [u8; 32],
    leaf_count: u64,
) -> Result<()> {
    require!(root != [0u8; 32], ArkheError::InvalidMmrRoot);
    require!(leaf_count > 0, ArkheError::InvalidLeafCount);

    if existing_authority != Pubkey::default() {
        require_keys_eq!(
            existing_authority,
            signer,
            ArkheError::UnauthorizedRootAuthority
        );
        require!(
            leaf_count >= existing_leaf_count,
            ArkheError::NonMonotonicLeafCount
        );
    }

    Ok(())
}

/// Validates inputs and recipient constraints for a SOL royalty settlement.
pub fn validate_royalty_settlement(
    record_hash: [u8; 32],
    amount: u64,
    recipient: Pubkey,
) -> Result<()> {
    require!(amount > 0, ArkheError::ZeroRoyaltyAmount);
    require!(record_hash != [0u8; 32], ArkheError::InvalidRecordHash);
    require_keys_neq!(recipient, Pubkey::default(), ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, system_program::ID, ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, crate::ID, ArkheError::InvalidRecipient);
    Ok(())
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
            system_program::Transfer {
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

#[error_code]
pub enum ArkheError {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use anchor_lang::{AccountDeserialize, AccountSerialize, InstructionData};

    #[test]
    fn program_id_and_checkpoint_layout_match_contract() {
        assert_eq!(
            crate::ID.to_string(),
            "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY"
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

        // First initialization succeeds for any valid non-zero root and leaf_count > 0
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 1).is_ok());

        // Zero root or zero leaf count fails
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, [0u8; 32], 1).is_err());
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 0).is_err());

        // Untrusted authority cannot overwrite checkpoint
        assert!(validate_mmr_root_update(authority, 1, attacker, root_v2, 2).is_err());

        // Authorized signer can advance monotonically
        assert!(validate_mmr_root_update(authority, 1, authority, root_v2, 5).is_ok());

        // Leaf count rollback is rejected
        assert!(validate_mmr_root_update(authority, 5, authority, root_v2, 4).is_err());
    }

    #[test]
    fn settle_royalty_enforces_amount_hash_and_recipient() {
        let recipient = Pubkey::new_unique();
        let record_hash = [0xabu8; 32];

        // Valid settlement passes
        assert!(validate_royalty_settlement(record_hash, 100_000_000, recipient).is_ok());

        // Zero-amount rejected
        assert!(validate_royalty_settlement(record_hash, 0, recipient).is_err());

        // All-zero record hash rejected
        assert!(validate_royalty_settlement([0u8; 32], 100_000, recipient).is_err());

        // Invalid recipients rejected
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
        // 8-byte discriminator + 32-byte root + 8-byte u64 leaf_count
        assert_eq!(post_data.len(), 48);

        let settle_data = crate::instruction::SettleRoyalty {
            record_hash: [0x22u8; 32],
            amount: 50_000_000,
        }
        .data();
        // 8-byte discriminator + 32-byte record_hash + 8-byte u64 amount
        assert_eq!(settle_data.len(), 48);
    }
}
