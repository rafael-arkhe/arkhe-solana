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

## Verificações Locais de Rust, Python e TypeScript/Node

### Rust (`build_and_test`)

Workflow de CI: job `build_and_test` em `.github/workflows/ci.yml`.

```bash
cargo build --locked --workspace --verbose
cargo nextest run --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --all --check
```

### Python (Ruff em toda a árvore e workflow reutilizável)

Workflows de CI: job `python-ruff` em `.github/workflows/python-lint.yml` (toda a árvore) e job `python-ruff` em `.github/workflows/python-ruff.yml` (fixado por SHA em `rafael-arkhe/arkhe/.github/workflows/reusable-python-ruff.yml`, com configuração canônica na raiz em `ruff.toml`, mirando Python 3.10). Os hooks `ruff-check` e `ruff-format` em `.pre-commit-config.yaml` validam todos os arquivos `.py` em stage.

```bash
pip install ruff==0.17.6
ruff check .
ruff format --check .
python3 ../arkhe/tools/scripts/ruff_diff_check.py --base origin/main --head HEAD
pre-commit validate-config
pre-commit run ruff-check --files <caminho.py>
```

### Python e TypeScript/Node (`ptbr-guard`, `pt-br-localization` e `js-lint`)

Workflows de CI: job `ptbr-guard` em `.github/workflows/ptbr-governance.yml` (fixado em `ptbr-guard-v1.3.0`), job `pt-br-localization` em `.github/workflows/ci.yml` e jobs `root-biome`, `frontend-biome` e `preflight-verifier-lint` em `.github/workflows/js-lint.yml` (fixado por SHA em `rafael-arkhe/arkhe/.github/workflows/reusable-js-lint.yml`).

Os pacotes JS/TS não-Angular (raiz e `frontend/`) são padronizados em **Biome** (`@biomejs/biome` 2.6.10) em modo estrito (`biome check --error-on-warnings .` e `biome format .`):

```bash
python3 scripts/check_pt_br_locale.py
node scripts/check-pt-br-localization.mjs

# Biome (raiz e frontend) + verificador preflight
npm run lint
npm run format:check
npm --prefix frontend run lint
npm --prefix frontend run format:check
npm --prefix arkhe-preflight-verifier run lint
```

### Frontend e Testes Anchor (`anchor_verify`)

Workflow de CI: job `anchor_verify` em `.github/workflows/ci.yml`. Executa o lint com Biome (`npm run lint`) e os testes unitários em `frontend/`, além da suíte Rust/Anchor de `arkhe-verify`.

```bash
cd frontend
npm ci
npm run lint
npm test -- --run
```
