use crate::error::WormholeNttError;
use crate::types::{NttRoyaltyPayload, VerifiedVaa};
use async_trait::async_trait;
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};
use std::collections::{HashMap, HashSet};

/// Size of a single Wormhole guardian signature entry (1-byte guardian index + 65-byte secp256k1 sig).
const GUARDIAN_SIGNATURE_LEN: usize = 66;
/// Fixed length of the VAA body header before payload bytes:
/// timestamp(4) + nonce(4) + emitter_chain(2) + emitter_address(32) + sequence(8) + consistency_level(1) = 51.
const VAA_BODY_HEADER_LEN: usize = 51;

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

/// In-memory static `GuardianSetProvider` keyed by `guardian_set_index`.
#[derive(Debug, Clone, Default)]
pub struct StaticGuardianSetProvider {
    sets: HashMap<u32, GuardianSet>,
}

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

#[async_trait]
impl GuardianSetProvider for StaticGuardianSetProvider {
    async fn get_guardian_set(&self, index: u32) -> Result<GuardianSet, WormholeNttError> {
        self.get_sync(index)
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

/// Parses a binary Wormhole VAA (version 1) synchronously using a `StaticGuardianSetProvider`.
pub fn parse_and_verify_vaa(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &StaticGuardianSetProvider,
) -> Result<VerifiedVaa, WormholeNttError> {
    let guardian_set_index = peek_guardian_set_index(raw_vaa)?;
    let guardian_set = guardian_sets.get_sync(guardian_set_index)?;
    parse_and_verify_vaa_with_guardian_set(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        &guardian_set,
    )
}

/// Parses and verifies a binary Wormhole VAA asynchronously, fetching guardian sets via
/// `GuardianSetProvider` and refreshing once on rotation if signature verification fails.
pub async fn parse_and_verify_vaa_async(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_sets: &dyn GuardianSetProvider,
) -> Result<VerifiedVaa, WormholeNttError> {
    let guardian_set_index = peek_guardian_set_index(raw_vaa)?;
    let guardian_set = guardian_sets.get_guardian_set(guardian_set_index).await?;
    match parse_and_verify_vaa_with_guardian_set(
        raw_vaa,
        min_guardian_quorum,
        trusted_emitters,
        &guardian_set,
    ) {
        Ok(verified) => Ok(verified),
        Err(WormholeNttError::InvalidSignature { .. }) => {
            let refreshed = guardian_sets
                .refresh_guardian_set(guardian_set_index)
                .await?;
            parse_and_verify_vaa_with_guardian_set(
                raw_vaa,
                min_guardian_quorum,
                trusted_emitters,
                &refreshed,
            )
        }
        Err(err) => Err(err),
    }
}

/// Parses a binary Wormhole VAA (version 1), computes the canonical double-Keccak-256 digest,
/// recovers and verifies every guardian secp256k1 signature against `guardian_set`, validates
/// quorum & guardian uniqueness, verifies the emitter against `trusted_emitters`, and decodes
/// the Arkhe royalty payload.
pub fn parse_and_verify_vaa_with_guardian_set(
    raw_vaa: &[u8],
    min_guardian_quorum: usize,
    trusted_emitters: &HashMap<u16, String>,
    guardian_set: &GuardianSet,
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

/// Encodes a cryptographically signed binary Wormhole VAA using real secp256k1 guardian keys.
pub fn sign_vaa(
    params: &VaaEnvelopeParams,
    payload: &NttRoyaltyPayload,
    guardian_signers: &[(u8, &SigningKey)],
) -> Result<Vec<u8>, WormholeNttError> {
    let sig_count = u8::try_from(guardian_signers.len()).map_err(|_| {
        WormholeNttError::InvalidRequest("too many guardian signatures for u8 header".into())
    })?;
    let body = encode_vaa_body(params, payload)?;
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
    use crate::types::{NttMode, WormholeChainId};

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
}
