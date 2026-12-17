//! Verificação pós-quântica fail-closed para `ML-DSA-65` (FIPS 204),
//! `AKG-MMR-v2` (via `arkhe-mmr`) e `AKG-CBOR-v1` com `BLAKE3` no grafo de atestação
//! do `arkhe-solana`.
//!
//! Preserva o modelo dual-hash (SHA-256 + BLAKE3) e rejeita chaves/assinaturas legadas
//! `ML-DSA-44` ou contextos FIPS 204 não registrados.

use arkhe_mmr::{verify_inclusion_proof, InclusionProof};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Verifier};

pub const MLDSA65_PK_LEN: usize = ml_dsa_65::PK_LEN;
pub const MLDSA65_SIG_LEN: usize = ml_dsa_65::SIG_LEN;

/// Tamanho normativo da chave pública NIST FIPS 205 SLH-DSA-SHA2-128s (32 bytes).
pub const SLH_DSA_128S_PK_LEN: usize = arkhe_pqc_core::SLH_DSA_SHA2_128S_PK_LEN;

/// Tamanho normativo da assinatura NIST FIPS 205 SLH-DSA-SHA2-128s (7856 bytes).
pub const SLH_DSA_128S_SIG_LEN: usize = arkhe_pqc_core::SLH_DSA_SHA2_128S_SIG_LEN;

/// Separador de domínio BLAKE3 para o compromisso de raiz SLH-DSA ancorado em `MmrRootCheckpoint`.
pub const SLH_DSA_ROOT_COMMITMENT_DOMAIN: &[u8] = b"ARKHE:SLH_DSA_ROOT_COMMITMENT:v1";

/// Registro unificado de contextos FIPS 205 (SLH-DSA-SHA2-128s) para modo contingência (I-WG-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fips205Context {
    EmergencyRotationV1,
    ContingencyAttestationV1,
    WormgraphContingencyV1,
}

/// Chave pública SLH-DSA-SHA2-128s (FIPS 205, 32 bytes) validada via `arkhe-pqc-core`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlhDsa128sPublicKey {
    pub bytes: [u8; SLH_DSA_128S_PK_LEN],
}

/// Trait de verificação fail-closed para assinaturas SLH-DSA-SHA2-128s (FIPS 205).
pub trait SlhDsa128sVerifier {
    fn verify_slh_dsa_128s(
        &self,
        message: &[u8],
        signature: &[u8],
        context: &[u8],
    ) -> Result<(), String>;
}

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
            Self::WormgraphV1 => b"arkhe-wormgraph-v1",
            Self::EvidentialV2 => b"arkhe-evidential-v2",
            Self::AfirV2 => b"arkhe-afir-v2",
            Self::Rfc0002V1 => b"arkhe-rfc0002-v1",
            Self::C2paClaimV1 => b"arkhe-c2pa-claim-v1",
            Self::RbbEvidenceV3 => b"ARKHE_RBB_EVIDENCE_V3",
            Self::RbbAttestV1 => b"ARKHE_RBB_ATTEST_V1",
        }
    }

    pub fn is_registered(ctx: &[u8]) -> bool {
        matches!(
            ctx,
            b"arkhe-wormgraph-v1"
                | b"arkhe-evidential-v2"
                | b"arkhe-afir-v2"
                | b"arkhe-rfc0002-v1"
                | b"arkhe-c2pa-claim-v1"
                | b"ARKHE_RBB_EVIDENCE_V3"
                | b"ARKHE_RBB_ATTEST_V1"
        )
    }
}

/// Verifica assinatura `ML-DSA-65` (FIPS 204) de forma fail-closed.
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
    if !Fips204Context::is_registered(context) {
        return Err("contexto FIPS 204 não registrado no catálogo normativo Arkhe".into());
    }
    if public_key.len() != MLDSA65_PK_LEN {
        return Err(format!(
            "tamanho inválido da chave pública ML-DSA-65: esperado {} bytes, recebido {} bytes",
            MLDSA65_PK_LEN,
            public_key.len()
        ));
    }
    if signature.len() != MLDSA65_SIG_LEN {
        return Err(format!(
            "tamanho inválido da assinatura ML-DSA-65: esperado {} bytes, recebido {} bytes",
            MLDSA65_SIG_LEN,
            signature.len()
        ));
    }

    let pk_arr: [u8; MLDSA65_PK_LEN] = public_key
        .try_into()
        .map_err(|_| "falha ao converter chave pública ML-DSA-65".to_string())?;
    let sig_arr: [u8; MLDSA65_SIG_LEN] = signature
        .try_into()
        .map_err(|_| "falha ao converter assinatura ML-DSA-65".to_string())?;

    let pk = ml_dsa_65::PublicKey::try_from_bytes(pk_arr)
        .map_err(|_| "chave pública ML-DSA-65 malformada".to_string())?;

    if pk.verify(message, &sig_arr, context) {
        Ok(())
    } else {
        Err("assinatura ML-DSA-65 inválida para a mensagem e contexto informados".into())
    }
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
    use fips204::traits::{KeyGen, Signer};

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
}
