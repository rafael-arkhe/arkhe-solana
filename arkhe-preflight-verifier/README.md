# Descontinuado: `arkhe-preflight-verifier`

Esta cópia legada do verificador Arkhe Preflight em `rafael-arkhe/arkhe-solana` foi **descontinuada** e removida para eliminar divergência entre repositórios e garantir verificação estritamente *fail-closed* (sem assinaturas Solana fabricadas ou aprovações sintéticas).

## Verificador Canônico

O verificador oficial Arkhe Preflight v23 foi consolidado em **`rafael-arkhe/arkhe-chain`**:

- **Diretório canônico:** [`apps/preflight`](https://github.com/rafael-arkhe/arkhe-chain/tree/main/apps/preflight)
- **Execução local (a partir da raiz do repositório `arkhe-chain`):**

```bash
pnpm --filter @arkhe/preflight-ui... install
node packages/i18n-pt-br/scripts/build.mjs
pnpm dev:preflight
```

Para executar o verificador em linha de comando, utilize o script oficial `arkhe_preflight_v23.py` publicado em `arkhe-chain/apps/preflight` (ou via `/api/script/download` na interface web).
