use arkhe_attestation::pqc::{verify_mldsa65_strict, Fips204Context as AttestationFips204Context};
use arkhe_mmr::{verify_inclusion_proof, InclusionProof, Mmr, PROFILE_DIGEST_HEX, PROFILE_ID};
use arkhe_verify_primitives::signature::{verify_ml_dsa_65_with_context_bytes, Fips204Context};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Verifier};
use serde_json::Value;

const VECTORS_JSON: &str = include_str!("../../../tests/vectors/akg_federated_conformance_v1.json");

fn decode_hex_32(hex_str: &str) -> [u8; 32] {
    hex::decode(hex_str)
        .expect("valid hex")
        .try_into()
        .expect("32 bytes")
}

#[test]
fn federated_conformance_mldsa65_mmr_v2_and_tee_blake3() {
    let doc: Value = serde_json::from_str(VECTORS_JSON).expect("valid conformance json");
    assert_eq!(doc["schema"], "akg-federated-conformance/v1");
    assert_eq!(doc["profile"]["signature"], "ML-DSA-65");
    assert_eq!(doc["profile"]["mmr"], PROFILE_ID);
    assert_eq!(doc["profile"]["mmr_profile_digest_hex"], PROFILE_DIGEST_HEX);

    // 1. ML-DSA-65 valid & invalid vectors
    let pk = hex::decode(doc["ml_dsa_65"]["public_key_hex"].as_str().unwrap()).unwrap();
    let pk_arr: [u8; ml_dsa_65::PK_LEN] = pk.clone().try_into().expect("ML-DSA-65 pk len");
    let pk_fips = ml_dsa_65::PublicKey::try_from_bytes(pk_arr).expect("valid ML-DSA-65 pk");
    for entry in doc["ml_dsa_65"]["valid_vectors"].as_array().unwrap() {
        let ctx = hex::decode(entry["context_hex"].as_str().unwrap()).unwrap();
        let msg = hex::decode(entry["message_hex"].as_str().unwrap()).unwrap();
        let sig = hex::decode(entry["signature_hex"].as_str().unwrap()).unwrap();
        let sig_arr: [u8; ml_dsa_65::SIG_LEN] = sig.clone().try_into().expect("ML-DSA-65 sig len");
        assert!(!ctx.is_empty());
        assert!(
            pk_fips.verify(&msg, &sig_arr, &ctx),
            "valid vector {} failed fips204 verification",
            entry["id"]
        );
        if Fips204Context::is_registered(&ctx) {
            verify_ml_dsa_65_with_context_bytes(&msg, &sig, &pk, &ctx)
                .unwrap_or_else(|e| panic!("valid vector {} failed: {e}", entry["id"]));
        }
        if AttestationFips204Context::is_registered(&ctx) {
            verify_mldsa65_strict(&pk, &msg, &sig, &ctx).unwrap_or_else(|e| {
                panic!(
                    "vetor válido {} falhou em verify_mldsa65_strict: {e}",
                    entry["id"]
                )
            });
        }
    }
    for entry in doc["ml_dsa_65"]["invalid_vectors"].as_array().unwrap() {
        let ctx = hex::decode(entry["context_hex"].as_str().unwrap()).unwrap();
        let msg = hex::decode(entry["message_hex"].as_str().unwrap()).unwrap();
        let sig = hex::decode(entry["signature_hex"].as_str().unwrap()).unwrap();
        if ctx.is_empty() {
            assert!(!AttestationFips204Context::is_registered(&ctx));
            let err = verify_mldsa65_strict(&pk, &msg, &sig, &ctx)
                .expect_err("vetor com contexto vazio deve ser rejeitado fail-closed");
            assert!(
                err.contains("vazio"),
                "erro esperado mencionando contexto vazio em pt-BR, recebido: {err}"
            );
        } else {
            assert!(
                verify_mldsa65_strict(&pk, &msg, &sig, &ctx).is_err(),
                "vetor inválido {} deve ser rejeitado em verify_mldsa65_strict",
                entry["id"]
            );
        }
        let verify_ctx = if ctx.is_empty() {
            b"arkhe-hybrid-pqc-v1".as_slice()
        } else {
            ctx.as_slice()
        };
        assert!(
            verify_ml_dsa_65_with_context_bytes(&msg, &sig, &pk, verify_ctx).is_err(),
            "invalid vector {} must be rejected",
            entry["id"]
        );
    }

    // 2. AKG-MMR-v2 root & inclusion proof
    let leaves: Vec<[u8; 32]> = doc["akg_mmr_v2"]["leaves_hex"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| decode_hex_32(v.as_str().unwrap()))
        .collect();
    let slices: Vec<&[u8]> = leaves.iter().map(|l| l.as_slice()).collect();
    let mmr = Mmr::from_raw_leaves(&slices);
    let expected_root = decode_hex_32(doc["akg_mmr_v2"]["root_hex"].as_str().unwrap());
    assert_eq!(mmr.root(), expected_root);

    let inc = &doc["akg_mmr_v2"]["valid_inclusion_proof"];
    let proof = InclusionProof {
        profile: inc["profile"].as_str().unwrap().to_string(),
        leaf_index: inc["leaf_index"].as_u64().unwrap(),
        total_leaves: inc["total_leaves"].as_u64().unwrap(),
        hashes: inc["hashes_hex"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| decode_hex_32(h.as_str().unwrap()))
            .collect(),
        directions: inc["directions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d.as_str().unwrap().to_string())
            .collect(),
    };
    let leaf = decode_hex_32(inc["leaf_hex"].as_str().unwrap());
    assert!(verify_inclusion_proof(&leaf, &proof, &expected_root));
    let bad_root = decode_hex_32(doc["akg_mmr_v2"]["invalid_root_hex"].as_str().unwrap());
    assert!(!verify_inclusion_proof(&leaf, &proof, &bad_root));

    // 3. TEE CosmWasm BLAKE3 co-attestation parity
    let tee = &doc["tee_co_attestation"];
    let domain = tee["domain_ascii"].as_str().unwrap().as_bytes();
    assert_eq!(domain, b"ARKHE-TEE-COATTEST-V1");
    let scheme_id = tee["scheme_id"].as_str().unwrap().as_bytes();
    let action_digest = hex::decode(tee["action_digest_hex"].as_str().unwrap()).unwrap();
    let proof_digest = hex::decode(tee["proof_digest_hex"].as_str().unwrap()).unwrap();
    let mut hasher = blake3::Hasher::new();
    hasher.update(domain);
    hasher.update(scheme_id);
    hasher.update(&action_digest);
    hasher.update(&proof_digest);
    let mut report_data = [0u8; 64];
    report_data[..32].copy_from_slice(hasher.finalize().as_bytes());
    assert_eq!(
        hex::encode(report_data),
        tee["cosmwasm_blake3_v1"]["report_data_hex"]
            .as_str()
            .unwrap()
    );
}

#[test]
fn federated_conformance_rejects_empty_fips204_context_fail_closed() {
    let doc: Value = serde_json::from_str(VECTORS_JSON).expect("valid conformance json");
    let pk = hex::decode(doc["ml_dsa_65"]["public_key_hex"].as_str().unwrap()).unwrap();
    let pk_arr: [u8; ml_dsa_65::PK_LEN] = pk.clone().try_into().expect("ML-DSA-65 pk len");
    let pk_fips = ml_dsa_65::PublicKey::try_from_bytes(pk_arr).expect("valid ML-DSA-65 pk");

    let empty_vec = doc["ml_dsa_65"]["invalid_vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "empty_context_rejected")
        .expect("vetor empty_context_rejected ausente em akg_federated_conformance_v1.json");

    let ctx = hex::decode(empty_vec["context_hex"].as_str().unwrap()).unwrap();
    let msg = hex::decode(empty_vec["message_hex"].as_str().unwrap()).unwrap();
    let sig = hex::decode(empty_vec["signature_hex"].as_str().unwrap()).unwrap();
    let sig_arr: [u8; ml_dsa_65::SIG_LEN] = sig.clone().try_into().expect("ML-DSA-65 sig len");

    assert!(ctx.is_empty());
    assert!(
        pk_fips.verify(&msg, &sig_arr, &ctx),
        "assinatura do vetor empty_context_rejected deve ser criptograficamente válida no fips204 cru para provar rejeição pela política fail-closed"
    );
    assert!(!AttestationFips204Context::is_registered(&ctx));

    let err = verify_mldsa65_strict(&pk, &msg, &sig, &ctx)
        .expect_err("verify_mldsa65_strict deve rejeitar contexto FIPS 204 vazio fail-closed");
    assert!(
        err.contains("vazio") && err.contains("proibido"),
        "erro deve informar proibição de contexto vazio em pt-BR, recebido: {err}"
    );

    let rfc_vec = doc["ml_dsa_65"]["valid_vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "rfc0002_v1_valid")
        .expect("vetor rfc0002_v1_valid ausente em akg_federated_conformance_v1.json");
    let rfc_ctx = hex::decode(rfc_vec["context_hex"].as_str().unwrap()).unwrap();
    let rfc_msg = hex::decode(rfc_vec["message_hex"].as_str().unwrap()).unwrap();
    let rfc_sig = hex::decode(rfc_vec["signature_hex"].as_str().unwrap()).unwrap();
    assert!(AttestationFips204Context::is_registered(&rfc_ctx));
    verify_mldsa65_strict(&pk, &rfc_msg, &rfc_sig, &rfc_ctx)
        .expect("contexto registrado arkhe-rfc0002-v1 deve continuar sendo aceito");
}
