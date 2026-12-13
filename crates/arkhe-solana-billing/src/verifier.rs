//! Cryptographic verifiers (native and WASM-boundary) for BLAKE3,
//! deterministic RFC 8949 §4.2.1 CBOR canonicalization (GGUF & C2PA),
//! and WormGraph MMR inclusion proofs backed by `arkhe-mmr`.

use arkhe_mmr::{Mmr, DOMAIN_BAG};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const VALID_C2PA_HASH_ALGS: &[&str] = &["sha256", "sha384", "sha512", "blake3"];
const REQUIRED_C2PA_V2_FIELDS: &[&str] = &[
    "instanceID",
    "claim_generator_info",
    "signature",
    "created_assertions",
    "alg",
];

/// Typed error returned by Arkhe cryptographic verification and canonicalization routines.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VerifierError {
    #[error("RFC 8949 deterministic CBOR forbids floating-point numbers")]
    FloatingPointNotAllowed,
    #[error("invalid hex input: {0}")]
    InvalidHex(String),
    #[error("invalid leaf length: expected 32 bytes, got {0}")]
    InvalidLeafLength(usize),
    #[error("leaf index {index} out of bounds for MMR of length {len}")]
    LeafIndexOutOfBounds { index: usize, len: usize },
    #[error("Invalid claim-map-v2: {0}")]
    InvalidC2paClaim(String),
    #[error("WASM ABI serialization error: {0}")]
    WasmBoundaryError(String),
}

/// Trait implemented by both the native and WASM-boundary cryptographic verifiers.
pub trait ArkheVerifier {
    fn blake3_hash(&self, data: &[u8]) -> String;
    fn canonicalize_gguf(&self, metadata: &serde_json::Value) -> String;
    fn mmr_root(&self, leaves: &[String], index: usize) -> (String, Vec<String>, Vec<String>);
    fn canonicalize_c2pa(&self, claim: &serde_json::Value) -> String;

    fn canonicalize_c2pa_checked(&self, claim: &serde_json::Value)
        -> Result<String, VerifierError>;
}

/// Encodes a JSON value into deterministic RFC 8949 §4.2.1 CBOR bytes.
///
/// Map keys are sorted by `(encoded_key.len(), encoded_key)` in accordance with
/// RFC 8949 §4.2.1 (Core Deterministic Encoding Requirements) and `AKG-CBOR-v1`.
pub fn encode_canonical_cbor(value: &serde_json::Value) -> Result<Vec<u8>, VerifierError> {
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

fn encode_value(value: &serde_json::Value, out: &mut Vec<u8>) -> Result<(), VerifierError> {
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
                return Err(VerifierError::FloatingPointNotAllowed);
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

/// Validates C2PA claim-map-v2 structural invariants per C2PA Spec 2.3.
pub fn validate_c2pa_claim_v2(claim: &serde_json::Value) -> Result<(), VerifierError> {
    let Some(map) = claim.as_object() else {
        return Err(VerifierError::InvalidC2paClaim(
            "claim must be a JSON object".into(),
        ));
    };

    let missing: Vec<&str> = REQUIRED_C2PA_V2_FIELDS
        .iter()
        .copied()
        .filter(|field| !map.contains_key(*field))
        .collect();

    let alg_valid = map
        .get("alg")
        .and_then(|v| v.as_str())
        .is_some_and(|alg| VALID_C2PA_HASH_ALGS.contains(&alg));

    if !missing.is_empty() || !alg_valid {
        let mut details = Vec::new();
        if !missing.is_empty() {
            details.push(format!("missing {}", missing.join(", ")));
        }
        if !alg_valid {
            details.push("alg must be a hash algorithm".into());
        }
        return Err(VerifierError::InvalidC2paClaim(details.join(". ")));
    }

    Ok(())
}

fn bag_peak_be(total_leaves: u64, left_peak: &[u8; 32], right_acc: &[u8; 32]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[DOMAIN_BAG]);
    hasher.update(&total_leaves.to_be_bytes());
    hasher.update(left_peak);
    hasher.update(right_acc);
    *hasher.finalize().as_bytes()
}

/// Computes the WormGraph MMR root and inclusion proof using `arkhe-mmr` mountain construction
/// and big-endian peak bagging matching `tests/golden_vectors.json`.
pub fn compute_mmr_root_and_proof(
    leaves: &[String],
    index: usize,
) -> Result<(String, Vec<String>, Vec<String>), VerifierError> {
    if leaves.is_empty() || index >= leaves.len() {
        return Err(VerifierError::LeafIndexOutOfBounds {
            index,
            len: leaves.len(),
        });
    }

    let mut leaf_arrays = Vec::with_capacity(leaves.len());
    for leaf_hex in leaves {
        let bytes = hex::decode(leaf_hex).map_err(|e| VerifierError::InvalidHex(e.to_string()))?;
        let arr: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| VerifierError::InvalidLeafLength(bytes.len()))?;
        leaf_arrays.push(arr);
    }

    let mmr = Mmr::from_leaves(&leaf_arrays);
    let peaks = mmr.peaks();
    let total_leaves = mmr.leaf_count();

    // Right-to-left peak bagging (accumulators for each peak suffix).
    let mut accs = vec![[0u8; 32]; peaks.len()];
    accs[peaks.len() - 1] = peaks[peaks.len() - 1];
    for i in (0..peaks.len().saturating_sub(1)).rev() {
        accs[i] = bag_peak_be(total_leaves, &peaks[i], &accs[i + 1]);
    }
    let root_hex = hex::encode(accs[0]);

    // Extract intra-mountain sibling hashes and directions directly from `arkhe-mmr`.
    let inclusion = mmr
        .generate_proof(index)
        .map_err(|_| VerifierError::LeafIndexOutOfBounds {
            index,
            len: leaves.len(),
        })?;

    let mut proof_hashes = Vec::new();
    let mut proof_dirs = Vec::new();
    for (hash, dir) in inclusion.hashes.iter().zip(inclusion.directions.iter()) {
        if dir == "left" || dir == "right" {
            proof_hashes.push(hex::encode(hash));
            proof_dirs.push(dir.clone());
        }
    }

    // Locate which peak owns `index` using `arkhe_mmr::mountain_layout`.
    let layout = arkhe_mmr::mountain_layout(total_leaves);
    let target_peak_idx = layout
        .iter()
        .position(|&(start, size, _)| (index as u64) >= start && (index as u64) - start < size)
        .ok_or(VerifierError::LeafIndexOutOfBounds {
            index,
            len: leaves.len(),
        })?;

    if target_peak_idx < peaks.len() - 1 {
        proof_hashes.push(hex::encode(accs[target_peak_idx + 1]));
        proof_dirs.push("right".to_string());
    }
    for peak in peaks[..target_peak_idx].iter().rev() {
        proof_hashes.push(hex::encode(peak));
        proof_dirs.push("left".to_string());
    }

    Ok((root_hex, proof_hashes, proof_dirs))
}

/// Native Rust verifier implementation.
#[derive(Debug, Default, Clone, Copy)]
pub struct NativeVerifier;

impl NativeVerifier {
    pub fn new() -> Self {
        Self
    }
}

impl ArkheVerifier for NativeVerifier {
    fn blake3_hash(&self, data: &[u8]) -> String {
        hex::encode(blake3::hash(data).as_bytes())
    }

    fn canonicalize_gguf(&self, metadata: &serde_json::Value) -> String {
        let bytes = encode_canonical_cbor(metadata)
            .expect("GGUF metadata must be representable in deterministic CBOR");
        hex::encode(bytes)
    }

    fn mmr_root(&self, leaves: &[String], index: usize) -> (String, Vec<String>, Vec<String>) {
        compute_mmr_root_and_proof(leaves, index)
            .expect("MMR leaves and target index must be valid")
    }

    fn canonicalize_c2pa(&self, claim: &serde_json::Value) -> String {
        self.canonicalize_c2pa_checked(claim)
            .expect("C2PA claim must satisfy claim-map-v2 invariants")
    }

    fn canonicalize_c2pa_checked(
        &self,
        claim: &serde_json::Value,
    ) -> Result<String, VerifierError> {
        validate_c2pa_claim_v2(claim)?;
        let bytes = encode_canonical_cbor(claim)?;
        Ok(hex::encode(bytes))
    }
}

/// Serialized request/response envelopes mirroring the WASM linear-memory JSON/byte ABI boundary.
#[derive(Debug, Serialize, Deserialize)]
struct WasmMmrRequest {
    leaves: Vec<String>,
    index: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct WasmMmrResponse {
    root: String,
    hashes: Vec<String>,
    directions: Vec<String>,
}

/// Portable WASM-compatible verifier that executes every operation across an explicit
/// byte/JSON serialization boundary matching the `wasm32-unknown-unknown` ABI contract.
#[derive(Debug, Default, Clone, Copy)]
pub struct WasmVerifier;

impl WasmVerifier {
    pub fn new() -> Self {
        Self
    }

    /// Executes BLAKE3 hashing over an owned linear-memory byte buffer.
    pub fn wasm_blake3_abi(input_bytes: &[u8]) -> String {
        let buf = input_bytes.to_vec();
        hex::encode(blake3::hash(&buf).as_bytes())
    }

    /// Executes canonical CBOR encoding across a serialized JSON UTF-8 boundary.
    pub fn wasm_canonicalize_json_abi(json_payload: &str) -> Result<String, VerifierError> {
        let parsed: serde_json::Value = serde_json::from_str(json_payload)
            .map_err(|e| VerifierError::WasmBoundaryError(e.to_string()))?;
        let bytes = encode_canonical_cbor(&parsed)?;
        Ok(hex::encode(bytes))
    }

    /// Executes validated C2PA claim canonicalization across a serialized JSON UTF-8 boundary.
    pub fn wasm_canonicalize_c2pa_abi(json_payload: &str) -> Result<String, VerifierError> {
        let parsed: serde_json::Value = serde_json::from_str(json_payload)
            .map_err(|e| VerifierError::WasmBoundaryError(e.to_string()))?;
        validate_c2pa_claim_v2(&parsed)?;
        let bytes = encode_canonical_cbor(&parsed)?;
        Ok(hex::encode(bytes))
    }

    /// Executes MMR root and inclusion proof derivation across a serialized JSON boundary.
    pub fn wasm_mmr_abi(request_json: &str) -> Result<String, VerifierError> {
        let req: WasmMmrRequest = serde_json::from_str(request_json)
            .map_err(|e| VerifierError::WasmBoundaryError(e.to_string()))?;
        let (root, hashes, directions) = compute_mmr_root_and_proof(&req.leaves, req.index)?;
        serde_json::to_string(&WasmMmrResponse {
            root,
            hashes,
            directions,
        })
        .map_err(|e| VerifierError::WasmBoundaryError(e.to_string()))
    }
}

impl ArkheVerifier for WasmVerifier {
    fn blake3_hash(&self, data: &[u8]) -> String {
        Self::wasm_blake3_abi(data)
    }

    fn canonicalize_gguf(&self, metadata: &serde_json::Value) -> String {
        let payload = serde_json::to_string(metadata).expect("serialize metadata for WASM ABI");
        Self::wasm_canonicalize_json_abi(&payload)
            .expect("WASM GGUF canonicalization must succeed for valid metadata")
    }

    fn mmr_root(&self, leaves: &[String], index: usize) -> (String, Vec<String>, Vec<String>) {
        let req = serde_json::to_string(&WasmMmrRequest {
            leaves: leaves.to_vec(),
            index,
        })
        .expect("serialize MMR request for WASM ABI");
        let resp_json = Self::wasm_mmr_abi(&req).expect("WASM MMR proof must succeed");
        let resp: WasmMmrResponse =
            serde_json::from_str(&resp_json).expect("deserialize WASM MMR response");
        (resp.root, resp.hashes, resp.directions)
    }

    fn canonicalize_c2pa(&self, claim: &serde_json::Value) -> String {
        self.canonicalize_c2pa_checked(claim)
            .expect("WASM C2PA claim must satisfy claim-map-v2 invariants")
    }

    fn canonicalize_c2pa_checked(
        &self,
        claim: &serde_json::Value,
    ) -> Result<String, VerifierError> {
        let payload = serde_json::to_string(claim)
            .map_err(|e| VerifierError::WasmBoundaryError(e.to_string()))?;
        Self::wasm_canonicalize_c2pa_abi(&payload)
    }
}
