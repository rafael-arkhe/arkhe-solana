use crate::error::BridgeRelayerError;
use crate::solana::{SolanaAccountMeta, SolanaInstruction, SolanaPubkey, SolanaTxSubmitter};
use async_trait::async_trait;
use circle_gateway::{CctpBurnEvent, CctpError, SolanaSettlementPort};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Configuration for canonical Circle CCTP V2 Solana `MessageTransmitter::receive_message` building.
#[derive(Debug, Clone)]
pub struct CctpSolanaConfig {
    pub message_transmitter_program_id: SolanaPubkey,
    /// Full ordered account list required by Circle's Solana `MessageTransmitter::receive_message`
    /// (payer, caller, authority_pda, message_transmitter, used_nonces, receiver, system_program,
    /// event_authority, program, and remaining accounts).
    pub receive_message_accounts: Vec<SolanaAccountMeta>,
}

/// Isolated Circle CCTP V2 instruction builder delegating to the canonical `receive_message` encoder.
#[derive(Debug, Clone)]
pub struct CctpInstructionBuilder {
    config: CctpSolanaConfig,
}

impl CctpInstructionBuilder {
    pub fn new(config: CctpSolanaConfig) -> Result<Self, BridgeRelayerError> {
        if config.receive_message_accounts.is_empty() {
            return Err(BridgeRelayerError::InvalidConfig(
                "CctpSolanaConfig.receive_message_accounts must not be empty".into(),
            ));
        }
        Ok(Self { config })
    }

    /// Builds the canonical Circle CCTP Solana `global:receive_message` instruction
    /// (Borsh `ReceiveMessageParams { message, attestation }`, with NO custom `nonce_32` suffix).
    pub fn build_mint_and_settle_instruction(
        &self,
        payer: SolanaPubkey,
        event: &CctpBurnEvent,
        attestation_hex: &str,
        _deterministic_nonce: &str,
    ) -> Result<SolanaInstruction, CctpError> {
        if event.message_bytes.is_empty() {
            return Err(CctpError::InvalidRequest(
                "CCTP burn event message_bytes must not be empty".into(),
            ));
        }
        let attestation_bytes = hex::decode(attestation_hex.trim().trim_start_matches("0x"))
            .map_err(|e| CctpError::AttestationFailed(format!("invalid attestation hex: {e}")))?;
        if attestation_bytes.is_empty() {
            return Err(CctpError::AttestationFailed(
                "attestation bytes must not be empty".into(),
            ));
        }

        let data = encode_receive_message_instruction(&event.message_bytes, &attestation_bytes)?;

        let mut accounts = Vec::with_capacity(self.config.receive_message_accounts.len() + 1);
        let has_payer = self
            .config
            .receive_message_accounts
            .iter()
            .any(|meta| meta.pubkey == payer);
        if !has_payer {
            accounts.push(SolanaAccountMeta::writable(payer, true));
        }
        accounts.extend(self.config.receive_message_accounts.iter().cloned());

        Ok(SolanaInstruction {
            program_id: self.config.message_transmitter_program_id,
            accounts,
            data,
        })
    }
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
            builder: CctpInstructionBuilder::new(config)?,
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

        let submitted =
            self.submitter
                .submit_instructions(vec![ix])
                .await
                .map_err(|e| match e {
                    BridgeRelayerError::ReconciliationRequired {
                        solana_tx_signature,
                        reason,
                    } => CctpError::ReconciliationRequired {
                        solana_tx_signature,
                        reason,
                    },
                    BridgeRelayerError::ConfirmationExhausted { attempts } => {
                        CctpError::ReconciliationRequired {
                            solana_tx_signature: None,
                            reason: format!(
                            "solana transaction confirmation exhausted after {attempts} attempts"
                        ),
                        }
                    }
                    other => CctpError::SolanaDispatch(other.to_string()),
                })?;

        Ok(submitted.signature)
    }
}

fn encode_receive_message_instruction(
    message: &[u8],
    attestation: &[u8],
) -> Result<Vec<u8>, CctpError> {
    let msg_len = u32::try_from(message.len())
        .map_err(|_| CctpError::InvalidRequest("CCTP message exceeds u32 length".into()))?;
    let att_len = u32::try_from(attestation.len())
        .map_err(|_| CctpError::InvalidRequest("CCTP attestation exceeds u32 length".into()))?;
    let digest = Sha256::digest(b"global:receive_message");
    let mut data = Vec::with_capacity(8 + 4 + message.len() + 4 + attestation.len());
    data.extend_from_slice(&digest[..8]);
    data.extend_from_slice(&msg_len.to_le_bytes());
    data.extend_from_slice(message);
    data.extend_from_slice(&att_len.to_le_bytes());
    data.extend_from_slice(attestation);
    Ok(data)
}
