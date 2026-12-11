# Contributing to Arkhe

We love your input! We want to make contributing to Arkhe as easy and transparent as possible.

## Pull Requests

1. Fork the repository and create your branch from `main`.
2. If you've added code that should be tested, add tests.
3. Ensure the test suite passes by running `cargo test`.
4. Make sure your code is properly formatted by running `cargo fmt`.
5. Submit your pull request!

## Any contributions you make will be under the GNU Affero General Public License version 3
In short, when you submit code changes, your contributions are understood to be under the same AGPLv3 that covers the project. Feel free to contact the maintainers if that's a concern.

## Política Linguística `pt-BR` e Glossário Canônico

Interfaces HTML (`<html lang="pt-BR">`), catálogos i18n e documentação em português seguem o glossário canônico centralizado em `rafael-arkhe/arkhe`:

- **Glossário versionado (JSON):** [`governance/ptbr-glossary.v1.json`](https://github.com/rafael-arkhe/arkhe/blob/main/governance/ptbr-glossary.v1.json)
- **Referência legível:** [`docs/GLOSSARIO-PT-BR.md`](https://github.com/rafael-arkhe/arkhe/blob/main/docs/GLOSSARIO-PT-BR.md)
- **Workflow em CI:** `.github/workflows/ptbr-governance.yml`

### Execução Local do Validador e Atualização da Linha de Base

Com `rafael-arkhe/arkhe` clonado em `../arkhe`:

```bash
python3 ../arkhe/tools/scripts/ptbr_guard.py \
  --repo-root . \
  --glossary ../arkhe/governance/ptbr-glossary.v1.json \
  --baseline .github/ptbr-baseline.json
```

Ao quitar dívidas legadas listadas em `.github/ptbr-baseline.json`, atualize a linha de base com `--update-baseline` e inclua o arquivo atualizado no pull request:

```bash
python3 ../arkhe/tools/scripts/ptbr_guard.py \
  --repo-root . \
  --glossary ../arkhe/governance/ptbr-glossary.v1.json \
  --baseline .github/ptbr-baseline.json \
  --update-baseline
```

