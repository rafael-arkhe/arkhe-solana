use crate::error::WormholeNttError;
use crate::types::{NttRoyaltyPayload, VerifiedVaa};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use sha3::{Digest, Keccak256};
use std::collections::{HashMap, HashSet};

/// Size of a single Wormhole guardian signature entry (1-byte guardian index + 65-byte secp256k1 sig).
const GUARDIAN_SIGNATURE_LEN: usize = 66;
/// Fixed length of the VAA body header before payload bytes:
/// timestamp(4) + nonce(4) + emitter_chain(2) + emitter_address(32) + sequence(8) + consistency_level(1) = 51.
const VAA_BODY_HEADER_LEN: usize = 51;

/// Wormhole guardian set consisting of a monotonic set index and 20-byte Ethereum-style guardian addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardianSet {
    pub index: u32,
    pub keys: Vec<[u8; 20]>,
}

impl GuardianSet {
    pub fn new(index: u32, keys: Vec<[u8; 20]>) -> Self {
        Self { index, keys }
    }
}

/// Derives the 20-byte Ethereum/Wormhole guardian address from an uncompressed secp256k1 verifying key:
/// `keccak256(uncompressed_pubkey[1..65])[12..32]`.
pub fn guardian_address_from_verifying_key(key: &VerifyingKey) -> [u8; 20] {
    let encoded = key.to_encoded_point(false);
    let uncompressed = encoded.as_bytes();
    let hash = Keccak256::digest(&uncompressed[1..]);
    let mut addr = [0u8; 20];
    addr.copy_from_slice(&hash[12..32]);
    addr
}

/// Computes Wormhole's canonical double Keccak-256 VAA body digest: `keccak256(keccak256(body))`.
pub fn double_keccak256(body: &[u8]) -> [u8; 32] {
    let first = Keccak256::digest(body);
    let second = Keccak256::digest(first);
    let mut out = [0u8; 32];
    out.copy_from_slice(&second);
    out
}

/// Parses a binary Wormhole VAA (version 1), verifies guardian set index, quorum, distinct guardian
/// indices, and secp256k1 guardian signatures over the double Keccak-256 body digest, verifies the
/// emitter against `trusted_emitters`, and decodes the Arkhe royalty payload.
pub fn parse_and_verify_vaa(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_set: &GuardianSet,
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
    if guardian_set_index != guardian_set.index {
        return Err(WormholeNttError::InvalidGuardianSet {
            expected: guardian_set.index,
            actual: guardian_set_index,
        });
    }

    let signature_count = usize::from(raw_vaa[5]);
    if min_guardian_quorum == 0 || guardian_set.keys.is_empty() {
        return Err(WormholeNttError::MalformedVaa(
            "guardian set and quorum must be non-zero".into(),
        ));
    }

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

    let body = &raw_vaa[sigs_end..];
    let digest = double_keccak256(body);

    // Enforce distinct guardian indices and verify every secp256k1 signature against `guardian_set`.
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
                reason: "guardian index out of range for guardian set".into(),
            })?;

        let sig_bytes = &raw_vaa[offset + 1..offset + GUARDIAN_SIGNATURE_LEN];
        let signature = Signature::from_slice(&sig_bytes[0..64]).map_err(|e| {
            WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("invalid secp256k1 signature encoding: {e}"),
            }
        })?;

        let recovery_byte = match sig_bytes[64] {
            0 | 1 => sig_bytes[64],
            27 => 0,
            28 => 1,
            other => {
                return Err(WormholeNttError::InvalidSignature {
                    guardian_index: guardian_idx,
                    reason: format!("invalid recovery id {other}"),
                });
            }
        };
        let recovery_id = RecoveryId::from_byte(recovery_byte).ok_or_else(|| {
            WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("unsupported recovery id {recovery_byte}"),
            }
        })?;

        let recovered_key = VerifyingKey::recover_from_prehash(&digest, &signature, recovery_id)
            .map_err(|e| WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: format!("secp256k1 recovery failed: {e}"),
            })?;

        let recovered_addr = guardian_address_from_verifying_key(&recovered_key);
        if &recovered_addr != expected_addr {
            return Err(WormholeNttError::InvalidSignature {
                guardian_index: guardian_idx,
                reason: "recovered signer does not match guardian address".into(),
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

fn encode_vaa_body(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
) -> Result<Vec<u8>, WormholeNttError> {
    let payload_bytes =
        serde_json::to_vec(payload).map_err(|e| WormholeNttError::InvalidRequest(e.to_string()))?;

    let mut body = Vec::with_capacity(VAA_BODY_HEADER_LEN + payload_bytes.len());
    body.extend_from_slice(&params.timestamp.to_be_bytes());
    body.extend_from_slice(&params.nonce.to_be_bytes());
    body.extend_from_slice(&params.emitter_chain.to_be_bytes());
    body.extend_from_slice(&params.emitter_address_32);
    body.extend_from_slice(&params.sequence.to_be_bytes());
    body.push(params.consistency_level);
    body.extend_from_slice(&payload_bytes);
    Ok(body)
}

/// Encodes a cryptographically signed binary Wormhole VAA using secp256k1 guardian signing keys.
/// Each entry in `signers` is `(guardian_index, &SigningKey)`.
pub fn encode_signed_vaa(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
    signers: &[(u8, &SigningKey)],
) -> Result<Vec<u8>, WormholeNttError> {
    let sig_count = u8::try_from(signers.len())
        .map_err(|_| WormholeNttError::InvalidRequest("too many guardian signers".into()))?;
    let body = encode_vaa_body(params, payload)?;
    let digest = double_keccak256(&body);

    let mut out = Vec::with_capacity(6 + signers.len() * GUARDIAN_SIGNATURE_LEN + body.len());
    out.push(1u8); // version
    out.extend_from_slice(&params.guardian_set_index.to_be_bytes());
    out.push(sig_count);

    for &(guardian_idx, signing_key) in signers {
        let (signature, recovery_id) = signing_key
            .sign_prehash_recoverable(&digest)
            .map_err(|e| WormholeNttError::InvalidRequest(format!("signing failed: {e}")))?;
        out.push(guardian_idx);
        out.extend_from_slice(&signature.to_bytes());
        out.push(recovery_id.to_byte());
    }

    out.extend_from_slice(&body);
    Ok(out)
}

/// Encodes a synthetic unsigned/stub binary Wormhole VAA (useful for negative/forgery tests).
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
        sig[64] = 27;
        out.extend_from_slice(&sig);
    }

    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{NttMode, WormholeChainId};

    fn test_guardian_keys(count: usize) -> (Vec<SigningKey>, GuardianSet) {
        let mut signing_keys = Vec::with_capacity(count);
        let mut addresses = Vec::with_capacity(count);
        for i in 0..count {
            let mut seed = [0u8; 32];
            seed[0] = 0x10;
            seed[31] = (i as u8).wrapping_add(1);
            let sk = SigningKey::from_bytes(&seed.into()).expect("valid test secp256k1 key");
            addresses.push(guardian_address_from_verifying_key(sk.verifying_key()));
            signing_keys.push(sk);
        }
        (signing_keys, GuardianSet::new(4, addresses))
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
        let (keys, guardian_set) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let params = test_params(3);
        let payload = test_payload();

        let raw_vaa = encode_signed_vaa(&params, &payload, &signers).expect("encode signed VAA");
        let verified = parse_and_verify_vaa(&raw_vaa, 2, &trusted_emitters(), &guardian_set)
            .expect("valid signed VAA must pass");

        let body = encode_vaa_body(&params, &payload).unwrap();
        let expected_hash = hex::encode(double_keccak256(&body));
        assert_eq!(verified.vaa_hash, expected_hash);
        assert_eq!(verified.sequence, 101);
        assert_eq!(verified.signature_count, 3);
    }

    #[test]
    fn rejects_forged_stub_signatures_from_encode_vaa() {
        let (_keys, guardian_set) = test_guardian_keys(3);
        let forged = encode_vaa(&test_params(3), &test_payload()).unwrap();
        let err = parse_and_verify_vaa(&forged, 2, &trusted_emitters(), &guardian_set).unwrap_err();
        assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));
    }

    #[test]
    fn rejects_tampered_body_after_signing() {
        let (keys, guardian_set) = test_guardian_keys(3);
        let signers: Vec<(u8, &SigningKey)> =
            keys.iter().enumerate().map(|(i, k)| (i as u8, k)).collect();
        let mut raw_vaa =
            encode_signed_vaa(&test_params(3), &test_payload(), &signers).expect("encode");

        // Flip a byte in the payload body
        let last_idx = raw_vaa.len() - 1;
        raw_vaa[last_idx] ^= 0x01;

        let err =
            parse_and_verify_vaa(&raw_vaa, 2, &trusted_emitters(), &guardian_set).unwrap_err();
        assert!(matches!(err, WormholeNttError::InvalidSignature { .. }));
    }

    #[test]
    fn rejects_wrong_guardian_key_and_mismatched_guardian_set_index() {
        let (keys, guardian_set) = test_guardian_keys(2);
        let mut rogue_seed = [0u8; 32];
        rogue_seed[0] = 0x99;
        let rogue_key = SigningKey::from_bytes(&rogue_seed.into()).unwrap();

        // Sign with rogue key claiming to be guardian index 0
        let forged = encode_signed_vaa(
            &test_params(2),
            &test_payload(),
            &[(0, &rogue_key), (1, &keys[1])],
        )
        .unwrap();
        let err = parse_and_verify_vaa(&forged, 2, &trusted_emitters(), &guardian_set).unwrap_err();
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
        let wrong_set_vaa = encode_signed_vaa(
            &wrong_set_params,
            &test_payload(),
            &[(0, &keys[0]), (1, &keys[1])],
        )
        .unwrap();
        let err = parse_and_verify_vaa(&wrong_set_vaa, 2, &trusted_emitters(), &guardian_set)
            .unwrap_err();
        assert!(matches!(
            err,
            WormholeNttError::InvalidGuardianSet {
                expected: 4,
                actual: 99
            }
        ));
    }

    #[test]
    fn rejects_duplicate_guardian_indices() {
        let (keys, guardian_set) = test_guardian_keys(2);
        let dup_vaa = encode_signed_vaa(
            &test_params(2),
            &test_payload(),
            &[(0, &keys[0]), (0, &keys[0])],
        )
        .unwrap();
        let err =
            parse_and_verify_vaa(&dup_vaa, 2, &trusted_emitters(), &guardian_set).unwrap_err();
        assert!(matches!(err, WormholeNttError::MalformedVaa(_)));
    }
}
