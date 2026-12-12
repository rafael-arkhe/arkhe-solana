# Arkhe Architecture

Language: [Português (canonical)](../../ARCHITECTURE.md) | English (reference mirror)


Arkhe's architecture is composed of a hybrid approach that separates provenance verification from financial settlement.

## Settlement Layer (Solana)

Solana is the primary settlement layer. The `arkhe-verify` (Anchor) program verifies Merkle Mountain Range (MMR) inclusion proofs coming from WormGraph. Royalties are executed using Token Extensions (Transfer Hooks) and integrated with payment gateways such as Pay.sh. This settlement layer is optimized for sub-second finality and very low transaction fees, making it ideal for micro-royalties. It leverages x402 and MPP to facilitate standard HTTP machine-to-machine payments.

**sol_blake3 Mitigation:** Since the `sol_blake3` system call is not yet active on the Solana mainnet, Arkhe uses a feature-gated fallback to `SHA-256` or runs on custom L2s (such as the SOON Network) and the `solana-test-validator` for local testing.

## Provenance Layer (Agnostic)

The provenance layer operates off-chain and is chain-agnostic. It verifies AI origin metadata and generates cryptographic proofs that can be anchored to either Ethereum or Solana.

The `arkhe-c2pa-bridge` manages C2PA (ISO 22144) manifests by parsing signatures and anchoring the hash (RecordHash) on Solana (via WormGraph) or on Ethereum (via Ethereum Attestation Service - EAS).

### Active Workspace Members (`Cargo.toml`):
* **`arkhe-core`**, **`arkhe-provenance-mcp`**, **`arkhe-attestation`**, **`arkhe-finance`**, and **`arkhe-boot`** are the 5 compiled members of the current Rust workspace.
* **`arkhe-c2pa-bridge`** is maintained under `crates/arkhe-c2pa-bridge` as a standalone crate outside the root workspace.

### Planned Modules (`planned` — not yet implemented):
The modules below represent roadmap components that are not compiled workspace members (see [`docs/ROADMAP_COMPONENTS.md`](../ROADMAP_COMPONENTS.md)):
* **`arkhe-watermark-llm`** (`planned`): Detection and embedding of SynthID-Text watermarks.
* **`arkhe-provenance-llm`** (`planned`): Generation of Canonical JSON (RFC 8785) provenance envelopes.
* **`arkhe-eu-ai-act`** (`planned`): Validation of EU AI Act Article 50(2) requirements (C2PA + Watermark).
* **`arkhe-light-shed-detect`** (`planned`): Spectral detection of adversarial perturbations (Glaze/Nightshade Bypass).
* **`arkhe-royalty-verify`** (`planned`): WormGraph inclusion verification and atomic royalty settlement.

## Bridge Layer

We utilize Wormhole NTT (Native Token Transfers) and Circle's Cross-Chain Transfer Protocol (CCTP) to provide unified USDC balances and connect Solana's efficient settlement layer to the deep liquidity of the Ethereum DeFi ecosystem.
