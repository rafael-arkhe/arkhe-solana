# Arquitetura do Arkhe

Idioma: Português (canônico) | [English](docs/en/ARCHITECTURE.md)

A arquitetura do Arkhe é composta por uma abordagem híbrida que separa a verificação de proveniência da liquidação financeira.

## Camada de Liquidação (Solana)

A Solana é a camada primária de liquidação. O programa `arkhe-verify` (Anchor) verifica provas de inclusão de Merkle Mountain Range (MMR) provenientes do `WormGraph`. Os royalties são executados utilizando Token Extensions (Transfer Hooks) e integrados a gateways de pagamento como o Pay.sh. Essa camada de liquidação é otimizada para finalidade em menos de um segundo e taxas de transação muito baixas, tornando-a ideal para microrroyalties. Ela utiliza x402 e MPP para viabilizar pagamentos HTTP máquina-a-máquina padronizados.

**Mitigação de `sol_blake3`:** Como a chamada de sistema `sol_blake3` ainda não está ativa na mainnet da Solana, o Arkhe utiliza um fallback controlado por feature gate para `SHA-256` ou executa em L2s customizadas (como a SOON Network) e no `solana-test-validator` para testes locais.

## Camada de Proveniência (Agnóstica)

A camada de proveniência opera off-chain e é agnóstica de blockchain. Ela verifica metadados de origem de IA e gera provas criptográficas que podem ser ancoradas tanto no Ethereum quanto na Solana.

A crate `arkhe-c2pa-bridge` gerencia manifestos C2PA (ISO 22144), analisando assinaturas e ancorando o hash (`RecordHash`) na Solana (via `WormGraph`) ou no Ethereum (via Ethereum Attestation Service - EAS).

### Membros Ativos do Workspace (`Cargo.toml`):
* **`arkhe-core`**, **`arkhe-provenance-mcp`**, **`arkhe-attestation`**, **`arkhe-finance`** e **`arkhe-boot`** compõem os 5 membros compilados do workspace Rust atual.
* **`arkhe-c2pa-bridge`** é mantida em `crates/arkhe-c2pa-bridge` como crate independente fora do workspace raiz.

### Módulos Planejados (`planned` — ainda não implementados):
Os módulos abaixo representam componentes planejados no roadmap (sem implementação compilada no workspace; veja [`docs/ROADMAP_COMPONENTS.md`](docs/ROADMAP_COMPONENTS.md)):
* **`arkhe-watermark-llm`** (`planned`): Responsável pela detecção e incorporação de marcas d'água SynthID-Text.
* **`arkhe-provenance-llm`** (`planned`): Gera envelopes de proveniência em JSON Canônico (RFC 8785).
* **`arkhe-eu-ai-act`** (`planned`): Valida se uma saída atende aos requisitos do Artigo 50(2) do EU AI Act (C2PA + marca d'água).
* **`arkhe-light-shed-detect`** (`planned`): Detecção espectral de perturbações adversariais (contorno de Glaze/Nightshade).
* **`arkhe-royalty-verify`** (`planned`): Verificação de inclusão no `WormGraph` e liquidação atômica de royalties.

## Camada de Ponte (Bridge)

Utilizamos Wormhole NTT (Native Token Transfers) e o Cross-Chain Transfer Protocol (CCTP) da Circle para fornecer saldos unificados de USDC e conectar a camada eficiente de liquidação da Solana à liquidez profunda do ecossistema DeFi do Ethereum.
