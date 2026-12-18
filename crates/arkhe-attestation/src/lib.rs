//! arkhe-attestation — grafo de atestação, freshness check e gate fail-closed.
//!
//! Portado dos scripts Python originais (attestation_graph.py,
//! verify_freshness.py, evaluateAttestation.ts, junit_to_report.py)
//! para o ecossistema Rust do arkhe-solana.
//!
//! Invariantes:
//!   - BFS de propagação de compromised com depth correcto (não hardcoded).
//!   - Dual-hash SHA-256 + BLAKE3 verificado em AMBAS as direcções.
//!   - Fail-closed: sem freshness.json, claims de código ficam compromised.

pub mod envelope;
pub mod graph;
pub mod hash;
pub mod junit;
pub mod pqc;
pub mod types;

pub use envelope::{
    decode_and_verify_receipt_envelope, dual_hash_digest, issue_attestation_envelope,
    verify_attestation_envelope, verify_attestation_envelope_default, verify_receipt_envelope,
    EnvelopeError, Fips204Context, MmrProofRef, ReceiptEnvelope, SuiteId, SuitePolicy,
    RECEIPT_ENVELOPE_VERSION_V1,
};
pub use graph::{build_graph, detect_cycles, propagate_compromised};
pub use hash::{aggregate_hash, compute_source_hashes};
pub use pqc::{
    compute_slh_dsa_root_commitment, encode_akg_cbor_v1, verify_attestation_pqc,
    verify_mldsa65_strict, verify_slh_dsa_128s_strict, Fips205Context, SlhDsa128sPublicKey,
    SlhDsa128sVerifier, FIPS205_CTX_CONTINGENCY_V1, MLDSA65_PK_LEN, MLDSA65_SIG_LEN,
    SLH_DSA_128S_PK_LEN, SLH_DSA_128S_SIG_LEN, SLH_DSA_ROOT_COMMITMENT_DOMAIN,
};
pub use types::{Claim, ClaimStatus, DualHash, Freshness, GateDecision};
