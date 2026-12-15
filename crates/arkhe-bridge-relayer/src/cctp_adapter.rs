use crate::error::BridgeRelayerError;
use crate::solana::{SolanaAccountMeta, SolanaInstruction, SolanaPubkey, SolanaTxSubmitter};
use async_trait::async_trait;
use circle_gateway::{CctpBurnEvent, CctpError, SolanaSettlementPort};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Configuration for isolated Circle CCTP Solana instruction building.
#[derive(Debug, Clone)]
pub struct CctpSolanaConfig {
    pub message_transmitter_program_id: SolanaPubkey,
    pub token_messenger_minter_program_id: SolanaPubkey,
    pub settlement_vault_pubkey: SolanaPubkey,
}

/// Isolated Circle CCTP instruction builder (no dependency on Wormhole state or APIs).
#[derive(Debug, Clone)]
pub struct CctpInstructionBuilder {
    config: CctpSolanaConfig,
}

impl CctpInstructionBuilder {
    pub fn new(config: CctpSolanaConfig) -> Self {
        Self { config }
    }

    /// Builds the Solana CCTP `receive_message` + Arkhe settlement instruction payload.
    pub fn build_mint_and_settle_instruction(
        &self,
        payer: SolanaPubkey,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<SolanaInstruction, CctpError> {
        let recipient_pubkey = SolanaPubkey::from_base58(&event.mint_recipient).map_err(|e| {
            CctpError::InvalidRequest(format!("invalid Solana mint_recipient pubkey: {e}"))
        })?;
        let attestation_bytes = hex::decode(attestation_hex.trim_start_matches("0x"))
            .map_err(|e| CctpError::AttestationFailed(format!("invalid attestation hex: {e}")))?;

        // Anchor-style 8-byte discriminator: sha256("global:receive_cctp_royalty")[..8]
        let disc = Sha256::digest(b"global:receive_cctp_royalty");
        let nonce_bytes = deterministic_nonce.as_bytes();
        let work_bytes = event.work_id.as_bytes();
        let prov_bytes = event.provenance_hash.as_bytes();

        let mut data = Vec::with_capacity(
            8 + 4
                + 8
                + 8
                + 4
                + nonce_bytes.len()
                + 4
                + work_bytes.len()
                + 4
                + prov_bytes.len()
                + 4
                + event.message_bytes.len()
                + 4
                + attestation_bytes.len(),
        );
        data.extend_from_slice(&disc[..8]);
        data.extend_from_slice(&event.source_domain.to_le_bytes());
        data.extend_from_slice(&event.cctp_nonce.to_le_bytes());
        data.extend_from_slice(&event.amount_minor_units.to_le_bytes());
        append_len_prefixed(&mut data, nonce_bytes)?;
        append_len_prefixed(&mut data, work_bytes)?;
        append_len_prefixed(&mut data, prov_bytes)?;
        append_len_prefixed(&mut data, &event.message_bytes)?;
        append_len_prefixed(&mut data, &attestation_bytes)?;

        Ok(SolanaInstruction {
            program_id: self.config.message_transmitter_program_id,
            accounts: vec![
                SolanaAccountMeta::writable(payer, true),
                SolanaAccountMeta::writable(self.config.settlement_vault_pubkey, false),
                SolanaAccountMeta::writable(recipient_pubkey, false),
                SolanaAccountMeta::readonly(self.config.token_messenger_minter_program_id, false),
            ],
            data,
        })
    }
}

fn append_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), CctpError> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| CctpError::InvalidRequest("instruction payload exceeds u32::MAX".into()))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

/// Production `circle_gateway::SolanaSettlementPort` backed by the shared `SolanaTxSubmitter`.
#[derive(Clone)]
pub struct SolanaCctpAdapter {
    submitter: Arc<SolanaTxSubmitter>,
    builder: CctpInstructionBuilder,
}

impl SolanaCctpAdapter {
    pub fn new(
        submitter: Arc<SolanaTxSubmitter>,
        config: CctpSolanaConfig,
    ) -> Result<Self, BridgeRelayerError> {
        Ok(Self {
            submitter,
            builder: CctpInstructionBuilder::new(config),
        })
    }
}

#[async_trait]
impl SolanaSettlementPort for SolanaCctpAdapter {
    async fn mint_and_settle(
        &self,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        deterministic_nonce: &str,
    ) -> Result<String, CctpError> {
        let ix = self.builder.build_mint_and_settle_instruction(
            self.submitter.payer_pubkey(),
            event,
            attestation_hex,
            deterministic_nonce,
        )?;

        let submitted = self
            .submitter
            .submit_instructions(vec![ix])
            .await
            .map_err(|e| CctpError::SolanaDispatch(e.to_string()))?;

        Ok(submitted.signature)
    }
}
