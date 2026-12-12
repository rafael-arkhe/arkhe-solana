# EU AI Act - Article 50(2)

Language: [Português (canonical)](../../compliance/eu-ai-act-article-50.md) | English (reference mirror)


The upcoming Article 50 of the EU AI Act requires that AI outputs be marked in a machine-readable format to indicate artificial origin.

Arkhe utilizes a dual-layer approach:
1. Invisible robust watermarks (e.g., SynthID-Text), which embed the origin information directly into the content data.
2. Secure metadata (C2PA manifests), which provide verifiable and tamper-evident provenance assertions.

The planned (`planned`) crate `arkhe-eu-ai-act` (not yet implemented in the Rust workspace; see [`docs/ROADMAP_COMPONENTS.md`](../../ROADMAP_COMPONENTS.md)) is designed to combine these techniques to validate if an output meets the requirements and generate an auditable Compliance Report anchored on-chain, proving adherence to these regulations.
