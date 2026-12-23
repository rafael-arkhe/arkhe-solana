//! Verificação pós-quântica fail-closed para `ML-DSA-65` (FIPS 204),
//! `AKG-MMR-v2` (via `arkhe-mmr`) e `AKG-CBOR-v1` com `BLAKE3` no grafo de atestação
//! do `arkhe-solana`.
//!
//! Preserva o modelo dual-hash (SHA-256 + BLAKE3) e rejeita chaves/assinaturas legadas
//! `ML-DSA-44` ou contextos FIPS 204 não registrados.

use arkhe_mmr::{verify_inclusion_proof, InclusionProof};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Verifier};

pub const MLDSA65_PK_LEN: usize = arkhe_pqc_core::ML_DSA_65_PK_LEN;
pub const MLDSA65_SIG_LEN: usize = arkhe_pqc_core::ML_DSA_65_SIG_LEN;

/// Tamanho normativo da chave pública NIST FIPS 205 SLH-DSA-SHA2-128s (32 bytes).
pub const SLH_DSA_128S_PK_LEN: usize = arkhe_pqc_core::SLH_DSA_SHA2_128S_PK_LEN;

/// Tamanho normativo da assinatura NIST FIPS 205 SLH-DSA-SHA2-128s (7856 bytes).
pub const SLH_DSA_128S_SIG_LEN: usize = arkhe_pqc_core::SLH_DSA_SHA2_128S_SIG_LEN;

/// Separador de domínio BLAKE3 para o compromisso de raiz SLH-DSA ancorado em `MmrRootCheckpoint`.
pub const SLH_DSA_ROOT_COMMITMENT_DOMAIN: &[u8] = b"ARKHE:SLH_DSA_ROOT_COMMITMENT:v1";

/// Contexto canônico não vazio FIPS 205 para contingência constitucional (Invariante I-WG-06).
pub const FIPS205_CTX_CONTINGENCY_V1: &[u8] = b"arkhe-l4-slh-dsa-contingency-v1";

/// Registro unificado de contextos FIPS 205 (SLH-DSA-SHA2-128s) para modo contingência (I-WG-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fips205Context {
    EmergencyRotationV1,
    ContingencyAttestationV1,
    WormgraphContingencyV1,
    L4ContingencyV1,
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

impl Fips205Context {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::EmergencyRotationV1 => b"arkhe-slh-dsa-emergency-rotation-v1",
            Self::ContingencyAttestationV1 => b"arkhe-slh-dsa-contingency-v1",
            Self::WormgraphContingencyV1 => b"arkhe-wormgraph-slh-dsa-v1",
            Self::L4ContingencyV1 => FIPS205_CTX_CONTINGENCY_V1,
        }
    }

    pub fn is_registered(ctx: &[u8]) -> bool {
        matches!(
            ctx,
            b"arkhe-slh-dsa-emergency-rotation-v1"
                | b"arkhe-slh-dsa-contingency-v1"
                | b"arkhe-wormgraph-slh-dsa-v1"
                | b"arkhe-l4-slh-dsa-contingency-v1"
        )
    }
}

impl SlhDsa128sPublicKey {
    /// Decodifica uma chave pública SLH-DSA-SHA2-128s (32 bytes) via `arkhe-pqc-core`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let pk = arkhe_pqc_core::SlhDsaSha2_128sPublicKey::from_bytes(bytes)
            .map_err(|e| format!("chave pública SLH-DSA-SHA2-128s inválida: {e}"))?;
        Ok(Self {
            bytes: pk.to_bytes(),
        })
    }
}

impl SlhDsa128sVerifier for SlhDsa128sPublicKey {
    fn verify_slh_dsa_128s(
        &self,
        message: &[u8],
        signature: &[u8],
        context: &[u8],
    ) -> Result<(), String> {
        verify_slh_dsa_128s_strict(&self.bytes, message, signature, context)
    }
}

/// Verifica assinatura `SLH-DSA-SHA2-128s` (FIPS 205, 7856 bytes) de forma fail-closed
/// delegando integralmente a `arkhe-pqc-core` (sem reimplementar `fips205`).
pub fn verify_slh_dsa_128s_strict(
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
    context: &[u8],
) -> Result<(), String> {
    if context.is_empty() {
        return Err(
            "contexto FIPS 205 vazio é proibido em verificação ativa SLH-DSA (fail-closed)".into(),
        );
    }
    if context.len() > arkhe_pqc_core::MAX_FIPS204_CONTEXT_LEN {
        return Err("contexto FIPS 205 excede o limite normativo de 255 bytes".into());
    }
    if !Fips205Context::is_registered(context) {
        return Err("contexto FIPS 205 não registrado no catálogo normativo Arkhe".into());
    }
    if public_key.len() != SLH_DSA_128S_PK_LEN {
        return Err(format!(
            "tamanho inválido da chave pública SLH-DSA-SHA2-128s: esperado {} bytes, recebido {} bytes",
            SLH_DSA_128S_PK_LEN,
            public_key.len()
        ));
    }
    if signature.len() != SLH_DSA_128S_SIG_LEN {
        return Err(format!(
            "tamanho inválido da assinatura SLH-DSA-SHA2-128s: esperado {} bytes, recebido {} bytes",
            SLH_DSA_128S_SIG_LEN,
            signature.len()
        ));
    }
    arkhe_pqc_core::verify_slh_dsa_sha2_128s(public_key, message, signature, context)
        .map_err(|e| format!("falha na verificação SLH-DSA-SHA2-128s (FIPS 205): {e}"))
}

/// Calcula o compromisso `BLAKE3` de 32 bytes sobre um conjunto não vazio de chaves públicas
/// SLH-DSA-SHA2-128s (32 bytes cada), ancorável em `MmrRootCheckpoint.slh_dsa_root_commitment`.
pub fn compute_slh_dsa_root_commitment(
    public_keys: &[[u8; SLH_DSA_128S_PK_LEN]],
) -> Result<[u8; 32], String> {
    if public_keys.is_empty() {
        return Err("conjunto de chaves públicas SLH-DSA-128s não pode ser vazio".into());
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(SLH_DSA_ROOT_COMMITMENT_DOMAIN);
    hasher.update(&(public_keys.len() as u32).to_le_bytes());
    for pk in public_keys {
        hasher.update(pk);
    }
    Ok(*hasher.finalize().as_bytes())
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

    #[test]
    fn verify_slh_dsa_128s_strict_rejects_empty_context() {
        assert!(!Fips205Context::is_registered(b""));
        assert_eq!(SLH_DSA_128S_PK_LEN, 32);
        assert_eq!(SLH_DSA_128S_SIG_LEN, 7856);

        let seed = [0x3Cu8; arkhe_pqc_core::SLH_DSA_SHA2_128S_SEED_LEN];
        let (pk, sk) =
            arkhe_pqc_core::keygen_slh_dsa_sha2_128s_from_seed(&seed).expect("keygen slh-dsa-128s");
        let pk_bytes = pk.to_bytes();
        let msg = b"arkhe-solana-slh-dsa-contingency-attestation";
        let ctx = Fips205Context::EmergencyRotationV1.as_bytes();
        let sig = sk
            .sign_deterministic(msg, ctx)
            .expect("assinatura SLH-DSA-SHA2-128s válida");
        assert_eq!(sig.len(), 7856);

        // Contexto registrado válido é aceito tanto pela função quanto pelo trait.
        verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, ctx)
            .expect("assinatura SLH-DSA-128s com contexto registrado deve passar");
        let typed_pk = SlhDsa128sPublicKey::from_bytes(&pk_bytes).expect("pk slh-dsa válida");
        typed_pk
            .verify_slh_dsa_128s(msg, &sig, ctx)
            .expect("verificação via trait SlhDsa128sVerifier deve passar");

        // Contexto vazio deve ser rejeitado fail-closed em pt-BR.
        let err = verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, b"")
            .expect_err("contexto FIPS 205 vazio deve ser rejeitado fail-closed");
        assert!(
            err.contains("vazio") && err.contains("proibido"),
            "mensagem de erro deve explicar rejeição fail-closed de contexto vazio, recebido: {err}"
        );

        // Contexto não registrado e mensagem adulterada falham fail-closed.
        assert!(verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, b"arkhe-nao-registrado").is_err());
        assert!(verify_slh_dsa_128s_strict(&pk_bytes, b"tampered", &sig, ctx).is_err());

        // Compromisso blake3 para MmrRootCheckpoint é determinístico e rejeita conjunto vazio.
        assert!(compute_slh_dsa_root_commitment(&[]).is_err());
        let c1 = compute_slh_dsa_root_commitment(&[pk_bytes]).expect("commitment");
        let c2 = compute_slh_dsa_root_commitment(&[pk_bytes]).expect("commitment determinístico");
        assert_eq!(c1, c2);
        assert_ne!(c1, [0u8; 32]);
    }

    #[test]
    fn verify_slh_dsa_128s_strict_accepts_valid_and_rejects_tampered() {
        assert_eq!(SLH_DSA_128S_PK_LEN, 32);
        assert_eq!(SLH_DSA_128S_SIG_LEN, 7856);

        let seed = [0x44u8; arkhe_pqc_core::SLH_DSA_SHA2_128S_SEED_LEN];
        let (pk, sk) = arkhe_pqc_core::keygen_slh_dsa_sha2_128s_from_seed(&seed)
            .expect("keygen determinístico SLH-DSA-SHA2-128s");
        let pk_bytes = pk.to_bytes();
        let msg = b"arkhe-solana-contingency-root-commitment-v1";
        let sig = sk
            .sign_deterministic(msg, FIPS205_CTX_CONTINGENCY_V1)
            .expect("assinatura SLH-DSA-SHA2-128s válida");

        // Assinatura válida com contexto não vazio deve ser aceita.
        assert_eq!(
            verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, FIPS205_CTX_CONTINGENCY_V1),
            Ok(())
        );

        // Contexto vazio deve ser rejeitado (fail-closed).
        let empty_err = verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, b"")
            .expect_err("contexto FIPS 205 vazio deve ser rejeitado");
        assert!(
            empty_err.contains("vazio") && empty_err.contains("proibido"),
            "mensagem esperada em pt-BR, recebido: {empty_err}"
        );

        // Contexto > 255 bytes deve ser rejeitado.
        let long_ctx = [b'c'; 256];
        assert!(verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, &long_ctx).is_err());

        // Mensagem adulterada deve ser rejeitada.
        assert!(verify_slh_dsa_128s_strict(
            &pk_bytes,
            b"mensagem-adulterada",
            &sig,
            FIPS205_CTX_CONTINGENCY_V1
        )
        .is_err());

        // Assinatura adulterada deve ser rejeitada.
        let mut tampered_sig = sig;
        tampered_sig[0] ^= 0x01;
        assert!(verify_slh_dsa_128s_strict(
            &pk_bytes,
            msg,
            &tampered_sig,
            FIPS205_CTX_CONTINGENCY_V1
        )
        .is_err());

        // Contexto divergente deve ser rejeitado.
        assert!(
            verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig, b"arkhe-outro-contexto-v1").is_err()
        );

        // Comprimentos inválidos de chave pública e assinatura devem ser rejeitados.
        assert!(
            verify_slh_dsa_128s_strict(&pk_bytes[..16], msg, &sig, FIPS205_CTX_CONTINGENCY_V1)
                .is_err()
        );
        assert!(
            verify_slh_dsa_128s_strict(&pk_bytes, msg, &sig[..64], FIPS205_CTX_CONTINGENCY_V1)
                .is_err()
        );
    }
}
