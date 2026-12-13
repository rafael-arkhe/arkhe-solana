use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use thiserror::Error;

/// Typed errors returned by Arkhe cryptographic and canonicalization verifiers.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum VerifierError {
    #[error("invalid hex input: {0}")]
    InvalidHex(String),

    #[error("unsupported JSON number for canonical CBOR: {0}")]
    UnsupportedNumber(String),

    #[error("invalid MMR leaf index {index} for {len} leaves")]
    InvalidMmrIndex { index: usize, len: usize },

    #[error("Invalid claim-map-v2: {0}")]
    InvalidC2paClaim(String),

    #[error("WASM boundary serialization error: {0}")]
    WasmBoundary(String),
}

/// Trait implemented by both native Rust and WASM-boundary verifiers.
pub trait ArkheVerifier {
    fn blake3_hash(&self, data: &[u8]) -> String;
    fn canonicalize_gguf(&self, metadata: &Value) -> Result<String, VerifierError>;
    fn mmr_root(
        &self,
        leaves: &[String],
        index: usize,
    ) -> Result<(String, Vec<String>, Vec<String>), VerifierError>;
    fn canonicalize_c2pa(&self, claim: &Value) -> Result<String, VerifierError>;
}

/// Native Rust implementation of Arkhe BLAKE3, AKG-CBOR-v1, WormGraph MMR, and C2PA v2 verification.
#[derive(Debug, Clone, Default)]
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

    fn canonicalize_gguf(&self, metadata: &Value) -> Result<String, VerifierError> {
        let bytes = encode_canonical_cbor(metadata)?;
        Ok(hex::encode(bytes))
    }

    fn mmr_root(
        &self,
        leaves: &[String],
        index: usize,
    ) -> Result<(String, Vec<String>, Vec<String>), VerifierError> {
        compute_mmr_v1_root_and_proof(leaves, index)
    }

    fn canonicalize_c2pa(&self, claim: &Value) -> Result<String, VerifierError> {
        validate_c2pa_claim_v2(claim)?;
        let bytes = encode_canonical_cbor(claim)?;
        Ok(hex::encode(bytes))
    }
}

#[derive(Serialize, Deserialize)]
struct WasmMmrRequest {
    leaves: Vec<String>,
    target_index: usize,
}

#[derive(Serialize, Deserialize)]
struct WasmMmrResponse {
    root_hash_hex: String,
    inclusion_proof_hashes: Vec<String>,
    inclusion_proof_directions: Vec<String>,
}

/// WASM-boundary verifier exercising deterministic JSON-serialized ABI calls
/// matching the `wasm-bindgen` contract used by browser/edge verifiers.
#[derive(Debug, Clone, Default)]
pub struct WasmVerifier {
    inner: NativeVerifier,
}

impl WasmVerifier {
    pub fn new() -> Self {
        Self {
            inner: NativeVerifier::new(),
        }
    }

    pub fn blake3_hash_hex_abi(&self, data_hex: &str) -> Result<String, VerifierError> {
        let bytes = hex::decode(data_hex).map_err(|e| VerifierError::InvalidHex(e.to_string()))?;
        Ok(self.inner.blake3_hash(&bytes))
    }

    pub fn canonicalize_gguf_json_abi(&self, metadata_json: &str) -> Result<String, VerifierError> {
        let val: Value = serde_json::from_str(metadata_json)
            .map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        self.inner.canonicalize_gguf(&val)
    }

    pub fn mmr_root_and_proof_json_abi(&self, req_json: &str) -> Result<String, VerifierError> {
        let req: WasmMmrRequest = serde_json::from_str(req_json)
            .map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        let (root_hash_hex, inclusion_proof_hashes, inclusion_proof_directions) =
            self.inner.mmr_root(&req.leaves, req.target_index)?;
        let resp = WasmMmrResponse {
            root_hash_hex,
            inclusion_proof_hashes,
            inclusion_proof_directions,
        };
        serde_json::to_string(&resp).map_err(|e| VerifierError::WasmBoundary(e.to_string()))
    }

    pub fn canonicalize_c2pa_json_abi(&self, claim_json: &str) -> Result<String, VerifierError> {
        let val: Value = serde_json::from_str(claim_json)
            .map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        self.inner.canonicalize_c2pa(&val)
    }
}

impl ArkheVerifier for WasmVerifier {
    fn blake3_hash(&self, data: &[u8]) -> String {
        let hex_in = hex::encode(data);
        self.blake3_hash_hex_abi(&hex_in)
            .expect("valid hex roundtrip")
    }

    fn canonicalize_gguf(&self, metadata: &Value) -> Result<String, VerifierError> {
        let json_in = serde_json::to_string(metadata)
            .map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        self.canonicalize_gguf_json_abi(&json_in)
    }

    fn mmr_root(
        &self,
        leaves: &[String],
        index: usize,
    ) -> Result<(String, Vec<String>, Vec<String>), VerifierError> {
        let req = WasmMmrRequest {
            leaves: leaves.to_vec(),
            target_index: index,
        };
        let req_json =
            serde_json::to_string(&req).map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        let resp_json = self.mmr_root_and_proof_json_abi(&req_json)?;
        let resp: WasmMmrResponse = serde_json::from_str(&resp_json)
            .map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        Ok((
            resp.root_hash_hex,
            resp.inclusion_proof_hashes,
            resp.inclusion_proof_directions,
        ))
    }

    fn canonicalize_c2pa(&self, claim: &Value) -> Result<String, VerifierError> {
        let json_in =
            serde_json::to_string(claim).map_err(|e| VerifierError::WasmBoundary(e.to_string()))?;
        self.canonicalize_c2pa_json_abi(&json_in)
    }
}

/// Validates C2PA 2.3 claim-map-v2 required fields and hash algorithm constraint.
fn validate_c2pa_claim_v2(claim: &Value) -> Result<(), VerifierError> {
    let obj = claim
        .as_object()
        .ok_or_else(|| VerifierError::InvalidC2paClaim("claim must be a JSON object".into()))?;

    let mut missing = Vec::new();
    for field in ["instanceID", "signature", "created_assertions"] {
        if !obj.contains_key(field) {
            missing.push(field);
        }
    }

    let alg_valid = obj
        .get("alg")
        .and_then(Value::as_str)
        .is_some_and(|alg| matches!(alg, "sha256" | "sha384" | "sha512" | "blake3"));

    if !missing.is_empty() || !alg_valid {
        let mut msg = String::new();
        if !missing.is_empty() {
            msg.push_str(&format!("missing {}.", missing.join(", ")));
        }
        if !alg_valid {
            if !msg.is_empty() {
                msg.push(' ');
            }
            msg.push_str("alg must be a hash algorithm.");
        }
        return Err(VerifierError::InvalidC2paClaim(msg));
    }

    Ok(())
}

/// Encodes a `serde_json::Value` into RFC 8949 §4.2.1 Core Deterministic CBOR (AKG-CBOR-v1).
/// Map keys are sorted by bytewise lexicographic order of their deterministic CBOR encodings.
pub fn encode_canonical_cbor(value: &Value) -> Result<Vec<u8>, VerifierError> {
    let mut buf = Vec::new();
    write_cbor_value(&mut buf, value)?;
    Ok(buf)
}

fn write_major_and_arg(buf: &mut Vec<u8>, major: u8, val: u64) {
    let mt = major << 5;
    if val < 24 {
        buf.push(mt | (val as u8));
    } else if val <= u8::MAX as u64 {
        buf.push(mt | 24);
        buf.push(val as u8);
    } else if val <= u16::MAX as u64 {
        buf.push(mt | 25);
        buf.extend_from_slice(&(val as u16).to_be_bytes());
    } else if val <= u32::MAX as u64 {
        buf.push(mt | 26);
        buf.extend_from_slice(&(val as u32).to_be_bytes());
    } else {
        buf.push(mt | 27);
        buf.extend_from_slice(&val.to_be_bytes());
    }
}

fn write_cbor_value(buf: &mut Vec<u8>, value: &Value) -> Result<(), VerifierError> {
    match value {
        Value::Null => buf.push(0xf6),
        Value::Bool(false) => buf.push(0xf4),
        Value::Bool(true) => buf.push(0xf5),
        Value::Number(num) => {
            if let Some(u) = num.as_u64() {
                write_major_and_arg(buf, 0, u);
            } else if let Some(i) = num.as_i64() {
                // Negative integer n is encoded as major type 1 with argument (-1 - n).
                let arg = (-1i128 - i128::from(i)) as u64;
                write_major_and_arg(buf, 1, arg);
            } else if let Some(f) = num.as_f64() {
                buf.push(0xfb);
                buf.extend_from_slice(&f.to_be_bytes());
            } else {
                return Err(VerifierError::UnsupportedNumber(num.to_string()));
            }
        }
        Value::String(s) => {
            let bytes = s.as_bytes();
            write_major_and_arg(buf, 3, bytes.len() as u64);
            buf.extend_from_slice(bytes);
        }
        Value::Array(items) => {
            write_major_and_arg(buf, 4, items.len() as u64);
            for item in items {
                write_cbor_value(buf, item)?;
            }
        }
        Value::Object(map) => {
            let mut entries: Vec<(Vec<u8>, &Value)> = Vec::with_capacity(map.len());
            for (k, v) in map {
                let mut key_buf = Vec::new();
                write_major_and_arg(&mut key_buf, 3, k.len() as u64);
                key_buf.extend_from_slice(k.as_bytes());
                entries.push((key_buf, v));
            }
            // RFC 8949 §4.2.1 bytewise lexicographic order of encoded keys.
            entries.sort_by(|a, b| a.0.cmp(&b.0));

            write_major_and_arg(buf, 5, entries.len() as u64);
            for (encoded_key, val) in entries {
                buf.extend_from_slice(&encoded_key);
                write_cbor_value(buf, val)?;
            }
        }
    }
    Ok(())
}

fn mmr_leaf_hash(data: &[u8]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(&[0x00]);
    h.update(data);
    *h.finalize().as_bytes()
}

fn mmr_node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(&[0x01]);
    h.update(left);
    h.update(right);
    *h.finalize().as_bytes()
}

fn mmr_bag_hash(size: u64, peak: &[u8; 32], acc: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(&[0x02]);
    h.update(&size.to_be_bytes());
    h.update(peak);
    h.update(acc);
    *h.finalize().as_bytes()
}

/// Computes WormGraph MMR root and inclusion proof matching `spec/mmr-profile-v1.md`
/// and `tests/golden_vectors.json`.
fn compute_mmr_v1_root_and_proof(
    leaves_hex: &[String],
    target_index: usize,
) -> Result<(String, Vec<String>, Vec<String>), VerifierError> {
    let n = leaves_hex.len();
    if n == 0 || target_index >= n {
        return Err(VerifierError::InvalidMmrIndex {
            index: target_index,
            len: n,
        });
    }

    let mut leaves = Vec::with_capacity(n);
    for leaf_hex in leaves_hex {
        let bytes = hex::decode(leaf_hex).map_err(|e| VerifierError::InvalidHex(e.to_string()))?;
        leaves.push(bytes);
    }

    let mut nodes: HashMap<(usize, usize), [u8; 32]> = HashMap::new();

    fn build_perfect(
        leaves: &[Vec<u8>],
        nodes: &mut HashMap<(usize, usize), [u8; 32]>,
        start_idx: usize,
        height: usize,
    ) -> [u8; 32] {
        if height == 0 {
            let hash = mmr_leaf_hash(&leaves[start_idx]);
            nodes.insert((0, start_idx), hash);
            return hash;
        }
        let left = build_perfect(leaves, nodes, start_idx, height - 1);
        let right = build_perfect(leaves, nodes, start_idx + (1 << (height - 1)), height - 1);
        let val = mmr_node_hash(&left, &right);
        nodes.insert((height, start_idx), val);
        val
    }

    // Decompose n into power-of-two mountains from largest to smallest.
    let mut peaks: Vec<(usize, usize, [u8; 32])> = Vec::new();
    let mut start = 0usize;
    let mut rem = n;
    let mut h = 0usize;
    while (1usize << h) <= rem {
        h += 1;
    }
    h -= 1;

    let mut target_peak_idx = 0usize;
    let mut target_peak_h = 0usize;
    let mut target_peak_start = 0usize;

    while rem > 0 {
        while (1usize << h) > rem {
            h -= 1;
        }
        let size = 1usize << h;
        let peak_hash = build_perfect(&leaves, &mut nodes, start, h);
        if start <= target_index && target_index < start + size {
            target_peak_idx = peaks.len();
            target_peak_h = h;
            target_peak_start = start;
        }
        peaks.push((h, start, peak_hash));
        start += size;
        rem -= size;
    }

    let mut accs = vec![[0u8; 32]; peaks.len()];
    accs[peaks.len() - 1] = peaks[peaks.len() - 1].2;
    for i in (0..peaks.len() - 1).rev() {
        accs[i] = mmr_bag_hash(n as u64, &peaks[i].2, &accs[i + 1]);
    }
    let root_hash = accs[0];

    let mut proof_hashes = Vec::new();
    let mut proof_dirs = Vec::new();

    let local_idx = target_index - target_peak_start;
    for level in 0..target_peak_h {
        let pos_at_level = local_idx >> level;
        let sibling_pos = pos_at_level ^ 1;
        let sibling_start = target_peak_start + (sibling_pos << level);
        let sibling_hash = nodes[&(level, sibling_start)];
        proof_hashes.push(hex::encode(sibling_hash));
        if pos_at_level.is_multiple_of(2) {
            proof_dirs.push("right".to_owned());
        } else {
            proof_dirs.push("left".to_owned());
        }
    }

    if target_peak_idx < peaks.len() - 1 {
        proof_hashes.push(hex::encode(accs[target_peak_idx + 1]));
        proof_dirs.push("right".to_owned());
    }

    for peak in peaks[..target_peak_idx].iter().rev() {
        proof_hashes.push(hex::encode(peak.2));
        proof_dirs.push("left".to_owned());
    }

    Ok((hex::encode(root_hash), proof_hashes, proof_dirs))
}
