#![allow(unexpected_cfgs, deprecated)]

use crate::program::ArkheVerify;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::{
    blake3, ed25519_program, hash::hash as sha256_hash, instruction::Instruction, program::invoke,
    sysvar::instructions as sysvar_instructions,
};
use anchor_lang::system_program;

declare_id!("85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY");

/// PDA seed for the singleton `MmrRootCheckpoint` account.
pub const MMR_ROOT_SEED: &[u8] = b"mmr_root";

/// PDA seed prefix for deterministic `Work` provenance accounts (`[b"work", record_hash]`).
pub const WORK_SEED: &[u8] = b"work";

/// PDA seed prefix for single-use `RoyaltyReceipt` replay-protection accounts.
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Maximum UTF-8 byte length for a `Work.metadata_uri` string.
pub const MAX_METADATA_URI_LEN: usize = 200;

/// Separador de domínio para vouchers canônicos Ed25519 de liquidação de royalties (v2).
pub const ROYALTY_VOUCHER_DOMAIN_V2: &[u8; 16] = b"ARKHE-ROYALTY-V2";

/// Modo de liquidação direta (`settle_royalty`, sem prova MMR inline).
pub const ROYALTY_SETTLEMENT_MODE_DIRECT: u8 = 0x00;

/// Modo de liquidação com prova de inclusão MMR obrigatória (`settle_royalty_with_mmr_proof`).
pub const ROYALTY_SETTLEMENT_MODE_MMR: u8 = 0x01;

/// Exact byte length of a canonical v2 royalty settlement voucher message:
/// 16 (domain) + 32 (program_id) + 32 (record_hash) + 32 (recipient) + 8 (amount)
/// + 32 (settlement_id) + 8 (expiry_slot) + 1 (settlement_mode) = 161 bytes.
pub const ROYALTY_VOUCHER_MESSAGE_LEN: usize = 161;

/// Separador de domínio de 16 bytes (`"ARKHE-ANCHOR-V1\0"`) para pré-autorização Ed25519 de `anchor_record`.
pub const ANCHOR_AUTH_DOMAIN: &[u8; 16] = b"ARKHE-ANCHOR-V1\0";

/// Comprimento exato em bytes da mensagem canônica de pré-autorização de ancoragem:
/// 16 (domain) + 32 (program_id) + 32 (record_hash) + 32 (authority) + 8 (expiry_slot) = 120 bytes.
pub const ANCHOR_AUTH_MESSAGE_LEN: usize = 120;

/// Minimum length of an Ed25519SigVerify precompile instruction header (2-byte header + 14-byte offsets).
const ED25519_HEADER_LEN: usize = 16;

/// Limite de pacote de transação legacy da Solana (IPv6 MTU 1280 - 48 bytes de cabeçalho).
pub const SOLANA_TX_PACKET_LIMIT_BYTES: usize = 1232;

/// Profundidade máxima permitida de prova de inclusão `AKG-MMR-v2` on-chain
/// (limita o orçamento de computação Solana e suporta até 2^32 folhas).
pub const MAX_MMR_PROOF_DEPTH: usize = 32;

/// Número máximo de picos auxiliares permitidos na verificação `AKG-MMR-v2` on-chain.
pub const MAX_MMR_PEAKS: usize = 32;

/// Teto combinado de hashes (`siblings + left_peaks + right_peaks`) de uma prova `AKG-MMR-v2`
/// que cabe em uma única transação legacy Solana de 1232 bytes para `verify_mmr_inclusion`.
pub const MAX_VERIFY_MMR_SINGLE_TX_HASHES: usize = 30;

/// Teto combinado de hashes (`siblings + left_peaks + right_peaks`) de uma prova `AKG-MMR-v2`
/// que cabe em uma única transação legacy Solana de 1232 bytes para `settle_royalty_with_mmr_proof`
/// (incluindo instrução `Ed25519SigVerify` de 273 bytes para voucher v2 de 161 bytes e 9 contas).
pub const MAX_SETTLE_MMR_SINGLE_TX_HASHES: usize = 13;

/// Número máximo de hashes aceitos em uma prova de inclusão `AKG-MMR-v2` (limite O(log N) para u64).
pub const MAX_MMR_PROOF_HASHES: usize = 128;

/// Number of recent authorized MMR roots retained in the checkpoint ring buffer.
pub const MMR_ROOT_HISTORY_LEN: usize = 16;

/// Teto rígido de tamanho serializado por transação na Solana (1232 bytes).
pub const MAX_SOLANA_TX_BYTES: usize = SOLANA_TX_PACKET_LIMIT_BYTES;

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

/// Sobrecarga fixa (em bytes) de uma transação legacy Solana para `emergency_rotate_authority_with_stark`
/// (1 assinatura = 65 B, cabeçalho = 3 B, 4 chaves = 129 B, blockhash = 32 B, metadados da instrução = 8 B,
/// discriminador + argumentos fixos = 181 B => 418 B antes de `proof_bytes`).
pub const EMERGENCY_ROTATE_TX_FIXED_OVERHEAD_BYTES: usize = 237 + 181;

/// Estima o tamanho serializado de uma transação legacy Solana para `emergency_rotate_authority_with_stark`.
pub fn estimate_emergency_rotate_tx_bytes(proof_bytes_len: usize) -> usize {
    EMERGENCY_ROTATE_TX_FIXED_OVERHEAD_BYTES.saturating_add(proof_bytes_len)
}

/// Timelock mínimo em slots para ativação de um programa verificador STARK emergencial
/// (~24 horas considerando ~400 ms por slot na Solana: 86_400 s / 0,4 s = 216_000 slots).
pub const EMERGENCY_VERIFIER_TIMELOCK_SLOTS: u64 = 216_000;

/// Nome canônico da instrução CPI esperada no programa verificador STARK externo.
pub const VERIFY_SLH_DSA_ROTATION_PROOF_IX_NAME: &str = "verify_slh_dsa_rotation_proof";

/// Argumentos serializados via Anchor/Borsh para a instrução CPI externa
/// `verify_slh_dsa_rotation_proof(public_inputs_digest, proof_bytes)`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct VerifySlhDsaRotationProofArgs {
    pub public_inputs_digest: [u8; 32],
    pub proof_bytes: Vec<u8>,
}

/// Calcula o discriminador Anchor de 8 bytes (`sha256("global:verify_slh_dsa_rotation_proof")[..8]`)
/// esperado pelo programa verificador STARK externo via CPI.
pub fn verify_slh_dsa_rotation_proof_discriminator() -> [u8; 8] {
    let digest = sha256_hash(format!("global:{VERIFY_SLH_DSA_ROTATION_PROOF_IX_NAME}").as_bytes());
    let mut disc = [0u8; 8];
    disc.copy_from_slice(&digest.to_bytes()[..8]);
    disc
}

/// Constrói a instrução CPI para o programa verificador STARK externo:
/// `verify_slh_dsa_rotation_proof(public_inputs_digest, proof_bytes)`.
pub fn build_verify_slh_dsa_rotation_proof_cpi_instruction(
    verifier_program: Pubkey,
    public_inputs_digest: [u8; 32],
    proof_bytes: &[u8],
) -> Result<Instruction> {
    require_keys_neq!(
        verifier_program,
        Pubkey::default(),
        ArkheError::StarkEmergencyVerificationDisabled
    );
    let args = VerifySlhDsaRotationProofArgs {
        public_inputs_digest,
        proof_bytes: proof_bytes.to_vec(),
    };
    let mut data = Vec::with_capacity(8 + 32 + 4 + proof_bytes.len());
    data.extend_from_slice(&verify_slh_dsa_rotation_proof_discriminator());
    args.serialize(&mut data)
        .map_err(|_| error!(ArkheError::InvalidStarkRotationProof))?;

    Ok(Instruction {
        program_id: verifier_program,
        accounts: Vec::new(),
        data,
    })
}

/// Valida o endereço de um programa verificador STARK externo proposto e calcula o slot mínimo
/// de ativação respeitando o timelock de 24h (`EMERGENCY_VERIFIER_TIMELOCK_SLOTS`).
pub fn validate_emergency_verifier_proposal(
    upgrade_authority_address: Option<Pubkey>,
    signer: Pubkey,
    verifier_program: Pubkey,
    current_slot: u64,
) -> Result<u64> {
    validate_upgrade_authority(upgrade_authority_address, signer)?;
    require_keys_neq!(
        verifier_program,
        Pubkey::default(),
        ArkheError::InvalidEmergencyVerifierProgram
    );
    require_keys_neq!(
        verifier_program,
        system_program::ID,
        ArkheError::InvalidEmergencyVerifierProgram
    );
    require_keys_neq!(
        verifier_program,
        crate::ID,
        ArkheError::InvalidEmergencyVerifierProgram
    );
    current_slot
        .checked_add(EMERGENCY_VERIFIER_TIMELOCK_SLOTS)
        .ok_or_else(|| error!(ArkheError::EmergencyVerifierTimelockNotElapsed))
}

/// Valida a ativação de um programa verificador STARK emergencial proposto, exigindo
/// `upgrade_authority` BPF e cumprimento integral do timelock mínimo de 24h em slots.
pub fn validate_emergency_verifier_activation(
    upgrade_authority_address: Option<Pubkey>,
    signer: Pubkey,
    pending_verifier_program: Pubkey,
    verifier_activation_slot: u64,
    current_slot: u64,
) -> Result<()> {
    validate_upgrade_authority(upgrade_authority_address, signer)?;
    require_keys_neq!(
        pending_verifier_program,
        Pubkey::default(),
        ArkheError::NoPendingEmergencyVerifier
    );
    require!(
        current_slot >= verifier_activation_slot,
        ArkheError::EmergencyVerifierTimelockNotElapsed
    );
    Ok(())
}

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

/// Valida fail-closed as pré-condições de uma rotação emergencial de autoridade via compromisso
/// SLH-DSA antes de delegar a verificação criptográfica STARK via CPI para `emergency_verifier_program`,
/// garantindo conformidade estrita com o teto de 1232 B/tx da Solana.
#[allow(clippy::too_many_arguments)]
pub fn validate_emergency_stark_rotation(
    checkpoint_authority: Pubkey,
    checkpoint_slh_dsa_root_commitment: [u8; 32],
    checkpoint_emergency_rotation_epoch: u64,
    checkpoint_emergency_verifier_program: Pubkey,
    provided_verifier_program: Pubkey,
    new_authority: Pubkey,
    rotation_epoch: u64,
    envelope_hash: [u8; 32],
    stark_proof: &CompactStarkRotationProof,
) -> Result<[u8; 32]> {
    require_keys_neq!(
        checkpoint_emergency_verifier_program,
        Pubkey::default(),
        ArkheError::StarkEmergencyVerificationDisabled
    );
    require_keys_eq!(
        provided_verifier_program,
        checkpoint_emergency_verifier_program,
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
    require!(
        estimate_emergency_rotate_tx_bytes(stark_proof.proof_bytes.len()) <= MAX_SOLANA_TX_BYTES,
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

    Ok(expected_public_inputs)
}

/// Separador de domínio de folha `AKG-MMR-v2`: `BLAKE3(0x00 || leaf)`.
const MMR_DOMAIN_LEAF: [u8; 1] = [0x00];
/// Separador de domínio de nó interno `AKG-MMR-v2`: `BLAKE3(0x01 || left || right)`.
const MMR_DOMAIN_NODE: [u8; 1] = [0x01];
/// Separador de domínio de empacotamento de picos `AKG-MMR-v2`:
/// `BLAKE3(0x02 || total_leaves_le || right_acc || left_peak)`.
const MMR_DOMAIN_BAG: [u8; 1] = [0x02];

/// Empacota picos `AKG-MMR-v2` da direita para a esquerda sobre picos ordenados da maior para a menor montanha.
pub fn mmr_v2_bag_peaks(total_leaves: u64, peaks: &[[u8; 32]]) -> [u8; 32] {
    match peaks.len() {
        0 => blake3::hashv(&[b""]).to_bytes(),
        1 => peaks[0],
        _ => {
            let mut acc = *peaks.last().expect("peaks non-empty");
            for left_peak in peaks[..peaks.len() - 1].iter().rev() {
                acc = mmr_bag_hash(total_leaves, &acc, left_peak);
            }
            acc
        }
    }
}

/// Calcula o layout determinístico de montanhas `(start_leaf_index, leaf_count, height)` para `total_leaves`.
pub fn mmr_v2_mountain_layout(total_leaves: u64) -> Vec<(u64, u64, u32)> {
    let mut layout = Vec::new();
    let mut offset = 0u64;
    for bit in (0..64u32).rev() {
        let size = 1u64 << bit;
        if (total_leaves & size) != 0 {
            layout.push((offset, size, bit));
            offset += size;
        }
    }
    layout
}

/// Verificador autocontido de prova de inclusão `AKG-MMR-v2` usando a syscall nativa `blake3` da Solana
/// no formato federado (`hashes` + `directions` com `left`/`right`/`bag_peak_<idx>`).
pub fn verify_mmr_inclusion_v2(
    leaf: &[u8],
    leaf_index: u64,
    total_leaves: u64,
    hashes: &[[u8; 32]],
    directions: &[String],
    expected_root: &[u8; 32],
) -> Result<()> {
    require!(*expected_root != [0u8; 32], ArkheError::InvalidMmrRoot);
    require!(total_leaves > 0, ArkheError::InvalidLeafCount);
    require!(leaf_index < total_leaves, ArkheError::MmrIndexOutOfBounds);
    require!(
        hashes.len() <= MAX_MMR_PROOF_HASHES && directions.len() <= MAX_MMR_PROOF_HASHES,
        ArkheError::InvalidMmrProofShape
    );
    require!(
        hashes.len() == directions.len(),
        ArkheError::InvalidMmrProofShape
    );

    let layout = mmr_v2_mountain_layout(total_leaves);
    let mut target_peak_idx = None;
    let mut target_start = 0u64;
    let mut target_height = 0u32;

    for (i, &(start, size, height)) in layout.iter().enumerate() {
        if leaf_index >= start && leaf_index - start < size {
            target_peak_idx = Some(i);
            target_start = start;
            target_height = height;
            break;
        }
    }

    let target_peak_idx = target_peak_idx.ok_or_else(|| error!(ArkheError::MmrIndexOutOfBounds))?;
    let expected_steps = (target_height as usize)
        .checked_add(layout.len().saturating_sub(1))
        .ok_or_else(|| error!(ArkheError::InvalidMmrProofShape))?;
    require!(
        hashes.len() == expected_steps,
        ArkheError::InvalidMmrProofShape
    );

    let mut current = blake3::hashv(&[&MMR_DOMAIN_LEAF, leaf]).to_bytes();
    let mut pos = leaf_index - target_start;

    for step in 0..(target_height as usize) {
        let sibling = &hashes[step];
        let dir = directions[step].as_str();
        let expect_right = (pos & 1) == 0;
        if expect_right {
            require!(dir == "right", ArkheError::InvalidMmrProofDirection);
            current = mmr_node_hash(&current, sibling);
        } else {
            require!(dir == "left", ArkheError::InvalidMmrProofDirection);
            current = mmr_node_hash(sibling, &current);
        }
        pos >>= 1;
    }

    let mut peaks: Vec<Option<[u8; 32]>> = vec![None; layout.len()];
    peaks[target_peak_idx] = Some(current);

    for step in (target_height as usize)..hashes.len() {
        let dir = directions[step].as_str();
        let idx_str = dir
            .strip_prefix("bag_peak_")
            .ok_or_else(|| error!(ArkheError::InvalidMmrProofDirection))?;
        let peak_idx = idx_str
            .parse::<usize>()
            .map_err(|_| error!(ArkheError::InvalidMmrProofDirection))?;
        require!(
            peak_idx < layout.len() && peak_idx != target_peak_idx && peaks[peak_idx].is_none(),
            ArkheError::InvalidMmrPeakIndex
        );
        peaks[peak_idx] = Some(hashes[step]);
    }

    let resolved_peaks: Vec<[u8; 32]> = peaks
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| error!(ArkheError::InvalidMmrProofShape))?;

    let computed_root = mmr_v2_bag_peaks(total_leaves, &resolved_peaks);
    require!(computed_root == *expected_root, ArkheError::MmrRootMismatch);
    Ok(())
}

/// Prova de inclusão `AKG-MMR-v2` serializada para verificação on-chain via syscall nativa `blake3`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct MmrInclusionProofArgs {
    /// Índice baseado em zero da folha na MMR.
    pub leaf_index: u64,
    /// Total de folhas na MMR no momento do checkpoint.
    pub total_leaves: u64,
    /// Nós irmãos da folha até o pico da sua montanha (de baixo para cima).
    pub siblings: Vec<[u8; 32]>,
    /// Picos das montanhas à esquerda da montanha alvo (da maior para a menor).
    pub left_peaks: Vec<[u8; 32]>,
    /// Picos das montanhas à direita da montanha alvo (da maior para a menor).
    pub right_peaks: Vec<[u8; 32]>,
}

/// Calcula `LeafHash = BLAKE3(0x00 || leaf)` usando a syscall nativa `blake3` da Solana.
#[inline]
pub fn mmr_leaf_hash(leaf: &[u8; 32]) -> [u8; 32] {
    blake3::hashv(&[&MMR_DOMAIN_LEAF, leaf]).to_bytes()
}

/// Calcula `NodeHash = BLAKE3(0x01 || left || right)` usando a syscall nativa `blake3` da Solana.
#[inline]
pub fn mmr_node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    blake3::hashv(&[&MMR_DOMAIN_NODE, left, right]).to_bytes()
}

/// Calcula `BagHash = BLAKE3(0x02 || total_leaves_le || right_acc || left_peak)` usando a syscall nativa `blake3`.
#[inline]
pub fn mmr_bag_hash(total_leaves: u64, right_acc: &[u8; 32], left_peak: &[u8; 32]) -> [u8; 32] {
    let total_le = total_leaves.to_le_bytes();
    blake3::hashv(&[&MMR_DOMAIN_BAG, &total_le, right_acc, left_peak]).to_bytes()
}

/// Calcula estritamente a raiz `AKG-MMR-v2` de uma prova de inclusão para `leaf`
/// com profundidade, picos auxiliares e orçamento combinado limitados (`MAX_MMR_PROOF_DEPTH`,
/// `MAX_MMR_PEAKS` e `max_hashes` específico da instrução).
pub fn compute_akg_mmr_v2_root(
    leaf: &[u8; 32],
    proof: &MmrInclusionProofArgs,
    max_hashes: usize,
) -> Result<[u8; 32]> {
    require!(proof.total_leaves > 0, ArkheError::InvalidLeafCount);
    require!(
        proof.leaf_index < proof.total_leaves,
        ArkheError::InvalidMmrProof
    );
    require!(
        proof.siblings.len() <= MAX_MMR_PROOF_DEPTH,
        ArkheError::MmrProofDepthExceeded
    );
    let aux_peaks = proof
        .left_peaks
        .len()
        .checked_add(proof.right_peaks.len())
        .ok_or_else(|| error!(ArkheError::MmrProofDepthExceeded))?;
    require!(
        aux_peaks <= MAX_MMR_PEAKS,
        ArkheError::MmrProofDepthExceeded
    );
    let total_hashes = proof
        .siblings
        .len()
        .checked_add(aux_peaks)
        .ok_or_else(|| error!(ArkheError::MmrProofDepthExceeded))?;
    require!(
        total_hashes <= max_hashes,
        ArkheError::MmrProofDepthExceeded
    );

    // Decompõe `total_leaves` em montanhas (potências de 2 da maior para a menor).
    let mut layout: Vec<(u64, u64, usize)> = Vec::new();
    let mut current_idx: u64 = 0;
    let mut remaining = proof.total_leaves;
    while remaining > 0 {
        let height = (63 - remaining.leading_zeros()) as usize;
        let size = 1u64 << height;
        layout.push((current_idx, size, height));
        current_idx = current_idx
            .checked_add(size)
            .ok_or_else(|| error!(ArkheError::InvalidMmrProof))?;
        remaining -= size;
    }

    // Localiza a montanha que contém `proof.leaf_index`.
    let mut target_peak_idx = None;
    for (idx, &(start, size, height)) in layout.iter().enumerate() {
        let end = start
            .checked_add(size)
            .ok_or_else(|| error!(ArkheError::InvalidMmrProof))?;
        if proof.leaf_index >= start && proof.leaf_index < end {
            target_peak_idx = Some((idx, start, height));
            break;
        }
    }
    let (peak_idx, mountain_start, expected_height) =
        target_peak_idx.ok_or_else(|| error!(ArkheError::InvalidMmrProof))?;

    require!(
        expected_height <= MAX_MMR_PROOF_DEPTH,
        ArkheError::MmrProofDepthExceeded
    );
    require!(
        proof.siblings.len() == expected_height,
        ArkheError::InvalidMmrProof
    );
    require!(
        proof.left_peaks.len() == peak_idx,
        ArkheError::InvalidMmrProof
    );
    require!(
        proof.right_peaks.len() == layout.len().saturating_sub(peak_idx + 1),
        ArkheError::InvalidMmrProof
    );

    // Sobe da folha até o pico da montanha alvo.
    let mut acc = mmr_leaf_hash(leaf);
    let mut local_pos = proof.leaf_index - mountain_start;
    for sibling in &proof.siblings {
        if (local_pos & 1) == 0 {
            acc = mmr_node_hash(&acc, sibling);
        } else {
            acc = mmr_node_hash(sibling, &acc);
        }
        local_pos >>= 1;
    }

    // Empacota os picos da direita para a esquerda conforme `AKG-MMR-v2`.
    let mut peaks = Vec::with_capacity(layout.len());
    peaks.extend_from_slice(&proof.left_peaks);
    peaks.push(acc);
    peaks.extend_from_slice(&proof.right_peaks);

    let computed_root = match peaks.len() {
        0 => return err!(ArkheError::InvalidMmrProof),
        1 => peaks[0],
        _ => {
            let mut bagged = peaks[peaks.len() - 1];
            for peak in peaks[..peaks.len() - 1].iter().rev() {
                bagged = mmr_bag_hash(proof.total_leaves, &bagged, peak);
            }
            bagged
        }
    };

    require!(computed_root != [0u8; 32], ArkheError::InvalidMmrRoot);
    Ok(computed_root)
}

/// Verifica estritamente uma prova de inclusão `AKG-MMR-v2` para `leaf` contra `expected_root`
/// com profundidade, picos auxiliares e orçamento combinado limitados (`MAX_MMR_PROOF_DEPTH`,
/// `MAX_MMR_PEAKS` e `max_hashes` específico da instrução).
pub fn verify_akg_mmr_v2_inclusion(
    leaf: &[u8; 32],
    proof: &MmrInclusionProofArgs,
    expected_root: &[u8; 32],
    max_hashes: usize,
) -> Result<()> {
    require!(*expected_root != [0u8; 32], ArkheError::InvalidMmrRoot);
    let computed_root = compute_akg_mmr_v2_root(leaf, proof, max_hashes)?;
    require!(computed_root == *expected_root, ArkheError::InvalidMmrProof);
    Ok(())
}

/// Verifica estritamente uma prova de inclusão `AKG-MMR-v2` contra o histórico recente de
/// raízes do `MmrRootCheckpoint` (`checkpoint.contains_root(&computed_root)`) sob a guarda
/// monotônica `proof.total_leaves > 0 && proof.total_leaves <= checkpoint.leaf_count`,
/// retornando a raiz `computed_root` efetivamente verificada.
pub fn verify_akg_mmr_v2_against_checkpoint(
    leaf: &[u8; 32],
    proof: &MmrInclusionProofArgs,
    checkpoint: &MmrRootCheckpoint,
    max_hashes: usize,
) -> Result<[u8; 32]> {
    require!(checkpoint.root != [0u8; 32], ArkheError::InvalidMmrRoot);
    require!(
        checkpoint.leaf_count > 0
            && proof.total_leaves > 0
            && proof.total_leaves <= checkpoint.leaf_count,
        ArkheError::InvalidLeafCount
    );

    let computed_root = compute_akg_mmr_v2_root(leaf, proof, max_hashes)?;
    require!(
        checkpoint.contains_root(&computed_root),
        ArkheError::InvalidMmrProof
    );

    Ok(computed_root)
}

/// Validates that a proposed or initial checkpoint authority key is usable.
pub fn validate_authority_pubkey(authority: Pubkey) -> Result<()> {
    require_keys_neq!(authority, Pubkey::default(), ArkheError::InvalidAuthority);
    require_keys_neq!(authority, system_program::ID, ArkheError::InvalidAuthority);
    require_keys_neq!(authority, crate::ID, ArkheError::InvalidAuthority);
    Ok(())
}

/// Validates that the signer matches the program's configured BPF upgrade authority.
pub fn validate_upgrade_authority(
    upgrade_authority_address: Option<Pubkey>,
    signer: Pubkey,
) -> Result<()> {
    match upgrade_authority_address {
        Some(expected) if expected == signer => Ok(()),
        _ => err!(ArkheError::UnauthorizedUpgradeAuthority),
    }
}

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

/// Validates inputs for anchoring a deterministic `Work` provenance PDA.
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
    amount: u64,
    recipient: Pubkey,
    work_authority: Pubkey,
    settlement_id: [u8; 32],
    current_slot: u64,
    expiry_slot: u64,
) -> Result<()> {
    require!(amount > 0, ArkheError::ZeroRoyaltyAmount);
    require!(record_hash != [0u8; 32], ArkheError::InvalidRecordHash);
    require!(settlement_id != [0u8; 32], ArkheError::InvalidSettlementId);
    require_keys_neq!(recipient, Pubkey::default(), ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, system_program::ID, ArkheError::InvalidRecipient);
    require_keys_neq!(recipient, crate::ID, ArkheError::InvalidRecipient);
    require_keys_eq!(recipient, work_authority, ArkheError::UnauthorizedRecipient);
    require!(current_slot <= expiry_slot, ArkheError::VoucherExpired);
    Ok(())
}

/// Constrói a mensagem canônica v2 de 161 bytes assinada por `checkpoint.authority` para um
/// voucher de liquidação de royalty com byte explícito de modo (`settlement_mode`).
pub fn build_settlement_voucher_message(
    program_id: &Pubkey,
    record_hash: &[u8; 32],
    recipient: &Pubkey,
    amount: u64,
    settlement_id: &[u8; 32],
    expiry_slot: u64,
    settlement_mode: u8,
) -> [u8; ROYALTY_VOUCHER_MESSAGE_LEN] {
    let mut message = [0u8; ROYALTY_VOUCHER_MESSAGE_LEN];
    message[0..16].copy_from_slice(ROYALTY_VOUCHER_DOMAIN_V2);
    message[16..48].copy_from_slice(program_id.as_ref());
    message[48..80].copy_from_slice(record_hash);
    message[80..112].copy_from_slice(recipient.as_ref());
    message[112..120].copy_from_slice(&amount.to_le_bytes());
    message[120..152].copy_from_slice(settlement_id);
    message[152..160].copy_from_slice(&expiry_slot.to_le_bytes());
    message[160] = settlement_mode;
    message
}

/// Constrói a mensagem canônica de 120 bytes assinada por `checkpoint.authority` para
/// pré-autorizar a ancoragem de um PDA global `Work` vinculando `(record_hash, authority, expiry_slot)`.
pub fn build_anchor_authorization_message(
    program_id: &Pubkey,
    record_hash: &[u8; 32],
    authority: &Pubkey,
    expiry_slot: u64,
) -> [u8; ANCHOR_AUTH_MESSAGE_LEN] {
    let mut message = [0u8; ANCHOR_AUTH_MESSAGE_LEN];
    message[0..16].copy_from_slice(ANCHOR_AUTH_DOMAIN);
    message[16..48].copy_from_slice(program_id.as_ref());
    message[48..80].copy_from_slice(record_hash);
    message[80..112].copy_from_slice(authority.as_ref());
    message[112..120].copy_from_slice(&expiry_slot.to_le_bytes());
    message
}

fn read_u16_le(data: &[u8], offset: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(offset..offset + 2)
        .ok_or_else(|| error!(ArkheError::InvalidVoucherSignature))?
        .try_into()
        .map_err(|_| error!(ArkheError::InvalidVoucherSignature))?;
    Ok(u16::from_le_bytes(bytes))
}

/// Introspects a preceding native Solana `Ed25519SigVerify` precompile instruction
/// and verifies that:
/// - It targets the exact native Ed25519 precompile program ID with no accounts.
/// - It verifies exactly one signature with zero cross-instruction offset indirection.
/// - The embedded public key matches `expected_authority` verbatim.
/// - The embedded message matches `expected_message` verbatim.
pub fn verify_ed25519_voucher_instruction(
    ix: &Instruction,
    expected_authority: &Pubkey,
    expected_message: &[u8],
) -> Result<()> {
    require_keys_eq!(
        ix.program_id,
        ed25519_program::ID,
        ArkheError::InvalidVoucherSignature
    );
    require!(ix.accounts.is_empty(), ArkheError::InvalidVoucherSignature);
    require!(
        ix.data.len() >= ED25519_HEADER_LEN,
        ArkheError::InvalidVoucherSignature
    );

    let num_signatures = ix.data[0];
    let padding = ix.data[1];
    require!(
        num_signatures == 1 && padding == 0,
        ArkheError::InvalidVoucherSignature
    );

    let signature_offset = read_u16_le(&ix.data, 2)? as usize;
    let signature_ix_index = read_u16_le(&ix.data, 4)?;
    let public_key_offset = read_u16_le(&ix.data, 6)? as usize;
    let public_key_ix_index = read_u16_le(&ix.data, 8)?;
    let message_data_offset = read_u16_le(&ix.data, 10)? as usize;
    let message_data_size = read_u16_le(&ix.data, 12)? as usize;
    let message_ix_index = read_u16_le(&ix.data, 14)?;

    // Strictly forbid cross-instruction offset indirection: all fields must live inline.
    require!(
        signature_ix_index == u16::MAX
            && public_key_ix_index == u16::MAX
            && message_ix_index == u16::MAX,
        ArkheError::InvalidVoucherSignature
    );

    // Offsets must not overlap the 16-byte header.
    require!(
        signature_offset >= ED25519_HEADER_LEN
            && public_key_offset >= ED25519_HEADER_LEN
            && message_data_offset >= ED25519_HEADER_LEN,
        ArkheError::InvalidVoucherSignature
    );

    let sig_end = signature_offset
        .checked_add(64)
        .ok_or_else(|| error!(ArkheError::InvalidVoucherSignature))?;
    let pk_end = public_key_offset
        .checked_add(32)
        .ok_or_else(|| error!(ArkheError::InvalidVoucherSignature))?;
    let msg_end = message_data_offset
        .checked_add(message_data_size)
        .ok_or_else(|| error!(ArkheError::InvalidVoucherSignature))?;

    require!(
        sig_end <= ix.data.len() && pk_end <= ix.data.len() && msg_end <= ix.data.len(),
        ArkheError::InvalidVoucherSignature
    );

    let pubkey_bytes = &ix.data[public_key_offset..pk_end];
    require!(
        pubkey_bytes == expected_authority.as_ref(),
        ArkheError::InvalidVoucherSignature
    );

    require!(
        message_data_size == expected_message.len(),
        ArkheError::InvalidVoucherSignature
    );
    let message_bytes = &ix.data[message_data_offset..msg_end];
    require!(
        message_bytes == expected_message,
        ArkheError::InvalidVoucherSignature
    );

    Ok(())
}

#[program]
pub mod arkhe_verify {
    use super::*;

    /// Initializes the singleton `MmrRootCheckpoint` PDA.
    ///
    /// Strictly gated on the BPF Upgradeable Loader upgrade authority of this program.
    pub fn initialize_checkpoint(
        ctx: Context<InitializeCheckpoint>,
        authority: Pubkey,
    ) -> Result<()> {
        validate_upgrade_authority(
            ctx.accounts.program_data.upgrade_authority_address,
            ctx.accounts.upgrade_authority.key(),
        )?;
        validate_authority_pubkey(authority)?;

        let slot = Clock::get()?.slot;
        let checkpoint = &mut ctx.accounts.checkpoint;
        checkpoint.authority = authority;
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
        checkpoint.emergency_verifier_program = Pubkey::default();
        checkpoint.pending_verifier_program = Pubkey::default();
        checkpoint.verifier_activation_slot = 0;

        emit!(CheckpointInitializedEvent {
            upgrade_authority: ctx.accounts.upgrade_authority.key(),
            authority,
            slot,
        });

        Ok(())
    }

    /// Proposes a new checkpoint authority for two-step key rotation.
    pub fn propose_authority(ctx: Context<ProposeAuthority>, new_authority: Pubkey) -> Result<()> {
        validate_authority_pubkey(new_authority)?;
        require_keys_neq!(
            new_authority,
            ctx.accounts.checkpoint.authority,
            ArkheError::InvalidAuthority
        );

        let slot = Clock::get()?.slot;
        let checkpoint = &mut ctx.accounts.checkpoint;
        checkpoint.pending_authority = new_authority;

        emit!(AuthorityProposedEvent {
            current_authority: checkpoint.authority,
            pending_authority: new_authority,
            slot,
        });

        Ok(())
    }

    /// Accepts a pending checkpoint authority rotation.
    pub fn accept_authority(ctx: Context<AcceptAuthority>) -> Result<()> {
        let slot = Clock::get()?.slot;
        let checkpoint = &mut ctx.accounts.checkpoint;
        let previous_authority = checkpoint.authority;
        let new_authority = ctx.accounts.new_authority.key();

        checkpoint.authority = new_authority;
        checkpoint.pending_authority = Pubkey::default();

        emit!(AuthorityAcceptedEvent {
            previous_authority,
            new_authority,
            slot,
        });

        Ok(())
    }

    /// Updates the latest authorized `AKG-MMR-v2` root checkpoint PDA.
    ///
    /// Requires `MmrRootCheckpoint` to have been initialized via `initialize_checkpoint`,
    /// restricts updates to `checkpoint.authority`, and enforces monotonic `leaf_count`.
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

    /// Propõe um programa verificador STARK externo para rotação emergencial SLH-DSA,
    /// sujeito a timelock mínimo de 24h (`EMERGENCY_VERIFIER_TIMELOCK_SLOTS`) e restrito
    /// exclusivamente à `upgrade_authority` BPF (`BpfLoaderUpgradeable`).
    pub fn propose_emergency_verifier(
        ctx: Context<ProposeEmergencyVerifier>,
        verifier_program: Pubkey,
    ) -> Result<()> {
        let slot = Clock::get()?.slot;
        let activation_slot = validate_emergency_verifier_proposal(
            ctx.accounts.program_data.upgrade_authority_address,
            ctx.accounts.upgrade_authority.key(),
            verifier_program,
            slot,
        )?;

        let checkpoint = &mut ctx.accounts.checkpoint;
        checkpoint.pending_verifier_program = verifier_program;
        checkpoint.verifier_activation_slot = activation_slot;
        checkpoint.updated_at_slot = slot;

        emit!(EmergencyVerifierProposedEvent {
            upgrade_authority: ctx.accounts.upgrade_authority.key(),
            pending_verifier_program: verifier_program,
            activation_slot,
            slot,
        });

        Ok(())
    }

    /// Ativa o programa verificador STARK emergencial previamente proposto após o decurso
    /// completo do timelock de 24h, restrito exclusivamente à `upgrade_authority` BPF.
    pub fn activate_emergency_verifier(ctx: Context<ActivateEmergencyVerifier>) -> Result<()> {
        let slot = Clock::get()?.slot;
        let checkpoint = &mut ctx.accounts.checkpoint;
        validate_emergency_verifier_activation(
            ctx.accounts.program_data.upgrade_authority_address,
            ctx.accounts.upgrade_authority.key(),
            checkpoint.pending_verifier_program,
            checkpoint.verifier_activation_slot,
            slot,
        )?;

        let previous_verifier_program = checkpoint.emergency_verifier_program;
        let emergency_verifier_program = checkpoint.pending_verifier_program;
        checkpoint.emergency_verifier_program = emergency_verifier_program;
        checkpoint.pending_verifier_program = Pubkey::default();
        checkpoint.verifier_activation_slot = 0;
        checkpoint.updated_at_slot = slot;

        emit!(EmergencyVerifierActivatedEvent {
            upgrade_authority: ctx.accounts.upgrade_authority.key(),
            previous_verifier_program,
            emergency_verifier_program,
            slot,
        });

        Ok(())
    }

    /// Substitui `checkpoint.authority` mediante delegação CPI fail-closed para
    /// `checkpoint.emergency_verifier_program` (`verify_slh_dsa_rotation_proof`),
    /// exigindo retorno `Ok(())` do verificador externo e conformidade estrita com < 1232 B/tx.
    pub fn emergency_rotate_authority_with_stark(
        ctx: Context<EmergencyRotateAuthorityWithStark>,
        new_authority: Pubkey,
        rotation_epoch: u64,
        envelope_hash: [u8; 32],
        stark_proof: CompactStarkRotationProof,
    ) -> Result<()> {
        let checkpoint = &mut ctx.accounts.checkpoint;
        let verifier_program_key = ctx.accounts.emergency_verifier_program.key();
        let public_inputs_digest = validate_emergency_stark_rotation(
            checkpoint.authority,
            checkpoint.slh_dsa_root_commitment,
            checkpoint.emergency_rotation_epoch,
            checkpoint.emergency_verifier_program,
            verifier_program_key,
            new_authority,
            rotation_epoch,
            envelope_hash,
            &stark_proof,
        )?;
        require!(
            ctx.accounts.emergency_verifier_program.executable,
            ArkheError::StarkEmergencyVerificationDisabled
        );

        let cpi_ix = build_verify_slh_dsa_rotation_proof_cpi_instruction(
            checkpoint.emergency_verifier_program,
            public_inputs_digest,
            &stark_proof.proof_bytes,
        )?;
        invoke(
            &cpi_ix,
            &[ctx.accounts.emergency_verifier_program.to_account_info()],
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

    /// Verifica on-chain uma prova de inclusão `AKG-MMR-v2` (via syscall nativa `blake3`)
    /// contra o histórico recente de 16 raízes armazenado em `MmrRootCheckpoint.root_history`
    /// com guarda monotônica `proof.total_leaves <= checkpoint.leaf_count` e profundidade limitada.
    pub fn verify_mmr_inclusion(
        ctx: Context<VerifyMmrInclusion>,
        leaf: [u8; 32],
        proof: MmrInclusionProofArgs,
    ) -> Result<()> {
        let checkpoint = &ctx.accounts.checkpoint;
        let computed_root = verify_akg_mmr_v2_against_checkpoint(
            &leaf,
            &proof,
            checkpoint,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES,
        )?;

        let slot = Clock::get()?.slot;
        emit!(MmrInclusionVerifiedEvent {
            leaf,
            leaf_index: proof.leaf_index,
            total_leaves: proof.total_leaves,
            root: computed_root,
            slot,
        });

        Ok(())
    }

    /// Anchors a 32-byte BLAKE3 work `record_hash` and C2PA `metadata_uri` into a
    /// deterministic `Work` PDA bound to the signing creator `authority` with Ed25519
    /// pre-authorization signed by `checkpoint.authority`.
    pub fn anchor_record(
        ctx: Context<AnchorRecord>,
        record_hash: [u8; 32],
        metadata_uri: String,
        expiry_slot: u64,
    ) -> Result<()> {
        let checkpoint_authority = ctx.accounts.checkpoint.authority;
        validate_authority_pubkey(checkpoint_authority)?;

        let normalized_uri = validate_anchor_record(record_hash, &metadata_uri)?;
        let authority_key = ctx.accounts.authority.key();
        let slot = Clock::get()?.slot;
        require!(slot <= expiry_slot, ArkheError::VoucherExpired);

        let ixs_info = ctx.accounts.instructions_sysvar.to_account_info();
        let current_ix_index = sysvar_instructions::load_current_index_checked(&ixs_info)
            .map_err(|_| error!(ArkheError::InvalidInstructionsSysvar))?
            as usize;
        require!(current_ix_index > 0, ArkheError::MissingVoucherSignature);

        let prev_ix =
            sysvar_instructions::load_instruction_at_checked(current_ix_index - 1, &ixs_info)
                .map_err(|_| error!(ArkheError::MissingVoucherSignature))?;

        let expected_message = build_anchor_authorization_message(
            &crate::ID,
            &record_hash,
            &authority_key,
            expiry_slot,
        );
        verify_ed25519_voucher_instruction(&prev_ix, &checkpoint_authority, &expected_message)?;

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

    /// Settles a SOL royalty payment from `payer` to `work.authority` via System Program CPI
    /// after verifying an anchored `Work` PDA, a preceding Ed25519 v2 voucher (`mode = 0x00`)
    /// signed by `checkpoint.authority`, and initializing a single-use `RoyaltyReceipt` PDA.
    pub fn settle_royalty(
        ctx: Context<SettleRoyalty>,
        record_hash: [u8; 32],
        amount: u64,
        settlement_id: [u8; 32],
        expiry_slot: u64,
    ) -> Result<()> {
        execute_royalty_settlement(
            ctx,
            record_hash,
            amount,
            settlement_id,
            expiry_slot,
            ROYALTY_SETTLEMENT_MODE_DIRECT,
        )
    }

    /// Liquida um pagamento de royalty em SOL exigindo adicionalmente uma prova de inclusão
    /// `AKG-MMR-v2` válida vinculando `record_hash` a uma raiz presente no histórico recente
    /// de `MmrRootCheckpoint.root_history` (com guarda monotônica `proof.total_leaves <= checkpoint.leaf_count`),
    /// validando voucher v2 exclusivo do modo MMR (`mode = 0x01`).
    pub fn settle_royalty_with_mmr_proof(
        ctx: Context<SettleRoyalty>,
        record_hash: [u8; 32],
        amount: u64,
        settlement_id: [u8; 32],
        expiry_slot: u64,
        proof: MmrInclusionProofArgs,
    ) -> Result<()> {
        let checkpoint = &ctx.accounts.checkpoint;
        let computed_root = verify_akg_mmr_v2_against_checkpoint(
            &record_hash,
            &proof,
            checkpoint,
            MAX_SETTLE_MMR_SINGLE_TX_HASHES,
        )?;

        let slot = Clock::get()?.slot;
        emit!(MmrInclusionVerifiedEvent {
            leaf: record_hash,
            leaf_index: proof.leaf_index,
            total_leaves: proof.total_leaves,
            root: computed_root,
            slot,
        });

        execute_royalty_settlement(
            ctx,
            record_hash,
            amount,
            settlement_id,
            expiry_slot,
            ROYALTY_SETTLEMENT_MODE_MMR,
        )
    }
}

/// Helper privado compartilhado por `settle_royalty` (`0x00`) e `settle_royalty_with_mmr_proof` (`0x01`)
/// para validar o voucher v2 com separação criptográfica explícita de modo e efetuar a liquidação.
fn execute_royalty_settlement(
    ctx: Context<SettleRoyalty>,
    record_hash: [u8; 32],
    amount: u64,
    settlement_id: [u8; 32],
    expiry_slot: u64,
    settlement_mode: u8,
) -> Result<()> {
    let checkpoint_authority = ctx.accounts.checkpoint.authority;
    validate_authority_pubkey(checkpoint_authority)?;

    let recipient_key = ctx.accounts.recipient.key();
    let work_authority = ctx.accounts.work.authority;
    let slot = Clock::get()?.slot;
    validate_royalty_settlement(
        record_hash,
        amount,
        recipient_key,
        work_authority,
        settlement_id,
        slot,
        expiry_slot,
    )?;

    let ixs_info = ctx.accounts.instructions_sysvar.to_account_info();
    let current_ix_index = sysvar_instructions::load_current_index_checked(&ixs_info)
        .map_err(|_| error!(ArkheError::InvalidInstructionsSysvar))?
        as usize;
    require!(current_ix_index > 0, ArkheError::MissingVoucherSignature);

    let prev_ix = sysvar_instructions::load_instruction_at_checked(current_ix_index - 1, &ixs_info)
        .map_err(|_| error!(ArkheError::MissingVoucherSignature))?;

    let expected_message = build_settlement_voucher_message(
        &crate::ID,
        &record_hash,
        &recipient_key,
        amount,
        &settlement_id,
        expiry_slot,
        settlement_mode,
    );
    verify_ed25519_voucher_instruction(&prev_ix, &checkpoint_authority, &expected_message)?;

    let cpi_ctx = CpiContext::new(
        ctx.accounts.system_program.to_account_info(),
        system_program::Transfer {
            from: ctx.accounts.payer.to_account_info(),
            to: ctx.accounts.recipient.to_account_info(),
        },
    );
    system_program::transfer(cpi_ctx, amount)?;

    let receipt = &mut ctx.accounts.receipt;
    receipt.settlement_id = settlement_id;
    receipt.record_hash = record_hash;
    receipt.payer = ctx.accounts.payer.key();
    receipt.recipient = recipient_key;
    receipt.amount = amount;
    receipt.settled_at_slot = slot;
    receipt.bump = ctx.bumps.receipt;

    emit!(RoyaltySettledEvent {
        settlement_id,
        record_hash,
        payer: ctx.accounts.payer.key(),
        recipient: recipient_key,
        amount,
        slot,
    });

    Ok(())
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
    #[account(mut)]
    pub upgrade_authority: Signer<'info>,
    #[account(
        constraint = program.programdata_address()? == Some(program_data.key())
            @ ArkheError::InvalidProgramData
    )]
    pub program: Program<'info, ArkheVerify>,
    #[account(
        constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key())
            @ ArkheError::UnauthorizedUpgradeAuthority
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
        constraint = checkpoint.pending_authority != Pubkey::default()
            @ ArkheError::NoPendingAuthority,
        constraint = checkpoint.pending_authority == new_authority.key()
            @ ArkheError::UnauthorizedPendingAuthority,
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
pub struct VerifyMmrInclusion<'info> {
    #[account(
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
}

#[derive(Accounts)]
#[instruction(record_hash: [u8; 32])]
pub struct AnchorRecord<'info> {
    #[account(
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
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
    /// CHECK: Verified by address constraint to be the Solana Instructions sysvar.
    #[account(address = sysvar_instructions::ID @ ArkheError::InvalidInstructionsSysvar)]
    pub instructions_sysvar: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(record_hash: [u8; 32], amount: u64, settlement_id: [u8; 32], expiry_slot: u64)]
pub struct SettleRoyalty<'info> {
    #[account(
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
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
        seeds = [RECEIPT_SEED, settlement_id.as_ref()],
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
    /// CHECK: Verified by address constraint to be the Solana Instructions sysvar.
    #[account(address = sysvar_instructions::ID @ ArkheError::InvalidInstructionsSysvar)]
    pub instructions_sysvar: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct ProposeEmergencyVerifier<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub upgrade_authority: Signer<'info>,
    #[account(
        constraint = program.programdata_address()? == Some(program_data.key())
            @ ArkheError::InvalidProgramData
    )]
    pub program: Program<'info, ArkheVerify>,
    #[account(
        constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key())
            @ ArkheError::UnauthorizedUpgradeAuthority
    )]
    pub program_data: Account<'info, ProgramData>,
}

#[derive(Accounts)]
pub struct ActivateEmergencyVerifier<'info> {
    #[account(
        mut,
        seeds = [MMR_ROOT_SEED],
        bump = checkpoint.bump,
    )]
    pub checkpoint: Account<'info, MmrRootCheckpoint>,
    pub upgrade_authority: Signer<'info>,
    #[account(
        constraint = program.programdata_address()? == Some(program_data.key())
            @ ArkheError::InvalidProgramData
    )]
    pub program: Program<'info, ArkheVerify>,
    #[account(
        constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key())
            @ ArkheError::UnauthorizedUpgradeAuthority
    )]
    pub program_data: Account<'info, ProgramData>,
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
    /// CHECK: Validado fail-closed contra `checkpoint.emergency_verifier_program` (não nulo e executável) antes do `invoke` CPI.
    pub emergency_verifier_program: UncheckedAccount<'info>,
}

/// On-chain `AKG-MMR-v2` root checkpoint with a 16-entry ring buffer of recent roots.
///
/// Fase 1 (I-WG-06): inclui `slh_dsa_root_commitment` (32 bytes BLAKE3) ancorado on-chain
/// para verificação off-chain SLH-DSA-SHA2-128s; a verificação PQ-STARK on-chain delega via CPI
/// fail-closed para `emergency_verifier_program` (default zerado / desabilitado até ativação
/// via `upgrade_authority` BPF com timelock de 24h).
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
    /// Programa verificador STARK externo autorizado para CPI (default `Pubkey::default()`, fail-closed).
    pub emergency_verifier_program: Pubkey,
    /// Programa verificador STARK externo pendente de ativação após timelock de 24h.
    pub pending_verifier_program: Pubkey,
    /// Slot mínimo no qual `pending_verifier_program` pode ser ativado pela `upgrade_authority` BPF.
    pub verifier_activation_slot: u64,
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

/// Single-use on-chain receipt PDA preventing replay of a signed royalty settlement voucher.
#[account]
#[derive(InitSpace)]
pub struct RoyaltyReceipt {
    pub settlement_id: [u8; 32],
    pub record_hash: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub settled_at_slot: u64,
    pub bump: u8,
}

#[event]
pub struct CheckpointInitializedEvent {
    pub upgrade_authority: Pubkey,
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
    pub settlement_id: [u8; 32],
    pub record_hash: [u8; 32],
    pub payer: Pubkey,
    pub recipient: Pubkey,
    pub amount: u64,
    pub slot: u64,
}

#[event]
pub struct MmrInclusionVerifiedEvent {
    pub leaf: [u8; 32],
    pub leaf_index: u64,
    pub total_leaves: u64,
    pub root: [u8; 32],
    pub slot: u64,
}

#[event]
pub struct SlhDsaCommitmentUpdatedEvent {
    pub signer: Pubkey,
    pub previous_commitment: [u8; 32],
    pub new_commitment: [u8; 32],
    pub slot: u64,
}

#[event]
pub struct EmergencyVerifierProposedEvent {
    pub upgrade_authority: Pubkey,
    pub pending_verifier_program: Pubkey,
    pub activation_slot: u64,
    pub slot: u64,
}

#[event]
pub struct EmergencyVerifierActivatedEvent {
    pub upgrade_authority: Pubkey,
    pub previous_verifier_program: Pubkey,
    pub emergency_verifier_program: Pubkey,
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
    #[msg("Chave pública de autoridade inválida.")]
    InvalidAuthority,
    #[msg("Nenhuma rotação de autoridade pendente foi proposta.")]
    NoPendingAuthority,
    #[msg("Apenas a autoridade pendente proposta pode aceitar a titularidade.")]
    UnauthorizedPendingAuthority,
    #[msg("Identificador de liquidação inválido: não pode ser nulo.")]
    InvalidSettlementId,
    #[msg("Voucher de liquidação expirado para o slot atual.")]
    VoucherExpired,
    #[msg("Conta sysvar de instruções Solana inválida.")]
    InvalidInstructionsSysvar,
    #[msg("Instrução Ed25519 de verificação de assinatura do voucher ausente.")]
    MissingVoucherSignature,
    #[msg("Assinatura Ed25519 do voucher de liquidação inválida ou não autorizada.")]
    InvalidVoucherSignature,
    #[msg("A URI de metadados C2PA não pode estar vazia.")]
    EmptyMetadataUri,
    #[msg("A URI de metadados C2PA excede o limite máximo de 200 bytes UTF-8.")]
    MetadataUriTooLong,
    #[msg("A URI de metadados C2PA contém caracteres de controle inválidos.")]
    InvalidMetadataUri,
    #[msg("O destinatário do royalty deve corresponder à autoridade registrada da obra.")]
    UnauthorizedRecipient,
    #[msg("Profundidade ou número de picos da prova MMR excede o limite on-chain.")]
    MmrProofDepthExceeded,
    #[msg("Prova de inclusão AKG-MMR-v2 inválida para a raiz ancorada no checkpoint.")]
    InvalidMmrProof,
    #[msg("Índice de folha MMR fora dos limites do checkpoint.")]
    MmrIndexOutOfBounds,
    #[msg("Formato ou comprimento inválido de prova de inclusão AKG-MMR-v2.")]
    InvalidMmrProofShape,
    #[msg("Direção inválida na prova de inclusão AKG-MMR-v2.")]
    InvalidMmrProofDirection,
    #[msg("Índice de pico inválido ou duplicado na prova de inclusão AKG-MMR-v2.")]
    InvalidMmrPeakIndex,
    #[msg("Raiz AKG-MMR-v2 recalculada não corresponde ao checkpoint on-chain.")]
    MmrRootMismatch,
    #[msg("Compromisso SLH-DSA inválido: o resumo BLAKE3 de 32 bytes não pode ser nulo.")]
    InvalidSlhDsaCommitment,
    #[msg("Apenas a autoridade atual do checkpoint ou a upgrade_authority pode atualizar o compromisso SLH-DSA.")]
    UnauthorizedSlhDsaCommitmentAuthority,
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
    #[msg("Programa verificador STARK emergencial inválido (nulo, System Program ou próprio programa).")]
    InvalidEmergencyVerifierProgram,
    #[msg("Nenhum programa verificador STARK emergencial pendente para ativação.")]
    NoPendingEmergencyVerifier,
    #[msg("Timelock mínimo de 24h em slots para ativação do verificador STARK ainda não expirou.")]
    EmergencyVerifierTimelockNotElapsed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use anchor_lang::solana_program::instruction::AccountMeta;
    use anchor_lang::{AccountDeserialize, AccountSerialize, InstructionData};

    fn make_ed25519_ix(
        authority: &Pubkey,
        signature: &[u8; 64],
        message: &[u8],
        sig_ix_idx: u16,
        pk_ix_idx: u16,
        msg_ix_idx: u16,
    ) -> Instruction {
        let public_key_offset: u16 = 16;
        let signature_offset: u16 = 48;
        let message_data_offset: u16 = 112;
        let message_data_size: u16 = message.len() as u16;

        let mut data = Vec::with_capacity(112 + message.len());
        data.push(1u8); // num_signatures
        data.push(0u8); // padding
        data.extend_from_slice(&signature_offset.to_le_bytes());
        data.extend_from_slice(&sig_ix_idx.to_le_bytes());
        data.extend_from_slice(&public_key_offset.to_le_bytes());
        data.extend_from_slice(&pk_ix_idx.to_le_bytes());
        data.extend_from_slice(&message_data_offset.to_le_bytes());
        data.extend_from_slice(&message_data_size.to_le_bytes());
        data.extend_from_slice(&msg_ix_idx.to_le_bytes());
        data.extend_from_slice(authority.as_ref());
        data.extend_from_slice(signature);
        data.extend_from_slice(message);

        Instruction {
            program_id: ed25519_program::ID,
            accounts: vec![],
            data,
        }
    }

    #[test]
    fn program_id_and_account_layouts_match_contract() {
        assert_eq!(
            crate::ID.to_string(),
            "85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY"
        );
        // 32 (authority) + 32 (pending_authority) + 32 (root) + 8 (leaf_count)
        // + 8 (updated_at_slot) + 16*32 (root_history) + 1 + 1 + 32 (slh_dsa_root_commitment)
        // + 1 (bump) + 8 (emergency_rotation_epoch) + 32 (emergency_verifier_program)
        // + 32 (pending_verifier_program) + 8 (verifier_activation_slot)
        assert_eq!(MmrRootCheckpoint::INIT_SPACE, 739);
        // 32 (authority) + 32 (record_hash) + (4 + 200) (metadata_uri) + 8 (anchored_at_slot) + 1 (bump)
        assert_eq!(Work::INIT_SPACE, 277);
        // 32 (settlement_id) + 32 (record_hash) + 32 (payer) + 32 (recipient) + 8 (amount) + 8 (settled_at_slot) + 1 (bump)
        assert_eq!(RoyaltyReceipt::INIT_SPACE, 145);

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
            emergency_verifier_program: Pubkey::default(),
            pending_verifier_program: Pubkey::default(),
            verifier_activation_slot: 0,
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
        assert_eq!(decoded.emergency_verifier_program, Pubkey::default());
        assert_eq!(decoded.pending_verifier_program, Pubkey::default());
        assert_eq!(decoded.verifier_activation_slot, 0);

        let settlement_id = [0x99u8; 32];
        let (receipt_pda, receipt_bump) =
            Pubkey::find_program_address(&[RECEIPT_SEED, settlement_id.as_ref()], &crate::ID);
        assert_ne!(receipt_pda, Pubkey::default());

        let receipt = RoyaltyReceipt {
            settlement_id,
            record_hash: [0x11u8; 32],
            payer: Pubkey::new_unique(),
            recipient: Pubkey::new_unique(),
            amount: 100_000_000,
            settled_at_slot: 456_789,
            bump: receipt_bump,
        };
        let mut rbuf = Vec::new();
        receipt.try_serialize(&mut rbuf).unwrap();
        assert_eq!(rbuf.len(), 8 + RoyaltyReceipt::INIT_SPACE);

        let mut rslice: &[u8] = &rbuf;
        let rdecoded = RoyaltyReceipt::try_deserialize(&mut rslice).unwrap();
        assert_eq!(rdecoded.settlement_id, settlement_id);
        assert_eq!(rdecoded.amount, 100_000_000);
        assert_eq!(rdecoded.bump, receipt_bump);
    }

    #[test]
    fn upgrade_authority_and_authority_validation() {
        let upgrade_auth = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();

        assert!(validate_upgrade_authority(Some(upgrade_auth), upgrade_auth).is_ok());
        assert!(validate_upgrade_authority(Some(upgrade_auth), attacker).is_err());
        assert!(validate_upgrade_authority(None, upgrade_auth).is_err());

        assert!(validate_authority_pubkey(upgrade_auth).is_ok());
        assert!(validate_authority_pubkey(Pubkey::default()).is_err());
        assert!(validate_authority_pubkey(system_program::ID).is_err());
        assert!(validate_authority_pubkey(crate::ID).is_err());
    }

    #[test]
    fn post_mmr_root_enforces_initialized_authority_and_monotonicity() {
        let authority = Pubkey::new_unique();
        let attacker = Pubkey::new_unique();
        let root_v1 = [0x11u8; 32];
        let root_v2 = [0x22u8; 32];

        // Uninitialized checkpoint (Pubkey::default()) is rejected
        assert!(validate_mmr_root_update(Pubkey::default(), 0, authority, root_v1, 1).is_err());

        // Zero root or zero leaf count fails
        assert!(validate_mmr_root_update(authority, 0, authority, [0u8; 32], 1).is_err());
        assert!(validate_mmr_root_update(authority, 0, authority, root_v1, 0).is_err());

        // Untrusted authority cannot overwrite checkpoint
        assert!(validate_mmr_root_update(authority, 1, attacker, root_v2, 2).is_err());

        // Authorized signer can advance monotonically
        assert!(validate_mmr_root_update(authority, 0, authority, root_v1, 1).is_ok());
        assert!(validate_mmr_root_update(authority, 1, authority, root_v2, 5).is_ok());

        // Leaf count rollback is rejected
        assert!(validate_mmr_root_update(authority, 5, authority, root_v2, 4).is_err());
    }

    #[test]
    fn anchor_record_enforces_hash_and_metadata_uri_rules() {
        let record_hash = [0x12u8; 32];

        // Valid URI is trimmed and accepted
        let uri = validate_anchor_record(record_hash, "  ipfs://bafybeigarkhework  ").unwrap();
        assert_eq!(uri, "ipfs://bafybeigarkhework");

        // Zero record hash rejected
        assert!(validate_anchor_record([0u8; 32], "ipfs://ok").is_err());

        // Empty or whitespace-only URI rejected
        assert!(validate_anchor_record(record_hash, "").is_err());
        assert!(validate_anchor_record(record_hash, "   \t  ").is_err());

        // URI exceeding 200 UTF-8 bytes rejected
        let long_uri = format!("ipfs://{}", "a".repeat(MAX_METADATA_URI_LEN));
        assert!(validate_anchor_record(record_hash, &long_uri).is_err());

        // Control characters rejected
        assert!(validate_anchor_record(record_hash, "ipfs://bad\nuri").is_err());
    }

    #[test]
    fn settle_royalty_enforces_amount_hash_recipient_settlement_id_and_expiry() {
        let work_authority = Pubkey::new_unique();
        let wrong_recipient = Pubkey::new_unique();
        let record_hash = [0xabu8; 32];
        let settlement_id = [0xcdu8; 32];

        // Valid settlement passes (including exact expiry slot)
        assert!(validate_royalty_settlement(
            record_hash,
            100_000_000,
            work_authority,
            work_authority,
            settlement_id,
            100,
            100,
        )
        .is_ok());

        // Recipient mismatch with work.authority rejected
        assert!(validate_royalty_settlement(
            record_hash,
            100_000_000,
            wrong_recipient,
            work_authority,
            settlement_id,
            100,
            100,
        )
        .is_err());

        // Expired voucher rejected when current_slot > expiry_slot
        assert!(validate_royalty_settlement(
            record_hash,
            100_000_000,
            work_authority,
            work_authority,
            settlement_id,
            101,
            100,
        )
        .is_err());

        // Zero-amount rejected
        assert!(validate_royalty_settlement(
            record_hash,
            0,
            work_authority,
            work_authority,
            settlement_id,
            50,
            100
        )
        .is_err());

        // All-zero record hash rejected
        assert!(validate_royalty_settlement(
            [0u8; 32],
            100_000,
            work_authority,
            work_authority,
            settlement_id,
            50,
            100
        )
        .is_err());

        // All-zero settlement_id rejected
        assert!(validate_royalty_settlement(
            record_hash,
            100_000,
            work_authority,
            work_authority,
            [0u8; 32],
            50,
            100
        )
        .is_err());

        // Invalid recipients rejected
        assert!(validate_royalty_settlement(
            record_hash,
            100_000,
            Pubkey::default(),
            Pubkey::default(),
            settlement_id,
            50,
            100
        )
        .is_err());
        assert!(validate_royalty_settlement(
            record_hash,
            100_000,
            system_program::ID,
            system_program::ID,
            settlement_id,
            50,
            100
        )
        .is_err());
        assert!(validate_royalty_settlement(
            record_hash,
            100_000,
            crate::ID,
            crate::ID,
            settlement_id,
            50,
            100
        )
        .is_err());
    }

    #[test]
    fn ed25519_voucher_introspection_enforces_program_offsets_authority_and_message() {
        let authority = Pubkey::new_unique();
        let wrong_authority = Pubkey::new_unique();
        let recipient = Pubkey::new_unique();
        let record_hash = [0x33u8; 32];
        let settlement_id = [0x44u8; 32];
        let amount = 250_000_000u64;
        let expiry_slot = 999_000u64;
        let sig = [0x55u8; 64];

        let msg = build_settlement_voucher_message(
            &crate::ID,
            &record_hash,
            &recipient,
            amount,
            &settlement_id,
            expiry_slot,
            ROYALTY_SETTLEMENT_MODE_DIRECT,
        );
        assert_eq!(msg.len(), ROYALTY_VOUCHER_MESSAGE_LEN);
        assert_eq!(&msg[0..16], ROYALTY_VOUCHER_DOMAIN_V2);
        assert_eq!(&msg[16..48], crate::ID.as_ref());
        assert_eq!(msg[160], ROYALTY_SETTLEMENT_MODE_DIRECT);

        // Valid inline Ed25519 instruction passes
        let valid_ix = make_ed25519_ix(&authority, &sig, &msg, u16::MAX, u16::MAX, u16::MAX);
        assert!(verify_ed25519_voucher_instruction(&valid_ix, &authority, &msg).is_ok());

        // Wrong program ID rejected
        let mut wrong_prog = valid_ix.clone();
        wrong_prog.program_id = system_program::ID;
        assert!(verify_ed25519_voucher_instruction(&wrong_prog, &authority, &msg).is_err());

        // Non-empty accounts rejected
        let mut with_accounts = valid_ix.clone();
        with_accounts
            .accounts
            .push(AccountMeta::new_readonly(authority, false));
        assert!(verify_ed25519_voucher_instruction(&with_accounts, &authority, &msg).is_err());

        // Cross-instruction offset indirection rejected (any index != u16::MAX)
        let cross_sig = make_ed25519_ix(&authority, &sig, &msg, 0, u16::MAX, u16::MAX);
        assert!(verify_ed25519_voucher_instruction(&cross_sig, &authority, &msg).is_err());
        let cross_pk = make_ed25519_ix(&authority, &sig, &msg, u16::MAX, 0, u16::MAX);
        assert!(verify_ed25519_voucher_instruction(&cross_pk, &authority, &msg).is_err());
        let cross_msg = make_ed25519_ix(&authority, &sig, &msg, u16::MAX, u16::MAX, 0);
        assert!(verify_ed25519_voucher_instruction(&cross_msg, &authority, &msg).is_err());

        // Wrong authority rejected
        assert!(verify_ed25519_voucher_instruction(&valid_ix, &wrong_authority, &msg).is_err());

        // Tampered message field (e.g. amount) rejected
        let tampered_msg = build_settlement_voucher_message(
            &crate::ID,
            &record_hash,
            &recipient,
            amount + 1,
            &settlement_id,
            expiry_slot,
            ROYALTY_SETTLEMENT_MODE_DIRECT,
        );
        assert!(verify_ed25519_voucher_instruction(&valid_ix, &authority, &tampered_msg).is_err());

        // Multiple signatures in one instruction rejected
        let mut multi_sig = valid_ix.clone();
        multi_sig.data[0] = 2;
        assert!(verify_ed25519_voucher_instruction(&multi_sig, &authority, &msg).is_err());

        // Truncated data rejected
        let mut truncated = valid_ix.clone();
        truncated.data.truncate(10);
        assert!(verify_ed25519_voucher_instruction(&truncated, &authority, &msg).is_err());

        // Mode mismatch (MMR voucher submitted to direct settle_royalty) rejected
        let mmr_msg = build_settlement_voucher_message(
            &crate::ID,
            &record_hash,
            &recipient,
            amount,
            &settlement_id,
            expiry_slot,
            ROYALTY_SETTLEMENT_MODE_MMR,
        );
        assert_eq!(mmr_msg[160], ROYALTY_SETTLEMENT_MODE_MMR);
        let mmr_ix = make_ed25519_ix(&authority, &sig, &mmr_msg, u16::MAX, u16::MAX, u16::MAX);
        assert!(verify_ed25519_voucher_instruction(&mmr_ix, &authority, &msg).is_err());
        assert!(verify_ed25519_voucher_instruction(&valid_ix, &authority, &mmr_msg).is_err());
        assert!(verify_ed25519_voucher_instruction(&mmr_ix, &authority, &mmr_msg).is_ok());

        // Legacy 160-byte ARKHE-ROYALTY-V1 voucher rejected against v2 161-byte contract
        let mut legacy_v1_msg = [0u8; 160];
        legacy_v1_msg[0..16].copy_from_slice(b"ARKHE-ROYALTY-V1");
        legacy_v1_msg[16..160].copy_from_slice(&msg[16..160]);
        let legacy_ix = make_ed25519_ix(
            &authority,
            &sig,
            &legacy_v1_msg,
            u16::MAX,
            u16::MAX,
            u16::MAX,
        );
        assert!(verify_ed25519_voucher_instruction(&legacy_ix, &authority, &msg).is_err());
        assert!(verify_ed25519_voucher_instruction(&legacy_ix, &authority, &mmr_msg).is_err());
    }

    #[test]
    fn anchor_authorization_ed25519_binds_record_hash_authority_and_expiry_slot() {
        let checkpoint_authority = Pubkey::new_unique();
        let creator = Pubkey::new_unique();
        let front_runner = Pubkey::new_unique();
        let record_hash = [0x77u8; 32];
        let expiry_slot = 555_000u64;
        let sig = [0x88u8; 64];

        let creator_msg =
            build_anchor_authorization_message(&crate::ID, &record_hash, &creator, expiry_slot);
        assert_eq!(creator_msg.len(), ANCHOR_AUTH_MESSAGE_LEN);
        assert_eq!(&creator_msg[0..16], ANCHOR_AUTH_DOMAIN);
        assert_eq!(&creator_msg[16..48], crate::ID.as_ref());
        assert_eq!(&creator_msg[48..80], &record_hash);
        assert_eq!(&creator_msg[80..112], creator.as_ref());
        assert_eq!(&creator_msg[112..120], &expiry_slot.to_le_bytes());

        let valid_ix = make_ed25519_ix(
            &checkpoint_authority,
            &sig,
            &creator_msg,
            u16::MAX,
            u16::MAX,
            u16::MAX,
        );
        assert!(
            verify_ed25519_voucher_instruction(&valid_ix, &checkpoint_authority, &creator_msg)
                .is_ok()
        );

        // Front-runner substituting its own wallet as `authority` fails verification
        let front_runner_expected = build_anchor_authorization_message(
            &crate::ID,
            &record_hash,
            &front_runner,
            expiry_slot,
        );
        assert!(verify_ed25519_voucher_instruction(
            &valid_ix,
            &checkpoint_authority,
            &front_runner_expected
        )
        .is_err());

        // Front-runner self-signing its own authorization fails against `checkpoint.authority`
        let self_signed_ix = make_ed25519_ix(
            &front_runner,
            &sig,
            &front_runner_expected,
            u16::MAX,
            u16::MAX,
            u16::MAX,
        );
        assert!(verify_ed25519_voucher_instruction(
            &self_signed_ix,
            &checkpoint_authority,
            &front_runner_expected
        )
        .is_err());
    }

    #[test]
    fn instruction_data_encoding_matches_frontend_wire_format() {
        let init_data = crate::instruction::InitializeCheckpoint {
            authority: Pubkey::new_unique(),
        }
        .data();
        // 8-byte discriminator + 32-byte authority
        assert_eq!(init_data.len(), 40);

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
            settlement_id: [0x33u8; 32],
            expiry_slot: 123_456,
        }
        .data();
        // 8-byte discriminator + 32-byte record_hash + 8-byte u64 amount + 32-byte settlement_id + 8-byte u64 expiry_slot
        assert_eq!(settle_data.len(), 88);

        let anchor_data = crate::instruction::AnchorRecord {
            record_hash: [0x12u8; 32],
            metadata_uri: "ipfs://bafybeigarkhe".to_string(),
            expiry_slot: 777_000,
        }
        .data();
        // 8-byte discriminator + 32-byte record_hash + 4-byte u32 len + 20-byte uri + 8-byte expiry_slot
        assert_eq!(anchor_data.len(), 8 + 32 + 4 + 20 + 8);

        let verify_mmr_data = crate::instruction::VerifyMmrInclusion {
            leaf: [0x11u8; 32],
            proof: MmrInclusionProofArgs {
                leaf_index: 2,
                total_leaves: 5,
                siblings: vec![[0x22u8; 32]],
                left_peaks: vec![],
                right_peaks: vec![[0x33u8; 32]],
            },
        }
        .data();
        assert!(verify_mmr_data.len() > 8 + 32 + 8);
    }

    fn decode_hex_32(s: &str) -> [u8; 32] {
        assert_eq!(s.len(), 64);
        let bytes = s.as_bytes();
        let mut out = [0u8; 32];
        for i in 0..32 {
            let hi = (bytes[i * 2] as char).to_digit(16).unwrap() as u8;
            let lo = (bytes[i * 2 + 1] as char).to_digit(16).unwrap() as u8;
            out[i] = (hi << 4) | lo;
        }
        out
    }

    #[test]
    fn verify_mmr_inclusion_v2_matches_federated_conformance_vector_and_fails_closed() {
        const FEDERATED_JSON: &str =
            include_str!("../../../tests/vectors/akg_federated_conformance_v1.json");
        let root_hex = "ee920177eec7fb7222df7ad4bfd2b7296ed9701d40d752a4353347ec723bee93";
        let leaf_hex = "4e72da1ba1c323826d500e3c935fd26029f01e6e3b250f2bcd3ef56e00289b2c";
        let h0_hex = "3759cff88a5531cd47ebd9fa8e0cdb3e662567186fa09744ac9001020e7e987d";
        let h1_hex = "97c1d540abddca22d7f7c6296dbb92d8245c959cd4ecb0e2536791f027eb9401";
        let h2_hex = "12536b7e56c823b404f4d73e4aa68a1bbcf785d7148166def4cd58220ad4d743";
        assert!(FEDERATED_JSON.contains(root_hex));
        assert!(FEDERATED_JSON.contains(leaf_hex));

        let root = decode_hex_32(root_hex);
        let leaf = decode_hex_32(leaf_hex);
        let hashes = vec![
            decode_hex_32(h0_hex),
            decode_hex_32(h1_hex),
            decode_hex_32(h2_hex),
        ];
        let directions = vec![
            "right".to_string(),
            "left".to_string(),
            "bag_peak_1".to_string(),
        ];

        // Valid multi-peak AKG-MMR-v2 inclusion proof passes
        assert!(verify_mmr_inclusion_v2(&leaf, 2, 5, &hashes, &directions, &root).is_ok());

        // Tampered leaf fails closed
        let mut bad_leaf = leaf;
        bad_leaf[0] ^= 0xff;
        assert!(verify_mmr_inclusion_v2(&bad_leaf, 2, 5, &hashes, &directions, &root).is_err());

        // Tampered root fails closed
        let mut bad_root = root;
        bad_root[0] ^= 0xff;
        assert!(verify_mmr_inclusion_v2(&leaf, 2, 5, &hashes, &directions, &bad_root).is_err());

        // Out-of-bounds leaf index fails closed
        assert!(verify_mmr_inclusion_v2(&leaf, 5, 5, &hashes, &directions, &root).is_err());

        // Mismatched hashes/directions length fails closed
        assert!(verify_mmr_inclusion_v2(&leaf, 2, 5, &hashes[..2], &directions, &root).is_err());

        // Invalid direction fails closed
        let bad_dirs = vec![
            "right".to_string(),
            "up".to_string(),
            "bag_peak_1".to_string(),
        ];
        assert!(verify_mmr_inclusion_v2(&leaf, 2, 5, &hashes, &bad_dirs, &root).is_err());

        // Duplicate peak index fails closed
        let dup_peak_dirs = vec![
            "right".to_string(),
            "left".to_string(),
            "bag_peak_0".to_string(),
        ];
        assert!(verify_mmr_inclusion_v2(&leaf, 2, 5, &hashes, &dup_peak_dirs, &root).is_err());
    }

    /// Constrói uma árvore `AKG-MMR-v2` de referência em memória e gera `(root, MmrInclusionProofArgs)`
    /// para qualquer `leaf_index` em `0..leaves.len()`.
    fn build_reference_mmr_and_proof(
        leaves: &[[u8; 32]],
        leaf_index: usize,
    ) -> ([u8; 32], MmrInclusionProofArgs) {
        let total_leaves = leaves.len() as u64;
        assert!(leaf_index < leaves.len());

        // Decompõe em montanhas (potências de 2 da maior para a menor).
        type MountainLevels = Vec<Vec<[u8; 32]>>;
        let mut mountains: Vec<(usize, usize, MountainLevels)> = Vec::new();
        let mut offset = 0usize;
        let mut remaining = leaves.len();
        while remaining > 0 {
            let height = (usize::BITS - 1 - remaining.leading_zeros()) as usize;
            let size = 1usize << height;
            let mut levels = Vec::with_capacity(height + 1);
            let base: Vec<[u8; 32]> = leaves[offset..offset + size]
                .iter()
                .map(mmr_leaf_hash)
                .collect();
            levels.push(base);
            for lvl in 0..height {
                let prev = &levels[lvl];
                let mut next = Vec::with_capacity(prev.len() / 2);
                #[allow(clippy::chunks_exact_to_as_chunks)]
                for pair in prev.chunks_exact(2) {
                    next.push(mmr_node_hash(&pair[0], &pair[1]));
                }
                levels.push(next);
            }
            mountains.push((offset, size, levels));
            offset += size;
            remaining -= size;
        }

        let peaks: Vec<[u8; 32]> = mountains
            .iter()
            .map(|(_, _, lvls)| lvls.last().unwrap()[0])
            .collect();
        let root = if peaks.len() == 1 {
            peaks[0]
        } else {
            let mut acc = peaks[peaks.len() - 1];
            for p in peaks[..peaks.len() - 1].iter().rev() {
                acc = mmr_bag_hash(total_leaves, &acc, p);
            }
            acc
        };

        let target_m = mountains
            .iter()
            .position(|(start, size, _)| leaf_index >= *start && leaf_index < *start + *size)
            .unwrap();
        let (start, _, ref levels) = mountains[target_m];
        let mut local_idx = leaf_index - start;
        let mut siblings = Vec::with_capacity(levels.len() - 1);
        for level in &levels[..levels.len() - 1] {
            siblings.push(level[local_idx ^ 1]);
            local_idx >>= 1;
        }

        let left_peaks = peaks[..target_m].to_vec();
        let right_peaks = peaks[target_m + 1..].to_vec();

        (
            root,
            MmrInclusionProofArgs {
                leaf_index: leaf_index as u64,
                total_leaves,
                siblings,
                left_peaks,
                right_peaks,
            },
        )
    }

    #[test]
    fn akg_mmr_v2_verifies_single_and_multi_mountain_proofs_and_rejects_tampering() {
        for count in [1usize, 2, 3, 5, 7, 13] {
            let leaves: Vec<[u8; 32]> = (0..count)
                .map(|i| blake3::hash(&[i as u8; 4]).to_bytes())
                .collect();

            for idx in 0..count {
                let (root, proof) = build_reference_mmr_and_proof(&leaves, idx);
                assert!(
                    verify_akg_mmr_v2_inclusion(
                        &leaves[idx],
                        &proof,
                        &root,
                        MAX_VERIFY_MMR_SINGLE_TX_HASHES
                    )
                    .is_ok(),
                    "prova válida falhou para count={count}, idx={idx}"
                );

                // Folha adulterada deve falhar.
                let mut bad_leaf = leaves[idx];
                bad_leaf[0] ^= 0xff;
                assert!(verify_akg_mmr_v2_inclusion(
                    &bad_leaf,
                    &proof,
                    &root,
                    MAX_VERIFY_MMR_SINGLE_TX_HASHES
                )
                .is_err());

                // Raiz adulterada deve falhar.
                let mut bad_root = root;
                bad_root[31] ^= 0x01;
                assert!(verify_akg_mmr_v2_inclusion(
                    &leaves[idx],
                    &proof,
                    &bad_root,
                    MAX_VERIFY_MMR_SINGLE_TX_HASHES
                )
                .is_err());

                // Irmão adulterado deve falhar quando houver irmãos.
                if !proof.siblings.is_empty() {
                    let mut bad_proof = proof.clone();
                    bad_proof.siblings[0][0] ^= 0x80;
                    assert!(verify_akg_mmr_v2_inclusion(
                        &leaves[idx],
                        &bad_proof,
                        &root,
                        MAX_VERIFY_MMR_SINGLE_TX_HASHES
                    )
                    .is_err());
                }
            }
        }
    }

    #[test]
    fn akg_mmr_v2_enforces_max_proof_depth_and_bounds() {
        let leaf = [0x42u8; 32];
        let root = [0x99u8; 32];

        // Profundidade acima de MAX_MMR_PROOF_DEPTH é rejeitada.
        let deep_proof = MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: 1u64 << 33,
            siblings: vec![[0x11u8; 32]; MAX_MMR_PROOF_DEPTH + 1],
            left_peaks: vec![],
            right_peaks: vec![],
        };
        assert!(verify_akg_mmr_v2_inclusion(
            &leaf,
            &deep_proof,
            &root,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES
        )
        .is_err());

        // Soma combinada (siblings + left_peaks + right_peaks) acima de MAX_VERIFY_MMR_SINGLE_TX_HASHES
        // é rejeitada mesmo quando irmãos e picos ficam isoladamente abaixo de 32.
        let combined_overflow_proof = MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: (1u64 << 16) + ((1u64 << 15) - 1),
            siblings: vec![[0x11u8; 32]; 16],
            left_peaks: vec![],
            right_peaks: vec![[0x22u8; 32]; MAX_VERIFY_MMR_SINGLE_TX_HASHES - 15],
        };
        assert_eq!(
            combined_overflow_proof.siblings.len()
                + combined_overflow_proof.left_peaks.len()
                + combined_overflow_proof.right_peaks.len(),
            MAX_VERIFY_MMR_SINGLE_TX_HASHES + 1
        );
        let combined_err = verify_akg_mmr_v2_inclusion(
            &leaf,
            &combined_overflow_proof,
            &root,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES,
        )
        .expect_err("prova acima de MAX_VERIFY_MMR_SINGLE_TX_HASHES deve falhar");
        assert!(
            combined_err.to_string().contains("MmrProofDepthExceeded"),
            "erro inesperado: {combined_err}"
        );

        // Índice fora do intervalo é rejeitado.
        let oob_proof = MmrInclusionProofArgs {
            leaf_index: 5,
            total_leaves: 5,
            siblings: vec![],
            left_peaks: vec![],
            right_peaks: vec![],
        };
        assert!(verify_akg_mmr_v2_inclusion(
            &leaf,
            &oob_proof,
            &root,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES
        )
        .is_err());

        // Árvore vazia é rejeitada.
        let empty_proof = MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: 0,
            siblings: vec![],
            left_peaks: vec![],
            right_peaks: vec![],
        };
        assert!(verify_akg_mmr_v2_inclusion(
            &leaf,
            &empty_proof,
            &root,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES
        )
        .is_err());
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
            emergency_verifier_program: Pubkey::default(),
            pending_verifier_program: Pubkey::default(),
            verifier_activation_slot: 0,
        };
        checkpoint.slh_dsa_root_commitment = commitment_v1;
        let mut buf = Vec::new();
        checkpoint.try_serialize(&mut buf).unwrap();
        assert_eq!(buf.len(), 8 + MmrRootCheckpoint::INIT_SPACE);
        let mut slice: &[u8] = &buf;
        let decoded = MmrRootCheckpoint::try_deserialize(&mut slice).unwrap();
        assert_eq!(decoded.slh_dsa_root_commitment, commitment_v1);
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
            emergency_verifier_program: Pubkey::default(),
            pending_verifier_program: Pubkey::default(),
            verifier_activation_slot: 0,
        };

        assert!(!checkpoint.contains_root(&[0u8; 32]));

        for i in 1u8..=20u8 {
            let root = [i; 32];
            checkpoint.record_root(root, u64::from(i), u64::from(i) * 10);
        }

        assert_eq!(checkpoint.root_history_len as usize, MMR_ROOT_HISTORY_LEN);
        assert_eq!(checkpoint.root_history_index, 4);
        assert_eq!(checkpoint.root, [20u8; 32]);

        for i in 1u8..=4u8 {
            assert!(!checkpoint.contains_root(&[i; 32]));
        }
        for i in 5u8..=20u8 {
            assert!(checkpoint.contains_root(&[i; 32]));
        }
    }

    fn make_compact_stark_proof_envelope(
        current_authority: &Pubkey,
        new_authority: &Pubkey,
        slh_dsa_root_commitment: [u8; 32],
        rotation_epoch: u64,
        envelope_hash: [u8; 32],
        fri_root: [u8; 32],
        proof_bytes: Vec<u8>,
    ) -> CompactStarkRotationProof {
        let public_inputs_digest = compute_emergency_stark_public_inputs_digest(
            &crate::ID,
            current_authority,
            new_authority,
            &slh_dsa_root_commitment,
            rotation_epoch,
            &envelope_hash,
        );
        CompactStarkRotationProof {
            version: SLH_DSA_STARK_PROOF_VERSION_V1,
            slh_dsa_root_commitment,
            fri_root,
            public_inputs_digest,
            proof_bytes,
        }
    }

    #[test]
    fn emergency_rotate_fails_closed_when_verifier_unset_or_mismatched() {
        let current_authority = Pubkey::new_unique();
        let new_authority = Pubkey::new_unique();
        let configured_verifier = Pubkey::new_unique();
        let rogue_verifier = Pubkey::new_unique();
        let commitment = blake3::hash(b"arkhe-slh-dsa-quorum-root-v1").to_bytes();
        let envelope_hash = blake3::hash(b"slh-dsa-emergency-envelope-1").to_bytes();
        let fri_root = blake3::hash(b"fri-merkle-root-v1").to_bytes();
        let proof_bytes = vec![0xA5u8; 224];

        let proof_envelope = make_compact_stark_proof_envelope(
            &current_authority,
            &new_authority,
            commitment,
            1,
            envelope_hash,
            fri_root,
            proof_bytes.clone(),
        );

        // Fail-closed quando `emergency_verifier_program == Pubkey::default()` (estado padrão).
        let unset_err = validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            Pubkey::default(),
            Pubkey::default(),
            new_authority,
            1,
            envelope_hash,
            &proof_envelope,
        )
        .unwrap_err();
        assert_eq!(
            unset_err,
            error!(ArkheError::StarkEmergencyVerificationDisabled)
        );

        // Fail-closed mesmo se o chamador informar um programa verificador arbitrário enquanto o PDA está zerado.
        let unset_with_provided_err = validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            Pubkey::default(),
            configured_verifier,
            new_authority,
            1,
            envelope_hash,
            &proof_envelope,
        )
        .unwrap_err();
        assert_eq!(
            unset_with_provided_err,
            error!(ArkheError::StarkEmergencyVerificationDisabled)
        );

        // Fail-closed quando a conta de verificador passada diverge do `emergency_verifier_program` no PDA.
        let mismatch_err = validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            configured_verifier,
            rogue_verifier,
            new_authority,
            1,
            envelope_hash,
            &proof_envelope,
        )
        .unwrap_err();
        assert_eq!(
            mismatch_err,
            error!(ArkheError::StarkEmergencyVerificationDisabled)
        );

        // Pré-validação aceita apenas quando o verificador coincide e encaminha o digest para a CPI.
        let digest = validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            configured_verifier,
            configured_verifier,
            new_authority,
            1,
            envelope_hash,
            &proof_envelope,
        )
        .expect("pré-validação com verificador configurado deve produzir digest para CPI");
        assert_eq!(digest, proof_envelope.public_inputs_digest);

        // Construtor de instrução CPI falha fechado para `Pubkey::default()` e serializa corretamente o payload.
        assert_eq!(
            build_verify_slh_dsa_rotation_proof_cpi_instruction(
                Pubkey::default(),
                digest,
                &proof_bytes
            )
            .unwrap_err(),
            error!(ArkheError::StarkEmergencyVerificationDisabled)
        );
        let cpi_ix = build_verify_slh_dsa_rotation_proof_cpi_instruction(
            configured_verifier,
            digest,
            &proof_bytes,
        )
        .expect("instrução CPI válida");
        assert_eq!(cpi_ix.program_id, configured_verifier);
        assert!(cpi_ix.accounts.is_empty());
        assert_eq!(
            &cpi_ix.data[..8],
            &verify_slh_dsa_rotation_proof_discriminator()
        );
        let decoded_args = VerifySlhDsaRotationProofArgs::try_from_slice(&cpi_ix.data[8..])
            .expect("argumentos CPI Borsh válidos");
        assert_eq!(decoded_args.public_inputs_digest, digest);
        assert_eq!(decoded_args.proof_bytes, proof_bytes);

        // Rejeita compromisso SLH-DSA divergente, replay de época e assinatura SLH-DSA bruta (7856 B > 1232 B/tx).
        let mut wrong_commitment_proof = proof_envelope.clone();
        wrong_commitment_proof.slh_dsa_root_commitment[0] ^= 0xff;
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            configured_verifier,
            configured_verifier,
            new_authority,
            1,
            envelope_hash,
            &wrong_commitment_proof,
        )
        .is_err());

        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            1,
            configured_verifier,
            configured_verifier,
            new_authority,
            1,
            envelope_hash,
            &proof_envelope,
        )
        .is_err());

        let mut raw_slh_sig_proof = proof_envelope.clone();
        raw_slh_sig_proof.proof_bytes = vec![0x42u8; 7856];
        assert!(validate_emergency_stark_rotation(
            current_authority,
            commitment,
            0,
            configured_verifier,
            configured_verifier,
            new_authority,
            1,
            envelope_hash,
            &raw_slh_sig_proof,
        )
        .is_err());

        // Limite estrito de 1232 B/tx para a transação serializada de rotação emergencial.
        let ix_data = crate::instruction::EmergencyRotateAuthorityWithStark {
            new_authority,
            rotation_epoch: 1,
            envelope_hash,
            stark_proof: proof_envelope,
        }
        .data();
        let estimated_serialized_tx_bytes = 237 + ix_data.len();
        assert_eq!(
            estimated_serialized_tx_bytes,
            estimate_emergency_rotate_tx_bytes(proof_bytes.len())
        );
        assert!(
            estimated_serialized_tx_bytes <= MAX_SOLANA_TX_BYTES,
            "transação de rotação emergencial ({estimated_serialized_tx_bytes} B) excedeu o teto de {MAX_SOLANA_TX_BYTES} B/tx"
        );
    }

    #[test]
    fn emergency_verifier_activation_requires_bpf_upgrade_authority_and_timelock() {
        let upgrade_authority = Pubkey::new_unique();
        let compromised_checkpoint_authority = Pubkey::new_unique();
        let verifier_program = Pubkey::new_unique();
        let propose_slot = 500_000u64;

        // `checkpoint.authority` comprometida NÃO pode propor nem ativar verificador externo.
        assert_eq!(
            validate_emergency_verifier_proposal(
                Some(upgrade_authority),
                compromised_checkpoint_authority,
                verifier_program,
                propose_slot,
            )
            .unwrap_err(),
            error!(ArkheError::UnauthorizedUpgradeAuthority)
        );
        assert_eq!(
            validate_emergency_verifier_proposal(
                None,
                upgrade_authority,
                verifier_program,
                propose_slot,
            )
            .unwrap_err(),
            error!(ArkheError::UnauthorizedUpgradeAuthority)
        );

        // Endereços inválidos (default, System Program, próprio programa) são rejeitados.
        for invalid_program in [Pubkey::default(), system_program::ID, crate::ID] {
            assert_eq!(
                validate_emergency_verifier_proposal(
                    Some(upgrade_authority),
                    upgrade_authority,
                    invalid_program,
                    propose_slot,
                )
                .unwrap_err(),
                error!(ArkheError::InvalidEmergencyVerifierProgram)
            );
        }

        // Proposta válida pela `upgrade_authority` agenda ativação para `slot + 216_000` (~24h).
        let activation_slot = validate_emergency_verifier_proposal(
            Some(upgrade_authority),
            upgrade_authority,
            verifier_program,
            propose_slot,
        )
        .expect("proposta válida pela upgrade_authority BPF");
        assert_eq!(
            activation_slot,
            propose_slot + EMERGENCY_VERIFIER_TIMELOCK_SLOTS
        );

        // Ativação sem proposta pendente falha fechado.
        assert_eq!(
            validate_emergency_verifier_activation(
                Some(upgrade_authority),
                upgrade_authority,
                Pubkey::default(),
                activation_slot,
                activation_slot,
            )
            .unwrap_err(),
            error!(ArkheError::NoPendingEmergencyVerifier)
        );

        // Ativação antes do decurso do timelock de 24h falha mesmo com `upgrade_authority`.
        assert_eq!(
            validate_emergency_verifier_activation(
                Some(upgrade_authority),
                upgrade_authority,
                verifier_program,
                activation_slot,
                activation_slot - 1,
            )
            .unwrap_err(),
            error!(ArkheError::EmergencyVerifierTimelockNotElapsed)
        );

        // `checkpoint.authority` comprometida NÃO pode ativar mesmo após o timelock.
        assert_eq!(
            validate_emergency_verifier_activation(
                Some(upgrade_authority),
                compromised_checkpoint_authority,
                verifier_program,
                activation_slot,
                activation_slot,
            )
            .unwrap_err(),
            error!(ArkheError::UnauthorizedUpgradeAuthority)
        );

        // Apenas `upgrade_authority` BPF em `slot >= activation_slot` consegue ativar.
        assert!(validate_emergency_verifier_activation(
            Some(upgrade_authority),
            upgrade_authority,
            verifier_program,
            activation_slot,
            activation_slot,
        )
        .is_ok());
    }

    fn compact_u16_len(v: usize) -> usize {
        if v < 0x80 {
            1
        } else if v < 0x4000 {
            2
        } else {
            3
        }
    }

    /// Calcula o tamanho exato em bytes de uma transação legacy Solana para
    /// `Ed25519SigVerify` (voucher v2 de 161 B -> 273 B) + `settle_royalty_with_mmr_proof`
    /// com 9 contas distintas (`payer != recipient`) e `hash_count` hashes de 32 B.
    fn serialized_settle_with_mmr_tx_bytes(hash_count: usize) -> usize {
        let ed25519_data_len = 112 + ROYALTY_VOUCHER_MESSAGE_LEN; // 112 + 161 = 273 B
        let settle_data = crate::instruction::SettleRoyaltyWithMmrProof {
            record_hash: [0x11u8; 32],
            amount: 100_000_000,
            settlement_id: [0x22u8; 32],
            expiry_slot: 999_000,
            proof: MmrInclusionProofArgs {
                leaf_index: 0,
                total_leaves: 1u64 << (hash_count as u32),
                siblings: vec![[0x33u8; 32]; hash_count],
                left_peaks: vec![],
                right_peaks: vec![],
            },
        }
        .data();

        // 1 signer (payer), 9 unique account keys:
        // payer, receipt, recipient, checkpoint, work, instructions_sysvar, system_program, ed25519_program, arkhe_verify
        let sig_count = 1usize;
        let account_keys = 9usize;
        let mut total = compact_u16_len(sig_count) + sig_count * 64;
        total += 3; // message header
        total += compact_u16_len(account_keys) + account_keys * 32;
        total += 32; // recent blockhash
        total += compact_u16_len(2); // 2 instructions

        // Instruction 0: Ed25519SigVerify (0 accounts, 273-byte data)
        total += 1 + compact_u16_len(0) + compact_u16_len(ed25519_data_len) + ed25519_data_len;
        // Instruction 1: settle_royalty_with_mmr_proof (7 accounts)
        total +=
            1 + compact_u16_len(7) + 7 + compact_u16_len(settle_data.len()) + settle_data.len();
        total
    }

    #[test]
    fn enforces_max_settle_mmr_single_tx_hashes_13_with_161_byte_v2_voucher_under_1232_bytes() {
        assert_eq!(ROYALTY_VOUCHER_MESSAGE_LEN, 161);
        assert_eq!(MAX_SETTLE_MMR_SINGLE_TX_HASHES, 13);
        assert_eq!(MAX_VERIFY_MMR_SINGLE_TX_HASHES, 30);

        // 13 hashes com voucher v2 de 161 bytes cabem em <= 1232 bytes (1210 bytes)
        let bytes_13 = serialized_settle_with_mmr_tx_bytes(MAX_SETTLE_MMR_SINGLE_TX_HASHES);
        assert_eq!(bytes_13, 1210);
        assert!(bytes_13 <= SOLANA_TX_PACKET_LIMIT_BYTES);

        // 14 hashes estouram 1232 bytes (1242 bytes) e são rejeitados on-chain
        let bytes_14 = serialized_settle_with_mmr_tx_bytes(MAX_SETTLE_MMR_SINGLE_TX_HASHES + 1);
        assert_eq!(bytes_14, 1242);
        assert!(bytes_14 > SOLANA_TX_PACKET_LIMIT_BYTES);

        // Prova válida de 13 hashes (árvore de 2^13 folhas) passa em MAX_SETTLE_MMR_SINGLE_TX_HASHES
        let leaf = [0x42u8; 32];
        let siblings_13 = vec![[0x11u8; 32]; MAX_SETTLE_MMR_SINGLE_TX_HASHES];
        let mut expected_root = mmr_leaf_hash(&leaf);
        for sib in &siblings_13 {
            expected_root = mmr_node_hash(&expected_root, sib);
        }
        let proof_13 = MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: 1u64 << (MAX_SETTLE_MMR_SINGLE_TX_HASHES as u32),
            siblings: siblings_13,
            left_peaks: vec![],
            right_peaks: vec![],
        };
        assert!(verify_akg_mmr_v2_inclusion(
            &leaf,
            &proof_13,
            &expected_root,
            MAX_SETTLE_MMR_SINGLE_TX_HASHES
        )
        .is_ok());

        // 14 hashes são rejeitados em settle_royalty_with_mmr_proof (MmrProofDepthExceeded),
        // mas ainda aceitos em verify_mmr_inclusion (MAX_VERIFY_MMR_SINGLE_TX_HASHES = 30)
        let siblings_14 = vec![[0x11u8; 32]; MAX_SETTLE_MMR_SINGLE_TX_HASHES + 1];
        let mut expected_root_14 = mmr_leaf_hash(&leaf);
        for sib in &siblings_14 {
            expected_root_14 = mmr_node_hash(&expected_root_14, sib);
        }
        let proof_14 = MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: 1u64 << ((MAX_SETTLE_MMR_SINGLE_TX_HASHES + 1) as u32),
            siblings: siblings_14,
            left_peaks: vec![],
            right_peaks: vec![],
        };
        let err_14 = verify_akg_mmr_v2_inclusion(
            &leaf,
            &proof_14,
            &expected_root_14,
            MAX_SETTLE_MMR_SINGLE_TX_HASHES,
        )
        .expect_err("14 hashes devem ser rejeitados em settle_royalty_with_mmr_proof");
        assert!(err_14.to_string().contains("MmrProofDepthExceeded"));
        assert!(verify_akg_mmr_v2_inclusion(
            &leaf,
            &proof_14,
            &expected_root_14,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES
        )
        .is_ok());
    }

    #[test]
    fn verify_mmr_inclusion_and_settle_accept_recent_root_history_and_reject_evicted_root() {
        assert_eq!(MmrRootCheckpoint::INIT_SPACE, 739);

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
            bump: 254,
            emergency_rotation_epoch: 0,
            emergency_verifier_program: Pubkey::default(),
            pending_verifier_program: Pubkey::default(),
            verifier_activation_slot: 0,
        };

        // Constrói 18 folhas determinísticas para 17 atualizações consecutivas (1..=17) + prova futura (18).
        let all_leaves: Vec<[u8; 32]> = (0..18usize)
            .map(|i| blake3::hash(format!("arkhe-mmr-history-leaf-{i}").as_bytes()).to_bytes())
            .collect();

        // Registra as primeiras 16 raízes (leaf_count 1..=16), preenchendo o ring buffer.
        let mut roots_and_proofs: Vec<([u8; 32], MmrInclusionProofArgs)> = Vec::new();
        for count in 1..=MMR_ROOT_HISTORY_LEN {
            let (root, proof) = build_reference_mmr_and_proof(&all_leaves[..count], 0);
            checkpoint.record_root(root, count as u64, (count as u64) * 100);
            roots_and_proofs.push((root, proof));
        }

        // Prova contra a 1ª raiz histórica (total_leaves = 1 < checkpoint.leaf_count = 16)
        // ainda está dentro das 16 entradas e deve ser aceita tanto em `verify_mmr_inclusion`
        // quanto em `settle_royalty_with_mmr_proof`, retornando `computed_root == root_1 != checkpoint.root`.
        let (first_root, ref first_proof) = roots_and_proofs[0];
        assert_ne!(first_root, checkpoint.root);
        let verified_for_verify = verify_akg_mmr_v2_against_checkpoint(
            &all_leaves[0],
            first_proof,
            &checkpoint,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES,
        )
        .expect("raiz histórica dentro das 16 entradas deve ser aceita em verify_mmr_inclusion");
        assert_eq!(verified_for_verify, first_root);

        let verified_for_settle = verify_akg_mmr_v2_against_checkpoint(
            &all_leaves[0],
            first_proof,
            &checkpoint,
            MAX_SETTLE_MMR_SINGLE_TX_HASHES,
        )
        .expect(
            "raiz histórica dentro das 16 entradas deve ser aceita em settle_royalty_with_mmr_proof",
        );
        assert_eq!(verified_for_settle, first_root);

        // 17ª atualização despeja a 1ª raiz do ring buffer de 16 entradas.
        let (root_17, proof_17) = build_reference_mmr_and_proof(&all_leaves[..17], 0);
        checkpoint.record_root(root_17, 17, 1_700);
        assert!(!checkpoint.contains_root(&first_root));

        // Raiz despejada na 17ª atualização deve ser rejeitada fail-closed em ambos os orçamentos.
        for max_hashes in [
            MAX_VERIFY_MMR_SINGLE_TX_HASHES,
            MAX_SETTLE_MMR_SINGLE_TX_HASHES,
        ] {
            let evicted_err = verify_akg_mmr_v2_against_checkpoint(
                &all_leaves[0],
                first_proof,
                &checkpoint,
                max_hashes,
            )
            .expect_err("raiz despejada na 17ª atualização deve ser rejeitada");
            assert_eq!(evicted_err, error!(ArkheError::InvalidMmrProof));
        }

        // A 2ª raiz (agora a mais antiga entre as 16 retidas) e a 17ª raiz (atual) seguem aceitas.
        let (second_root, ref second_proof) = roots_and_proofs[1];
        assert_eq!(
            verify_akg_mmr_v2_against_checkpoint(
                &all_leaves[0],
                second_proof,
                &checkpoint,
                MAX_SETTLE_MMR_SINGLE_TX_HASHES,
            )
            .expect("2ª raiz retida no ring buffer deve ser aceita"),
            second_root
        );
        assert_eq!(
            verify_akg_mmr_v2_against_checkpoint(
                &all_leaves[0],
                &proof_17,
                &checkpoint,
                MAX_VERIFY_MMR_SINGLE_TX_HASHES,
            )
            .expect("17ª raiz atual deve ser aceita"),
            root_17
        );

        // Guarda monotônica: `proof.total_leaves > checkpoint.leaf_count` é rejeitada com `InvalidLeafCount`.
        let (_, future_proof) = build_reference_mmr_and_proof(&all_leaves[..18], 0);
        assert!(future_proof.total_leaves > checkpoint.leaf_count);
        for max_hashes in [
            MAX_VERIFY_MMR_SINGLE_TX_HASHES,
            MAX_SETTLE_MMR_SINGLE_TX_HASHES,
        ] {
            let future_err = verify_akg_mmr_v2_against_checkpoint(
                &all_leaves[0],
                &future_proof,
                &checkpoint,
                max_hashes,
            )
            .expect_err("proof.total_leaves > checkpoint.leaf_count deve ser rejeitado");
            assert_eq!(future_err, error!(ArkheError::InvalidLeafCount));
        }

        // `proof.total_leaves == 0` também é rejeitado com `InvalidLeafCount`.
        let zero_leaves_proof = MmrInclusionProofArgs {
            leaf_index: 0,
            total_leaves: 0,
            siblings: vec![],
            left_peaks: vec![],
            right_peaks: vec![],
        };
        let zero_err = verify_akg_mmr_v2_against_checkpoint(
            &all_leaves[0],
            &zero_leaves_proof,
            &checkpoint,
            MAX_VERIFY_MMR_SINGLE_TX_HASHES,
        )
        .expect_err("proof.total_leaves == 0 deve ser rejeitado");
        assert_eq!(zero_err, error!(ArkheError::InvalidLeafCount));
    }
}
