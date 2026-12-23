# AGENTS.md

Diretrizes operacionais para agentes e contribuidores no repositório `rafael-arkhe/arkhe-solana`.

## Política Linguística `pt-BR` e Glossário Canônico

Este repositório consome a política linguística `pt-BR` centralizada em [`rafael-arkhe/arkhe`](https://github.com/rafael-arkhe/arkhe), sem duplicar scripts de validação:

- **Glossário versionado (fonte única):** [`governance/ptbr-glossary.v1.json`](https://github.com/rafael-arkhe/arkhe/blob/main/governance/ptbr-glossary.v1.json)
- **Referência legível:** [`docs/GLOSSARIO-PT-BR.md`](https://github.com/rafael-arkhe/arkhe/blob/main/docs/GLOSSARIO-PT-BR.md)
- **Workflow chamador em CI:** `.github/workflows/ptbr-governance.yml` (fixado por SHA em `rafael-arkhe/arkhe/.github/workflows/reusable-ptbr-guard.yml`)
- **Linha de base local:** `.github/ptbr-baseline.json`

### Execução Local do Validador `pt-BR`

Com um clone local de `rafael-arkhe/arkhe` ao lado deste repositório (por exemplo em `../arkhe`):

```bash
python3 ../arkhe/tools/scripts/ptbr_guard.py \
  --repo-root . \
  --glossary ../arkhe/governance/ptbr-glossary.v1.json \
  --baseline .github/ptbr-baseline.json \
  --exclude-paths "docs/en" \
  --report-out ptbr-audit-report.json
```

### Como Atualizar a Linha de Base (`.github/ptbr-baseline.json`)

Ao quitar dívidas legadas (corrigir `<html lang="pt-BR">`, traduzir chaves i18n ou remover termos `pt-PT`), atualize `.github/ptbr-baseline.json` executando:

```bash
python3 ../arkhe/tools/scripts/ptbr_guard.py \
  --repo-root . \
  --glossary ../arkhe/governance/ptbr-glossary.v1.json \
  --baseline .github/ptbr-baseline.json \
  --exclude-paths "docs/en" \
  --update-baseline
```

## Guarda de Permissões Mínimas em Workflows (`.github/workflows/`)

Todos os workflows do GitHub Actions devem declarar `permissions: { contents: read }` no nível superior e restringir escopos de escrita apenas a jobs dedicados que não executam em `pull_request`.

Com um clone local de `rafael-arkhe/arkhe` ao lado deste repositório (por exemplo em `../arkhe`), execute localmente antes de abrir um pull request:

```bash
python3 ../arkhe/tools/scripts/workflow_permissions_guard.py --repo-root .
```

Workflow de CI: `.github/workflows/workflow-permissions-guard.yml` (fixado por SHA em `rafael-arkhe/arkhe/.github/workflows/reusable-workflow-permissions-guard.yml`).

## Validação Local de Workflows (`.github/workflows/**`)

Workflow de CI: `.github/workflows/workflow-lint.yml` (fixado por SHA em `rafael-arkhe/arkhe/.github/workflows/reusable-workflow-guard.yml`).

Com um clone local de `rafael-arkhe/arkhe` ao lado deste repositório (por exemplo em `../arkhe`) e `actionlint`, `shellcheck` e `pyyaml` instalados, execute na raiz do repositório antes de abrir um pull request que altere `.github/workflows/**`:

```bash
python3 ../arkhe/tools/scripts/validate_workflows.py \
  --repo-root . \
  --baseline .github/workflow-lint-baseline.json \
  --require-actionlint \
  --strict-files .github/workflows/<arquivo-modificado>.yml
```

## Guardrails de `pre-commit` e Auditoria Centralizada

Este repositório consome o hub centralizado de guardrails em `rafael-arkhe/arkhe` por meio do workflow `.github/workflows/guardrail-audit.yml` (job `guardrail-audit`), que valida `.pre-commit-config.yaml`, a fixação por commit SHA de 40 caracteres e as referências de jobs em `AGENTS.md`.

```bash
pip install pre-commit
pre-commit install
pre-commit run --all-files
```

## Pipeline Local Canônico (`make pipeline-local`)

O `Makefile` na raiz expõe o pipeline local padronizado de 7 estágios (estágios `1–6` locais + `pipeline-local`, com execução fail-closed; o estágio `7` — `deploy` — permanece estritamente remoto):

```bash
make pipeline-local
# Ou execute estágios individuais:
make validate
make compile
make test
make package
make verify
make install
```

- `validate`: guardas de higiene/workspace/i18n (`check_zero_byte_files.py`, `check_repo_hygiene.py`, `check_single_workspace.py`, `check_cargo_workspace_ci_coverage.py`, `check_pt_br_locale.py`, `check_docs_i18n_parity.py --mode strict`, `scripts/check-pt-br-localization.mjs`), Ruff (`ruff check .`, `ruff format --check .`), Rust (`cargo fmt --all --check`, `cargo clippy --workspace --locked -- -D warnings`) e JS/TS (`npm run lint`, `npm --prefix frontend run lint`, `npm --prefix frontend run typecheck`, `npm --prefix arkhe-preflight-verifier run lint`).
- `compile`: `cargo build --locked --workspace` e `npm --prefix frontend run build`.
- `test`: `cargo nextest run --locked --workspace` (com fallback para `cargo test --locked --workspace`), testes Rust de `programs/arkhe-verify`, `python3 -m unittest tools/scripts/test_check_repo_hygiene.py -v` e `npm --prefix frontend test -- --run`.
- `package`: `cargo build --release --locked -p arkhe-attestation -p arkhe-provenance-mcp`.
- `verify`: golden vectors (`arkhe-attestation`, `federated_conformance`, `arkhe-solana-billing`, `programs/arkhe-verify`) e validadores do hub quando `../arkhe` estiver presente.
- `install`: `cargo fetch --locked` e verificação de integridade dos lockfiles (`Cargo.lock`, `yarn.lock`, `uv.lock`).

## Verificações Locais de Rust, Python e TypeScript/Node

### Rust (`build_and_test`)

Workflow de CI: job `build_and_test` em `.github/workflows/ci.yml`.

```bash
cargo build --locked --workspace --verbose
cargo nextest run --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --all --check
```

### Python (Ruff em toda a árvore)

Workflow de CI: job `python-ruff` em `.github/workflows/python-lint.yml` (toda a árvore, com configuração canônica na raiz em `ruff.toml`, mirando Python 3.10). Os hooks `ruff-check` e `ruff-format` em `.pre-commit-config.yaml` validam todos os arquivos `.py` em stage.

```bash
pip install ruff==0.17.6
ruff check .
ruff format --check .
pre-commit validate-config
pre-commit run ruff-check --files <caminho.py>
```

### Python e TypeScript/Node (`ptbr-guard`, `pt-br-localization`, `js-ts-lint` e `frontend-build`)

Workflows de CI: job `ptbr-guard` em `.github/workflows/ptbr-governance.yml` (fixado em `ptbr-guard-v1.3.0`), jobs `pt-br-localization`, `js-ts-lint` e `frontend-build` em `.github/workflows/ci.yml`, e jobs `root-biome`, `frontend-biome` e `preflight-verifier-lint` em `.github/workflows/js-lint.yml`. Os hooks locais `root-biome`, `frontend-biome`, `frontend-typecheck` e `preflight-verifier-lint` em `.pre-commit-config.yaml` executam as mesmas verificações JS/TS (`Biome` e `typecheck` TypeScript) por caminho.

```bash
python3 scripts/check_pt_br_locale.py
python3 scripts/check_cargo_workspace_ci_coverage.py --repo-root .
python3 scripts/check_docs_i18n_parity.py --mode strict
python3 tools/scripts/check_repo_hygiene.py
python3 tools/scripts/check_single_workspace.py --repo-root .
python3 tools/scripts/check_zero_byte_files.py
node scripts/check-pt-br-localization.mjs

# Lint e formatação Biome na raiz (tests/, frontend/, bridge/, sdk/)
NODE_AUTH_TOKEN="" yarn install --frozen-lockfile
npm run lint
npm run format:check
# Para formatar automaticamente arquivos com drift:
npm run lint:fix

# Lint (Biome) e verificação de tipos (TypeScript) do frontend
NODE_AUTH_TOKEN="" npm --prefix frontend ci
npm --prefix frontend run lint
npm --prefix frontend run typecheck

# Lint do arkhe-preflight-verifier (canonical-ref.mjs --check)
cd arkhe-preflight-verifier && npm ci && npm run lint
```

### Frontend e Verificação Anchor (`frontend-build` e `anchor_verify`)

Workflows de CI: jobs `frontend-build` e `anchor_verify` em `.github/workflows/ci.yml` e job `frontend-biome` em `.github/workflows/js-lint.yml`. Executam o linter/formatador `Biome`, a verificação de tipos TypeScript (`npm --prefix frontend run typecheck`), o build e os testes unitários em `frontend/`.

```bash
cd frontend
npm ci
npm run lint
npm run typecheck
npm run build
npm test -- --run
```

Para executar diretamente a partir da raiz do repositório (paridade com `.pre-commit-config.yaml`):

```bash
npm --prefix frontend run lint
npm --prefix frontend run typecheck
```
