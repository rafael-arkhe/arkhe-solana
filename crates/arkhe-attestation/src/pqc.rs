//! Verificação pós-quântica fail-closed para `ML-DSA-65` (FIPS 204),
//! `AKG-MMR-v2` (via `arkhe-mmr`) e `AKG-CBOR-v1` com `BLAKE3` no grafo de atestação
//! do `arkhe-solana`.
//!
//! Preserva o modelo dual-hash (SHA-256 + BLAKE3) e rejeita chaves/assinaturas legadas
//! `ML-DSA-44` ou contextos FIPS 204 não registrados.

use arkhe_mmr::{verify_inclusion_proof, InclusionProof};
use arkhe_verify_primitives::{
    verify_ml_dsa_65_with_context_bytes, Fips204Context as CanonicalFips204Context, SignatureError,
    ML_DSA_65_PUBLIC_KEY_LEN, ML_DSA_65_SIGNATURE_LEN,
};

pub const MLDSA65_PK_LEN: usize = ML_DSA_65_PUBLIC_KEY_LEN;
pub const MLDSA65_SIG_LEN: usize = ML_DSA_65_SIGNATURE_LEN;

/// Registro unificado de contextos FIPS 204 (ML-DSA-65) compartilhado entre os repositórios Arkhe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fips204Context {
    WormgraphV1,
    EvidentialV2,
    AfirV2,
    Rfc0002V1,
    C2paClaimV1,
    RbbEvidenceV3,
    RbbAttestV1,
}

impl Fips204Context {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::WormgraphV1 => CanonicalFips204Context::WormgraphV1.as_bytes(),
            Self::EvidentialV2 => CanonicalFips204Context::EvidentialV2.as_bytes(),
            Self::AfirV2 => CanonicalFips204Context::AfirV2.as_bytes(),
            Self::Rfc0002V1 => CanonicalFips204Context::Rfc0002V1.as_bytes(),
            Self::C2paClaimV1 => CanonicalFips204Context::C2paClaimV1.as_bytes(),
            Self::RbbEvidenceV3 => CanonicalFips204Context::RbbEvidenceV3.as_bytes(),
            Self::RbbAttestV1 => CanonicalFips204Context::RbbAttestV1.as_bytes(),
        }
    }

    pub fn is_registered(ctx: &[u8]) -> bool {
        !ctx.is_empty() && CanonicalFips204Context::from_bytes(ctx).is_some()
    }
}

/// Verifica assinatura `ML-DSA-65` (FIPS 204) de forma fail-closed delegando para `arkhe-verify-primitives`.
pub fn verify_mldsa65_strict(
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
    context: &[u8],
) -> Result<(), String> {
    if context.is_empty() {
        return Err("contexto FIPS 204 vazio é proibido em verificação ativa (fail-closed)".into());
    }
    if context.len() > 255 {
        return Err("contexto FIPS 204 excede o limite normativo de 255 bytes".into());
    }

    verify_ml_dsa_65_with_context_bytes(message, signature, public_key, context).map_err(|err| {
        match err {
            SignatureError::UnregisteredContext => {
                "contexto FIPS 204 não registrado no catálogo normativo Arkhe".into()
            }
            SignatureError::WrongPublicKeyLength { expected, actual } => format!(
                "tamanho inválido da chave pública ML-DSA-65: esperado {} bytes, recebido {} bytes",
                expected, actual
            ),
            SignatureError::WrongSignatureLength { expected, actual } => format!(
                "tamanho inválido da assinatura ML-DSA-65: esperado {} bytes, recebido {} bytes",
                expected, actual
            ),
            SignatureError::InvalidPublicKey => "chave pública ML-DSA-65 malformada".into(),
            _ => "assinatura ML-DSA-65 inválida para a mensagem e contexto informados".into(),
        }
    })
}

/// Verifica uma atestação pós-quântica completa (`ML-DSA-65` + inclusão `AKG-MMR-v2`).
pub fn verify_attestation_pqc(
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
    context: &[u8],
    mmr_leaf: &[u8; 32],
    mmr_proof: &InclusionProof,
    mmr_root: &[u8; 32],
) -> Result<(), String> {
    verify_mldsa65_strict(public_key, message, signature, context)?;
    if !verify_inclusion_proof(mmr_leaf, mmr_proof, mmr_root) {
        return Err("prova de inclusão AKG-MMR-v2 inválida".into());
    }
    Ok(())
}

/// Codificação determinística `AKG-CBOR-v1` (RFC 8949 §4.2) sobre `serde_json::Value`.
pub fn encode_akg_cbor_v1(value: &serde_json::Value) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    encode_value(value, &mut out)?;
    Ok(out)
}

fn write_type_and_len(major: u8, val: u64, out: &mut Vec<u8>) {
    let m = major << 5;
    if val < 24 {
        out.push(m | (val as u8));
    } else if val <= u8::MAX as u64 {
        out.push(m | 24);
        out.push(val as u8);
    } else if val <= u16::MAX as u64 {
        out.push(m | 25);
        out.extend_from_slice(&(val as u16).to_be_bytes());
    } else if val <= u32::MAX as u64 {
        out.push(m | 26);
        out.extend_from_slice(&(val as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&val.to_be_bytes());
    }
}

fn encode_value(value: &serde_json::Value, out: &mut Vec<u8>) -> Result<(), String> {
    match value {
        serde_json::Value::Null => out.push(0xf6),
        serde_json::Value::Bool(false) => out.push(0xf4),
        serde_json::Value::Bool(true) => out.push(0xf5),
        serde_json::Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                write_type_and_len(0, u, out);
            } else if let Some(i) = n.as_i64() {
                if i >= 0 {
                    write_type_and_len(0, i as u64, out);
                } else {
                    write_type_and_len(1, (-1i128 - i as i128) as u64, out);
                }
            } else {
                return Err("AKG-CBOR-v1 proíbe números de ponto flutuante".into());
            }
        }
        serde_json::Value::String(s) => {
            write_type_and_len(3, s.len() as u64, out);
            out.extend_from_slice(s.as_bytes());
        }
        serde_json::Value::Array(items) => {
            write_type_and_len(4, items.len() as u64, out);
            for item in items {
                encode_value(item, out)?;
            }
        }
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(Vec<u8>, &serde_json::Value)> = Vec::with_capacity(map.len());
            for (k, v) in map {
                let mut kb = Vec::new();
                write_type_and_len(3, k.len() as u64, &mut kb);
                kb.extend_from_slice(k.as_bytes());
                entries.push((kb, v));
            }
            entries.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
            write_type_and_len(5, entries.len() as u64, out);
            for (kb, v) in entries {
                out.extend_from_slice(&kb);
                encode_value(v, out)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arkhe_mmr::{InclusionProof, Mmr};
    use fips204::ml_dsa_65;
    use fips204::traits::{KeyGen, SerDes, Signer};

    #[test]
    fn rejeita_contexto_vazio_fail_closed_mesmo_com_assinatura_valida() {
        assert!(!Fips204Context::is_registered(b""));

        let (pk, sk) = ml_dsa_65::KG::keygen_from_seed(&[0x42u8; 32]);
        let pk_bytes = pk.into_bytes();
        let msg = b"payload-com-contexto-vazio-proibido";
        let sig = sk
            .try_sign_with_seed(&[0u8; 32], msg, b"")
            .expect("assinatura fips204 com contexto vazio para teste de regressão");

        let err = verify_mldsa65_strict(&pk_bytes, msg, &sig, b"")
            .expect_err("contexto FIPS 204 vazio deve ser rejeitado fail-closed");
        assert!(
            err.contains("vazio") && err.contains("proibido"),
            "mensagem de erro deve explicar rejeição de contexto vazio em pt-BR, recebido: {err}"
        );

        let leaf = [0x11u8; 32];
        let mmr = Mmr::from_raw_leaves(&[leaf.as_slice()]);
        let root = mmr.root();
        let proof = InclusionProof {
            profile: arkhe_mmr::PROFILE_ID.to_string(),
            leaf_index: 0,
            total_leaves: 1,
            hashes: vec![],
            directions: vec![],
        };
        assert!(
            verify_attestation_pqc(&pk_bytes, msg, &sig, b"", &leaf, &proof, &root).is_err(),
            "verify_attestation_pqc deve rejeitar contexto vazio fail-closed"
        );
    }

    #[test]
    fn aceita_todos_os_contextos_registrados_nao_vazios() {
        let contextos = [
            Fips204Context::WormgraphV1,
            Fips204Context::EvidentialV2,
            Fips204Context::AfirV2,
            Fips204Context::Rfc0002V1,
            Fips204Context::C2paClaimV1,
            Fips204Context::RbbEvidenceV3,
            Fips204Context::RbbAttestV1,
        ];

        let (pk, sk) = ml_dsa_65::KG::keygen_from_seed(&[0x55u8; 32]);
        let pk_bytes = pk.into_bytes();
        let msg = b"payload-contexto-registrado-arkhe";

        for ctx in contextos {
            let ctx_bytes = ctx.as_bytes();
            assert!(!ctx_bytes.is_empty());
            assert!(Fips204Context::is_registered(ctx_bytes));

            let sig = sk
                .try_sign_with_seed(&[0u8; 32], msg, ctx_bytes)
                .expect("assinatura ML-DSA-65 válida");
            verify_mldsa65_strict(&pk_bytes, msg, &sig, ctx_bytes).unwrap_or_else(|e| {
                panic!("contexto registrado {:?} deveria ser aceito: {e}", ctx)
            });
        }
    }

    #[test]
    fn rejeita_contexto_nao_registrado_e_contexto_acima_de_255_bytes() {
        let (pk, sk) = ml_dsa_65::KG::keygen_from_seed(&[0x77u8; 32]);
        let pk_bytes = pk.into_bytes();
        let msg = b"payload-contexto-invalido";
        let sig = sk
            .try_sign_with_seed(&[0u8; 32], msg, b"arkhe-wormgraph-v1")
            .expect("assinatura ML-DSA-65 válida");

        assert!(!Fips204Context::is_registered(b"arkhe-nao-registrado-v1"));
        assert!(verify_mldsa65_strict(&pk_bytes, msg, &sig, b"arkhe-nao-registrado-v1").is_err());

        let longo = [b'a'; 256];
        assert!(verify_mldsa65_strict(&pk_bytes, msg, &sig, &longo).is_err());
    }

    #[test]
    fn delega_catalogo_canonico_arkhe_verify_primitives() {
        let ctx = CanonicalFips204Context::ReceiptEnvelopeV1.as_bytes();
        assert!(Fips204Context::is_registered(ctx));

        let (pk, sk) = ml_dsa_65::KG::keygen_from_seed(&[0x99u8; 32]);
        let pk_bytes = pk.into_bytes();
        let msg = b"payload-catalogo-canonico-primitivas";
        let sig = sk
            .try_sign_with_seed(&[0u8; 32], msg, ctx)
            .expect("assinatura ML-DSA-65 válida");
        verify_mldsa65_strict(&pk_bytes, msg, &sig, ctx)
            .expect("delegação a arkhe-verify-primitives deve aceitar ReceiptEnvelopeV1");
    }
}
