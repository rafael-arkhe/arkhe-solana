//! Cross-suite golden vector and downgrade rejection tests for `arkhe-attestation`.

use arkhe_attestation::{
    decode_and_verify_receipt_envelope, issue_attestation_envelope,
    verify_attestation_envelope_default, DualHash, EnvelopeError, Fips204Context, MmrProofRef,
    ReceiptEnvelope, SuiteId, SuitePolicy, RECEIPT_ENVELOPE_VERSION_V1,
};

#[test]
fn issues_ml_dsa_65_attestation_envelope_and_blocks_downgrade() {
    let dual = DualHash {
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        blake3: Some("6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85".into()),
    };
    let mmr = Some(MmrProofRef {
        root: [0x5Au8; 32],
        leaf_index: 1,
        total_leaves: 4,
    });
    let (env, pk) = issue_attestation_envelope(&dual, mmr, &[0x65u8; 32]).expect("issue");
    assert_eq!(env.suite, SuiteId::MlDsa65);

    let digest = verify_attestation_envelope_default(&env, &pk).expect("verify ml-dsa-65");
    let encoded = env.encode_cbor();
    let (decoded, decoded_digest) =
        decode_and_verify_receipt_envelope(&encoded, &pk, &SuitePolicy::mldsa65_only())
            .expect("decode and verify");
    assert_eq!(decoded, env);
    assert_eq!(decoded_digest, digest);

    // Downgrade attempts to MlDsa44 and Ed25519 must fail deterministically.
    let downgrade_44 = ReceiptEnvelope {
        version: RECEIPT_ENVELOPE_VERSION_V1,
        suite: SuiteId::MlDsa44,
        context: Fips204Context::RbbEvidenceV3,
        payload_digest: env.payload_digest,
        mmr_proof: mmr,
        signature: vec![0u8; 2420],
    };
    assert_eq!(
        verify_attestation_envelope_default(&downgrade_44, &pk),
        Err(EnvelopeError::DisallowedSuite {
            suite: SuiteId::MlDsa44
        })
    );

    let downgrade_ed = ReceiptEnvelope {
        suite: SuiteId::Ed25519,
        ..downgrade_44
    };
    assert_eq!(
        verify_attestation_envelope_default(&downgrade_ed, &[0u8; 32]),
        Err(EnvelopeError::DisallowedSuite {
            suite: SuiteId::Ed25519
        })
    );
}
