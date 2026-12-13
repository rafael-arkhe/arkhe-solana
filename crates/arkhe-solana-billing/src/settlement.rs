//! Solana-native creator payout reconciliation alongside Stripe Connect onboarding.
//!
//! Produces deterministic BLAKE3 payout commitments and reconciles off-chain billing
//! records against on-chain Solana settlement state.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Settlement reconciliation status between off-chain billing state and Solana on-chain state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationStatus {
    Matched,
    Drifted,
    PendingOnChain,
    MissingOffChain,
}

/// Off-chain creator payout record linked to a Stripe Connect account and Solana wallet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolanaPayoutRecord {
    pub payout_id: String,
    pub work_id: String,
    pub stripe_account_id: String,
    pub solana_recipient: String,
    pub amount_lamports: u64,
    pub currency: String,
}

/// Verified on-chain Solana settlement account snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnChainPayoutState {
    pub tx_signature: String,
    pub slot: u64,
    pub solana_recipient: String,
    pub settled_lamports: u64,
    pub commitment_hex: String,
}

/// Structured reconciliation output returned to billing callers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutReconciliationReport {
    pub payout_id: String,
    pub work_id: String,
    pub expected_commitment_hex: String,
    pub status: ReconciliationStatus,
    pub drift_reasons: Vec<String>,
    pub tx_signature: Option<String>,
    pub slot: Option<u64>,
}

/// Validation errors for Solana payout reconciliation inputs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SettlementReconciliationError {
    #[error("payout_id must not be empty")]
    EmptyPayoutId,
    #[error("work_id must not be empty")]
    EmptyWorkId,
    #[error("solana_recipient must not be empty")]
    EmptyRecipient,
    #[error("amount_lamports must be greater than zero")]
    ZeroAmount,
}

impl SolanaPayoutRecord {
    /// Computes the deterministic domain-separated BLAKE3 commitment for this payout record.
    pub fn commitment_hex(&self) -> Result<String, SettlementReconciliationError> {
        if self.payout_id.trim().is_empty() {
            return Err(SettlementReconciliationError::EmptyPayoutId);
        }
        if self.work_id.trim().is_empty() {
            return Err(SettlementReconciliationError::EmptyWorkId);
        }
        if self.solana_recipient.trim().is_empty() {
            return Err(SettlementReconciliationError::EmptyRecipient);
        }
        if self.amount_lamports == 0 {
            return Err(SettlementReconciliationError::ZeroAmount);
        }

        let mut hasher = blake3::Hasher::new();
        hasher.update(b"arkhe-solana-payout-v1\0");
        hasher.update(self.payout_id.as_bytes());
        hasher.update(&[0]);
        hasher.update(self.work_id.as_bytes());
        hasher.update(&[0]);
        hasher.update(self.stripe_account_id.as_bytes());
        hasher.update(&[0]);
        hasher.update(self.solana_recipient.as_bytes());
        hasher.update(&[0]);
        hasher.update(&self.amount_lamports.to_le_bytes());
        hasher.update(self.currency.as_bytes());
        Ok(hex::encode(hasher.finalize().as_bytes()))
    }
}

/// Reconciles an off-chain creator payout record against an optional on-chain Solana state.
pub fn reconcile_solana_payout(
    offchain: &SolanaPayoutRecord,
    onchain: Option<&OnChainPayoutState>,
) -> Result<PayoutReconciliationReport, SettlementReconciliationError> {
    let expected_commitment_hex = offchain.commitment_hex()?;

    let Some(chain) = onchain else {
        return Ok(PayoutReconciliationReport {
            payout_id: offchain.payout_id.clone(),
            work_id: offchain.work_id.clone(),
            expected_commitment_hex,
            status: ReconciliationStatus::PendingOnChain,
            drift_reasons: Vec::new(),
            tx_signature: None,
            slot: None,
        });
    };

    let mut drift_reasons = Vec::new();
    if chain.solana_recipient != offchain.solana_recipient {
        drift_reasons.push(format!(
            "recipient mismatch: offchain={}, onchain={}",
            offchain.solana_recipient, chain.solana_recipient
        ));
    }
    if chain.settled_lamports != offchain.amount_lamports {
        drift_reasons.push(format!(
            "amount mismatch: offchain={} lamports, onchain={} lamports",
            offchain.amount_lamports, chain.settled_lamports
        ));
    }
    if chain.commitment_hex != expected_commitment_hex {
        drift_reasons.push(format!(
            "commitment mismatch: expected={}, onchain={}",
            expected_commitment_hex, chain.commitment_hex
        ));
    }

    let status = if drift_reasons.is_empty() {
        ReconciliationStatus::Matched
    } else {
        ReconciliationStatus::Drifted
    };

    Ok(PayoutReconciliationReport {
        payout_id: offchain.payout_id.clone(),
        work_id: offchain.work_id.clone(),
        expected_commitment_hex,
        status,
        drift_reasons,
        tx_signature: Some(chain.tx_signature.clone()),
        slot: Some(chain.slot),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payout() -> SolanaPayoutRecord {
        SolanaPayoutRecord {
            payout_id: "pay-001".into(),
            work_id: "work-abc".into(),
            stripe_account_id: "acct_1234567890".into(),
            solana_recipient: "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU".into(),
            amount_lamports: 1_500_000,
            currency: "SOL".into(),
        }
    }

    #[test]
    fn matched_payout_reconciles_cleanly() {
        let record = sample_payout();
        let commitment = record.commitment_hex().unwrap();
        let onchain = OnChainPayoutState {
            tx_signature: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
            slot: 312_440_120,
            solana_recipient: record.solana_recipient.clone(),
            settled_lamports: record.amount_lamports,
            commitment_hex: commitment.clone(),
        };

        let report = reconcile_solana_payout(&record, Some(&onchain)).unwrap();
        assert_eq!(report.status, ReconciliationStatus::Matched);
        assert!(report.drift_reasons.is_empty());
        assert_eq!(report.expected_commitment_hex, commitment);
        assert_eq!(
            report.tx_signature.as_deref(),
            Some(onchain.tx_signature.as_str())
        );
        assert_eq!(report.slot, Some(312_440_120));
    }

    #[test]
    fn drifted_payout_reports_amount_and_commitment_mismatch() {
        let record = sample_payout();
        let onchain = OnChainPayoutState {
            tx_signature: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d".into(),
            slot: 312_440_121,
            solana_recipient: record.solana_recipient.clone(),
            settled_lamports: 900_000,
            commitment_hex: "00".repeat(32),
        };

        let report = reconcile_solana_payout(&record, Some(&onchain)).unwrap();
        assert_eq!(report.status, ReconciliationStatus::Drifted);
        assert_eq!(report.drift_reasons.len(), 2);
    }

    #[test]
    fn pending_onchain_when_no_solana_record_exists() {
        let record = sample_payout();
        let report = reconcile_solana_payout(&record, None).unwrap();
        assert_eq!(report.status, ReconciliationStatus::PendingOnChain);
        assert!(report.tx_signature.is_none());
    }

    #[test]
    fn rejects_zero_amount_payout() {
        let mut record = sample_payout();
        record.amount_lamports = 0;
        assert_eq!(
            record.commitment_hex().unwrap_err(),
            SettlementReconciliationError::ZeroAmount
        );
    }
}
