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

## Segurança da Cadeia de Suprimentos em Workflows (`.github/workflows/`)

Toda edição ou criação de workflows do GitHub Actions neste repositório deve seguir as regras obrigatórias abaixo:

- **Fixação por SHA em `uses:`:** Todas as ações externas (`uses:`) devem ser fixadas em um commit SHA completo de 40 caracteres hexadecimais com comentário de versão ao final (por exemplo, `uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4`). Nunca utilize tags mutáveis (`@v4`, `@latest`) ou nomes de branch (`@main`, `@stable`).
- **Verificação de integridade SHA-256 para instaladores e binários:** Não execute scripts remotos via pipe não verificado (`curl ... | sh`) nem compile dependências a partir de `git clone` sem commit SHA fixado. Todo artefato baixado em etapas de shell deve apontar para uma versão ou commit fixado e ter seu resumo `SHA-256` validado com `sha256sum -c -` antes da execução.
- **Privilégio mínimo:** Preserve os blocos `permissions:` restritos e `persist-credentials: false` em etapas de checkout; instale binários auxiliares em `$HOME/.local/bin` (adicionando ao `$GITHUB_PATH`) sem `sudo`.
- **Atualizações automatizadas:** Mantenha `.github/dependabot.yml` configurado para o ecossistema `github-actions` para manter os SHAs atualizados com segurança.
