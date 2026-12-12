//! Versioned multi-suite receipt envelope emission (`SuiteId::MlDsa65` only)
//! and fail-closed `SuitePolicy` verification for `arkhe-attestation`.

use crate::types::DualHash;
pub use arkhe_verify_primitives::{
    blake3_bytes, decode_and_verify_receipt_envelope, verify_receipt_envelope, EnvelopeError,
    Fips204Context, MmrProofRef, ReceiptEnvelope, SuiteId, SuitePolicy,
    ML_DSA_65_PUBLIC_KEY_LEN, RECEIPT_ENVELOPE_VERSION_V1,
};

/// Computes the canonical BLAKE3 digest binding both components of a [`DualHash`].
pub fn dual_hash_digest(dual: &DualHash) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"arkhe-solana-dual-hash-v1\0");
    hasher.update(dual.sha256.as_bytes());
    hasher.update(b"\0");
    if let Some(ref b3) = dual.blake3 {
        hasher.update(b3.as_bytes());
    }
    *hasher.finalize().as_bytes()
}

/// Emits a versioned [`ReceiptEnvelope`] over `dual_hash` using
/// [`SuiteId::MlDsa65`] exclusively.
pub fn issue_attestation_envelope(
    dual_hash: &DualHash,
    mmr_proof: Option<MmrProofRef>,
    seed: &[u8; 32],
) -> Result<(ReceiptEnvelope, [u8; ML_DSA_65_PUBLIC_KEY_LEN]), String> {
    use fips204::traits::{KeyGen, SerDes, Signer};
    let (pk, sk) = fips204::ml_dsa_65::KG::keygen_from_seed(seed);
    let mut envelope = ReceiptEnvelope::new_ml_dsa_65(
        Fips204Context::ReceiptEnvelopeV1,
        dual_hash_digest(dual_hash),
        mmr_proof,
        Vec::new(),
    );
    let digest = envelope.canonical_digest();
    let sig = sk
        .try_sign_with_seed(&[0u8; 32], &digest, envelope.context.as_bytes())
        .map_err(|_| "failed to sign ML-DSA-65 attestation envelope".to_string())?;
    envelope.signature = sig.to_vec();
    Ok((envelope, pk.into_bytes()))
}

/// Verifies a versioned [`ReceiptEnvelope`] against `public_key` under an
/// explicit [`SuitePolicy`].
pub fn verify_attestation_envelope(
    envelope: &ReceiptEnvelope,
    public_key: &[u8],
    policy: &SuitePolicy,
) -> Result<[u8; 32], EnvelopeError> {
    verify_receipt_envelope(envelope, public_key, policy)
}

/// Verifies a versioned [`ReceiptEnvelope`] using the production default policy
/// ([`SuitePolicy::mldsa65_only`]).
pub fn verify_attestation_envelope_default(
    envelope: &ReceiptEnvelope,
    public_key: &[u8],
) -> Result<[u8; 32], EnvelopeError> {
    verify_receipt_envelope(envelope, public_key, &SuitePolicy::mldsa65_only())
}
