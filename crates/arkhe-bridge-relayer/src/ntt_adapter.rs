use crate::error::BridgeRelayerError;
use crate::solana::{SolanaAccountMeta, SolanaInstruction, SolanaPubkey, SolanaTxSubmitter};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use wormhole_ntt::{SolanaNttPort, VerifiedVaa, WormholeNttError};

/// Configuration for canonical Wormhole NTT Solana inbound settlement (`receive_wormhole_message`)
/// requiring an on-chain Wormhole `PostedVaa` account and official NTT Manager / Transceiver PDAs.
#[derive(Debug, Clone)]
pub struct NttSolanaConfig {
    pub ntt_manager_program_id: SolanaPubkey,
    pub wormhole_core_program_id: SolanaPubkey,
    pub wormhole_transceiver_program_id: SolanaPubkey,
    pub posted_vaa_account: SolanaPubkey,
    pub ntt_config_pda: SolanaPubkey,
    pub ntt_peer_pda: SolanaPubkey,
    pub transceiver_message_pda: SolanaPubkey,
    pub inbox_item_pda: SolanaPubkey,
    pub custody_vault_pubkey: SolanaPubkey,
    pub system_program_id: SolanaPubkey,
}

impl NttSolanaConfig {
    pub fn validate(&self) -> Result<(), BridgeRelayerError> {
        let zero = SolanaPubkey([0u8; 32]);
        for (name, key) in [
            ("ntt_manager_program_id", self.ntt_manager_program_id),
            ("wormhole_core_program_id", self.wormhole_core_program_id),
            (
                "wormhole_transceiver_program_id",
                self.wormhole_transceiver_program_id,
            ),
            ("posted_vaa_account", self.posted_vaa_account),
            ("ntt_config_pda", self.ntt_config_pda),
            ("ntt_peer_pda", self.ntt_peer_pda),
            ("transceiver_message_pda", self.transceiver_message_pda),
            ("inbox_item_pda", self.inbox_item_pda),
            ("custody_vault_pubkey", self.custody_vault_pubkey),
        ] {
            if key == zero {
                return Err(BridgeRelayerError::InvalidConfig(format!(
                    "NttSolanaConfig.{name} must be non-zero"
                )));
            }
        }
        Ok(())
    }
}

/// Isolated Wormhole NTT instruction builder targeting the official Wormhole NTT Solana program
/// with `PostedVaa` and official NTT PDAs.
#[derive(Debug, Clone)]
pub struct NttInstructionBuilder {
    config: NttSolanaConfig,
}

impl NttInstructionBuilder {
    pub fn new(config: NttSolanaConfig) -> Result<Self, BridgeRelayerError> {
        config.validate()?;
        Ok(Self { config })
    }

    /// Builds the canonical Wormhole NTT Solana `global:receive_wormhole_message` instruction
    /// referencing the on-chain `PostedVaa` account and official NTT Manager / Transceiver PDAs.
    pub fn build_complete_settlement_instruction(
        &self,
        payer: SolanaPubkey,
        vaa: &VerifiedVaa,
        _deterministic_nonce: &str,
    ) -> Result<SolanaInstruction, WormholeNttError> {
        let recipient_pubkey = SolanaPubkey::from_base58(&vaa.payload.recipient).map_err(|e| {
            WormholeNttError::InvalidRequest(format!("invalid Solana recipient pubkey: {e}"))
        })?;
        let data = Sha256::digest(b"global:receive_wormhole_message")[..8].to_vec();

        Ok(SolanaInstruction {
            program_id: self.config.ntt_manager_program_id,
            accounts: vec![
                SolanaAccountMeta::writable(payer, true),
                SolanaAccountMeta::readonly(self.config.ntt_config_pda, false),
                SolanaAccountMeta::readonly(self.config.ntt_peer_pda, false),
                SolanaAccountMeta::readonly(self.config.posted_vaa_account, false),
                SolanaAccountMeta::writable(self.config.transceiver_message_pda, false),
                SolanaAccountMeta::writable(self.config.inbox_item_pda, false),
                SolanaAccountMeta::writable(self.config.custody_vault_pubkey, false),
                SolanaAccountMeta::writable(recipient_pubkey, false),
                SolanaAccountMeta::readonly(self.config.wormhole_transceiver_program_id, false),
                SolanaAccountMeta::readonly(self.config.wormhole_core_program_id, false),
                SolanaAccountMeta::readonly(self.config.system_program_id, false),
            ],
            data,
        })
    }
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
            builder: NttInstructionBuilder::new(config)?,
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

        let submitted =
            self.submitter
                .submit_instructions(vec![ix])
                .await
                .map_err(|e| match e {
                    BridgeRelayerError::ReconciliationRequired {
                        solana_tx_signature,
                        reason,
                    } => WormholeNttError::ReconciliationRequired {
                        solana_tx_signature,
                        reason,
                    },
                    BridgeRelayerError::ConfirmationExhausted { attempts } => {
                        WormholeNttError::ReconciliationRequired {
                            solana_tx_signature: None,
                            reason: format!(
                            "solana transaction confirmation exhausted after {attempts} attempts"
                        ),
                        }
                    }
                    other => WormholeNttError::SolanaDispatch(other.to_string()),
                })?;

        Ok(submitted.signature)
    }
}
