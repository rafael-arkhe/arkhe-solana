//! Binary codecs for Wormhole NTT envelopes (`TransceiverMessage`, `NttManagerMessage`,
//! `NativeTokenTransfer`) and the canonical `ARKHE_NTT_PAYLOAD_V1` payload.

use crate::error::WormholeNttError;
use crate::types::{NttMode, NttRoyaltyPayload};
use sha3::{Digest, Keccak256};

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

pub(crate) fn encode_recipient_bytes32(recipient: &str) -> Result<[u8; 32], WormholeNttError> {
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

/// Default non-zero Solana NTT manager address used when constructing test VAA envelopes.
pub const DEFAULT_SOLANA_NTT_MANAGER_ADDRESS: [u8; 32] = [0x4E; 32];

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
    decode_wormhole_ntt_envelope_with_expected(
        bytes,
        crate::types::WormholeChainId::Solana.id(),
        None,
    )
}

/// Decodes and validates an official Wormhole NTT envelope against an expected destination
/// `to_chain` and optional `recipient_ntt_manager_address`.
pub fn decode_wormhole_ntt_envelope_with_expected(
    bytes: &[u8],
    expected_to_chain: u16,
    expected_recipient_ntt_manager: Option<[u8; 32]>,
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
    if transceiver_msg.source_ntt_manager_address == [0u8; 32] {
        return Err(WormholeNttError::MalformedVaa(
            "TransceiverMessage source_ntt_manager_address must be non-zero".into(),
        ));
    }
    if transceiver_msg.recipient_ntt_manager_address == [0u8; 32] {
        return Err(WormholeNttError::MalformedVaa(
            "TransceiverMessage recipient_ntt_manager_address must be non-zero".into(),
        ));
    }
    if let Some(expected_mgr) = expected_recipient_ntt_manager {
        if transceiver_msg.recipient_ntt_manager_address != expected_mgr {
            return Err(WormholeNttError::MalformedVaa(
                "TransceiverMessage recipient_ntt_manager_address mismatch".into(),
            ));
        }
    }
    let manager_msg = decode_ntt_manager_message(&transceiver_msg.ntt_manager_payload)?;
    let ntt = decode_native_token_transfer(&manager_msg.payload)?;
    if ntt.to_chain != expected_to_chain {
        return Err(WormholeNttError::MalformedVaa(format!(
            "NativeTokenTransfer to_chain {} != expected {}",
            ntt.to_chain, expected_to_chain
        )));
    }
    if ntt.trimmed_amount == 0 {
        return Err(WormholeNttError::MalformedVaa(
            "NativeTokenTransfer trimmed_amount must be positive".into(),
        ));
    }
    let (payload, client_nonce) = decode_arkhe_ntt_payload_v1_raw(&ntt.additional_payload)?;
    if ntt.trimmed_amount != payload.amount_minor_units {
        return Err(WormholeNttError::MalformedVaa(format!(
            "NativeTokenTransfer trimmed_amount {} != ARKHE_NTT_PAYLOAD_V1 amount {}",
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
