use crate::error::WormholeNttError;
use crate::types::{NttRoyaltyPayload, VerifiedVaa};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

/// Size of a single Wormhole guardian signature entry (1-byte guardian index + 65-byte secp256k1 sig).
const GUARDIAN_SIGNATURE_LEN: usize = 66;
/// Fixed length of the VAA body header before payload bytes:
/// timestamp(4) + nonce(4) + emitter_chain(2) + emitter_address(32) + sequence(8) + consistency_level(1) = 51.
const VAA_BODY_HEADER_LEN: usize = 51;

/// Parses a binary Wormhole VAA (version 1), validates guardian quorum & uniqueness,
/// verifies the emitter against `trusted_emitters`, and decodes the Arkhe royalty payload.
pub fn parse_and_verify_vaa(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
) -> Result<VerifiedVaa, WormholeNttError> {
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

    let guardian_set_index = u32::from_be_bytes([raw_vaa[1], raw_vaa[2], raw_vaa[3], raw_vaa[4]]);
    let signature_count = usize::from(raw_vaa[5]);

    if signature_count < min_guardian_quorum {
        return Err(WormholeNttError::InsufficientQuorum {
            actual: signature_count,
            required: min_guardian_quorum,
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

    // Enforce distinct guardian indices and non-zero signatures.
    let mut seen_guardians = HashSet::with_capacity(signature_count);
    for i in 0..signature_count {
        let offset = 6 + i * GUARDIAN_SIGNATURE_LEN;
        let guardian_idx = raw_vaa[offset];
        if !seen_guardians.insert(guardian_idx) {
            return Err(WormholeNttError::MalformedVaa(format!(
                "duplicate guardian index {guardian_idx}"
            )));
        }
        let sig_bytes = &raw_vaa[offset + 1..offset + GUARDIAN_SIGNATURE_LEN];
        if sig_bytes.iter().all(|&b| b == 0) {
            return Err(WormholeNttError::MalformedVaa(format!(
                "zero signature for guardian {guardian_idx}"
            )));
        }
    }

    let body = &raw_vaa[sigs_end..];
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

    let payload: NttRoyaltyPayload = serde_json::from_slice(payload_bytes).map_err(|e| {
        WormholeNttError::MalformedVaa(format!("invalid Arkhe royalty payload JSON: {e}"))
    })?;

    if payload.work_id.trim().is_empty() || payload.provenance_hash.trim().is_empty() {
        return Err(WormholeNttError::MalformedVaa(
            "payload missing work_id or provenance_hash".into(),
        ));
    }
    if payload.amount_minor_units == 0 {
        return Err(WormholeNttError::MalformedVaa(
            "payload amount_minor_units must be positive".into(),
        ));
    }

    // Wormhole double-hash body digest (SHA-256 of SHA-256 of body).
    let first = Sha256::digest(body);
    let vaa_hash = hex::encode(Sha256::digest(first));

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

/// Encodes a synthetic binary Wormhole VAA for local testing and simulation.
pub fn encode_vaa(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
) -> Result<Vec<u8>, WormholeNttError> {
    let payload_bytes =
        serde_json::to_vec(payload).map_err(|e| WormholeNttError::InvalidRequest(e.to_string()))?;

    let mut out = Vec::with_capacity(
        6 + usize::from(params.signature_count) * GUARDIAN_SIGNATURE_LEN
            + VAA_BODY_HEADER_LEN
            + payload_bytes.len(),
    );
    out.push(1u8); // version
    out.extend_from_slice(&params.guardian_set_index.to_be_bytes());
    out.push(params.signature_count);

    for idx in 0..params.signature_count {
        out.push(idx);
        let mut sig = [0u8; 65];
        sig[0] = idx.wrapping_add(1);
        sig[64] = 27;
        out.extend_from_slice(&sig);
    }

    out.extend_from_slice(&params.timestamp.to_be_bytes());
    out.extend_from_slice(&params.nonce.to_be_bytes());
    out.extend_from_slice(&params.emitter_chain.to_be_bytes());
    out.extend_from_slice(&params.emitter_address_32);
    out.extend_from_slice(&params.sequence.to_be_bytes());
    out.push(params.consistency_level);
    out.extend_from_slice(&payload_bytes);
    Ok(out)
}
