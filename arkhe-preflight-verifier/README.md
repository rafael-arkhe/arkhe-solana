# `arkhe-preflight-verifier` (Descontinuado — Consumidor Canônico)

Esta cópia legada do verificador **Arkhe Preflight** em `rafael-arkhe/arkhe-solana` foi **descontinuada** e removida para eliminar divergências de código, testes e localização, garantindo verificação estritamente *fail-closed* (sem assinaturas Solana fabricadas ou aprovações sintéticas).

## Verificador Canônico

O código-fonte oficial do **Arkhe Preflight v23** (incluindo `solana-transaction.ts`, `solana-web3.service.spec.ts`, `solana-api.ts` e os scripts Python `arkhe_preflight_v21.py` / `arkhe_preflight_v23.py`) foi consolidado em:

- **Repositório canônico:** `rafael-arkhe/arkhe-chain`
- **Caminho canônico:** [`apps/preflight`](https://github.com/rafael-arkhe/arkhe-chain/tree/main/apps/preflight)
- **Pacote canônico:** `@arkhe/preflight-ui`
- **Catálogo de i18n (`pt-BR`):** `@arkhe/i18n-pt-br/catalogs/preflight`

### Execução local (a partir da raiz de `rafael-arkhe/arkhe-chain`)

```bash
pnpm --filter @arkhe/preflight-ui... install
node packages/i18n-pt-br/scripts/build.mjs
pnpm dev:preflight
```

Para executar o verificador em linha de comando, utilize o script oficial `arkhe_preflight_v23.py` publicado em `arkhe-chain/apps/preflight` (ou via `/api/script/download` na interface web).
