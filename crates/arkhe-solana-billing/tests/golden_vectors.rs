use arkhe_solana_billing::verifier::{ArkheVerifier, NativeVerifier, WasmVerifier};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize)]
struct GoldenVector {
    id: String,
    component: String,
    normative_source: String,
    description: String,
    input: serde_json::Value,
    expected_output: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize)]
struct GoldenVectorSet {
    version: String,
    generated_by: String,
    vectors: Vec<GoldenVector>,
}

#[test]
fn run_golden_vectors() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let mut path = PathBuf::from(manifest_dir);
    path.push("../../tests/golden_vectors.json");

    let json_data =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("Failed to read {path:?}: {e}"));
    let vectors: GoldenVectorSet =
        serde_json::from_str(&json_data).expect("Failed to parse golden_vectors.json");

    let native = NativeVerifier::new();
    let wasm = WasmVerifier::new();

    for v in &vectors.vectors {
        match v.component.as_str() {
            "BLAKE3" => {
                let data_hex = v.input["data_hex"].as_str().unwrap();
                let data = hex::decode(data_hex).unwrap();
                let expected = v.expected_output["hash_hex"].as_str().unwrap();

                assert_eq!(
                    native.blake3_hash(&data),
                    expected,
                    "Native BLAKE3 failed on {}",
                    v.id
                );
                assert_eq!(
                    wasm.blake3_hash(&data),
                    expected,
                    "WASM BLAKE3 failed on {}",
                    v.id
                );
            }
            "GGUF Canonicalization" => {
                let expected = v.expected_output["canonical_cbor_hex"].as_str().unwrap();
                assert_eq!(
                    native.canonicalize_gguf(&v.input["metadata"]),
                    expected,
                    "Native GGUF failed on {}",
                    v.id
                );
                assert_eq!(
                    wasm.canonicalize_gguf(&v.input["metadata"]),
                    expected,
                    "WASM GGUF failed on {}",
                    v.id
                );
            }
            "WormGraph MMR" => {
                let leaves: Vec<String> = v.input["leaves"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap().to_string())
                    .collect();
                let index = v.input["target_index"].as_u64().unwrap() as usize;

                let expected_root = v.expected_output["root_hash_hex"].as_str().unwrap();
                let expected_hashes: Vec<String> = v.expected_output["inclusion_proof_hashes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap().to_string())
                    .collect();
                let expected_dirs: Vec<String> = v.expected_output["inclusion_proof_directions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap().to_string())
                    .collect();

                let (native_root, native_hashes, native_dirs) = native.mmr_root(&leaves, index);
                let (wasm_root, wasm_hashes, wasm_dirs) = wasm.mmr_root(&leaves, index);

                assert_eq!(
                    native_root, expected_root,
                    "Native MMR root failed on {}",
                    v.id
                );
                assert_eq!(
                    native_hashes, expected_hashes,
                    "Native MMR hashes failed on {}",
                    v.id
                );
                assert_eq!(
                    native_dirs, expected_dirs,
                    "Native MMR directions failed on {}",
                    v.id
                );

                assert_eq!(wasm_root, expected_root, "WASM MMR root failed on {}", v.id);
                assert_eq!(
                    wasm_hashes, expected_hashes,
                    "WASM MMR hashes failed on {}",
                    v.id
                );
                assert_eq!(
                    wasm_dirs, expected_dirs,
                    "WASM MMR directions failed on {}",
                    v.id
                );
            }
            "C2PA Manifest Parsing" => {
                if v.expected_output.get("error").is_some() {
                    assert!(
                        native
                            .canonicalize_c2pa_checked(&v.input["claim_json"])
                            .is_err(),
                        "Native C2PA should reject invalid claim {}",
                        v.id
                    );
                    assert!(
                        wasm.canonicalize_c2pa_checked(&v.input["claim_json"])
                            .is_err(),
                        "WASM C2PA should reject invalid claim {}",
                        v.id
                    );
                } else {
                    let expected = v.expected_output["canonical_cbor_hex"].as_str().unwrap();
                    assert_eq!(
                        native.canonicalize_c2pa(&v.input["claim_json"]),
                        expected,
                        "Native C2PA failed on {}",
                        v.id
                    );
                    assert_eq!(
                        wasm.canonicalize_c2pa(&v.input["claim_json"]),
                        expected,
                        "WASM C2PA failed on {}",
                        v.id
                    );
                }
            }
            _ => panic!("Unknown component: {}", v.component),
        }
    }
}
