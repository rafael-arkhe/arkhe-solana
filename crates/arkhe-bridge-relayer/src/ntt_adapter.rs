use crate::error::BridgeRelayerError;
use crate::solana::{SolanaAccountMeta, SolanaInstruction, SolanaPubkey, SolanaTxSubmitter};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use wormhole_ntt::{NttMode, SolanaNttPort, VerifiedVaa, WormholeNttError};

/// Configuration for isolated Wormhole NTT Solana instruction building.
#[derive(Debug, Clone)]
pub struct NttSolanaConfig {
    pub ntt_manager_program_id: SolanaPubkey,
    pub wormhole_core_program_id: SolanaPubkey,
    pub custody_vault_pubkey: SolanaPubkey,
}

/// Isolated Wormhole NTT instruction builder (no dependency on Circle CCTP state or APIs).
#[derive(Debug, Clone)]
pub struct NttInstructionBuilder {
    config: NttSolanaConfig,
}

impl NttInstructionBuilder {
    pub fn new(config: NttSolanaConfig) -> Self {
        Self { config }
    }

    /// Builds the Solana Wormhole NTT `complete_ntt_royalty_settlement` instruction payload.
    pub fn build_complete_settlement_instruction(
        &self,
        payer: SolanaPubkey,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<SolanaInstruction, WormholeNttError> {
        let recipient_pubkey = SolanaPubkey::from_base58(&vaa.payload.recipient).map_err(|e| {
            WormholeNttError::InvalidRequest(format!("invalid Solana recipient pubkey: {e}"))
        })?;
        let vaa_hash_bytes = hex::decode(vaa.vaa_hash.trim_start_matches("0x"))
            .map_err(|e| WormholeNttError::MalformedVaa(format!("invalid vaa_hash hex: {e}")))?;

        // Anchor-style 8-byte discriminator: sha256("global:complete_ntt_royalty_settlement")[..8]
        let disc = Sha256::digest(b"global:complete_ntt_royalty_settlement");
        let mode_byte: u8 = match vaa.payload.mode {
            NttMode::Locking => 0,
            NttMode::Burning => 1,
        };

        let nonce_bytes = deterministic_nonce.as_bytes();
        let work_bytes = vaa.payload.work_id.as_bytes();
        let prov_bytes = vaa.payload.provenance_hash.as_bytes();

        let mut data = Vec::with_capacity(
            8 + 4
                + 2
                + 8
                + 8
                + 1
                + 4
                + vaa_hash_bytes.len()
                + 4
                + nonce_bytes.len()
                + 4
                + work_bytes.len()
                + 4
                + prov_bytes.len(),
        );
        data.extend_from_slice(&disc[..8]);
        data.extend_from_slice(&vaa.guardian_set_index.to_le_bytes());
        data.extend_from_slice(&vaa.emitter_chain.to_le_bytes());
        data.extend_from_slice(&vaa.sequence.to_le_bytes());
        data.extend_from_slice(&vaa.payload.amount_minor_units.to_le_bytes());
        data.push(mode_byte);
        append_len_prefixed(&mut data, &vaa_hash_bytes)?;
        append_len_prefixed(&mut data, nonce_bytes)?;
        append_len_prefixed(&mut data, work_bytes)?;
        append_len_prefixed(&mut data, prov_bytes)?;

        Ok(SolanaInstruction {
            program_id: self.config.ntt_manager_program_id,
            accounts: vec![
                SolanaAccountMeta::writable(payer, true),
                SolanaAccountMeta::writable(self.config.custody_vault_pubkey, false),
                SolanaAccountMeta::writable(recipient_pubkey, false),
                SolanaAccountMeta::readonly(self.config.wormhole_core_program_id, false),
            ],
            data,
        })
    }
}

fn append_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), WormholeNttError> {
    let len = u32::try_from(bytes.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("instruction payload exceeds u32::MAX".into())
    })?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

/// Production `wormhole_ntt::SolanaNttPort` backed by the shared `SolanaTxSubmitter`.
#[derive(Clone)]
pub struct SolanaNttAdapter {
    submitter: Arc<SolanaTxSubmitter>,
    builder: NttInstructionBuilder,
}

impl SolanaNttAdapter {
    pub fn new(
        submitter: Arc<SolanaTxSubmitter>,
        config: NttSolanaConfig,
    ) -> Result<Self, BridgeRelayerError> {
        Ok(Self {
            submitter,
            builder: NttInstructionBuilder::new(config),
        })
    }
}

#[async_trait]
impl SolanaNttPort for SolanaNttAdapter {
    async fn complete_ntt_settlement(
        &self,
        vaa: &VerifiedVaa,
        deterministic_nonce: &str,
    ) -> Result<String, WormholeNttError> {
        let ix = self.builder.build_complete_settlement_instruction(
            self.submitter.payer_pubkey(),
            vaa,
            deterministic_nonce,
        )?;

        let submitted = self
            .submitter
            .submit_instructions(vec![ix])
            .await
            .map_err(|e| WormholeNttError::SolanaDispatch(e.to_string()))?;

        Ok(submitted.signature)
    }
}
