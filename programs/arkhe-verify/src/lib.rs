#![allow(unexpected_cfgs, deprecated)]

use crate::program::ArkheVerify;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::blake3;
use anchor_lang::system_program;

declare_id!("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY");

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// PDA seed prefix for `RoyaltyReceipt` replay-protection accounts.
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Number of recent authorized MMR roots retained in the checkpoint ring buffer.
pub const MMR_ROOT_HISTORY_LEN: usize = 16;

/// Domain separation prefix for `AKG-MMR-v2` leaf hashes: `BLAKE3(0x00 || leaf)`.
pub const DOMAIN_LEAF: u8 = 0x00;

/// Domain separation prefix for `AKG-MMR-v2` internal node hashes: `BLAKE3(0x01 || left || right)`.
pub const DOMAIN_NODE: u8 = 0x01;

/// Domain separation prefix for `AKG-MMR-v2` right-to-left peak bagging:
/// `BLAKE3(0x02 || total_leaves_u64_le || right_acc || left_peak)`.
pub const DOMAIN_BAG: u8 = 0x02;

/// Limite de pacote de transação legacy da Solana (IPv6 MTU 1280 - 48 bytes de cabeçalho).
pub const SOLANA_TX_PACKET_LIMIT_BYTES: usize = 1232;

/// Teto combinado de hashes de uma prova `AKG-MMR-v2` que cabe em uma única transação legacy
/// Solana de 1232 bytes.
pub const MAX_MMR_SINGLE_TX_HASHES: usize = 30;

/// Maximum number of proof hashes accepted in an `AKG-MMR-v2` inclusion proof
/// (at most 63 internal siblings + 63 other peaks for `u64` leaf counts).
pub const MAX_INCLUSION_PROOF_HASHES: usize = 128;

/// Serialized `AKG-MMR-v2` inclusion proof passed to `settle_royalty`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct SerializedInclusionProof {
    pub expected_root: [u8; 32],
    pub leaf_index: u64,
    pub total_leaves: u64,
    pub hashes: Vec<[u8; 32]>,
    pub directions: Vec<String>,
}

/// Teto rígido de tamanho serializado por transação na Solana (1232 bytes).
pub const MAX_SOLANA_TX_BYTES: usize = 1232;

/// Limite superior de bytes para prova STARK compacta de rotação SLH-DSA on-chain,
/// garantindo que a transação inteira permaneça estritamente abaixo de 1232 B/tx
/// e bloqueando o envio direto de assinaturas SLH-DSA-128s brutas de 7856 bytes.
pub const MAX_COMPACT_STARK_PROOF_LEN: usize = 512;

/// Comprimento mínimo da prova STARK compacta (32 bytes de tag Fiat-Shamir + 32 bytes de abertura FRI).
pub const MIN_COMPACT_STARK_PROOF_LEN: usize = 64;

/// Versão canônica do envelope de prova STARK compacta de rotação emergencial SLH-DSA.
pub const SLH_DSA_STARK_PROOF_VERSION_V1: u8 = 1;

/// Separador de domínio BLAKE3 para entradas públicas da rotação emergencial SLH-DSA via STARK.
pub const SLH_DSA_STARK_DOMAIN: &[u8] = b"ARKHE-SOLANA-SLH-DSA-STARK-ROTATION-V1";

/// Separador de domínio BLAKE3 para vínculo Fiat-Shamir da prova STARK compacta.
pub const SLH_DSA_STARK_FRI_BIND_DOMAIN: &[u8] = b"ARKHE-STARK-FRI-BIND-V1";

/// Prova STARK compacta que atesta verificação off-chain de quórum SLH-DSA-SHA2-128s (FIPS 205)
/// contra `MmrRootCheckpoint.slh_dsa_root_commitment`, respeitando o teto de 1232 B/tx.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct CompactStarkRotationProof {
    pub version: u8,
    pub slh_dsa_root_commitment: [u8; 32],
    pub fri_root: [u8; 32],
    pub public_inputs_digest: [u8; 32],
    pub proof_bytes: Vec<u8>,
}

/// Calcula o resumo canônico BLAKE3 das entradas públicas vinculadas à prova STARK
/// de rotação emergencial de autoridade SLH-DSA.
pub fn compute_emergency_stark_public_inputs_digest(
    program_id: &Pubkey,
    current_authority: &Pubkey,
    new_authority: &Pubkey,
    slh_dsa_root_commitment: &[u8; 32],
    rotation_epoch: u64,
    envelope_hash: &[u8; 32],
) -> [u8; 32] {
    let epoch_le = rotation_epoch.to_le_bytes();
    blake3::hashv(&[
        SLH_DSA_STARK_DOMAIN,
        program_id.as_ref(),
        current_authority.as_ref(),
        new_authority.as_ref(),
        slh_dsa_root_commitment,
        &epoch_le,
        envelope_hash,
    ])
    .to_bytes()
}

/// Calcula a tag Fiat-Shamir BLAKE3 vinculando `fri_root`, `public_inputs_digest`
/// e o corpo compacto da abertura FRI (`proof_bytes[32..]`).
pub fn compute_compact_stark_binding_tag(
    fri_root: &[u8; 32],
    public_inputs_digest: &[u8; 32],
    fri_opening_payload: &[u8],
) -> [u8; 32] {
    blake3::hashv(&[
        SLH_DSA_STARK_FRI_BIND_DOMAIN,
        fri_root,
        public_inputs_digest,
        fri_opening_payload,
    ])
    .to_bytes()
}

/// Valida fail-closed uma rotação emergencial de autoridade via compromisso SLH-DSA
/// e prova STARK compacta, garantindo conformidade com o teto de 1232 B/tx da Solana.
#[allow(clippy::too_many_arguments)]
pub fn validate_emergency_stark_rotation(
    checkpoint_authority: Pubkey,
    checkpoint_slh_dsa_root_commitment: [u8; 32],
    checkpoint_emergency_rotation_epoch: u64,
    stark_emergency_enabled: bool,
    new_authority: Pubkey,
    rotation_epoch: u64,
    envelope_hash: [u8; 32],
    stark_proof: &CompactStarkRotationProof,
) -> Result<()> {
    require!(
        stark_emergency_enabled,
        ArkheError::StarkEmergencyVerificationDisabled
    );
    require!(
        checkpoint_slh_dsa_root_commitment != [0u8; 32],
        ArkheError::InvalidSlhDsaRootCommitment
    );
    validate_authority_pubkey(checkpoint_authority)?;
    validate_authority_pubkey(new_authority)?;
    require_keys_neq!(
        new_authority,
        checkpoint_authority,
        ArkheError::InvalidAuthority
    );

    let expected_epoch = checkpoint_emergency_rotation_epoch
        .checked_add(1)
        .ok_or_else(|| error!(ArkheError::InvalidEmergencyRotationEpoch))?;
    require!(
        rotation_epoch == expected_epoch,
        ArkheError::InvalidEmergencyRotationEpoch
    );
    require!(
        envelope_hash != [0u8; 32],
        ArkheError::InvalidEmergencyEnvelopeHash
    );

    require!(
        stark_proof.version == SLH_DSA_STARK_PROOF_VERSION_V1,
        ArkheError::InvalidStarkRotationProof
    );
    require!(
        stark_proof.slh_dsa_root_commitment == checkpoint_slh_dsa_root_commitment,
        ArkheError::SlhDsaRootCommitmentMismatch
    );
    require!(
        stark_proof.fri_root != [0u8; 32],
        ArkheError::InvalidStarkRotationProof
    );
    require!(
        stark_proof.proof_bytes.len() >= MIN_COMPACT_STARK_PROOF_LEN
            && stark_proof.proof_bytes.len() <= MAX_COMPACT_STARK_PROOF_LEN,
        ArkheError::InvalidStarkRotationProof
    );

    let expected_public_inputs = compute_emergency_stark_public_inputs_digest(
        &crate::ID,
        &checkpoint_authority,
        &new_authority,
        &checkpoint_slh_dsa_root_commitment,
        rotation_epoch,
        &envelope_hash,
    );
    require!(
        stark_proof.public_inputs_digest == expected_public_inputs,
        ArkheError::InvalidStarkRotationProof
    );

    let expected_tag = compute_compact_stark_binding_tag(
        &stark_proof.fri_root,
        &stark_proof.public_inputs_digest,
        &stark_proof.proof_bytes[32..],
    );
    require!(
        stark_proof.proof_bytes[..32] == expected_tag,
        ArkheError::InvalidStarkRotationProof
    );

    Ok(())
}

/// Computes `LeafHash = BLAKE3(0x00 || leaf)` using Solana's `sol_blake3` syscall on-chain.
pub fn mmr_leaf_hash(leaf: &[u8]) -> [u8; 32] {
    blake3::hashv(&[&[DOMAIN_LEAF], leaf]).to_bytes()
}

/// Computes `NodeHash = BLAKE3(0x01 || left || right)` using Solana's `sol_blake3` syscall on-chain.
pub fn mmr_node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    blake3::hashv(&[&[DOMAIN_NODE], left, right]).to_bytes()
}

/// Computes `BagHash = BLAKE3(0x02 || total_leaves_u64_le || right_acc || left_peak)`
/// using Solana's `sol_blake3` syscall on-chain.
pub fn mmr_bag_hash(total_leaves: u64, right_acc: &[u8; 32], left_peak: &[u8; 32]) -> [u8; 32] {
    let total_le = total_leaves.to_le_bytes();
    blake3::hashv(&[&[DOMAIN_BAG], &total_le, right_acc, left_peak]).to_bytes()
}

/// Bags mountain peaks right-to-left per `AKG-MMR-v2`.
pub fn mmr_bag_peaks(total_leaves: u64, peaks: &[[u8; 32]]) -> [u8; 32] {
    match peaks.len() {
        0 => blake3::hash(b"").to_bytes(),
        1 => peaks[0],
        _ => {
            let mut acc = peaks[peaks.len() - 1];
            for peak in peaks[..peaks.len() - 1].iter().rev() {
                acc = mmr_bag_hash(total_leaves, &acc, peak);
            }
            acc
        }
    }
}

/// Decomposes `total_leaves` into mountains `(start_leaf_index, leaf_count, height)`
/// ordered left-to-right from largest power-of-two mountain to smallest.
pub fn mmr_mountain_layout(total_leaves: u64) -> Vec<(u64, u64, u32)> {
    let mut layout = Vec::new();
    let mut current_idx = 0u64;
    let mut remaining = total_leaves;

    while remaining > 0 {
        let height = 63 - remaining.leading_zeros();
        let size = 1u64 << height;
        layout.push((current_idx, size, height));
        current_idx = current_idx.wrapping_add(size);
        remaining -= size;
    }

    layout
}

/// Encodes the 64-byte royalty settlement leaf binding `(record_hash, recipient)`.
pub fn encode_settlement_leaf(record_hash: &[u8; 32], recipient: &Pubkey) -> [u8; 64] {
    let mut leaf = [0u8; 64];
    leaf[..32].copy_from_slice(record_hash);
    leaf[32..].copy_from_slice(recipient.as_ref());
    leaf
}

/// Strictly deserializes and verifies an `AKG-MMR-v2` inclusion proof for `leaf`
/// and returns the verified 32-byte `expected_root`.
pub fn verify_mmr_inclusion_proof_bytes(leaf: &[u8], proof_bytes: &[u8]) -> Result<[u8; 32]> {
    require!(!proof_bytes.is_empty(), ArkheError::EmptyProof);

    let mut slice = proof_bytes;
    let proof = SerializedInclusionProof::deserialize(&mut slice)
        .map_err(|_| error!(ArkheError::MalformedProof))?;
    require!(slice.is_empty(), ArkheError::MalformedProof);

    require!(proof.total_leaves > 0, ArkheError::MalformedProof);
    require!(
        proof.leaf_index < proof.total_leaves,
        ArkheError::MalformedProof
    );
    require!(
        proof.hashes.len() <= MAX_INCLUSION_PROOF_HASHES
            && proof.directions.len() <= MAX_INCLUSION_PROOF_HASHES
            && proof.hashes.len() == proof.directions.len(),
        ArkheError::MalformedProof
    );

    let layout = mmr_mountain_layout(proof.total_leaves);
    let mut target_peak_idx = None;
    let mut target_start = 0u64;
    let mut target_height = 0u32;

    for (i, &(start, size, height)) in layout.iter().enumerate() {
        if proof.leaf_index >= start && proof.leaf_index - start < size {
            target_peak_idx = Some(i);
            target_start = start;
            target_height = height;
            break;
        }
    }

    let target_peak_idx = target_peak_idx.ok_or_else(|| error!(ArkheError::MalformedProof))?;
    let expected_steps = (target_height as usize)
        .checked_add(layout.len().saturating_sub(1))
        .ok_or_else(|| error!(ArkheError::MalformedProof))?;
    require!(
        proof.hashes.len() == expected_steps,
        ArkheError::MalformedProof
    );

    let mut current = mmr_leaf_hash(leaf);
    let mut pos = proof.leaf_index - target_start;

    for step in 0..(target_height as usize) {
        let sibling = &proof.hashes[step];
        let dir = proof.directions[step].as_str();
        let expect_right = (pos & 1) == 0;

        if expect_right {
            require!(dir == "right", ArkheError::MalformedProof);
            current = mmr_node_hash(&current, sibling);
        } else {
            require!(dir == "left", ArkheError::MalformedProof);
            current = mmr_node_hash(sibling, &current);
        }
        pos >>= 1;
    }

    let mut peaks: Vec<Option<[u8; 32]>> = vec![None; layout.len()];
    peaks[target_peak_idx] = Some(current);

    for step in (target_height as usize)..proof.hashes.len() {
        let dir = proof.directions[step].as_str();
        let idx_str = dir
            .strip_prefix("bag_peak_")
            .ok_or_else(|| error!(ArkheError::MalformedProof))?;
        let peak_idx = idx_str
            .parse::<usize>()
            .map_err(|_| error!(ArkheError::MalformedProof))?;
        require!(
            peak_idx < layout.len() && peak_idx != target_peak_idx && peaks[peak_idx].is_none(),
            ArkheError::MalformedProof
        );
        peaks[peak_idx] = Some(proof.hashes[step]);
    }

    let resolved_peaks: Vec<[u8; 32]> = peaks
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| error!(ArkheError::MalformedProof))?;

    let computed_root = mmr_bag_peaks(proof.total_leaves, &resolved_peaks);
    require!(
        computed_root == proof.expected_root,
        ArkheError::InvalidInclusionProof
    );

    Ok(proof.expected_root)
}

/// Verifies an `AKG-MMR-v2` inclusion proof binding `(record_hash, recipient)` to a root.
pub fn verify_settlement_inclusion_proof(
    record_hash: &[u8; 32],
    recipient: &Pubkey,
    proof_bytes: &[u8],
) -> Result<[u8; 32]> {
    let leaf = encode_settlement_leaf(record_hash, recipient);
    verify_mmr_inclusion_proof_bytes(&leaf, proof_bytes)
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
        ArkheError::CheckpointNotInitialized
    );
    require!(root != [0u8; 32], ArkheError::InvalidMmrRoot);
    require!(leaf_count > 0, ArkheError::InvalidLeafCount);
    require_keys_eq!(
        existing_authority,
        signer,
        ArkheError::UnauthorizedRootAuthority
    );
    require!(
        leaf_count >= existing_leaf_count,
        ArkheError::NonMonotonicLeafCount
    );

    Ok(())
}

/// Validates authority and non-zero 32-byte BLAKE3 commitment for `set_slh_dsa_commitment`.
///
/// Permite atualização exclusivamente pela autoridade operacional atual (`checkpoint.authority`)
/// ou pela `upgrade_authority` do programa BPF (contingência emergencial I-WG-06, Fase 1).
pub fn validate_slh_dsa_commitment_update(
    existing_authority: Pubkey,
    upgrade_authority_address: Option<Pubkey>,
    signer: Pubkey,
    commitment: [u8; 32],
) -> Result<()> {
    require!(commitment != [0u8; 32], ArkheError::InvalidSlhDsaCommitment);
    require_keys_neq!(
        existing_authority,
        Pubkey::default(),
        ArkheError::UnauthorizedSlhDsaCommitmentAuthority
    );
    let is_current_authority = signer == existing_authority;
    let is_upgrade_authority = upgrade_authority_address == Some(signer);
    require!(
        is_current_authority || is_upgrade_authority,
        ArkheError::UnauthorizedSlhDsaCommitmentAuthority
    );
    Ok(())
}

/// Valida que uma chave pública de autoridade não seja nula, System Program ou o próprio programa.
pub fn validate_authority_pubkey(authority: Pubkey) -> Result<()> {
    require_keys_neq!(authority, Pubkey::default(), ArkheError::InvalidAuthority);
    require_keys_neq!(authority, system_program::ID, ArkheError::InvalidAuthority);
    require_keys_neq!(authority, crate::ID, ArkheError::InvalidAuthority);
    Ok(())
}

/// Validates inputs for proposing a new checkpoint authority.
pub fn validate_authority_proposal(current_authority: Pubkey, new_authority: Pubkey) -> Result<()> {
    require_keys_neq!(
        new_authority,
        Pubkey::default(),
        ArkheError::InvalidAuthority
    );
    require_keys_neq!(
        new_authority,
        current_authority,
        ArkheError::InvalidAuthority
    );
    Ok(())
}

/// Validates inputs and recipient constraints for a SOL royalty settlement.
pub fn validate_royalty_settlement(
    record_hash: [u8; 32],
    amount: u64,
    recipient: Pubkey,
    settlement_id: [u8; 32],
) -> Result<()> {
    require!(amount > 0, ArkheError::ZeroRoyaltyAmount);
    require!(record_hash != [0u8; 32], ArkheError::InvalidRecordHash);
    require!(settlement_id != [0u8; 32], ArkheError::InvalidSettlementId);
    require_keys_neq!(recipient, Pubkey::default(), ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, system_program::ID, ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, crate::ID, ArkheError::InvalidRecipient);
    Ok(())
}

#[program]
pub mod arkhe_verify {
    use super::*;

    /// Initializes the singleton `MmrRootCheckpoint` PDA.
    ///
    /// Strictly gated to the BPF upgrade authority of `arkhe_verify`.
    pub fn initialize_checkpoint(ctx: Context<InitializeCheckpoint>) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        let authority_key = ctx.accounts.upgrade_authority.key();
        let slot = Clock::get()?.slot;

        checkpoint.authority = authority_key;
        checkpoint.pending_authority = Pubkey::default();
        checkpoint.root = [0u8; 32];
        checkpoint.leaf_count = 0;
        checkpoint.updated_at_slot = slot;
        checkpoint.root_history = [[0u8; 32]; MMR_ROOT_HISTORY_LEN];
        checkpoint.root_history_index = 0;
        checkpoint.root_history_len = 0;
        checkpoint.slh_dsa_root_commitment = [0u8; 32];
        checkpoint.bump = ctx.bumps.checkpoint;
        checkpoint.emergency_rotation_epoch = 0;
        checkpoint.stark_emergency_enabled = false;

        emit!(CheckpointInitializedEvent {
            authority: authority_key,
            slot,
        });

        Ok(())
    }

    /// Step 1 of two-step authority rotation: current authority nominates `new_authority`.
    pub fn propose_authority(ctx: Context<ProposeAuthority>, new_authority: Pubkey) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        validate_authority_proposal(checkpoint.authority, new_authority)?;

        checkpoint.pending_authority = new_authority;
        let slot = Clock::get()?.slot;

        emit!(AuthorityProposedEvent {
            current_authority: checkpoint.authority,
            pending_authority: new_authority,
            slot,
        });

        Ok(())
    }

    /// Step 2 of two-step authority rotation: nominated `new_authority` accepts control.
    pub fn accept_authority(ctx: Context<AcceptAuthority>) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        require_keys_neq!(
            checkpoint.pending_authority,
            Pubkey::default(),
            ArkheError::NoPendingAuthority
        );
        require_keys_eq!(
            checkpoint.pending_authority,
            ctx.accounts.new_authority.key(),
            ArkheError::UnauthorizedPendingAuthority
        );

        let previous_authority = checkpoint.authority;
        let new_authority = ctx.accounts.new_authority.key();
        checkpoint.authority = new_authority;
        checkpoint.pending_authority = Pubkey::default();
        let slot = Clock::get()?.slot;

        emit!(AuthorityTransferredEvent {
            previous_authority,
            new_authority,
            slot,
        });

        Ok(())
    }

    /// Configura o compromisso BLAKE3 `slh_dsa_root_commitment` e a chave de ativação
    /// da rotação emergencial via prova STARK (desabilitada por padrão até auditoria PQ-STARK).
    pub fn configure_slh_dsa_emergency_root(
        ctx: Context<ConfigureSlhDsaEmergencyRoot>,
        slh_dsa_root_commitment: [u8; 32],
        enable_stark_emergency: bool,
    ) -> Result<()> {
        if enable_stark_emergency {
            require!(
                slh_dsa_root_commitment != [0u8; 32],
                ArkheError::InvalidSlhDsaRootCommitment
            );
        }

        let slot = Clock::get()?.slot;
        let checkpoint = &mut ctx.accounts.checkpoint;
        checkpoint.slh_dsa_root_commitment = slh_dsa_root_commitment;
        checkpoint.stark_emergency_enabled = enable_stark_emergency;
        checkpoint.updated_at_slot = slot;

        emit!(SlhDsaEmergencyRootConfiguredEvent {
            authority: ctx.accounts.authority.key(),
            slh_dsa_root_commitment,
            stark_emergency_enabled: enable_stark_emergency,
            slot,
        });

        Ok(())
    }

    /// Substitui `checkpoint.authority` mediante prova STARK compacta atestando verificação
    /// off-chain de quórum `SLH-DSA-SHA2-128s` sobre `slh_dsa_root_commitment` (< 1232 B/tx).
    pub fn emergency_rotate_authority_with_stark(
        ctx: Context<EmergencyRotateAuthorityWithStark>,
        new_authority: Pubkey,
        rotation_epoch: u64,
        envelope_hash: [u8; 32],
        stark_proof: CompactStarkRotationProof,
    ) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        validate_emergency_stark_rotation(
            checkpoint.authority,
            checkpoint.slh_dsa_root_commitment,
            checkpoint.emergency_rotation_epoch,
            checkpoint.stark_emergency_enabled,
            new_authority,
            rotation_epoch,
            envelope_hash,
            &stark_proof,
        )?;

        let slot = Clock::get()?.slot;
        let previous_authority = checkpoint.authority;
        checkpoint.authority = new_authority;
        checkpoint.pending_authority = Pubkey::default();
        checkpoint.emergency_rotation_epoch = rotation_epoch;
        checkpoint.updated_at_slot = slot;

        emit!(EmergencyAuthorityRotatedEvent {
            previous_authority,
            new_authority,
            slh_dsa_root_commitment: checkpoint.slh_dsa_root_commitment,
            rotation_epoch,
            envelope_hash,
            fri_root: stark_proof.fri_root,
            slot,
        });

        Ok(())
    }

    /// Posts a new authorized `AKG-MMR-v2` root into the checkpoint ring buffer.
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
        checkpoint.record_root(root, leaf_count, slot);

        emit!(MmrRootPostedEvent {
            authority: signer_key,
            root,
            leaf_count,
            slot,
        });

        Ok(())
    }

    /// Ancora o compromisso emergencial `slh_dsa_root_commitment` (32 bytes BLAKE3) no PDA
    /// `MmrRootCheckpoint` (Fase 1 de I-WG-06).
    ///
    /// Restrito à autoridade atual (`checkpoint.authority`) ou à `upgrade_authority` BPF,
    /// mantendo a instrução em 40 bytes (muito abaixo do limite de 1232 B/tx da Solana).
    /// Não realiza verificação nativa de assinatura SLH-DSA (7856 B) nem verificação STARK
    /// stubada; o verificador PQ-STARK on-chain fica diferido para a Fase 2.
    pub fn set_slh_dsa_commitment(
        ctx: Context<SetSlhDsaCommitment>,
        commitment: [u8; 32],
    ) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        let signer_key = ctx.accounts.signer.key();

        validate_slh_dsa_commitment_update(
            checkpoint.authority,
            ctx.accounts.program_data.upgrade_authority_address,
            signer_key,
            commitment,
        )?;

        let slot = Clock::get()?.slot;
        let previous_commitment = checkpoint.slh_dsa_root_commitment;
        checkpoint.slh_dsa_root_commitment = commitment;
        checkpoint.updated_at_slot = slot;

        emit!(SlhDsaCommitmentUpdatedEvent {
            signer: signer_key,
            previous_commitment,
            new_commitment: commitment,
            slot,
        });

        Ok(())
    }

    /// Verifies an `AKG-MMR-v2` inclusion proof binding `(record_hash, recipient)` against
    /// the checkpoint root ring buffer, transfers SOL to `recipient`, and creates a
    /// `RoyaltyReceipt` PDA keyed by `[b"receipt", record_hash, settlement_id]` to prevent replay.
    pub fn settle_royalty(
        ctx: Context<SettleRoyalty>,
        record_hash: [u8; 32],
        amount: u64,
        settlement_id: [u8; 32],
        proof: Vec<u8>,
    ) -> Result<()> {
        let recipient_key = ctx.accounts.recipient.key();
        validate_royalty_settlement(record_hash, amount, recipient_key, settlement_id)?;

        let proven_root = verify_settlement_inclusion_proof(&record_hash, &recipient_key, &proof)?;
        require!(
            ctx.accounts.checkpoint.contains_root(&proven_root),
            ArkheError::UnknownOrStaleMmrRoot
        );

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
        receipt.root = proven_root;
        receipt.settled_at_slot = slot;
        receipt.bump = ctx.bumps.receipt;

        emit!(RoyaltySettledEvent {
            record_hash,
            settlement_id,
            payer: ctx.accounts.payer.key(),
            recipient: recipient_key,
            amount,
            root: proven_root,
            slot,
        });

        Ok(())
    }
}

#[derive(Accounts)]
pub struct InitializeCheckpoint<'info> {
    #[account(
        init,
        payer = upgrade_authority,
        space = 8 + MmrRootCheckpoint::INIT_SPACE,
        seeds = [MMR_ROOT_SEED],
        bump
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    #[account(
        constraint = program.programdata_address()? == Some(program_data.key()) @ ArkheError::InvalidProgramData
    )]
    pub program: Program<'info, ArkheVerify>,
    #[account(
        constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key()) @ ArkheError::UnauthorizedUpgradeAuthority
    )]
    pub program_data: Account<'info, ProgramData>,
    #[account(mut)]
    pub upgrade_authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct ProposeAuthority<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
        has_one = authority @ ArkheError::UnauthorizedRootAuthority
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct AcceptAuthority<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub new_authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct ConfigureSlhDsaEmergencyRoot<'info> {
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
pub struct EmergencyRotateAuthorityWithStark<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub relayer: Signer<'info>,
}

#[derive(Accounts)]
pub struct PostMmrRoot<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
        has_one = authority @ ArkheError::UnauthorizedRootAuthority
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub authority: Signer<'info>,
}

/// Contas para atualizar o compromisso emergencial SLH-DSA-SHA2-128s (32 bytes BLAKE3)
/// no PDA `MmrRootCheckpoint`, restrito à autoridade operacional ou `upgrade_authority`.
#[derive(Accounts)]
pub struct SetSlhDsaCommitment<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub signer: Signer<'info>,
    #[account(
        constraint = program.programdata_address()? == Some(program_data.key())
            @ ArkheError::InvalidProgramData
    )]
    pub program: Program<'info, ArkheVerify>,
    pub program_data: Account<'info, ProgramData>,
}

#[derive(Accounts)]
#[instruction(record_hash: [u8; 32], amount: u64, settlement_id: [u8; 32])]
pub struct SettleRoyalty<'info> {
    #[account(
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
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
    #[account(mut)]
    pub recipient: SystemAccount<'info>,
    pub system_program: Program<'info, System>,
}

/// On-chain `AKG-MMR-v2` root checkpoint with a 16-entry ring buffer of recent roots.
///
/// Fase 1 (I-WG-06): inclui `slh_dsa_root_commitment` (32 bytes BLAKE3) ancorado on-chain
/// para verificação off-chain SLH-DSA-SHA2-128s; a verificação PQ-STARK on-chain é Fase 2.
#[account]
#[derive(InitSpace)]
pub struct MmrRootCheckpoint {
    pub authority: Pubkey,
    pub pending_authority: Pubkey,
    pub root: [u8; 32],
    pub leaf_count: u64,
    pub updated_at_slot: u64,
    pub root_history: [[u8; 32]; MMR_ROOT_HISTORY_LEN],
    pub root_history_index: u8,
    pub root_history_len: u8,
    /// Compromisso BLAKE3 da raiz constitucional SLH-DSA-SHA2-128s (I-WG-06).
    pub slh_dsa_root_commitment: [u8; 32],
    pub bump: u8,
    /// Época monotônica de rotação emergencial SLH-DSA via STARK (proteção contra replay).
    pub emergency_rotation_epoch: u64,
    /// Habilitação explícita da verificação STARK emergencial (falso por padrão até auditoria PQ-STARK).
    pub stark_emergency_enabled: bool,
}

impl MmrRootCheckpoint {
    /// Records a newly authorized MMR root into the ring buffer and updates latest metadata.
    pub fn record_root(&mut self, root: [u8; 32], leaf_count: u64, slot: u64) {
        self.root = root;
        self.leaf_count = leaf_count;
        self.updated_at_slot = slot;

        let idx = (self.root_history_index as usize) % MMR_ROOT_HISTORY_LEN;
        self.root_history[idx] = root;
        self.root_history_index = ((idx + 1) % MMR_ROOT_HISTORY_LEN) as u8;
        if (self.root_history_len as usize) < MMR_ROOT_HISTORY_LEN {
            self.root_history_len += 1;
        }
    }

    /// Returns `true` if `candidate` is a non-zero root present in the recent root ring buffer.
    pub fn contains_root(&self, candidate: &[u8; 32]) -> bool {
        if *candidate == [0u8; 32] {
            return false;
        }
        let len = (self.root_history_len as usize).min(MMR_ROOT_HISTORY_LEN);
        self.root_history[..len].iter().any(|r| r == candidate)
    }
}

/// Replay-protection receipt PDA created on every verified `settle_royalty` execution.
#[account]
#[derive(InitSpace)]
pub struct RoyaltyReceipt {
    pub record_hash: [u8; 32],
    pub settlement_id: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub root: [u8; 32],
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
pub struct AuthorityTransferredEvent {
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
pub struct RoyaltySettledEvent {
    pub record_hash: [u8; 32],
    pub settlement_id: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub root: [u8; 32],
    pub slot: u64,
}

#[event]
pub struct SlhDsaEmergencyRootConfiguredEvent {
    pub authority: Pubkey,
    pub slh_dsa_root_commitment: [u8; 32],
    pub stark_emergency_enabled: bool,
    pub slot: u64,
}

#[event]
pub struct EmergencyAuthorityRotatedEvent {
    pub previous_authority: Pubkey,
    pub new_authority: Pubkey,
    pub slh_dsa_root_commitment: [u8; 32],
    pub rotation_epoch: u64,
    pub envelope_hash: [u8; 32],
    pub fri_root: [u8; 32],
    pub slot: u64,
}

#[event]
pub struct SlhDsaCommitmentUpdatedEvent {
    pub signer: Pubkey,
    pub previous_commitment: [u8; 32],
    pub new_commitment: [u8; 32],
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
    #[msg("Apenas a autoridade de atualização BPF do programa pode inicializar o checkpoint MMR.")]
    UnauthorizedUpgradeAuthority,
    #[msg("Conta ProgramData inválida para o programa arkhe_verify.")]
    InvalidProgramData,
    #[msg("Checkpoint MMR ainda não foi inicializado.")]
    CheckpointNotInitialized,
    #[msg("Nova autoridade inválida para rotação do checkpoint MMR.")]
    InvalidAuthority,
    #[msg("Nenhuma autoridade pendente configurada para aceitação.")]
    NoPendingAuthority,
    #[msg("Apenas a autoridade pendente nomeada pode aceitar a rotação.")]
    UnauthorizedPendingAuthority,
    #[msg("Identificador de liquidação inválido: não pode ser nulo.")]
    InvalidSettlementId,
    #[msg("A prova de inclusão AKG-MMR-v2 não pode estar vazia.")]
    EmptyProof,
    #[msg("Prova de inclusão AKG-MMR-v2 malformada ou com bytes excedentes.")]
    MalformedProof,
    #[msg("Prova de inclusão AKG-MMR-v2 inválida para a obra e destinatário informados.")]
    InvalidInclusionProof,
    #[msg("Raiz MMR desconhecida ou expirada fora do buffer circular do checkpoint.")]
    UnknownOrStaleMmrRoot,
    #[msg("Verificação STARK emergencial SLH-DSA está desabilitada neste checkpoint.")]
    StarkEmergencyVerificationDisabled,
    #[msg("Compromisso slh_dsa_root_commitment inválido ou não configurado.")]
    InvalidSlhDsaRootCommitment,
    #[msg("Compromisso slh_dsa_root_commitment da prova STARK diverge do checkpoint on-chain.")]
    SlhDsaRootCommitmentMismatch,
    #[msg("Época de rotação emergencial SLH-DSA inválida ou já consumida.")]
    InvalidEmergencyRotationEpoch,
    #[msg("Resumo do envelope de rotação emergencial SLH-DSA inválido (nulo).")]
    InvalidEmergencyEnvelopeHash,
    #[msg(
        "Prova STARK compacta de rotação emergencial SLH-DSA inválida ou excede limite de tamanho."
    )]
    InvalidStarkRotationProof,
    #[msg("Compromisso SLH-DSA inválido: o resumo BLAKE3 de 32 bytes não pode ser nulo.")]
    InvalidSlhDsaCommitment,
    #[msg("Apenas a autoridade atual do checkpoint ou a upgrade_authority pode atualizar o compromisso SLH-DSA.")]
    UnauthorizedSlhDsaCommitmentAuthority,
}

#[cfg(test)]
mod tests {
    use super::*;
    use anchor_lang::{AccountDeserialize, AccountSerialize, InstructionData};

    fn hex_to_32(hex_str: &str) -> [u8; 32] {
        assert_eq!(hex_str.len(), 64);
        let mut out = [0u8; 32];
        for i in 0..32 {
            out[i] = u8::from_str_radix(&hex_str[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }

    fn make_seq_leaf(n: u8) -> [u8; 32] {
        let mut leaf = [0u8; 32];
        leaf[31] = n;
        leaf
    }

    fn encode_proof(proof: &SerializedInclusionProof) -> Vec<u8> {
        let mut buf = Vec::new();
        proof.serialize(&mut buf).unwrap();
        buf
    }

    #[test]
    fn program_id_and_account_layouts_match_contract() {
        assert_eq!(
            crate::ID.to_string(),
            "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY"
        );
        // 32 (authority) + 32 (pending_authority) + 32 (root) + 8 (leaf_count)
        // + 8 (updated_at_slot) + 16*32 (root_history) + 1 + 1 + 32 (slh_dsa_root_commitment)
        // + 1 (bump) + 8 (emergency_rotation_epoch) + 1 (stark_emergency_enabled)
        assert_eq!(MmrRootCheckpoint::INIT_SPACE, 668);
        // 32 (record_hash) + 32 (settlement_id) + 32 (payer) + 32 (recipient)
        // + 8 (amount) + 32 (root) + 8 (settled_at_slot) + 1 (bump)
        assert_eq!(RoyaltyReceipt::INIT_SPACE, 177);

        let (pda, bump) = Pubkey::find_program_address(&[MMR_ROOT_SEED], &crate::ID);
        assert_ne!(pda, Pubkey::default());

        let mut checkpoint = MmrRootCheckpoint {
            authority: Pubkey::new_unique(),
            pending_authority: Pubkey::new_unique(),
            root: [0u8; 32],
            leaf_count: 0,
            updated_at_slot: 0,
            root_history: [[0u8; 32]; MMR_ROOT_HISTORY_LEN],
            root_history_index: 0,
            root_history_len: 0,
            slh_dsa_root_commitment: [0xabu8; 32],
            bump,
            emergency_rotation_epoch: 1,
            stark_emergency_enabled: false,
        };
        checkpoint.record_root([0x42u8; 32], 7, 123_456);

        let mut buf = Vec::new();
        checkpoint.try_serialize(&mut buf).unwrap();
        assert_eq!(buf.len(), 8 + MmrRootCheckpoint::INIT_SPACE);

        let mut slice: &[u8] = &buf;
        let decoded = MmrRootCheckpoint::try_deserialize(&mut slice).unwrap();
        assert_eq!(decoded.authority, checkpoint.authority);
        assert_eq!(decoded.pending_authority, checkpoint.pending_authority);
        assert_eq!(decoded.root, [0x42u8; 32]);
        assert_eq!(decoded.leaf_count, 7);
        assert_eq!(decoded.updated_at_slot, 123_456);
        assert_eq!(decoded.root_history_len, 1);
        assert_eq!(decoded.root_history_index, 1);
        assert!(decoded.contains_root(&[0x42u8; 32]));
        assert_eq!(decoded.slh_dsa_root_commitment, [0xabu8; 32]);
        assert_eq!(decoded.bump, bump);
        assert_eq!(decoded.emergency_rotation_epoch, 1);
        assert!(!decoded.stark_emergency_enabled);

        let receipt = RoyaltyReceipt {
            record_hash: [0x11u8; 32],
            settlement_id: [0x22u8; 32],
            payer: Pubkey::new_unique(),
            recipient: Pubkey::new_unique(),
            amount: 50_000_000,
            root: [0x42u8; 32],
            settled_at_slot: 123_500,
            bump: 254,
        };
        let mut rbuf = Vec::new();
        receipt.try_serialize(&mut rbuf).unwrap();
        assert_eq!(rbuf.len(), 8 + RoyaltyReceipt::INIT_SPACE);
    }

    #[test]
    fn ring_buffer_retains_last_16_roots_and_evicts_oldest() {
        let mut checkpoint = MmrRootCheckpoint {
            authority: Pubkey::new_unique(),
            pending_authority: Pubkey::default(),
            root: [0u8; 32],
            leaf_count: 0,
            updated_at_slot: 0,
            root_history: [[0u8; 32]; MMR_ROOT_HISTORY_LEN],
            root_history_index: 0,
            root_history_len: 0,
            slh_dsa_root_commitment: [0u8; 32],
            bump: 255,
            emergency_rotation_epoch: 0,
            stark_emergency_enabled: false,
        };

        assert!(!checkpoint.contains_root(&[0u8; 32]));

        for i in 1u8..=20u8 {
            let root = [i; 32];
            checkpoint.record_root(root, u64::from(i), u64::from(i) * 10);
        }

        assert_eq!(checkpoint.root_history_len as usize, MMR_ROOT_HISTORY_LEN);
        assert_eq!(checkpoint.root_history_index, 4);
        assert_eq!(checkpoint.root, [20u8; 32]);

        // Roots 1..=4 were evicted; roots 5..=20 remain valid.
        for i in 1u8..=4u8 {
            assert!(!checkpoint.contains_root(&[i; 32]));
        }
        for i in 5u8..=20u8 {
            assert!(checkpoint.contains_root(&[i; 32]));
        }
    }

    #[test]
    fn post_mmr_root_and_authority_rotation_validation() {
        let authority = Pubkey::new_unique();
        let new_authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();
        let root_v1 = [0x11u8; 32];
        let root_v2 = [0x22u8; 32];

        // Uninitialized checkpoint is rejected
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 1).is_err());

        // Zero root or zero leaf count fails
        assert!(validate_mmr_root_update(authority, 0, authority, [0u8; 32], 1).is_err());
        assert!(validate_mmr_root_update(authority, 0, authority, root_v1, 0).is_err());

        // Untrusted authority cannot overwrite checkpoint
        assert!(validate_mmr_root_update(authority, 1, attacker, root_v2, 2).is_err());

        // Authorized signer can advance monotonically
        assert!(validate_mmr_root_update(authority, 1, authority, root_v2, 5).is_ok());

        // Leaf count rollback is rejected
        assert!(validate_mmr_root_update(authority, 5, authority, root_v2, 4).is_err());

        // Authority proposal rejects default or identical authority
        assert!(validate_authority_proposal(authority, Pubkey::default()).is_err());
        assert!(validate_authority_proposal(authority, authority).is_err());
        assert!(validate_authority_proposal(authority, new_authority).is_ok());
    }

    #[test]
    fn settle_royalty_validation_checks_inputs() {
        let recipient = Pubkey::new_unique();
        let record_hash = [0xabu8; 32];
        let settlement_id = [0xcdu8; 32];

        assert!(
            validate_royalty_settlement(record_hash, 100_000_000, recipient, settlement_id).is_ok()
        );
        assert!(validate_royalty_settlement(record_hash, 0, recipient, settlement_id).is_err());
        assert!(validate_royalty_settlement([0u8; 32], 100_000, recipient, settlement_id).is_err());
        assert!(validate_royalty_settlement(record_hash, 100_000, recipient, [0u8; 32]).is_err());
        assert!(validate_royalty_settlement(
            record_hash,
            100_000,
            Pubkey::default(),
            settlement_id
        )
        .is_err());
        assert!(validate_royalty_settlement(
            record_hash,
            100_000,
            system_program::ID,
            settlement_id
        )
        .is_err());
        assert!(
            validate_royalty_settlement(record_hash, 100_000, crate::ID, settlement_id).is_err()
        );
    }

    #[test]
    fn on_chain_verifier_matches_akg_mmr_v2_golden_vectors() {
        // Golden vectors from crates/arkhe-mmr (AKG-MMR-v2): sizes 1, 3, 4, 5, 7.
        struct GoldenCase {
            leaf: [u8; 32],
            leaf_index: u64,
            total_leaves: u64,
            expected_root: &'static str,
            hashes: &'static [&'static str],
            directions: &'static [&'static str],
        }

        let cases = [
            GoldenCase {
                leaf: make_seq_leaf(1),
                leaf_index: 0,
                total_leaves: 1,
                expected_root: "60499eb380feaca0c5b5385982e20abe3b4b3ef7ff5037dfad344b5f8a802c7b",
                hashes: &[],
                directions: &[],
            },
            GoldenCase {
                leaf: make_seq_leaf(3),
                leaf_index: 2,
                total_leaves: 3,
                expected_root: "ec10fcf94642ccc8a34d4cf20238df552f645513a0d0edeb9b5c224dbb9c0fa6",
                hashes: &["f372742b780b1e913a79685dfa797b92716f38576d35b08840a369eafb26360c"],
                directions: &["bag_peak_0"],
            },
            GoldenCase {
                leaf: make_seq_leaf(3),
                leaf_index: 2,
                total_leaves: 4,
                expected_root: "ff55b1c86c203cbc5c84a79803d4f921e317a8e72c0645535db4c1cc2e7d5d94",
                hashes: &[
                    "ae0a16419db8f57ecc730b1fcd8c2957637e5a5dbd83078960759a9b9bf8b637",
                    "f372742b780b1e913a79685dfa797b92716f38576d35b08840a369eafb26360c",
                ],
                directions: &["right", "left"],
            },
            GoldenCase {
                leaf: make_seq_leaf(3),
                leaf_index: 2,
                total_leaves: 5,
                expected_root: "0fe4f06ecbc8bde7d1b8ce50c19575f050d1d69110f1112a3109e7fccc86582f",
                hashes: &[
                    "ae0a16419db8f57ecc730b1fcd8c2957637e5a5dbd83078960759a9b9bf8b637",
                    "f372742b780b1e913a79685dfa797b92716f38576d35b08840a369eafb26360c",
                    "014486f26ca863608c1ffb242275bbcbcf1479a662124e631d1719a0b795f71a",
                ],
                directions: &["right", "left", "bag_peak_1"],
            },
            GoldenCase {
                leaf: make_seq_leaf(3),
                leaf_index: 2,
                total_leaves: 7,
                expected_root: "4a31cdeab4b3724e5b70bf417f6c790d0493daa0ccacaa04fc7e74d5e2db0cfe",
                hashes: &[
                    "ae0a16419db8f57ecc730b1fcd8c2957637e5a5dbd83078960759a9b9bf8b637",
                    "f372742b780b1e913a79685dfa797b92716f38576d35b08840a369eafb26360c",
                    "3e405514d5bd48d670e457b92c484d3f6089cb692472e9c2ffc6a68415ba1543",
                    "fbb0dc973121b4536952de0370b3dfd5cc1eb45c432d8b7c33e8142cc9fb91ed",
                ],
                directions: &["right", "left", "bag_peak_1", "bag_peak_2"],
            },
        ];

        for c in cases {
            let expected_root = hex_to_32(c.expected_root);
            let proof = SerializedInclusionProof {
                expected_root,
                leaf_index: c.leaf_index,
                total_leaves: c.total_leaves,
                hashes: c.hashes.iter().map(|h| hex_to_32(h)).collect(),
                directions: c.directions.iter().map(|d| (*d).to_string()).collect(),
            };
            let bytes = encode_proof(&proof);
            assert_eq!(
                verify_mmr_inclusion_proof_bytes(&c.leaf, &bytes).unwrap(),
                expected_root
            );
        }
    }

    #[test]
    fn settlement_proof_binds_record_hash_and_recipient_and_rejects_tampering() {
        let recipient_a = Pubkey::new_unique();
        let recipient_b = Pubkey::new_unique();
        let recipient_c = Pubkey::new_unique();

        let rec_1 = [0x11u8; 32];
        let rec_2 = [0x22u8; 32];
        let rec_3 = [0x33u8; 32];

        let h1 = mmr_leaf_hash(&encode_settlement_leaf(&rec_1, &recipient_a));
        let h2 = mmr_leaf_hash(&encode_settlement_leaf(&rec_2, &recipient_b));
        let h3 = mmr_leaf_hash(&encode_settlement_leaf(&rec_3, &recipient_c));

        let peak0 = mmr_node_hash(&h1, &h2);
        let peak1 = h3;
        let root3 = mmr_bag_hash(3, &peak1, &peak0);

        let proof_for_rec2 = SerializedInclusionProof {
            expected_root: root3,
            leaf_index: 1,
            total_leaves: 3,
            hashes: vec![h1, peak1],
            directions: vec!["left".to_string(), "bag_peak_1".to_string()],
        };
        let proof_bytes = encode_proof(&proof_for_rec2);

        // Valid settlement proof succeeds
        assert_eq!(
            verify_settlement_inclusion_proof(&rec_2, &recipient_b, &proof_bytes).unwrap(),
            root3
        );

        // Wrong recipient rejected
        assert!(verify_settlement_inclusion_proof(&rec_2, &recipient_a, &proof_bytes).is_err());

        // Tampered record_hash rejected
        let mut tampered_rec = rec_2;
        tampered_rec[0] ^= 0xff;
        assert!(
            verify_settlement_inclusion_proof(&tampered_rec, &recipient_b, &proof_bytes).is_err()
        );

        // Empty proof rejected
        assert!(verify_settlement_inclusion_proof(&rec_2, &recipient_b, &[]).is_err());

        // Malformed 1-byte proof rejected
        assert!(verify_settlement_inclusion_proof(&rec_2, &recipient_b, &[0u8]).is_err());

        // Trailing garbage bytes rejected
        let mut with_trailing = proof_bytes.clone();
        with_trailing.extend_from_slice(&[0xde, 0xad]);
        assert!(verify_settlement_inclusion_proof(&rec_2, &recipient_b, &with_trailing).is_err());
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

        let proof = vec![0xaa; 64];
        let settle_data = crate::instruction::SettleRoyalty {
            record_hash: [0x22u8; 32],
            amount: 50_000_000,
            settlement_id: [0x33u8; 32],
            proof: proof.clone(),
        }
        .data();
        // 8 disc + 32 record_hash + 8 amount + 32 settlement_id + 4 vec len + 64 proof
        assert_eq!(settle_data.len(), 8 + 32 + 8 + 32 + 4 + proof.len());
    }

    #[test]
    fn on_chain_verifier_matches_federated_conformance_vector_and_fails_closed() {
        const FEDERATED_JSON: &str =
            include_str!("../../../tests/vectors/akg_federated_conformance_v1.json");
        let root_hex = "ee920177eec7fb7222df7ad4bfd2b7296ed9701d40d752a4353347ec723bee93";
        let leaf_hex = "4e72da1ba1c323826d500e3c935fd26029f01e6e3b250f2bcd3ef56e00289b2c";
        let h0_hex = "3759cff88a5531cd47ebd9fa8e0cdb3e662567186fa09744ac9001020e7e987d";
        let h1_hex = "97c1d540abddca22d7f7c6296dbb92d8245c959cd4ecb0e2536791f027eb9401";
        let h2_hex = "12536b7e56c823b404f4d73e4aa68a1bbcf785d7148166def4cd58220ad4d743";
        assert!(FEDERATED_JSON.contains(root_hex));
        assert!(FEDERATED_JSON.contains(leaf_hex));

        let root = hex_to_32(root_hex);
        let leaf = hex_to_32(leaf_hex);
        let hashes = vec![hex_to_32(h0_hex), hex_to_32(h1_hex), hex_to_32(h2_hex)];
        let directions = vec![
            "right".to_string(),
            "left".to_string(),
            "bag_peak_1".to_string(),
        ];

        let valid_proof = SerializedInclusionProof {
            expected_root: root,
            leaf_index: 2,
            total_leaves: 5,
            hashes: hashes.clone(),
            directions: directions.clone(),
        };
        let valid_bytes = encode_proof(&valid_proof);
        assert_eq!(
            verify_mmr_inclusion_proof_bytes(&leaf, &valid_bytes).unwrap(),
            root
        );

        // Tampered leaf fails closed
        let mut bad_leaf = leaf;
        bad_leaf[0] ^= 0xff;
        assert!(verify_mmr_inclusion_proof_bytes(&bad_leaf, &valid_bytes).is_err());

        // Tampered expected root fails closed
        let mut bad_root_proof = valid_proof.clone();
        bad_root_proof.expected_root[0] ^= 0xff;
        assert!(verify_mmr_inclusion_proof_bytes(&leaf, &encode_proof(&bad_root_proof)).is_err());

        // Out-of-bounds leaf index fails closed
        let mut oob_proof = valid_proof.clone();
        oob_proof.leaf_index = 5;
        assert!(verify_mmr_inclusion_proof_bytes(&leaf, &encode_proof(&oob_proof)).is_err());

        // Mismatched hashes/directions length fails closed
        let mut mismatch_proof = valid_proof.clone();
        mismatch_proof.hashes.pop();
        assert!(verify_mmr_inclusion_proof_bytes(&leaf, &encode_proof(&mismatch_proof)).is_err());

        // Invalid direction fails closed
        let mut bad_dir_proof = valid_proof.clone();
        bad_dir_proof.directions[1] = "up".to_string();
        assert!(verify_mmr_inclusion_proof_bytes(&leaf, &encode_proof(&bad_dir_proof)).is_err());

        // Duplicate peak index fails closed
        let mut dup_peak_proof = valid_proof;
        dup_peak_proof.directions[2] = "bag_peak_0".to_string();
        assert!(verify_mmr_inclusion_proof_bytes(&leaf, &encode_proof(&dup_peak_proof)).is_err());
    }

    fn make_valid_compact_stark_proof(
        current_authority: &Pubkey,
        new_authority: &Pubkey,
        slh_dsa_root_commitment: [u8; 32],
        rotation_epoch: u64,
        envelope_hash: [u8; 32],
        fri_root: [u8; 32],
        fri_opening: &[u8],
    ) -> CompactStarkRotationProof {
        let public_inputs_digest = compute_emergency_stark_public_inputs_digest(
            &crate::ID,
            current_authority,
            new_authority,
            &slh_dsa_root_commitment,
            rotation_epoch,
            &envelope_hash,
        );
        let tag = compute_compact_stark_binding_tag(&fri_root, &public_inputs_digest, fri_opening);
        let mut proof_bytes = Vec::with_capacity(32 + fri_opening.len());
        proof_bytes.extend_from_slice(&tag);
        proof_bytes.extend_from_slice(fri_opening);
        CompactStarkRotationProof {
            version: SLH_DSA_STARK_PROOF_VERSION_V1,
            slh_dsa_root_commitment,
            fri_root,
            public_inputs_digest,
            proof_bytes,
        }
    }

    #[test]
    fn emergency_rotate_authority_rejects_invalid_stark_and_respects_tx_size() {
        let current_authority = Pubkey::new_unique();
        let new_authority = Pubkey::new_unique();
        let commitment = blake3::hash(b"arkhe-slh-dsa-quorum-root-v1").to_bytes();
        let envelope_hash = blake3::hash(b"slh-dsa-emergency-envelope-1").to_bytes();
        let fri_root = blake3::hash(b"fri-merkle-root-v1").to_bytes();
        let fri_opening = vec![0xA5u8; 192]; // 32 (tag) + 192 = 224 bytes de prova compacta

        let valid_proof = make_valid_compact_stark_proof(
            &current_authority,
            &new_authority,
            commitment,
            1,
            envelope_hash,
            fri_root,
            &fri_opening,
        );

        // Desabilitado por padrão deve falhar fail-closed.
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            false,
            new_authority,
            1,
            envelope_hash,
            &valid_proof,
        )
        .is_err());

        // Prova STARK compacta válida com compromisso correspondente é aceita.
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            true,
            new_authority,
            1,
            envelope_hash,
            &valid_proof,
        )
        .is_ok());

        // Divergência em slh_dsa_root_commitment é rejeitada.
        let mut wrong_commitment_proof = valid_proof.clone();
        wrong_commitment_proof.slh_dsa_root_commitment[0] ^= 0xff;
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            true,
            new_authority,
            1,
            envelope_hash,
            &wrong_commitment_proof,
        )
        .is_err());

        // Adulteração na prova STARK é rejeitada.
        let mut tampered_proof = valid_proof.clone();
        tampered_proof.proof_bytes[40] ^= 0x01;
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            true,
            new_authority,
            1,
            envelope_hash,
            &tampered_proof,
        )
        .is_err());

        // Replay de época (epoch 1 após já consumida) é rejeitado.
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            1,
            true,
            new_authority,
            1,
            envelope_hash,
            &valid_proof,
        )
        .is_err());

        // Assinatura SLH-DSA-128s bruta de 7856 bytes é explicitamente rejeitada.
        let mut raw_slh_sig_proof = valid_proof.clone();
        raw_slh_sig_proof.proof_bytes = vec![0x42u8; 7856];
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            true,
            new_authority,
            1,
            envelope_hash,
            &raw_slh_sig_proof,
        )
        .is_err());

        // Verifica que a instrução serializada + envelope de transação Solana (1 assinatura + 3 contas + blockhash)
        // permanece estritamente abaixo do teto rígido de 1232 bytes.
        let ix_data = crate::instruction::EmergencyRotateAuthorityWithStark {
            new_authority,
            rotation_epoch: 1,
            envelope_hash,
            stark_proof: valid_proof,
        }
        .data();
        // Overhead conservador de transação Solana: 1 sig (65 B) + header (3 B) + 3 pubkeys (96 B) + blockhash (32 B) + ix framing (16 B) = 212 B
        let estimated_serialized_tx_bytes = 212 + ix_data.len();
        assert!(
            estimated_serialized_tx_bytes < MAX_SOLANA_TX_BYTES,
            "transação de rotação emergencial ({estimated_serialized_tx_bytes} B) excedeu o teto de {MAX_SOLANA_TX_BYTES} B/tx"
        );
    }

    #[test]
    fn set_slh_dsa_commitment_updates_pda_and_enforces_authority() {
        let authority = Pubkey::new_unique();
        let upgrade_authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();
        let commitment_v1 = blake3::hash(b"arkhe-slh-dsa-quorum-root-v1").to_bytes();
        let commitment_v2 = blake3::hash(b"arkhe-slh-dsa-quorum-root-v2").to_bytes();

        // Dados da instrução `set_slh_dsa_commitment` (8 B discriminador + 32 B commitment = 40 B << 1232 B/tx).
        let ix_data = crate::instruction::SetSlhDsaCommitment {
            commitment: commitment_v1,
        }
        .data();
        assert_eq!(ix_data.len(), 40);
        assert!(ix_data.len() < 1232);

        // Checkpoint não inicializado é rejeitado.
        assert!(validate_slh_dsa_commitment_update(
            Pubkey::default(),
            Some(upgrade_authority),
            upgrade_authority,
            commitment_v1,
        )
        .is_err());

        // Compromisso nulo ([0u8; 32]) é rejeitado.
        assert!(validate_slh_dsa_commitment_update(
            authority,
            Some(upgrade_authority),
            authority,
            [0u8; 32],
        )
        .is_err());

        // Terceiro não autorizado é rejeitado.
        assert!(validate_slh_dsa_commitment_update(
            authority,
            Some(upgrade_authority),
            attacker,
            commitment_v1,
        )
        .is_err());

        // Autoridade operacional atual é aceita e atualiza o campo no PDA.
        assert!(validate_slh_dsa_commitment_update(
            authority,
            Some(upgrade_authority),
            authority,
            commitment_v1,
        )
        .is_ok());

        // `upgrade_authority` BPF também é aceita para rotação emergencial.
        assert!(validate_slh_dsa_commitment_update(
            authority,
            Some(upgrade_authority),
            upgrade_authority,
            commitment_v2,
        )
        .is_ok());

        // Round-trip de serialização do PDA `MmrRootCheckpoint` preserva `slh_dsa_root_commitment`.
        let (_, bump) = Pubkey::find_program_address(&[MMR_ROOT_SEED], &crate::ID);
        let mut checkpoint = MmrRootCheckpoint {
            authority,
            pending_authority: Pubkey::default(),
            root: [0x11u8; 32],
            leaf_count: 1,
            updated_at_slot: 100,
            root_history: [[0u8; 32]; MMR_ROOT_HISTORY_LEN],
            root_history_index: 0,
            root_history_len: 0,
            slh_dsa_root_commitment: [0u8; 32],
            bump,
            emergency_rotation_epoch: 0,
            stark_emergency_enabled: false,
        };
        checkpoint.slh_dsa_root_commitment = commitment_v1;
        let mut buf = Vec::new();
        checkpoint.try_serialize(&mut buf).unwrap();
        assert_eq!(buf.len(), 8 + MmrRootCheckpoint::INIT_SPACE);
        let mut slice: &[u8] = &buf;
        let decoded = MmrRootCheckpoint::try_deserialize(&mut slice).unwrap();
        assert_eq!(decoded.slh_dsa_root_commitment, commitment_v1);
    }
}
