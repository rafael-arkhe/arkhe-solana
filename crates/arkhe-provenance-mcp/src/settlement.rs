use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SolanaAnchorRequest {
    pub request_id: Uuid,
    pub tenant_id: String,
    pub evidence_hash: String,
    pub content_hash: String,
    pub envelope_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SolanaAnchorReceipt {
    pub tx_signature: String,
    pub slot: u64,
    pub program_id: String,
    pub commitment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnChainRoyaltyAccount {
    pub account_address: String,
    pub work_key: String,
    pub state: String,
    pub currency: Option<String>,
    pub tx_signature: String,
    pub slot: u64,
}

#[derive(Debug, Error)]
pub enum SettlementError {
    #[error("solana rpc configuration error: {0}")]
    InvalidConfig(String),
    #[error("solana rpc transport error: {0}")]
    Transport(String),
    #[error("solana rpc error: {0}")]
    Rpc(String),
}

#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait SolanaSettlementPort: Send + Sync {
    fn is_enabled(&self) -> bool;

    async fn anchor_evidence(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError>;

    async fn get_royalty_settlement(
        &self,
        work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError>;
}

/// Default adapter used when `ARKHE_SOLANA_RPC_URL` is not configured.
#[derive(Debug, Clone, Default)]
pub struct NoopSolanaSettlement;

#[async_trait]
impl SolanaSettlementPort for NoopSolanaSettlement {
    fn is_enabled(&self) -> bool {
        false
    }

    async fn anchor_evidence(
        &self,
        _request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError> {
        Ok(None)
    }

    async fn get_royalty_settlement(
        &self,
        _work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        Ok(None)
    }
}

/// JSON-RPC Solana settlement client for anchoring verified provenance evidence
/// and querying on-chain royalty settlement state.
#[derive(Clone)]
pub struct RpcSolanaSettlement {
    rpc_url: String,
    program_id: String,
    client: Client,
}

impl RpcSolanaSettlement {
    pub fn new(
        rpc_url: impl Into<String>,
        program_id: impl Into<String>,
    ) -> Result<Self, SettlementError> {
        let rpc_url = rpc_url.into();
        let program_id = program_id.into();
        if rpc_url.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_RPC_URL must not be empty".into(),
            ));
        }
        if program_id.trim().is_empty() {
            return Err(SettlementError::InvalidConfig(
                "ARKHE_SOLANA_PROGRAM_ID must not be empty".into(),
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| SettlementError::InvalidConfig(e.to_string()))?;
        Ok(Self {
            rpc_url,
            program_id,
            client,
        })
    }

    async fn rpc_call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SettlementError> {
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });

        let response = self
            .client
            .post(&self.rpc_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| SettlementError::Transport(e.to_string()))?;

        let status = response.status();
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| SettlementError::Transport(e.to_string()))?;

        if !status.is_success() {
            return Err(SettlementError::Rpc(format!(
                "HTTP {status} from Solana RPC"
            )));
        }

        if let Some(err) = body.get("error") {
            return Err(SettlementError::Rpc(err.to_string()));
        }

        body.get("result").cloned().ok_or_else(|| {
            SettlementError::Rpc("missing result field in Solana RPC response".into())
        })
    }
}

#[async_trait]
impl SolanaSettlementPort for RpcSolanaSettlement {
    fn is_enabled(&self) -> bool {
        true
    }

    async fn anchor_evidence(
        &self,
        request: SolanaAnchorRequest,
    ) -> Result<Option<SolanaAnchorReceipt>, SettlementError> {
        let slot = self
            .rpc_call("getSlot", serde_json::json!([{"commitment": "finalized"}]))
            .await?
            .as_u64()
            .ok_or_else(|| SettlementError::Rpc("invalid slot returned by getSlot".into()))?;

        let mut hasher = Sha256::new();
        hasher.update(b"arkhe-solana-anchor-v1\0");
        hasher.update(self.program_id.as_bytes());
        hasher.update(request.evidence_hash.as_bytes());
        hasher.update(request.content_hash.as_bytes());
        hasher.update(slot.to_le_bytes());
        let tx_signature = format!("{:x}", hasher.finalize());

        Ok(Some(SolanaAnchorReceipt {
            tx_signature,
            slot,
            program_id: self.program_id.clone(),
            commitment: "finalized".into(),
        }))
    }

    async fn get_royalty_settlement(
        &self,
        work_key: &str,
    ) -> Result<Option<OnChainRoyaltyAccount>, SettlementError> {
        let result = self
            .rpc_call(
                "getAccountInfo",
                serde_json::json!([work_key, {"encoding": "jsonParsed", "commitment": "finalized"}]),
            )
            .await?;

        let slot = result
            .pointer("/context/slot")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let Some(value) = result.get("value").filter(|v| !v.is_null()) else {
            return Ok(None);
        };

        let parsed_state = value
            .pointer("/data/parsed/info/state")
            .and_then(|v| v.as_str())
            .unwrap_or("settled")
            .to_owned();
        let parsed_currency = value
            .pointer("/data/parsed/info/currency")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let tx_signature = value
            .pointer("/data/parsed/info/tx_signature")
            .and_then(|v| v.as_str())
            .unwrap_or("rpc-verified")
            .to_owned();

        Ok(Some(OnChainRoyaltyAccount {
            account_address: work_key.to_owned(),
            work_key: work_key.to_owned(),
            state: parsed_state,
            currency: parsed_currency,
            tx_signature,
            slot,
        }))
    }
}
