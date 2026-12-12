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
  --report-out ptbr-audit-report.json
```

### Como Atualizar a Linha de Base (`.github/ptbr-baseline.json`)

Ao quitar dívidas legadas (corrigir `<html lang="pt-BR">`, traduzir chaves i18n ou remover termos `pt-PT`), atualize `.github/ptbr-baseline.json` executando:

```bash
python3 ../arkhe/tools/scripts/ptbr_guard.py \
  --repo-root . \
  --glossary ../arkhe/governance/ptbr-glossary.v1.json \
  --baseline .github/ptbr-baseline.json \
  --update-baseline
```

## Guardrails de `pre-commit`

Este repositório utiliza [`pre-commit`](https://pre-commit.com/) configurado em `.pre-commit-config.yaml` e validado pelo job `pre-commit-validate` em `.github/workflows/ci.yml`.

```bash
pip install pre-commit
pre-commit install
pre-commit run --all-files
pre-commit validate-config
```

## Comandos Locais de Lint, Formatação e Testes (Paridade com `.github/workflows/ci.yml`)

### Rust (`build_and_test`)

```bash
cargo fmt --all --check
cargo clippy --workspace -- -D warnings
cargo build --locked --workspace --verbose
cargo nextest run --workspace
```

### Python e Node/TypeScript (`ptbr-hygiene` e `pt-br-localization`)

```bash
python3 tools/scripts/check_ptbr_hygiene.py
node scripts/check-pt-br-localization.mjs
```
