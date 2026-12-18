use crate::error::WormholeNttError;
use crate::types::{NttMode, NttRoyaltyPayload, VerifiedVaa, WormholeChainId};
use async_trait::async_trait;
use base64::Engine as _;
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use sha3::{Digest, Keccak256};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

/// Size of a single Wormhole guardian signature entry (1-byte guardian index + 65-byte secp256k1 sig).
const GUARDIAN_SIGNATURE_LEN: usize = 66;
/// Fixed length of the VAA body header before payload bytes:
/// timestamp(4) + nonce(4) + emitter_chain(2) + emitter_address(32) + sequence(8) + consistency_level(1) = 51.
const VAA_BODY_HEADER_LEN: usize = 51;

/// Exact byte length of the canonical ABI-encoded `ARKHE_NTT_PAYLOAD_V1` binary payload (7 x 32-byte words).
/// Layout matches `arkhe-chain/contracts/bridges/src/wormhole-ntt/ArkheRoyaltyGateway.sol`:
/// - `[0..32]`: `keccak256("ARKHE_NTT_PAYLOAD_V1")`
/// - `[32..64]`: `workId` (`bytes32`)
/// - `[64..96]`: `provenanceHash` (`bytes32`)
/// - `[96..128]`: `amount` (`uint256`, big-endian; upper 24 bytes zero for `u64`)
/// - `[128..160]`: `recipient` (`bytes32`: 32-byte Solana Pubkey or left-padded 20-byte EVM address)
/// - `[160..192]`: `mode` (`uint8` ABI-padded: 0 = Locking, 1 = Burning)
/// - `[192..224]`: `clientNonce` (`bytes32`)
pub const ARKHE_NTT_PAYLOAD_V1_LEN: usize = 224;

/// Official Wormhole NTT `TransceiverMessage` prefix (`0x9945ff10`).
pub const WH_TRANSCEIVER_PAYLOAD_PREFIX: [u8; 4] = [0x99, 0x45, 0xff, 0x10];

/// Official Wormhole NTT `NativeTokenTransfer` payload prefix (`0x994e5454`).
pub const NATIVE_TOKEN_TRANSFER_PREFIX: [u8; 4] = [0x99, 0x4e, 0x54, 0x54];

/// Default decimals used when encoding ARKHE minor units into `NativeTokenTransfer.trimmed_decimals`.
pub const DEFAULT_NTT_TRIMMED_DECIMALS: u8 = 9;

/// Official Wormhole NTT `TransceiverMessage` (`0x9945ff10`) wire envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransceiverMessage {
    pub source_ntt_manager_address: [u8; 32],
    pub recipient_ntt_manager_address: [u8; 32],
    pub ntt_manager_payload: Vec<u8>,
    pub transceiver_payload: Vec<u8>,
}

/// Official Wormhole NTT `NttManagerMessage` wire envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NttManagerMessage {
    pub id: [u8; 32],
    pub sender: [u8; 32],
    pub payload: Vec<u8>,
}

/// Official Wormhole NTT v2 `NativeTokenTransfer` (`0x994e5454`) carrying `additional_payload`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeTokenTransfer {
    pub trimmed_decimals: u8,
    pub trimmed_amount: u64,
    pub source_token: [u8; 32],
    pub to: [u8; 32],
    pub to_chain: u16,
    pub additional_payload: Vec<u8>,
}

/// Computes `keccak256("ARKHE_NTT_PAYLOAD_V1")` matching `ArkheRoyaltyGateway.ARKHE_NTT_PAYLOAD_V1_TAG`.
pub fn arkhe_ntt_payload_v1_tag() -> [u8; 32] {
    let digest = Keccak256::digest(b"ARKHE_NTT_PAYLOAD_V1");
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Normalizes a work ID or provenance hash string into a canonical 32-byte identifier:
/// - If `value` is 64 hex chars (with optional `0x` prefix), decodes those exact 32 bytes.
/// - Otherwise computes `keccak256(value.as_bytes())` (matching Solidity `keccak256("...")`).
pub fn normalize_bytes32_id(value: &str) -> Result<[u8; 32], WormholeNttError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(WormholeNttError::InvalidRequest(
            "bytes32 identifier must not be empty".into(),
        ));
    }
    let hex_candidate = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex_candidate.len() == 64 && hex_candidate.bytes().all(|b| b.is_ascii_hexdigit()) {
        let decoded = hex::decode(hex_candidate).map_err(|e| {
            WormholeNttError::InvalidRequest(format!("invalid hex bytes32 identifier: {e}"))
        })?;
        let arr: [u8; 32] = decoded.try_into().map_err(|_| {
            WormholeNttError::InvalidRequest("expected 32-byte hex identifier".into())
        })?;
        return Ok(arr);
    }
    let digest = Keccak256::digest(trimmed.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

fn encode_recipient_bytes32(recipient: &str) -> Result<[u8; 32], WormholeNttError> {
    let trimmed = recipient.trim();
    if trimmed.is_empty() {
        return Err(WormholeNttError::InvalidRequest(
            "recipient must not be empty".into(),
        ));
    }
    if let Some(hex_str) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        let decoded = hex::decode(hex_str).map_err(|e| {
            WormholeNttError::InvalidRequest(format!("invalid hex recipient '{recipient}': {e}"))
        })?;
        if decoded.len() == 32 {
            let mut out = [0u8; 32];
            out.copy_from_slice(&decoded);
            return Ok(out);
        }
        if decoded.len() == 20 {
            let mut out = [0u8; 32];
            out[12..32].copy_from_slice(&decoded);
            return Ok(out);
        }
        return Err(WormholeNttError::InvalidRequest(format!(
            "hex recipient must be 20 or 32 bytes, got {}",
            decoded.len()
        )));
    }
    let decoded = bs58::decode(trimmed).into_vec().map_err(|e| {
        WormholeNttError::InvalidRequest(format!("invalid base58 recipient '{recipient}': {e}"))
    })?;
    decoded.try_into().map_err(|v: Vec<u8>| {
        WormholeNttError::InvalidRequest(format!(
            "base58 recipient must be 32 bytes, got {}",
            v.len()
        ))
    })
}

/// Encodes `NttRoyaltyPayload` into the canonical 224-byte Solidity ABI `ARKHE_NTT_PAYLOAD_V1` format
/// with an explicit 32-byte `client_nonce`.
pub fn encode_arkhe_ntt_payload_v1_with_nonce(
    payload: &NttRoyaltyPayload,
    client_nonce: [u8; 32],
) -> Result<Vec<u8>, WormholeNttError> {
    if payload.amount_minor_units == 0 {
        return Err(WormholeNttError::InvalidRequest(
            "payload amount_minor_units must be positive".into(),
        ));
    }
    let work_id = normalize_bytes32_id(&payload.work_id)?;
    let provenance_hash = normalize_bytes32_id(&payload.provenance_hash)?;
    if work_id == [0u8; 32] || provenance_hash == [0u8; 32] {
        return Err(WormholeNttError::InvalidRequest(
            "work_id and provenance_hash must be non-zero".into(),
        ));
    }
    let recipient = encode_recipient_bytes32(&payload.recipient)?;
    if recipient == [0u8; 32] {
        return Err(WormholeNttError::InvalidRequest(
            "recipient must be non-zero".into(),
        ));
    }

    let mut out = Vec::with_capacity(ARKHE_NTT_PAYLOAD_V1_LEN);
    out.extend_from_slice(&arkhe_ntt_payload_v1_tag());
    out.extend_from_slice(&work_id);
    out.extend_from_slice(&provenance_hash);
    out.extend_from_slice(&[0u8; 24]);
    out.extend_from_slice(&payload.amount_minor_units.to_be_bytes());
    out.extend_from_slice(&recipient);
    out.extend_from_slice(&[0u8; 31]);
    out.push(match payload.mode {
        NttMode::Locking => 0u8,
        NttMode::Burning => 1u8,
    });
    out.extend_from_slice(&client_nonce);
    debug_assert_eq!(out.len(), ARKHE_NTT_PAYLOAD_V1_LEN);
    Ok(out)
}

/// Encodes `NttRoyaltyPayload` into the canonical 224-byte `ARKHE_NTT_PAYLOAD_V1` format (zero `client_nonce`).
pub fn encode_arkhe_ntt_payload_v1(
    payload: &NttRoyaltyPayload,
) -> Result<Vec<u8>, WormholeNttError> {
    encode_arkhe_ntt_payload_v1_with_nonce(payload, [0u8; 32])
}

/// Decodes and validates a canonical 224-byte Solidity ABI `ARKHE_NTT_PAYLOAD_V1` binary payload,
/// returning both `NttRoyaltyPayload` and the 32-byte `client_nonce`. Fails closed on any length,
/// tag, padding, zero-field, or mode violation.
pub fn decode_arkhe_ntt_payload_v1_raw(
    bytes: &[u8],
) -> Result<(NttRoyaltyPayload, [u8; 32]), WormholeNttError> {
    if bytes.len() != ARKHE_NTT_PAYLOAD_V1_LEN {
        return Err(WormholeNttError::MalformedVaa(format!(
            "invalid ARKHE_NTT_PAYLOAD_V1 length: expected {ARKHE_NTT_PAYLOAD_V1_LEN}, got {}",
            bytes.len()
        )));
    }
    let expected_tag = arkhe_ntt_payload_v1_tag();
    if bytes[0..32] != expected_tag {
        return Err(WormholeNttError::MalformedVaa(
            "invalid ARKHE_NTT_PAYLOAD_V1 tag".into(),
        ));
    }

    let work_id_bytes = &bytes[32..64];
    let prov_bytes = &bytes[64..96];
    if work_id_bytes.iter().all(|&b| b == 0) || prov_bytes.iter().all(|&b| b == 0) {
        return Err(WormholeNttError::MalformedVaa(
            "ARKHE_NTT_PAYLOAD_V1 missing non-zero work_id or provenance_hash".into(),
        ));
    }

    // uint256 amount must fit in u64 (upper 24 bytes must be zero) and be positive.
    if bytes[96..120].iter().any(|&b| b != 0) {
        return Err(WormholeNttError::MalformedVaa(
            "ARKHE_NTT_PAYLOAD_V1 amount overflows u64".into(),
        ));
    }
    let amount_minor_units = u64::from_be_bytes([
        bytes[120], bytes[121], bytes[122], bytes[123], bytes[124], bytes[125], bytes[126],
        bytes[127],
    ]);
    if amount_minor_units == 0 {
        return Err(WormholeNttError::MalformedVaa(
            "ARKHE_NTT_PAYLOAD_V1 amount_minor_units must be positive".into(),
        ));
    }

    let recipient_bytes = &bytes[128..160];
    if recipient_bytes.iter().all(|&b| b == 0) {
        return Err(WormholeNttError::MalformedVaa(
            "ARKHE_NTT_PAYLOAD_V1 recipient must be non-zero".into(),
        ));
    }
    let recipient = bs58::encode(recipient_bytes).into_string();

    // uint8 mode ABI-padded to 32 bytes: upper 31 bytes must be zero.
    if bytes[160..191].iter().any(|&b| b != 0) {
        return Err(WormholeNttError::MalformedVaa(
            "ARKHE_NTT_PAYLOAD_V1 invalid mode word padding".into(),
        ));
    }
    let mode = match bytes[191] {
        0 => NttMode::Locking,
        1 => NttMode::Burning,
        other => {
            return Err(WormholeNttError::MalformedVaa(format!(
                "ARKHE_NTT_PAYLOAD_V1 invalid NTT mode {other}"
            )));
        }
    };

    let mut client_nonce = [0u8; 32];
    client_nonce.copy_from_slice(&bytes[192..224]);

    let payload = NttRoyaltyPayload {
        work_id: hex::encode(work_id_bytes),
        provenance_hash: hex::encode(prov_bytes),
        amount_minor_units,
        recipient,
        mode,
    };
    Ok((payload, client_nonce))
}

/// Decodes and validates a canonical 224-byte `ARKHE_NTT_PAYLOAD_V1` binary payload.
pub fn decode_arkhe_ntt_payload_v1(bytes: &[u8]) -> Result<NttRoyaltyPayload, WormholeNttError> {
    decode_arkhe_ntt_payload_v1_raw(bytes).map(|(payload, _)| payload)
}

/// Computes the official Wormhole NTT manager message digest matching Solidity:
/// `keccak256(abi.encodePacked(sourceChainId, encodedNttManagerMessage))`.
pub fn ntt_manager_message_digest(
    source_chain_id: u16,
    encoded_ntt_manager_message: &[u8],
) -> [u8; 32] {
    let mut hasher = Keccak256::new();
    hasher.update(source_chain_id.to_be_bytes());
    hasher.update(encoded_ntt_manager_message);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Encodes an official Wormhole NTT v2 `NativeTokenTransfer` (`0x994e5454`) with `additional_payload`.
pub fn encode_native_token_transfer(
    ntt: &NativeTokenTransfer,
) -> Result<Vec<u8>, WormholeNttError> {
    let additional_len = u16::try_from(ntt.additional_payload.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("additional_payload exceeds u16 length".into())
    })?;
    let mut out = Vec::with_capacity(81 + ntt.additional_payload.len());
    out.extend_from_slice(&NATIVE_TOKEN_TRANSFER_PREFIX);
    out.push(ntt.trimmed_decimals);
    out.extend_from_slice(&ntt.trimmed_amount.to_be_bytes());
    out.extend_from_slice(&ntt.source_token);
    out.extend_from_slice(&ntt.to);
    out.extend_from_slice(&ntt.to_chain.to_be_bytes());
    out.extend_from_slice(&additional_len.to_be_bytes());
    out.extend_from_slice(&ntt.additional_payload);
    Ok(out)
}

/// Decodes and validates an official Wormhole NTT v2 `NativeTokenTransfer` (`0x994e5454`).
pub fn decode_native_token_transfer(bytes: &[u8]) -> Result<NativeTokenTransfer, WormholeNttError> {
    if bytes.len() < 81 {
        return Err(WormholeNttError::MalformedVaa(
            "NativeTokenTransfer too short".into(),
        ));
    }
    if bytes[0..4] != NATIVE_TOKEN_TRANSFER_PREFIX {
        return Err(WormholeNttError::MalformedVaa(
            "invalid NativeTokenTransfer prefix".into(),
        ));
    }
    let trimmed_decimals = bytes[4];
    let trimmed_amount = u64::from_be_bytes([
        bytes[5], bytes[6], bytes[7], bytes[8], bytes[9], bytes[10], bytes[11], bytes[12],
    ]);
    let mut source_token = [0u8; 32];
    source_token.copy_from_slice(&bytes[13..45]);
    let mut to = [0u8; 32];
    to.copy_from_slice(&bytes[45..77]);
    let to_chain = u16::from_be_bytes([bytes[77], bytes[78]]);
    let additional_len = usize::from(u16::from_be_bytes([bytes[79], bytes[80]]));
    if bytes.len() != 81 + additional_len {
        return Err(WormholeNttError::MalformedVaa(format!(
            "NativeTokenTransfer length mismatch: expected {}, got {}",
            81 + additional_len,
            bytes.len()
        )));
    }
    Ok(NativeTokenTransfer {
        trimmed_decimals,
        trimmed_amount,
        source_token,
        to,
        to_chain,
        additional_payload: bytes[81..].to_vec(),
    })
}

/// Encodes an official Wormhole NTT `NttManagerMessage`.
pub fn encode_ntt_manager_message(msg: &NttManagerMessage) -> Result<Vec<u8>, WormholeNttError> {
    let payload_len = u16::try_from(msg.payload.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("NttManagerMessage payload exceeds u16 length".into())
    })?;
    let mut out = Vec::with_capacity(66 + msg.payload.len());
    out.extend_from_slice(&msg.id);
    out.extend_from_slice(&msg.sender);
    out.extend_from_slice(&payload_len.to_be_bytes());
    out.extend_from_slice(&msg.payload);
    Ok(out)
}

/// Decodes and validates an official Wormhole NTT `NttManagerMessage`.
pub fn decode_ntt_manager_message(bytes: &[u8]) -> Result<NttManagerMessage, WormholeNttError> {
    if bytes.len() < 66 {
        return Err(WormholeNttError::MalformedVaa(
            "NttManagerMessage too short".into(),
        ));
    }
    let mut id = [0u8; 32];
    id.copy_from_slice(&bytes[0..32]);
    let mut sender = [0u8; 32];
    sender.copy_from_slice(&bytes[32..64]);
    let payload_len = usize::from(u16::from_be_bytes([bytes[64], bytes[65]]));
    if bytes.len() != 66 + payload_len {
        return Err(WormholeNttError::MalformedVaa(format!(
            "NttManagerMessage length mismatch: expected {}, got {}",
            66 + payload_len,
            bytes.len()
        )));
    }
    Ok(NttManagerMessage {
        id,
        sender,
        payload: bytes[66..].to_vec(),
    })
}

/// Encodes an official Wormhole NTT `TransceiverMessage` (`0x9945ff10`).
pub fn encode_transceiver_message(msg: &TransceiverMessage) -> Result<Vec<u8>, WormholeNttError> {
    let ntt_len = u16::try_from(msg.ntt_manager_payload.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("ntt_manager_payload exceeds u16 length".into())
    })?;
    let transceiver_len = u16::try_from(msg.transceiver_payload.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("transceiver_payload exceeds u16 length".into())
    })?;
    let mut out =
        Vec::with_capacity(72 + msg.ntt_manager_payload.len() + msg.transceiver_payload.len());
    out.extend_from_slice(&WH_TRANSCEIVER_PAYLOAD_PREFIX);
    out.extend_from_slice(&msg.source_ntt_manager_address);
    out.extend_from_slice(&msg.recipient_ntt_manager_address);
    out.extend_from_slice(&ntt_len.to_be_bytes());
    out.extend_from_slice(&msg.ntt_manager_payload);
    out.extend_from_slice(&transceiver_len.to_be_bytes());
    out.extend_from_slice(&msg.transceiver_payload);
    Ok(out)
}

/// Decodes and validates an official Wormhole NTT `TransceiverMessage` (`0x9945ff10`).
pub fn decode_transceiver_message(bytes: &[u8]) -> Result<TransceiverMessage, WormholeNttError> {
    if bytes.len() < 72 {
        return Err(WormholeNttError::MalformedVaa(
            "TransceiverMessage too short".into(),
        ));
    }
    if bytes[0..4] != WH_TRANSCEIVER_PAYLOAD_PREFIX {
        return Err(WormholeNttError::MalformedVaa(
            "invalid TransceiverMessage prefix".into(),
        ));
    }
    let mut source_ntt_manager_address = [0u8; 32];
    source_ntt_manager_address.copy_from_slice(&bytes[4..36]);
    let mut recipient_ntt_manager_address = [0u8; 32];
    recipient_ntt_manager_address.copy_from_slice(&bytes[36..68]);
    let ntt_len = usize::from(u16::from_be_bytes([bytes[68], bytes[69]]));
    let offset = 70 + ntt_len;
    if bytes.len() < offset + 2 {
        return Err(WormholeNttError::MalformedVaa(
            "TransceiverMessage truncated nttManagerPayload".into(),
        ));
    }
    let ntt_manager_payload = bytes[70..offset].to_vec();
    let transceiver_len = usize::from(u16::from_be_bytes([bytes[offset], bytes[offset + 1]]));
    let expected_total = offset + 2 + transceiver_len;
    if bytes.len() != expected_total {
        return Err(WormholeNttError::MalformedVaa(format!(
            "TransceiverMessage length mismatch: expected {expected_total}, got {}",
            bytes.len()
        )));
    }
    let transceiver_payload = bytes[offset + 2..].to_vec();
    Ok(TransceiverMessage {
        source_ntt_manager_address,
        recipient_ntt_manager_address,
        ntt_manager_payload,
        transceiver_payload,
    })
}

/// Wraps `NttRoyaltyPayload` (`ARKHE_NTT_PAYLOAD_V1`, 224 bytes) inside the official Wormhole NTT
/// `TransceiverMessage` (`0x9945ff10`) -> `NttManagerMessage` -> `NativeTokenTransfer` (`0x994e5454`)
/// envelope (`additionalPayload`), in bit-for-bit parity with `ArkheRoyaltyGateway.sol`.
#[allow(clippy::too_many_arguments)]
pub fn encode_wormhole_ntt_envelope(
    payload: &NttRoyaltyPayload,
    client_nonce: [u8; 32],
    source_ntt_manager_address: [u8; 32],
    recipient_ntt_manager_address: [u8; 32],
    source_token: [u8; 32],
    to_chain: u16,
    message_id: [u8; 32],
    sender: [u8; 32],
    trimmed_decimals: u8,
) -> Result<Vec<u8>, WormholeNttError> {
    let arkhe_payload = encode_arkhe_ntt_payload_v1_with_nonce(payload, client_nonce)?;
    let recipient_bytes = encode_recipient_bytes32(&payload.recipient)?;
    let ntt = NativeTokenTransfer {
        trimmed_decimals,
        trimmed_amount: payload.amount_minor_units,
        source_token,
        to: recipient_bytes,
        to_chain,
        additional_payload: arkhe_payload,
    };
    let encoded_ntt = encode_native_token_transfer(&ntt)?;
    let manager_msg = NttManagerMessage {
        id: message_id,
        sender,
        payload: encoded_ntt,
    };
    let encoded_manager_msg = encode_ntt_manager_message(&manager_msg)?;
    let transceiver_msg = TransceiverMessage {
        source_ntt_manager_address,
        recipient_ntt_manager_address,
        ntt_manager_payload: encoded_manager_msg,
        transceiver_payload: Vec::new(),
    };
    encode_transceiver_message(&transceiver_msg)
}

/// Decodes and validates an official Wormhole NTT `TransceiverMessage` (`0x9945ff10`) ->
/// `NttManagerMessage` -> `NativeTokenTransfer` (`0x994e5454`) envelope, extracting and validating
/// the 224-byte `ARKHE_NTT_PAYLOAD_V1` carried in `additionalPayload`.
pub fn decode_wormhole_ntt_envelope(
    bytes: &[u8],
) -> Result<
    (
        NttRoyaltyPayload,
        [u8; 32],
        TransceiverMessage,
        NttManagerMessage,
        NativeTokenTransfer,
    ),
    WormholeNttError,
> {
    let transceiver_msg = decode_transceiver_message(bytes)?;
    let manager_msg = decode_ntt_manager_message(&transceiver_msg.ntt_manager_payload)?;
    let ntt = decode_native_token_transfer(&manager_msg.payload)?;
    if ntt.trimmed_amount == 0 {
        return Err(WormholeNttError::MalformedVaa(
            "NativeTokenTransfer trimmed_amount must be positive".into(),
        ));
    }
    if ntt.to_chain != WormholeChainId::Solana.id() {
        return Err(WormholeNttError::MalformedVaa(format!(
            "NativeTokenTransfer to_chain {} does not target Solana ({})",
            ntt.to_chain,
            WormholeChainId::Solana.id()
        )));
    }
    let (payload, client_nonce) = decode_arkhe_ntt_payload_v1_raw(&ntt.additional_payload)?;
    if ntt.trimmed_amount != payload.amount_minor_units {
        return Err(WormholeNttError::MalformedVaa(format!(
            "NativeTokenTransfer trimmed_amount {} does not match ARKHE_NTT_PAYLOAD_V1 amount_minor_units {}",
            ntt.trimmed_amount, payload.amount_minor_units
        )));
    }
    let payload_recipient = encode_recipient_bytes32(&payload.recipient)?;
    if ntt.to != payload_recipient {
        return Err(WormholeNttError::MalformedVaa(
            "NativeTokenTransfer recipient does not match ARKHE_NTT_PAYLOAD_V1 recipient".into(),
        ));
    }
    Ok((payload, client_nonce, transceiver_msg, manager_msg, ntt))
}

/// Validates that a verified VAA targets the expected destination Solana `NttManager` program.
pub fn validate_destination_ntt_manager(
    vaa: &VerifiedVaa,
    expected_ntt_manager: [u8; 32],
) -> Result<(), WormholeNttError> {
    if expected_ntt_manager == [0u8; 32] {
        return Err(WormholeNttError::InvalidRequest(
            "expected destination NttManager address must be non-zero".into(),
        ));
    }
    if vaa.recipient_ntt_manager_address != expected_ntt_manager {
        return Err(WormholeNttError::MalformedVaa(format!(
            "TransceiverMessage recipient_ntt_manager_address 0x{} does not match expected NttManager 0x{}",
            hex::encode(vaa.recipient_ntt_manager_address),
            hex::encode(expected_ntt_manager)
        )));
    }
    Ok(())
}

/// 20-byte Ethereum-style address representing a Wormhole guardian secp256k1 public key.
pub type GuardianAddress = [u8; 20];

/// A Wormhole guardian set containing the ordered 20-byte Ethereum addresses of active guardians.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardianSet {
    pub index: u32,
    pub keys: Vec<GuardianAddress>,
    #[serde(default)]
    pub expiration_time: Option<u32>,
}

impl GuardianSet {
    pub fn new(index: u32, keys: Vec<GuardianAddress>) -> Self {
        Self {
            index,
            keys,
            expiration_time: None,
        }
    }

    /// Strict Wormhole guardian quorum: `floor(2 * N / 3) + 1`.
    pub fn quorum(&self) -> usize {
        if self.keys.is_empty() {
            0
        } else {
            (self.keys.len() * 2) / 3 + 1
        }
    }

    /// Checks whether this guardian set is expired at `now_unix` (fail-closed).
    /// Wormhole convention: `expiration_time == 0` or `None` means currently active / no expiry set;
    /// any `expiration_time > 0` with `now_unix >= expiration_time` is expired.
    pub fn check_not_expired(&self, now_unix: u64) -> Result<(), WormholeNttError> {
        if let Some(expiration_time) = self.expiration_time {
            if expiration_time > 0 && now_unix >= u64::from(expiration_time) {
                return Err(WormholeNttError::ExpiredGuardianSet {
                    guardian_set_index: self.index,
                    expiration_time,
                    now_unix,
                });
            }
        }
        Ok(())
    }
}

fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(u64::MAX)
}

/// Provider resolving Wormhole guardian sets by `guardian_set_index`.
#[async_trait]
pub trait GuardianSetProvider: Send + Sync {
    async fn get_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError>;

    /// Refreshes `index` from upstream Wormhole Core state on guardian set rotation.
    async fn refresh_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        self.get_guardian_set(index).await
    }
}

/// In-memory static `GuardianSetProvider` keyed by `guardian_set_index` (test/dev only).
#[cfg(any(test, feature = "in-memory-store"))]
#[derive(Debug, Clone, Default)]
pub struct StaticGuardianSetProvider {
    sets: HashMap<u32, GuardianSet>,
}

#[cfg(any(test, feature = "in-memory-store"))]
impl StaticGuardianSetProvider {
    pub fn new(sets: impl IntoIterator<Item = GuardianSet>) -> Self {
        let map = sets.into_iter().map(|s| (s.index, s)).collect();
        Self { sets: map }
    }

    pub fn insert(&mut self, set: GuardianSet) {
        self.sets.insert(set.index, set);
    }

    pub fn get_sync(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        self.sets
            .get(&index)
            .cloned()
            .ok_or(WormholeNttError::UnknownGuardianSet {
                guardian_set_index: index,
            })
    }
}

#[cfg(any(test, feature = "in-memory-store"))]
#[async_trait]
impl GuardianSetProvider for StaticGuardianSetProvider {
    async fn get_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        self.get_sync(index)
    }
}

/// Derives a canonical Solana Program Derived Address (PDA) off the Ed25519 curve.
pub(crate) fn find_program_address(
    seeds: &[&[u8]],
    program_id: &[u8; 32],
) -> Result<([u8; 32], u8), WormholeNttError> {
    for bump in (0u8..=255).rev() {
        let mut hasher = Sha256::new();
        for seed in seeds {
            hasher.update(seed);
        }
        hasher.update([bump]);
        hasher.update(program_id);
        hasher.update(b"ProgramDerivedAddress");
        let digest = hasher.finalize();
        let mut candidate = [0u8; 32];
        candidate.copy_from_slice(&digest);
        if ed25519_dalek::VerifyingKey::from_bytes(&candidate).is_err() {
            return Ok((candidate, bump));
        }
    }
    Err(WormholeNttError::SolanaDispatch(
        "failed to derive off-curve Solana PDA".into(),
    ))
}

/// Derives the Wormhole Core Solana `GuardianSet` PDA: `["GuardianSet", index.to_be_bytes()]`.
pub fn derive_wormhole_guardian_set_pda(
    wormhole_core_program_id: &[u8; 32],
    guardian_set_index: u32,
) -> Result<[u8; 32], WormholeNttError> {
    let idx_be = guardian_set_index.to_be_bytes();
    let (pda, _) = find_program_address(&[b"GuardianSet", &idx_be], wormhole_core_program_id)?;
    Ok(pda)
}

/// Decodes Wormhole Core Solana Borsh-serialized `GuardianSetData` account bytes:
/// `index: u32 (LE) | keys: Vec<[u8; 20]> (u32 LE len + N*20 bytes) | creation_time: u32 (LE) | expiration_time: u32 (LE)`.
pub fn decode_wormhole_guardian_set_account(
    data: &[u8],
    expected_index: u32,
) -> Result<GuardianSet, WormholeNttError> {
    if data.len() < 16 {
        return Err(WormholeNttError::MalformedVaa(format!(
            "Wormhole GuardianSet account too short ({} bytes)",
            data.len()
        )));
    }
    let index = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    if index != expected_index {
        return Err(WormholeNttError::MalformedVaa(format!(
            "Wormhole GuardianSet account index {index} does not match requested {expected_index}"
        )));
    }
    let key_count = usize::try_from(u32::from_le_bytes([data[4], data[5], data[6], data[7]]))
        .map_err(|_| WormholeNttError::MalformedVaa("invalid guardian key count".into()))?;
    if key_count == 0 {
        return Err(WormholeNttError::MalformedVaa(format!(
            "Wormhole GuardianSet {index} contains zero guardian keys"
        )));
    }
    let keys_end =
        8usize
            .checked_add(key_count.checked_mul(20).ok_or_else(|| {
                WormholeNttError::MalformedVaa("guardian key length overflow".into())
            })?)
            .ok_or_else(|| WormholeNttError::MalformedVaa("guardian set length overflow".into()))?;
    if data.len() < keys_end + 8 {
        return Err(WormholeNttError::MalformedVaa(format!(
            "Wormhole GuardianSet account truncated: expected at least {} bytes, got {}",
            keys_end + 8,
            data.len()
        )));
    }

    let mut keys = Vec::with_capacity(key_count);
    for i in 0..key_count {
        let start = 8 + i * 20;
        let mut addr = [0u8; 20];
        addr.copy_from_slice(&data[start..start + 20]);
        keys.push(addr);
    }
    // Skip creation_time (4 bytes LE) at keys_end..keys_end + 4.
    let expiration_raw = u32::from_le_bytes([
        data[keys_end + 4],
        data[keys_end + 5],
        data[keys_end + 6],
        data[keys_end + 7],
    ]);
    let expiration_time = if expiration_raw == 0 {
        None
    } else {
        Some(expiration_raw)
    };

    Ok(GuardianSet {
        index,
        keys,
        expiration_time,
    })
}

/// Production `GuardianSetProvider` querying Wormhole Core on-chain `GuardianSet` PDA accounts
/// via Solana JSON-RPC (`getAccountInfo`), caching results in-memory and bypassing cache on refresh.
#[derive(Clone)]
pub struct SolanaWormholeGuardianSetProvider {
    rpc_url: String,
    wormhole_core_program_id: [u8; 32],
    commitment: String,
    http: Client,
    cache: Arc<RwLock<HashMap<u32, GuardianSet>>>,
}

impl SolanaWormholeGuardianSetProvider {
    pub fn new(
        rpc_url: impl Into<String>,
        wormhole_core_program_id: &str,
    ) -> Result<Self, WormholeNttError> {
        let rpc_url = rpc_url.into().trim().to_owned();
        if rpc_url.is_empty() {
            return Err(WormholeNttError::InvalidRequest(
                "wormhole guardian set rpc_url must not be empty".into(),
            ));
        }
        let program_bytes = bs58::decode(wormhole_core_program_id.trim())
            .into_vec()
            .map_err(|e| {
                WormholeNttError::InvalidRequest(format!(
                    "invalid base58 wormhole_core_program_id '{wormhole_core_program_id}': {e}"
                ))
            })?;
        let wormhole_core_program_id: [u8; 32] = program_bytes.try_into().map_err(|_| {
            WormholeNttError::InvalidRequest(format!(
                "wormhole_core_program_id '{wormhole_core_program_id}' must be 32 bytes"
            ))
        })?;
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| WormholeNttError::Transport(e.to_string()))?;
        Ok(Self {
            rpc_url,
            wormhole_core_program_id,
            commitment: "confirmed".to_owned(),
            http,
            cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    async fn fetch_onchain(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        let pda = derive_wormhole_guardian_set_pda(&self.wormhole_core_program_id, index)?;
        let pda_b58 = bs58::encode(pda).into_string();
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getAccountInfo",
            "params": [
                pda_b58,
                {
                    "encoding": "base64",
                    "commitment": self.commitment
                }
            ]
        });

        let resp = self
            .http
            .post(&self.rpc_url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| {
                WormholeNttError::Transport(format!("getAccountInfo transport error: {e}"))
            })?;

        if !resp.status().is_success() {
            return Err(WormholeNttError::Transport(format!(
                "getAccountInfo returned HTTP {}",
                resp.status()
            )));
        }

        let body: Value = resp.json().await.map_err(|e| {
            WormholeNttError::Transport(format!("getAccountInfo invalid JSON: {e}"))
        })?;

        if let Some(err) = body.get("error") {
            return Err(WormholeNttError::Transport(format!(
                "getAccountInfo RPC error: {err}"
            )));
        }

        let account_value = body.get("result").and_then(|r| r.get("value"));
        let Some(account) = account_value.filter(|v| !v.is_null()) else {
            return Err(WormholeNttError::UnknownGuardianSet {
                guardian_set_index: index,
            });
        };

        let encoded = account
            .get("data")
            .and_then(|d| d.as_array())
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .ok_or_else(|| {
                WormholeNttError::MalformedVaa(
                    "getAccountInfo missing base64 GuardianSet data".into(),
                )
            })?;

        let raw = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|e| {
                WormholeNttError::MalformedVaa(format!("invalid GuardianSet base64 data: {e}"))
            })?;

        let set = decode_wormhole_guardian_set_account(&raw, index)?;
        self.cache.write().await.insert(index, set.clone());
        Ok(set)
    }
}

#[async_trait]
impl GuardianSetProvider for SolanaWormholeGuardianSetProvider {
    async fn get_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        if let Some(cached) = self.cache.read().await.get(&index).cloned() {
            return Ok(cached);
        }
        self.fetch_onchain(index).await
    }

    async fn refresh_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        self.fetch_onchain(index).await
    }
}

/// Computes the canonical Wormhole VAA body digest: `keccak256(keccak256(body))`.
pub fn compute_vaa_digest(body: &[u8]) -> [u8; 32] {
    let first = Keccak256::digest(body);
    let second = Keccak256::digest(first);
    let mut out = [0u8; 32];
    out.copy_from_slice(&second);
    out
}

/// Derives the 20-byte Ethereum/Wormhole guardian address from a secp256k1 verifying key.
pub fn ethereum_address_from_verifying_key(verifying_key: &VerifyingKey) -> GuardianAddress {
    let uncompressed = verifying_key.to_sec1_point(false);
    let pubkey_bytes = &uncompressed.as_bytes()[1..]; // drop 0x04 prefix
    let hash = Keccak256::digest(pubkey_bytes);
    let mut addr = [0u8; 20];
    addr.copy_from_slice(&hash[12..]);
    addr
}

/// Derives the 20-byte Ethereum/Wormhole guardian address from a secp256k1 signing key.
pub fn guardian_address_from_signing_key(signing_key: &SigningKey) -> GuardianAddress {
    ethereum_address_from_verifying_key(signing_key.verifying_key())
}

/// Extracts the 4-byte guardian set index from the 6-byte VAA header without verifying signatures.
pub fn peek_guardian_set_index(raw_vaa: &[u8]) -> Result<u32, WormholeNttError> {
    if raw_vaa.len() < 6 {
        return Err(WormholeNttError::MalformedVaa(
            "VAA shorter than 6-byte header".into(),
        ));
    }
    let version = raw_vaa[0];
    if version != 1 {
        return Err(WormholeNttError::MalformedVaa(format!(
            "unsupported VAA version {version}, expected 1"
        )));
    }
    Ok(u32::from_be_bytes([
        raw_vaa[1], raw_vaa[2], raw_vaa[3], raw_vaa[4],
    ]))
}

/// Parses a binary Wormhole VAA (version 1) synchronously using a `StaticGuardianSetProvider` (test/dev only).
#[cfg(any(test, feature = "in-memory-store"))]
pub fn parse_and_verify_vaa(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &StaticGuardianSetProvider,
) -> Result<VerifiedVaa, WormholeNttError> {
    parse_and_verify_vaa_at(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        guardian_sets,
        current_unix_timestamp(),
    )
}

/// Parses a binary Wormhole VAA (version 1) synchronously at an explicit Unix timestamp (test/dev only).
#[cfg(any(test, feature = "in-memory-store"))]
pub fn parse_and_verify_vaa_at(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &StaticGuardianSetProvider,
    now_unix: u64,
) -> Result<VerifiedVaa, WormholeNttError> {
    let guardian_set_index = peek_guardian_set_index(raw_vaa)?;
    let guardian_set = guardian_sets.get_sync(guardian_set_index)?;
    parse_and_verify_vaa_with_guardian_set_at(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        &guardian_set,
        now_unix,
    )
}

/// Parses and verifies a binary Wormhole VAA asynchronously, fetching guardian sets via
/// `GuardianSetProvider` and refreshing at most once if signature verification fails or
/// a cached guardian set is expired.
pub async fn parse_and_verify_vaa_async(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &dyn GuardianSetProvider,
) -> Result<VerifiedVaa, WormholeNttError> {
    parse_and_verify_vaa_async_at(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        guardian_sets,
        current_unix_timestamp(),
    )
    .await
}

/// Parses and verifies a binary Wormhole VAA asynchronously at an explicit Unix timestamp.
/// Refreshes the guardian set at most once on `UnknownGuardianSet`, `InvalidSignature`, or
/// `ExpiredGuardianSet`.
pub async fn parse_and_verify_vaa_async_at(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &dyn GuardianSetProvider,
    now_unix: u64,
) -> Result<VerifiedVaa, WormholeNttError> {
    let guardian_set_index = peek_guardian_set_index(raw_vaa)?;
    let (guardian_set, already_refreshed) =
        match guardian_sets.get_guardian_set(guardian_set_index).await {
            Ok(set) => (set, false),
            Err(WormholeNttError::UnknownGuardianSet { .. }) => {
                let refreshed = guardian_sets
                    .refresh_guardian_set(guardian_set_index)
                    .await?;
                (refreshed, true)
            }
            Err(err) => return Err(err),
        };
    match parse_and_verify_vaa_with_guardian_set_at(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        &guardian_set,
        now_unix,
    ) {
        Ok(verified) => Ok(verified),
        Err(
            WormholeNttError::InvalidSignature { .. } | WormholeNttError::ExpiredGuardianSet { .. },
        ) if !already_refreshed => {
            let refreshed = guardian_sets
                .refresh_guardian_set(guardian_set_index)
                .await?;
            parse_and_verify_vaa_with_guardian_set_at(
                raw_vaa,
                min_guardian_quorum,
                trusted_emitters,
                &refreshed,
                now_unix,
            )
        }
        Err(err) => Err(err),
    }
}

/// Parses and verifies a binary Wormhole VAA asynchronously and validates the destination
/// Solana `NttManager` address in the `TransceiverMessage` envelope.
pub async fn parse_and_verify_vaa_async_for_manager(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &dyn GuardianSetProvider,
    expected_ntt_manager: [u8; 32],
) -> Result<VerifiedVaa, WormholeNttError> {
    let verified = parse_and_verify_vaa_async(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        guardian_sets,
    )
    .await?;
    validate_destination_ntt_manager(&verified, expected_ntt_manager)?;
    Ok(verified)
}

/// Parses a binary Wormhole VAA (version 1) against `guardian_set` using the system clock.
pub fn parse_and_verify_vaa_with_guardian_set(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_set: &GuardianSet,
) -> Result<VerifiedVaa, WormholeNttError> {
    parse_and_verify_vaa_with_guardian_set_at(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        guardian_set,
        current_unix_timestamp(),
    )
}

/// Parses a binary Wormhole VAA (version 1), validates `guardian_set.expiration_time` fail-closed
/// against `now_unix`, computes the canonical double-Keccak-256 digest, enforces EIP-2 low-s
/// canonical secp256k1 signatures (`s <= floor(n / 2)`), recovers and verifies every guardian
/// signature against `guardian_set`, validates quorum & guardian uniqueness, verifies the emitter
/// against `trusted_emitters`, and decodes the canonical 224-byte `ARKHE_NTT_PAYLOAD_V1` binary
/// payload.
///
/// Any guardian signature with a malleable high-s component (`s > floor(n / 2)`) is rejected
/// fail-closed with [`WormholeNttError::InvalidSignature`] before public key recovery.
pub fn parse_and_verify_vaa_with_guardian_set_at(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_set: &GuardianSet,
    now_unix: u64,
) -> Result<VerifiedVaa, WormholeNttError> {
    let guardian_set_index = peek_guardian_set_index(raw_vaa)?;
    let version = raw_vaa[0];
    let signature_count = usize::from(raw_vaa[5]);
    if min_guardian_quorum == 0 {
        return Err(WormholeNttError::MalformedVaa(
            "guardian quorum must be non-zero".into(),
        ));
    }

    if guardian_set.keys.is_empty() {
        return Err(WormholeNttError::MalformedVaa(format!(
            "guardian set {guardian_set_index} has no keys"
        )));
    }

    // Fail-closed check: reject expired guardian sets before accepting any signature.
    guardian_set.check_not_expired(now_unix)?;

    let required_quorum = std::cmp::max(min_guardian_quorum, guardian_set.quorum());
    if signature_count < required_quorum {
        return Err(WormholeNttError::InsufficientQuorum {
            actual: signature_count,
            required: required_quorum,
        });
    }

    let sigs_end = 6usize
        .checked_add(
            signature_count
                .checked_mul(GUARDIAN_SIGNATURE_LEN)
                .ok_or_else(|| {
                    WormholeNttError::MalformedVaa("signature length overflow".into())
                })?,
        )
        .ok_or_else(|| WormholeNttError::MalformedVaa("header length overflow".into()))?;

    if raw_vaa.len() < sigs_end + VAA_BODY_HEADER_LEN {
        return Err(WormholeNttError::MalformedVaa(
            "VAA truncated before body header".into(),
        ));
    }

    let body = &raw_vaa[sigs_end..];
    // Canonical Wormhole VAA double-Keccak-256 digest over the VAA body.
    let digest = compute_vaa_digest(body);

    // Recover and verify every guardian secp256k1 ECDSA signature against the guardian set.
    let mut seen_guardians = HashSet::with_capacity(signature_count);
    for i in 0..signature_count {
        let offset = 6 + i * GUARDIAN_SIGNATURE_LEN;
        let guardian_idx = raw_vaa[offset];
        if !seen_guardians.insert(guardian_idx) {
            return Err(WormholeNttError::MalformedVaa(format!(
                "duplicate guardian index {guardian_idx}"
            )));
        }
        let expected_addr = guardian_set
            .keys
            .get(usize::from(guardian_idx))
            .ok_or_else(|| WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!(
                    "guardian index {guardian_idx} out of bounds for set size {}",
                    guardian_set.keys.len()
                ),
            })?;

        let sig_bytes = &raw_vaa[offset + 1..offset + GUARDIAN_SIGNATURE_LEN];
        if sig_bytes.iter().all(|&b| b == 0) {
            return Err(WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: "zero signature".into(),
            });
        }

        let recovery_byte = sig_bytes[64];
        if recovery_byte > 1 {
            return Err(WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("invalid recovery id {recovery_byte}, expected 0 or 1"),
            });
        }
        let recovery_id = RecoveryId::from_byte(recovery_byte).ok_or_else(|| {
            WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("invalid recovery id {recovery_byte}"),
            }
        })?;

        let signature = Signature::from_slice(&sig_bytes[..64]).map_err(|e| {
            WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("invalid secp256k1 signature encoding: {e}"),
            }
        })?;

        if signature.normalize_s() != signature {
            return Err(WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: "non-canonical high-s secp256k1 signature".into(),
            });
        }

        let recovered_key = VerifyingKey::recover_from_prehash(&digest, &signature, recovery_id)
            .map_err(|e| WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("secp256k1 recovery failed: {e}"),
            })?;

        let recovered_addr = ethereum_address_from_verifying_key(&recovered_key);
        if &recovered_addr != expected_addr {
            return Err(WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!(
                    "recovered address 0x{} does not match guardian 0x{}",
                    hex::encode(recovered_addr),
                    hex::encode(expected_addr)
                ),
            });
        }
    }

    let timestamp = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let nonce = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
    let emitter_chain = u16::from_be_bytes([body[8], body[9]]);
    let emitter_address = hex::encode(&body[10..42]);
    let sequence = u64::from_be_bytes([
        body[42], body[43], body[44], body[45], body[46], body[47], body[48], body[49],
    ]);
    let consistency_level = body[50];
    let payload_bytes = &body[VAA_BODY_HEADER_LEN..];

    let expected_emitter =
        trusted_emitters
            .get(&emitter_chain)
            .ok_or_else(|| WormholeNttError::UntrustedEmitter {
                chain_id: emitter_chain,
                emitter: emitter_address.clone(),
            })?;

    if expected_emitter
        .trim_start_matches("0x")
        .to_ascii_lowercase()
        != emitter_address
    {
        return Err(WormholeNttError::UntrustedEmitter {
            chain_id: emitter_chain,
            emitter: emitter_address,
        });
    }

    let (payload, _, transceiver_msg, manager_msg, ntt) =
        decode_wormhole_ntt_envelope(payload_bytes)?;
    let ntt_manager_message_digest =
        ntt_manager_message_digest(emitter_chain, &transceiver_msg.ntt_manager_payload);
    let vaa_hash = hex::encode(digest);

    Ok(VerifiedVaa {
        version,
        guardian_set_index,
        signature_count,
        timestamp,
        nonce,
        emitter_chain,
        emitter_address,
        sequence,
        consistency_level,
        vaa_hash,
        to_chain: ntt.to_chain,
        source_ntt_manager_address: transceiver_msg.source_ntt_manager_address,
        recipient_ntt_manager_address: transceiver_msg.recipient_ntt_manager_address,
        message_id: manager_msg.id,
        source_token: ntt.source_token,
        ntt_manager_message_digest,
        payload,
    })
}

/// Parameters for encoding a binary Wormhole VAA.
#[derive(Debug, Clone, Copy)]
pub struct VaaEnvelopeParams {
    pub guardian_set_index: u32,
    pub signature_count: u8,
    pub timestamp: u32,
    pub nonce: u32,
    pub emitter_chain: u16,
    pub emitter_address_32: [u8; 32],
    pub sequence: u64,
    pub consistency_level: u8,
}

fn encode_vaa_body_from_bytes(params: &VaaEnvelopeParams, payload_bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(VAA_BODY_HEADER_LEN + payload_bytes.len());
    body.extend_from_slice(&params.timestamp.to_be_bytes());
    body.extend_from_slice(&params.nonce.to_be_bytes());
    body.extend_from_slice(&params.emitter_chain.to_be_bytes());
    body.extend_from_slice(&params.emitter_address_32);
    body.extend_from_slice(&params.sequence.to_be_bytes());
    body.push(params.consistency_level);
    body.extend_from_slice(payload_bytes);
    body
}

fn encode_default_envelope_for_vaa(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
) -> Result<Vec<u8>, WormholeNttError> {
    let mut message_id = [0u8; 32];
    message_id[24..32].copy_from_slice(&params.sequence.to_be_bytes());
    encode_wormhole_ntt_envelope(
        payload,
        [0u8; 32],
        params.emitter_address_32,
        [0u8; 32],
        [0u8; 32],
        crate::types::WormholeChainId::Solana.id(),
        message_id,
        params.emitter_address_32,
        DEFAULT_NTT_TRIMMED_DECIMALS,
    )
}

fn encode_vaa_body(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
) -> Result<Vec<u8>, WormholeNttError> {
    let payload_bytes = encode_default_envelope_for_vaa(params, payload)?;
    Ok(encode_vaa_body_from_bytes(params, &payload_bytes))
}

/// Encodes a cryptographically signed binary Wormhole VAA using raw pre-encoded payload bytes
/// (e.g., an EVM-emitted `ARKHE_NTT_PAYLOAD_V1` golden vector).
pub fn sign_vaa_raw_payload(
    params: &VaaEnvelopeParams,
    payload_bytes: &[u8],
    guardian_signers: &[(u8, &SigningKey)],
) -> Result<Vec<u8>, WormholeNttError> {
    let sig_count = u8::try_from(guardian_signers.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("too many guardian signatures for u8 header".into())
    })?;
    let body = encode_vaa_body_from_bytes(params, payload_bytes);
    let digest = compute_vaa_digest(&body);

    let mut out =
        Vec::with_capacity(6 + guardian_signers.len() * GUARDIAN_SIGNATURE_LEN + body.len());
    out.push(1u8); // version
    out.extend_from_slice(&params.guardian_set_index.to_be_bytes());
    out.push(sig_count);

    for &(guardian_idx, signing_key) in guardian_signers {
        let (sig, recovery_id) = signing_key.sign_prehash_recoverable(&digest);
        out.push(guardian_idx);
        out.extend_from_slice(&sig.to_bytes());
        out.push(recovery_id.to_byte());
    }

    out.extend_from_slice(&body);
    Ok(out)
}

/// Encodes a cryptographically signed binary Wormhole VAA using real secp256k1 guardian keys
/// and the official Wormhole NTT `TransceiverMessage` / `NttManagerMessage` / `NativeTokenTransfer`
/// envelope carrying `ARKHE_NTT_PAYLOAD_V1` in `additionalPayload`.
pub fn sign_vaa(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
    guardian_signers: &[(u8, &SigningKey)],
) -> Result<Vec<u8>, WormholeNttError> {
    let payload_bytes = encode_default_envelope_for_vaa(params, payload)?;
    sign_vaa_raw_payload(params, &payload_bytes, guardian_signers)
}

/// Encodes an unsigned/synthetic binary Wormhole VAA for negative tests (forged signatures).
/// `parse_and_verify_vaa` MUST reject VAAs produced by this function.
pub fn encode_vaa(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
) -> Result<Vec<u8>, WormholeNttError> {
    let body = encode_vaa_body(params, payload)?;
    let mut out = Vec::with_capacity(
        6 + usize::from(params.signature_count) * GUARDIAN_SIGNATURE_LEN + body.len(),
    );
    out.push(1u8); // version
    out.extend_from_slice(&params.guardian_set_index.to_be_bytes());
    out.push(params.signature_count);

    for idx in 0..params.signature_count {
        out.push(idx);
        let mut sig = [0u8; 65];
        sig[0] = idx.wrapping_add(1);
        sig[64] = 0;
        out.extend_from_slice(&sig);
    }

    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::WormholeChainId;

    fn test_guardian_keys(count: usize) -> (Vec<SigningKey>, StaticGuardianSetProvider) {
        let mut signing_keys = Vec::with_capacity(count);
        let mut addresses = Vec::with_capacity(count);
        for i in 0..count {
            let mut seed = [0u8; 32];
            seed[0] = 0x10;
            seed[31] = (i as u8).wrapping_add(1);
            let sk = SigningKey::from_bytes(&seed.into()).expect("valid test secp256k1 key");
            addresses.push(ethereum_address_from_verifying_key(sk.verifying_key()));
            signing_keys.push(sk);
        }
        let provider = StaticGuardianSetProvider::new([GuardianSet::new(4, addresses)]);
        (signing_keys, provider)
    }

    fn test_params(sig_count: u8) -> VaaEnvelopeParams {
        VaaEnvelopeParams {
            guardian_set_index: 4,
            signature_count: sig_count,
            timestamp: 1_700_000_000,
            nonce: 9,
            emitter_chain: WormholeChainId::Ethereum.id(),
            emitter_address_32: [0x44u8; 32],
            sequence: 101,
            consistency_level: 15,
        }
    }

    fn test_payload() -> NttRoyaltyPayload {
        NttRoyaltyPayload {
            work_id: "arkhe:work:vaa-test-001".into(),
            provenance_hash: "a".repeat(64),
            amount_minor_units: 1_000_000,
            recipient: "So11111111111111111111111111111111111111112".into(),
            mode: NttMode::Burning,
        }
    }

    fn trusted_emitters() -> HashMap<u16, String> {
        let mut map = HashMap::new();
        map.insert(WormholeChainId::Ethereum.id(), hex::encode([0x44u8; 32]));
        map
    }

    #[test]
    fn verifies_valid_signed_vaa_and_computes_double_keccak256_hash() {
        let (keys, provider) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let params = test_params(3);
        let payload = test_payload();

        let raw_vaa = sign_vaa(&params, &payload, &signers).expect("encode signed VAA");
        let verified = parse_and_verify_vaa(&raw_vaa, 2, &trusted_emitters(), &provider)
            .expect("valid signed VAA must pass");

        let body = encode_vaa_body(&params, &payload).unwrap();
        let expected_hash = hex::encode(compute_vaa_digest(&body));
        assert_eq!(verified.vaa_hash, expected_hash);
        assert_eq!(verified.sequence, 101);
        assert_eq!(verified.signature_count, 3);
        assert_eq!(verified.payload.amount_minor_units, 1_000_000);
        assert_eq!(verified.payload.mode, NttMode::Burning);
    }

    #[test]
    fn rejects_expired_guardian_set_fail_closed() {
        let (keys, mut provider) = test_guardian_keys(3);
        let mut expired_set = provider.get_sync(4).unwrap();
        expired_set.expiration_time = Some(1_700_000_100);
        provider.insert(expired_set);

        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let raw_vaa = sign_vaa(&test_params(3), &test_payload(), &signers).unwrap();

        // At now_unix < expiration_time, verification succeeds
        parse_and_verify_vaa_at(&raw_vaa, 2, &trusted_emitters(), &provider, 1_700_000_099)
            .expect("non-expired guardian set must succeed");

        // At now_unix >= expiration_time, verification fails closed with ExpiredGuardianSet
        let err =
            parse_and_verify_vaa_at(&raw_vaa, 2, &trusted_emitters(), &provider, 1_700_000_100)
                .unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::ExpiredGuardianSet {
                guardian_set_index: 4,
                expiration_time: 1_700_000_100,
                now_unix: 1_700_000_100,
            }
        ));
    }

    #[test]
    fn rejects_legacy_json_payload_in_vaa() {
        let (keys, provider) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let json_bytes = serde_json::to_vec(&test_payload()).unwrap();
        let raw_vaa = sign_vaa_raw_payload(&test_params(3), &json_bytes, &signers).unwrap();

        let err = parse_and_verify_vaa(&raw_vaa, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(err, WormholeNttError::MalformedVaa(_)));
    }

    #[test]
    fn rejects_forged_stub_signatures_from_encode_vaa() {
        let (_keys, provider) = test_guardian_keys(3);
        let forged = encode_vaa(&test_params(3), &test_payload()).unwrap();
        let err = parse_and_verify_vaa(&forged, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));
    }

    #[test]
    fn rejects_tampered_body_after_signing() {
        let (keys, provider) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let mut raw_vaa = sign_vaa(&test_params(3), &test_payload(), &signers).expect("encode");

        // Flip a byte in the payload body
        let last_idx = raw_vaa.len() - 1;
        raw_vaa[last_idx] ^= 0x01;

        let err = parse_and_verify_vaa(&raw_vaa, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));
    }

    #[test]
    fn rejects_wrong_guardian_key_and_mismatched_guardian_set_index() {
        let (keys, provider) = test_guardian_keys(2);
        let mut rogue_seed = [0u8; 32];
        rogue_seed[0] = 0x99;
        let rogue_key = SigningKey::from_bytes(&rogue_seed.into()).unwrap();

        // Sign with rogue key claiming to be guardian index 0
        let forged = sign_vaa(
            &test_params(2),
            &test_payload(),
            &[(0, &rogue_key), (1, &keys[1])],
        )
        .unwrap();
        let err = parse_and_verify_vaa(&forged, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::InvalidSignature {
                guardian_index: 0,
                ..
            }
        ));

        // Mismatched guardian set index
        let mut wrong_set_params = test_params(2);
        wrong_set_params.guardian_set_index = 99;
        let wrong_set_vaa = sign_vaa(
            &wrong_set_params,
            &test_payload(),
            &[(0, &keys[0]), (1, &keys[1])],
        )
        .unwrap();
        let err =
            parse_and_verify_vaa(&wrong_set_vaa, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::UnknownGuardianSet {
                guardian_set_index: 99
            }
        ));
    }

    #[test]
    fn rejects_unwrapped_raw_arkhe_payload_v1_in_vaa() {
        let (keys, provider) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let raw_224 = encode_arkhe_ntt_payload_v1(&test_payload()).unwrap();
        assert_eq!(raw_224.len(), ARKHE_NTT_PAYLOAD_V1_LEN);
        let raw_vaa = sign_vaa_raw_payload(&test_params(3), &raw_224, &signers).unwrap();

        let err = parse_and_verify_vaa(&raw_vaa, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(err, WormholeNttError::MalformedVaa(_)));
    }

    #[test]
    fn official_wormhole_ntt_envelope_roundtrip_and_solidity_parity() {
        let payload = NttRoyaltyPayload {
            work_id: "arkhe:work:ntt-001".into(),
            provenance_hash: "d".repeat(64),
            amount_minor_units: 5_000_000_000,
            recipient: "So11111111111111111111111111111111111111112".into(),
            mode: NttMode::Burning,
        };
        let client_nonce = [0x11u8; 32];
        let mut source_manager = [0u8; 32];
        source_manager[31] = 0x44;
        let mut recipient_manager = [0u8; 32];
        recipient_manager[31] = 0x55;
        let mut source_token = [0u8; 32];
        source_token[31] = 0x22;
        let mut msg_id = [0u8; 32];
        msg_id[31] = 77;

        let encoded = encode_wormhole_ntt_envelope(
            &payload,
            client_nonce,
            source_manager,
            recipient_manager,
            source_token,
            WormholeChainId::Solana.id(),
            msg_id,
            source_manager,
            9,
        )
        .unwrap();
        // TransceiverMessage (443) -> NttManagerMessage (371) -> NativeTokenTransfer (305) -> ARKHE_NTT_PAYLOAD_V1 (224)
        assert_eq!(encoded.len(), 443);
        assert_eq!(&encoded[0..4], &WH_TRANSCEIVER_PAYLOAD_PREFIX);

        let (decoded_payload, decoded_nonce, tm, mm, ntt) =
            decode_wormhole_ntt_envelope(&encoded).unwrap();
        assert_eq!(decoded_nonce, client_nonce);
        assert_eq!(decoded_payload.amount_minor_units, 5_000_000_000);
        assert_eq!(decoded_payload.recipient, payload.recipient);
        assert_eq!(decoded_payload.mode, NttMode::Burning);
        assert_eq!(tm.ntt_manager_payload.len(), 371);
        assert_eq!(mm.payload.len(), 305);
        assert_eq!(&mm.payload[0..4], &NATIVE_TOKEN_TRANSFER_PREFIX);
        assert_eq!(ntt.additional_payload.len(), 224);

        let digest =
            ntt_manager_message_digest(WormholeChainId::Ethereum.id(), &tm.ntt_manager_payload);
        let mut expected_hasher = Keccak256::new();
        expected_hasher.update(WormholeChainId::Ethereum.id().to_be_bytes());
        expected_hasher.update(&tm.ntt_manager_payload);
        assert_eq!(digest.as_slice(), expected_hasher.finalize().as_slice());
    }

    #[test]
    fn rejects_duplicate_guardian_indices() {
        let (keys, provider) = test_guardian_keys(2);
        let dup_vaa = sign_vaa(
            &test_params(2),
            &test_payload(),
            &[(0, &keys[0]), (0, &keys[0])],
        )
        .unwrap();
        let err = parse_and_verify_vaa(&dup_vaa, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(err, WormholeNttError::MalformedVaa(_)));
    }

    #[test]
    fn rejects_high_s_malleable_guardian_signature() {
        // secp256k1 curve order n (big-endian)
        const SECP256K1_ORDER_N: [u8; 32] = [
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFE, 0xBA, 0xAE, 0xDC, 0xE6, 0xAF, 0x48, 0xA0, 0x3B, 0xBF, 0xD2, 0x5E, 0x8C,
            0xD0, 0x36, 0x41, 0x41,
        ];

        let (keys, provider) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let params = test_params(3);
        let payload = test_payload();
        let valid_vaa = sign_vaa(&params, &payload, &signers).unwrap();

        // Sanity check: unmodified low-s VAA passes verification.
        parse_and_verify_vaa(&valid_vaa, 2, &trusted_emitters(), &provider)
            .expect("canonical low-s VAA must verify");

        // Mutate guardian 0 signature from (r, s, v) to malleable complement (r, n - s, v ^ 1).
        let mut high_s_vaa = valid_vaa.clone();
        let sig_start = 6 + 1; // version(1) + guardian_set_index(4) + sig_count(1) + guardian_idx(1)
        let s_slice = &mut high_s_vaa[sig_start + 32..sig_start + 64];
        let mut borrow = 0u16;
        for i in (0..32).rev() {
            let n_byte = u16::from(SECP256K1_ORDER_N[i]);
            let s_byte = u16::from(s_slice[i]) + borrow;
            if n_byte >= s_byte {
                s_slice[i] = (n_byte - s_byte) as u8;
                borrow = 0;
            } else {
                s_slice[i] = (n_byte + 256 - s_byte) as u8;
                borrow = 1;
            }
        }
        assert_eq!(borrow, 0);
        high_s_vaa[sig_start + 64] ^= 1;

        // Confirm the mutated signature is a genuine high-s complement that recovers guardian 0.
        let mutated_sig =
            Signature::from_slice(&high_s_vaa[sig_start..sig_start + 64]).expect("valid sig");
        assert_ne!(mutated_sig.normalize_s(), mutated_sig);
        let recovery_id = RecoveryId::from_byte(high_s_vaa[sig_start + 64]).unwrap();
        let body = &high_s_vaa[6 + 3 * GUARDIAN_SIGNATURE_LEN..];
        let digest = compute_vaa_digest(body);
        let recovered = VerifyingKey::recover_from_prehash(&digest, &mutated_sig, recovery_id)
            .expect("malleated complement recovers key");
        assert_eq!(
            ethereum_address_from_verifying_key(&recovered),
            ethereum_address_from_verifying_key(keys[0].verifying_key())
        );

        // Verifier must reject the high-s signature fail-closed with InvalidSignature.
        let err = parse_and_verify_vaa(&high_s_vaa, 2, &trusted_emitters(), &provider).unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::InvalidSignature {
                guardian_index: 0,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn rejects_wrong_to_chain_amount_and_refreshes_unknown_guardian_set() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct RefreshingProvider {
            set: GuardianSet,
            refreshes: AtomicUsize,
        }

        #[async_trait]
        impl GuardianSetProvider for RefreshingProvider {
            async fn get_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
                Err(WormholeNttError::UnknownGuardianSet {
                    guardian_set_index: index,
                })
            }

            async fn refresh_guardian_set(
                &self,
                index: u32,
            ) -> Result<GuardianSet, WormholeNttError> {
                self.refreshes.fetch_add(1, Ordering::SeqCst);
                if index == self.set.index {
                    Ok(self.set.clone())
                } else {
                    Err(WormholeNttError::UnknownGuardianSet {
                        guardian_set_index: index,
                    })
                }
            }
        }

        let (keys, static_provider) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let params = test_params(3);
        let payload = test_payload();
        let expected_manager = [0x55u8; 32];
        let wrong_manager = [0x66u8; 32];
        let mut msg_id = [0u8; 32];
        msg_id[31] = 1;

        // 1. Reject wrong to_chain (Ethereum = 2 instead of Solana = 1).
        let wrong_chain_env = encode_wormhole_ntt_envelope(
            &payload,
            [0u8; 32],
            params.emitter_address_32,
            expected_manager,
            [0x22u8; 32],
            WormholeChainId::Ethereum.id(),
            msg_id,
            params.emitter_address_32,
            DEFAULT_NTT_TRIMMED_DECIMALS,
        )
        .unwrap();
        let wrong_chain_vaa = sign_vaa_raw_payload(&params, &wrong_chain_env, &signers).unwrap();
        let err = parse_and_verify_vaa(&wrong_chain_vaa, 2, &trusted_emitters(), &static_provider)
            .unwrap_err();
        assert!(
            matches!(err, WormholeNttError::MalformedVaa(ref m) if m.contains("to_chain")),
            "expected to_chain rejection, got {err:?}"
        );

        // 2. Reject mismatched trimmed_amount vs ARKHE_NTT_PAYLOAD_V1 amount_minor_units.
        let arkhe_payload = encode_arkhe_ntt_payload_v1(&payload).unwrap();
        let mismatched_ntt = NativeTokenTransfer {
            trimmed_decimals: DEFAULT_NTT_TRIMMED_DECIMALS,
            trimmed_amount: payload.amount_minor_units - 1,
            source_token: [0x22u8; 32],
            to: encode_recipient_bytes32(&payload.recipient).unwrap(),
            to_chain: WormholeChainId::Solana.id(),
            additional_payload: arkhe_payload,
        };
        let encoded_mgr = encode_ntt_manager_message(&NttManagerMessage {
            id: msg_id,
            sender: params.emitter_address_32,
            payload: encode_native_token_transfer(&mismatched_ntt).unwrap(),
        })
        .unwrap();
        let mismatched_env = encode_transceiver_message(&TransceiverMessage {
            source_ntt_manager_address: params.emitter_address_32,
            recipient_ntt_manager_address: expected_manager,
            ntt_manager_payload: encoded_mgr,
            transceiver_payload: Vec::new(),
        })
        .unwrap();
        let mismatched_amt_vaa = sign_vaa_raw_payload(&params, &mismatched_env, &signers).unwrap();
        let err = parse_and_verify_vaa(
            &mismatched_amt_vaa,
            2,
            &trusted_emitters(),
            &static_provider,
        )
        .unwrap_err();
        assert!(
            matches!(err, WormholeNttError::MalformedVaa(ref m) if m.contains("trimmed_amount")),
            "expected trimmed_amount mismatch rejection, got {err:?}"
        );

        // 3. Valid Solana envelope + wrong destination NttManager is rejected.
        let valid_env = encode_wormhole_ntt_envelope(
            &payload,
            [0u8; 32],
            params.emitter_address_32,
            expected_manager,
            [0x22u8; 32],
            WormholeChainId::Solana.id(),
            msg_id,
            params.emitter_address_32,
            DEFAULT_NTT_TRIMMED_DECIMALS,
        )
        .unwrap();
        let valid_vaa = sign_vaa_raw_payload(&params, &valid_env, &signers).unwrap();

        let refreshing = RefreshingProvider {
            set: static_provider.get_sync(4).unwrap(),
            refreshes: AtomicUsize::new(0),
        };
        let err = parse_and_verify_vaa_async_for_manager(
            &valid_vaa,
            2,
            &trusted_emitters(),
            &refreshing,
            wrong_manager,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, WormholeNttError::MalformedVaa(ref m) if m.contains("recipient_ntt_manager_address")),
            "expected destination NttManager rejection, got {err:?}"
        );
        // 4. Verify UnknownGuardianSet triggered refresh_guardian_set on rotation.
        assert_eq!(refreshing.refreshes.load(Ordering::SeqCst), 1);

        let verified = parse_and_verify_vaa_async_for_manager(
            &valid_vaa,
            2,
            &trusted_emitters(),
            &refreshing,
            expected_manager,
        )
        .await
        .expect("valid Solana VAA matching NttManager must succeed after refresh");
        assert_eq!(verified.to_chain, WormholeChainId::Solana.id());
        assert_eq!(verified.recipient_ntt_manager_address, expected_manager);
        assert_eq!(refreshing.refreshes.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn solana_wormhole_guardian_set_provider_fetches_caches_and_refreshes_pda() {
        use axum::{routing::post, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::net::TcpListener;

        let wormhole_core = [0x66u8; 32];
        let wormhole_core_b58 = bs58::encode(wormhole_core).into_string();
        let expected_pda = derive_wormhole_guardian_set_pda(&wormhole_core, 4).unwrap();
        let expected_pda_b58 = bs58::encode(expected_pda).into_string();

        let (keys, _) = test_guardian_keys(3);
        let addrs: Vec<[u8; 20]> = keys
            .iter()
            .map(|k| ethereum_address_from_verifying_key(k.verifying_key()))
            .collect();

        // Borsh-encode GuardianSetData: index(u32 LE) + keys(Vec<[u8;20]>) + creation(u32 LE) + expiration(u32 LE)
        let mut raw_account = Vec::new();
        raw_account.extend_from_slice(&4u32.to_le_bytes());
        raw_account.extend_from_slice(&(addrs.len() as u32).to_le_bytes());
        for addr in &addrs {
            raw_account.extend_from_slice(addr);
        }
        raw_account.extend_from_slice(&1_700_000_000u32.to_le_bytes());
        raw_account.extend_from_slice(&0u32.to_le_bytes());
        let data_b64 = base64::engine::general_purpose::STANDARD.encode(&raw_account);

        let rpc_calls = Arc::new(AtomicUsize::new(0));
        let rpc_calls_srv = rpc_calls.clone();
        let pda_srv = expected_pda_b58.clone();
        let data_srv = data_b64.clone();

        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| {
                let rpc_calls_srv = rpc_calls_srv.clone();
                let pda_srv = pda_srv.clone();
                let data_srv = data_srv.clone();
                async move {
                    rpc_calls_srv.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(req["method"].as_str(), Some("getAccountInfo"));
                    let requested_pda = req["params"][0].as_str().unwrap_or("");
                    if requested_pda == pda_srv {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "context": { "slot": 500 },
                                "value": { "data": [data_srv, "base64"] }
                            }
                        }))
                    } else {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": { "context": { "slot": 500 }, "value": null }
                        }))
                    }
                }
            }),
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let provider =
            SolanaWormholeGuardianSetProvider::new(format!("http://{addr}"), &wormhole_core_b58)
                .unwrap();

        let set1 = provider.get_guardian_set(4).await.unwrap();
        assert_eq!(set1.index, 4);
        assert_eq!(set1.keys, addrs);
        assert_eq!(set1.expiration_time, None);
        assert_eq!(rpc_calls.load(Ordering::SeqCst), 1);

        // Second get_guardian_set hits cache (no extra RPC call).
        let set2 = provider.get_guardian_set(4).await.unwrap();
        assert_eq!(set2, set1);
        assert_eq!(rpc_calls.load(Ordering::SeqCst), 1);

        // refresh_guardian_set bypasses cache and queries RPC.
        let set3 = provider.refresh_guardian_set(4).await.unwrap();
        assert_eq!(set3, set1);
        assert_eq!(rpc_calls.load(Ordering::SeqCst), 2);

        // Missing on-chain PDA returns UnknownGuardianSet.
        let err = provider.get_guardian_set(99).await.unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::UnknownGuardianSet {
                guardian_set_index: 99
            }
        ));

        server.abort();
    }
}
