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

## Auditoria de Cadeia de Suprimentos de CI (`.github/workflows/**`)

Todas as referências externas `uses:` em `.github/workflows/**` devem estar fixadas em SHAs de commit de 40 caracteres hexadecimais, sem pipes remotos não verificados (`curl | sh`) nem `git clone` não fixado em etapas shell.

Workflow de CI: `.github/workflows/ci-supply-chain-guard.yml` (fixado por SHA em `rafael-arkhe/arkhe/.github/workflows/reusable-ci-supply-chain-guard.yml`).

Com um clone local de `rafael-arkhe/arkhe` ao lado deste repositório (por exemplo em `../arkhe`), execute na raiz do repositório:

```bash
python3 ../arkhe/tools/scripts/ci_supply_chain_guard.py --repo-root .
zizmor --offline .github/workflows
```
