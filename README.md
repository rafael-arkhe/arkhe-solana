> [!WARNING]
> **Repositório consolidado e em processo de arquivamento (somente leitura):**
> Este repositório foi consolidado no monorepo Cargo unificado [**`rafael-arkhe/arkhe-chain`**](https://github.com/rafael-arkhe/arkhe-chain) preservando o histórico Git. Todo desenvolvimento ativo continua lá:
> - Camada Solana (`crates/`, `programs/`, `frontend/`, `bridge/`) → [`solana/`](https://github.com/rafael-arkhe/arkhe-chain/tree/main/solana)
> - Crate de faturamento renomeada de `arkhe-core` para `arkhe-solana-billing` em [`solana/crates/arkhe-solana-billing/`](https://github.com/rafael-arkhe/arkhe-chain/tree/main/solana/crates/arkhe-solana-billing) (licença `AGPL-3.0-only` preservada)
> - Programa Anchor `arkhe-verify` → [`solana/programs/arkhe-verify/`](https://github.com/rafael-arkhe/arkhe-chain/tree/main/solana/programs/arkhe-verify)
>
> Após o merge da consolidação, este repositório deve ser arquivado em modo somente leitura.

# Arkhe

Idioma: Português (canônico) | [English](docs/en/README.md)

Arkhe é uma arquitetura blockchain híbrida para proveniência de IA e micropagamentos de royalties. Ela alinha uma arquitetura técnica complexa (proveniência, IA e blockchain) às realidades jurídicas e financeiras de dezenas de países. A arquitetura do projeto utiliza um modelo blockchain híbrido: Solana para execução e liquidação (usando Pay.sh/x402) e Ethereum (EVM) para liquidez e atestação (EAS).

## Três Pilares do Arkhe

1. **Padrões Internacionais (C2PA e Convenção de Berna)**
   O Arkhe posiciona-se como uma camada de conformidade e liquidação sobre frameworks consolidados. Utilizando C2PA (ISO 22144), trata proveniência legível por máquina. Para atender aos requisitos do Artigo 50 do EU AI Act com relatórios de conformidade auditáveis ancorados on-chain, o roadmap prevê a crate planejada (`planned`) `arkhe-eu-ai-act` (consulte [`docs/ROADMAP_COMPONENTS.md`](docs/ROADMAP_COMPONENTS.md)).

2. **Infraestrutura de Micropagamentos (Solana)**
   Utilizando Solana para transações em menos de um segundo e taxas de fração de centavo, o Arkhe integra-se aos protocolos Pay.sh (Google Cloud), x402 e MPP. Os royalties são liquidados atomicamente apenas quando uma prova de inclusão válida é verificada on-chain via `WormGraph`. O ambiente principal de liquidação usa o contrato `arkhe-verify` (Anchor) para validar essas provas.

3. **Interoperabilidade (Proveniência Agnóstica de Blockchain)**
   Em vez de substituir registros nacionais, o Arkhe conecta-se a eles. A crate `arkhe-c2pa-bridge` ancora manifestos C2PA na Solana (`WormGraph`) e no Ethereum (EAS), habilitando liquidez cross-chain enquanto mantém liquidação eficiente.

## Estrutura do Projeto

O repositório Arkhe está estruturado como um workspace Rust Cargo contendo múltiplas crates, contratos inteligentes Solana construídos com o framework Anchor e uma aplicação web frontend.

*   **`crates/` (membros ativos do workspace em `Cargo.toml`)**: `arkhe-core`, `arkhe-provenance-mcp`, `arkhe-attestation`, `arkhe-finance` e `arkhe-boot`. Além delas, `arkhe-c2pa-bridge` reside em `crates/arkhe-c2pa-bridge` como crate isolada fora dos membros padrão do workspace. Crates ainda não implementadas (`arkhe-eu-ai-act`, `arkhe-watermark-llm`, `arkhe-provenance-llm`, `arkhe-royalty-verify`, `arkhe-light-shed-detect` e a família `akg-*`) estão catalogadas como `planned` em [`docs/ROADMAP_COMPONENTS.md`](docs/ROADMAP_COMPONENTS.md).
*   **`programs/`**: Contém os contratos inteligentes Solana baseados em Anchor (por exemplo, `arkhe-verify`).
*   **`frontend/`**: Aplicação web Vite + React + TypeScript, utilizando `vitest` para testes.
    *   **Arquitetura**: O frontend utiliza WebGPU para aceleração, com fallback para WebAssembly (por exemplo, usando `blake3-wasm-rs` ou `hash-wasm`) para operações criptográficas como hashing BLAKE3 quando WebGPU não está disponível.
    *   **Implantação**: O frontend é implantado na Vercel como uma Single Page Application (SPA). Ele requer um arquivo `vercel.json` no diretório `frontend/` configurado com reescritas de rota para `index.html` (roteamento no lado do cliente) e cabeçalhos COOP/COEP (`Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Embedder-Policy: require-corp`) para suporte a `SharedArrayBuffer` em WASM.

## Primeiros Passos

Para configurar o workspace do projeto localmente:

1.  **Pré-requisitos**: Instale Rust, Solana CLI e Anchor.
2.  **Compilar Crates Rust**: Execute `cargo build` para compilar as crates Rust.
3.  **Compilar Contratos Inteligentes**: Execute `anchor build` para compilar os contratos inteligentes Solana.

### Ambiente de Desenvolvimento Local

Para iniciar um nó Solana local, utilize o script fornecido:

```bash
bash scripts/start-test-validator.sh
```

Por padrão, a feature `sol_blake3` (HTW2pSyErTj4BV6KBM9NZ9VBUJVxt7sacNWcf76wtzb3) fica inativa, espelhando a mainnet. Para habilitá-la explicitamente em testes, utilize a flag `--blake3`:

```bash
bash scripts/start-test-validator.sh --blake3
```
Alternativamente, você pode executar `solana-test-validator -r` com o feature gate explicitamente habilitado.

Consulte [`docs/README.md`](docs/README.md), [`docs/guides/quickstart.md`](docs/guides/quickstart.md) e [`docs/guides/local-development.md`](docs/guides/local-development.md) para informações mais detalhadas.

## Testes e Contribuições

Contribuições são bem-vindas! Siga estas diretrizes:

1.  **Formatação**: Garanta que seu código esteja devidamente formatado executando `cargo fmt`.
2.  **Testes**: Verifique se a suíte de testes passa executando `cargo test`.
    *   **Nota sobre `arkhe-c2pa-bridge`**: Esta crate possui conflitos conhecidos de resolução de dependências upstream com `rasn` e `bs58` (via `c2pa` e `anchor-lang`). Ao executar testes em todo o workspace, pode ser necessário isolá-la via `default-members` no `Cargo.toml` raiz ou testá-la individualmente via `cargo test -p arkhe-c2pa-bridge`.
3.  **Pull Requests**: Crie uma branch a partir de `main`, adicione testes para o seu código e envie seu pull request. As contribuições são realizadas sob a GNU Affero General Public License versão 3.
