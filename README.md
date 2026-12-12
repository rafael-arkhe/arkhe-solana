# Arkhe

Idioma: Português (canônico) | [English](docs/en/README.md)

Arkhe é uma arquitetura blockchain híbrida para proveniência de IA e micropagamentos de royalties. Ela alinha uma arquitetura técnica complexa (proveniência, IA e blockchain) às realidades jurídicas e financeiras de dezenas de países. A arquitetura do projeto utiliza um modelo blockchain híbrido: Solana para execução e liquidação (usando Pay.sh/x402) e Ethereum (EVM) para liquidez e atestação (EAS).

## Os Três Pilares do Arkhe

1. **Padrões Internacionais (C2PA e Convenção de Berna)**
   O Arkhe posiciona-se como uma camada de conformidade e liquidação sobre frameworks consolidados. Utilizando C2PA (ISO 22144), trata a proveniência legível por máquina. Para atender aos requisitos do Artigo 50 do EU AI Act com Relatórios de Conformidade auditáveis ancorados on-chain, o roadmap prevê o crate planejado (`planned`) `arkhe-eu-ai-act` (consulte [`docs/ROADMAP_COMPONENTS.md`](docs/ROADMAP_COMPONENTS.md)).

2. **Infraestrutura de Micropagamentos (Solana)**
   Utilizando a Solana para transações sub-segundo e taxas de frações de centavo, o Arkhe integra-se aos protocolos Pay.sh (Google Cloud), x402 e MPP. Os royalties são liquidados atomicamente somente se uma prova de inclusão válida for verificada on-chain via WormGraph. O ambiente principal de liquidação usa o contrato `arkhe-verify` (Anchor) para validar essas provas.

3. **Interoperabilidade (Proveniência Agnóstica de Cadeia)**
   Em vez de substituir registros nacionais, o Arkhe conecta-se a eles. O `arkhe-c2pa-bridge` ancora manifestos C2PA na Solana (WormGraph) e no Ethereum (EAS), habilitando liquidez cross-chain mantendo liquidação eficiente.

## Estrutura do Projeto

O repositório Arkhe é estruturado como um workspace Cargo Rust contendo múltiplos crates, contratos inteligentes Solana construídos com o framework Anchor e uma aplicação web frontend.

*   **`crates/` (membros ativos do workspace em `Cargo.toml`)**: `arkhe-core`, `arkhe-provenance-mcp`, `arkhe-attestation`, `arkhe-finance` e `arkhe-boot`. Além deles, `arkhe-c2pa-bridge` reside em `crates/arkhe-c2pa-bridge` como crate isolado fora dos membros padrão do workspace. Crates ainda não implementados (`arkhe-eu-ai-act`, `arkhe-watermark-llm`, `arkhe-provenance-llm`, `arkhe-royalty-verify`, `arkhe-light-shed-detect` e a família `akg-*`) estão catalogados como `planned` em [`docs/ROADMAP_COMPONENTS.md`](docs/ROADMAP_COMPONENTS.md).
*   **`programs/`**: Contém os contratos inteligentes Solana baseados em Anchor (por exemplo, `arkhe-verify`).
*   **`frontend/`**: Uma aplicação web Vite + React + TypeScript, utilizando `vitest` para testes.
    *   **Arquitetura**: O frontend utiliza WebGPU para aceleração, com fallback para WebAssembly (por exemplo, usando `blake3-wasm-rs` ou `hash-wasm`) para operações criptográficas como hash BLAKE3 quando WebGPU não está disponível.
    *   **Implantação**: O frontend é implantado na Vercel como uma Single Page Application (SPA). Exige um arquivo `vercel.json` no diretório `frontend/` configurado com reescritas de rota para `index.html` para roteamento no lado do cliente, além de cabeçalhos COOP/COEP (`Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Embedder-Policy: require-corp`) para suporte a SharedArrayBuffer em WASM.

## Primeiros Passos

Para configurar o workspace do projeto localmente:

1.  **Pré-requisitos**: Instale Rust, Solana CLI e Anchor.
2.  **Compilar os Crates Rust**: Execute `cargo build` para compilar os crates Rust.
3.  **Compilar os Contratos Inteligentes**: Execute `anchor build` para compilar os contratos inteligentes Solana.

### Ambiente de Desenvolvimento Local

Para iniciar um nó Solana local, utilize o script fornecido:

```bash
bash scripts/start-test-validator.sh
```

Por padrão, a feature `sol_blake3` (HTW2pSyErTj4BV6KBM9NZ9VBUJVxt7sacNWcf76wtzb3) está inativa, espelhando a mainnet. Para habilitá-la explicitamente em testes, utilize a flag `--blake3`:

```bash
bash scripts/start-test-validator.sh --blake3
```
Alternativamente, você pode executar `solana-test-validator -r` com a feature gate explicitamente habilitada.

Consulte `docs/guides/quickstart.md` e `docs/guides/local-development.md` para informações mais detalhadas.

## Testes e Contribuição

Contribuições são muito bem-vindas! Siga estas diretrizes:

1.  **Formatação**: Garanta que seu código esteja devidamente formatado executando `cargo fmt`.
2.  **Testes**: Verifique se a suíte de testes passa executando `cargo test`.
    *   **Nota sobre `arkhe-c2pa-bridge`**: Este crate possui conflitos conhecidos de resolução de dependências upstream com `rasn` e `bs58` (via `c2pa` e `anchor-lang`). Ao executar testes em todo o workspace, pode exigir isolamento via `default-members` no `Cargo.toml` raiz ou teste individual via `cargo test -p arkhe-c2pa-bridge`.
3.  **Pull Requests**: Crie uma branch a partir de `main`, adicione testes para o seu código e envie seu pull request. As contribuições são feitas sob a GNU Affero General Public License version 3.
