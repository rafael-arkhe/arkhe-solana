# Registro de Componentes do Roadmap

Este documento cataloga os componentes ativos do repositório `arkhe-solana` e mantém o registro centralizado dos subsistemas planejados (`planned`) cujos arquivos vazios e esqueletos não compilados foram removidos do repositório.

> **Regra de organização:** diretórios executáveis (`crates/`, `programs/`, `.github/`) mantêm apenas código ativo e fluxos operacionais. Novos módulos, RFCs, especificações, SDKs e vetores de teste só devem voltar a criar arquivos no repositório quando houver implementação ou conteúdo efetivo.

## 1. Componentes Ativos

### Membros Ativos do Workspace Cargo (`Cargo.toml`)

Os 5 crates abaixo são os únicos membros compilados e testados no workspace Rust raiz (`Cargo.toml`):

| Crate | Caminho | Status | Função |
| --- | --- | --- | --- |
| `arkhe-core` | `crates/arkhe-core` | `active` | Núcleo de domínio, migrações SQL e integração `stripe` |
| `arkhe-provenance-mcp` | `crates/arkhe-provenance-mcp` | `active` | Servidor MCP de proveniência, medição, preflight e royalties |
| `arkhe-attestation` | `crates/arkhe-attestation` | `active` | Grafo de atestação, hashing e relatórios JUnit |
| `arkhe-finance` | `crates/arkhe-finance` | `active` | Provas de ação, políticas financeiras e verificações temporais |
| `arkhe-boot` | `crates/arkhe-boot` | `active` | Inicialização e seleção de backend |

### Componentes Ativos Fora do Workspace Raiz

| Componente | Caminho | Status | Observação |
| --- | --- | --- | --- |
| `arkhe-c2pa-bridge` | `crates/arkhe-c2pa-bridge` | `standalone` | Crate WASM/Rust isolado do workspace raiz devido a conflitos de dependências upstream (`rasn`/`bs58`); contém `verify_c2pa_manifest` em `src/lib.rs` |
| `arkhe-verify` | `programs/arkhe-verify` | `active` | Programa Anchor Solana com instruções `anchor_record`, `verify_inclusion` e `settle_royalty` em `src/lib.rs` |

---

## 2. Crates Rust Planejados (`crates/`)

Os 13 esqueletos de crates abaixo não faziam parte do `Cargo.toml` raiz e foram removidos do diretório `crates/`.

### Família `arkhe-*` (5 crates)

| Crate | Caminho anterior | Status | Escopo planejado |
| --- | --- | --- | --- |
| `arkhe-eu-ai-act` | `crates/arkhe-eu-ai-act` | `planned` | Validação de conformidade com o Artigo 50(2) do EU AI Act (C2PA + marca d'água) e geração de relatórios auditáveis (`check`, `invariants`, `report`) |
| `arkhe-light-shed-detect` | `crates/arkhe-light-shed-detect` | `planned` | Detecção espectral de perturbações adversariais e contorno de Glaze/Nightshade (`classify`, `spectral`, `invariants`) |
| `arkhe-provenance-llm` | `crates/arkhe-provenance-llm` | `planned` | Geração e verificação por replay de envelopes de proveniência em JSON canônico RFC 8785 (`canonical`, `envelope`, `replay`, `invariants`) |
| `arkhe-royalty-verify` | `crates/arkhe-royalty-verify` | `planned` | Verificação de inclusão no WormGraph e liquidação atômica de royalties na Solana (`payment`, `settle`, `solana`, `verify`, `invariants`) |
| `arkhe-watermark-llm` | `crates/arkhe-watermark-llm` | `planned` | Incorporação e detecção de marcas d'água SynthID-Text para LLMs (`config`, `embed`, `detect`, `invariants`) |

### Família `akg-*` (8 crates)

| Crate | Caminho anterior | Status | Escopo planejado |
| --- | --- | --- | --- |
| `akg-assess` | `crates/akg-assess` | `planned` | Avaliação de composição, fechamento de interferência e derivação de decisões |
| `akg-branch` | `crates/akg-branch` | `planned` | Grafo de dependências, fronteira, ordenação, revisões e estado de branch |
| `akg-cbor` | `crates/akg-cbor` | `planned` | Canonicalização CBOR determinística, ordenação, separadores de domínio e projeção de fio |
| `akg-cli` | `crates/akg-cli` | `planned` | Interface de linha de comando (`anchor`, `assess`, `audit`, `blame`, `dispute`, `integrate`, `intent`, `log`, `patch`, `status`, `sync`, `undo`, `verify`) |
| `akg-core` | `crates/akg-core` | `planned` | Gramática de claims, álgebra de efeitos, núcleo de intenção, obrigações e matriz de interferência |
| `akg-integrator` | `crates/akg-integrator` | `planned` | Avaliador determinístico de elegibilidade e validade local, de evidência, de independência, de dependência e de composição |
| `akg-policy` | `crates/akg-policy` | `planned` | Políticas `baseline` e `bootstrap`, regras de independência e quórum |
| `akg-verify` | `crates/akg-verify` | `planned` | Verificação de registros, frescor, footprint, identidade de verificador e métodos (contratual, executável, formal) |

---

## 3. Submódulos Internos Planejados

Submódulos vazios e não declarados removidos de crates ativos e do programa Anchor:

| Componente | Submódulos removidos | Status |
| --- | --- | --- |
| `crates/arkhe-core/src/` | `error.rs`, `hash.rs`, `types.rs`, `traits/{mod.rs, provenance.rs, settlement.rs}` | `planned` |
| `crates/arkhe-c2pa-bridge/src/` | `anchor.rs`, `invariants.rs`, `manifest.rs`, `verify.rs` | `planned` |
| `programs/arkhe-verify/src/` | `errors.rs`, `instructions/{mod.rs, anchor_record.rs, settle_royalty.rs, verify_inclusion.rs}`, `state/{mod.rs, work_record.rs, wormgraph.rs}`, `utils/{mod.rs, blake3.rs, mmr.rs}` (além de `programs/Anchor.toml` e `programs/Cargo.toml`) | `planned` |

---

## 4. RFCs e Especificações Planejadas

### RFCs (`rfcs/`)

A RFC `rfcs/0001-intent-core-and-claim-semantics/README.md` permanece ativa. Os demais arquivos abaixo foram removidos por estarem vazios:

| Documento / Conjunto | Caminho anterior | Status |
| --- | --- | --- |
| Índice e modelo de RFC | `rfcs/README.md`, `rfcs/0000-template.md` | `planned` |
| Complementos da RFC 0001 | `rfcs/0001-intent-core-and-claim-semantics/{changelog.md, errata/0001-safe-scope-interpretation.md, diagrams/*.svg}` | `planned` |
| RFC 0002 — Registros de Verificação e Protocolo de Integração | `rfcs/0002-verification-records-and-integration-protocol/` (README, apêndices B0/B1/B2, changelog e diagramas) | `planned` |
| RFC 0003 — Camada de Transporte e CRDT | `rfcs/0003-transport-and-crdt-layer/README.md` | `planned` |

### Especificações (`specs/`)

| Especificação | Caminho anterior | Status |
| --- | --- | --- |
| Índice de especificações | `specs/README.md` | `planned` |
| `akg-cbor-v1` | `specs/akg-cbor-v1/` (especificação, regras de canonicalização, separadores de domínio e exemplos CBOR) | `planned` |
| Políticas AKG | `specs/policies/{akg-baseline-v1.md, akg-poc-bootstrap-v1.md}` | `planned` |
| Projeção de fio (`wire-projection`) | `specs/wire-projection/` (`branch-integration-state`, `integration-assessment`, `verification-record` e subtipos) | `planned` |

---

## 5. SDKs e Pontes (Bridges) Planejados

| Subsistemas | Arquivos vazios removidos | Status |
| --- | --- | --- |
| SDK Python (`sdk/python/`) | `pyproject.toml`, `dist/app.pyz`, `arkhe/{__init__.py, c2pa.py, eas.py, royalty.py}` | `planned` |
| SDK TypeScript (`sdk/typescript/`) | `src/{index.ts, royalty.ts, x402.ts}` (outros artefatos existentes em `sdk/typescript/` foram preservados) | `planned` |
| Ponte Circle Gateway (`bridge/circle-gateway/`) | `src/{lib.rs, nanopayments.rs, unified_balance.rs}` (contrato Solidity e `Cargo.toml` preservados) | `planned` |
| Ponte Wormhole NTT (`bridge/wormhole-ntt/`) | `src/{lib.rs, evm.rs, solana.rs}` (ABI e `Cargo.toml` preservados) | `planned` |

---

## 6. Categorias de Vetores de Teste e Testes de Integração Planejados

O vetor `test-vectors/conformance/c01-valid-verification-record.json` e o arquivo `tests/golden_vectors.json` permanecem ativos. As categorias abaixo foram removidas por estarem vazias:

| Categoria | Caminho anterior | Status |
| --- | --- | --- |
| Vetores de conformidade `c02`–`c21` | `test-vectors/conformance/c02-*.json` até `c21-*.json` (e `test-vectors/README.md`) | `planned` |
| Saídas esperadas de conformidade | `test-vectors/expected/c01-{decision.txt, digest.bin, findings.json, signature-message.bin}` | `planned` |
| Vetores golden CBOR | `test-vectors/golden/minimal-{branch-state, integration-assessment, intent-core, verification-record}.cbor` | `planned` |
| Vetores de paridade `p01`–`p03` | `test-vectors/parity/p01-*.json` até `p03-*.json` | `planned` |
| Testes de integração na raiz (`tests/`) | `tests/{c2pa_anchor.rs, light_shed_detect.rs, royalty_settlement.rs, solana_local_validator.rs, watermark_roundtrip.rs}` | `planned` |

---

## 7. Exemplos, Scripts, Configurações, Documentos e Workflows Planejados

| Categoria | Arquivos vazios removidos | Status |
| --- | --- | --- |
| Exemplos (`examples/`) | `README.md`, `add-audit-log/*.json`, `harden-auth/*.json`, `retire-audit-v0/*.json` | `planned` |
| Scripts operacionais (`scripts/`) | `benchmark-blake3.sh`, `build-wasm-parity.sh`, `check-domain-separators.sh`, `deploy-devnet.sh`, `fund-wallet.sh`, `generate-golden-vectors.sh`, `lint-rfc-markdown.sh`, `verify-canonical-parity.sh` | `planned` |
| Configurações (`config/`) | `config/eas/schemas.json`, `config/solana/{devnet, mainnet, testnet}.toml` | `planned` |
| Guias de documentação (`docs/`) | `docs/{README.md, architecture.md, fail-closed-principles.md, getting-started.md, glossary.md, migration-from-git.md, roles-and-responsibilities.md}`, `docs/compliance/README.md` | `planned` |
| Workflows e governança GitHub (`.github/`) | `.github/workflows/{golden-vectors.yml, parity-check.yml}`, `.github/CODEOWNERS`, `.github/PULL_REQUEST_TEMPLATE.md` | `planned` |
| Protótipo e raiz | `frontend/prototipo/script.js`, `.env.example`, `CODE_OF_CONDUCT.md`, `NOTICE` | `planned` |
