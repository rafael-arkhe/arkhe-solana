# Pacotes Vendorizados (`vendor/`)

Este diretório armazena tarballs determinísticos de pacotes internos `@arkhe/*` cuja fonte canônica reside em `rafael-arkhe/arkhe-chain`.

## Pacotes atuais

- `arkhe-i18n-pt-br-0.1.0.tgz` — catálogos e utilitários de localização `pt-BR` (`packages/i18n-pt-br`).
- `arkhe-offline-web-policy-0.1.0.tgz` — fontes locais `@fontsource`, gerador de CSP offline e verificador CLI (`packages/offline-web-policy`).

## Fluxo de atualização (para evitar divergência entre repositórios)

1. Atualize a versão e compile o pacote em `rafael-arkhe/arkhe-chain/packages/offline-web-policy`:
   ```bash
   node packages/offline-web-policy/scripts/build.mjs
   node --test packages/offline-web-policy/tests/*.test.mjs
   cd packages/offline-web-policy && npm pack --pack-destination /tmp
   ```
2. Substitua o arquivo `vendor/arkhe-offline-web-policy-<versao>.tgz` neste repositório.
3. Atualize o caminho `file:../vendor/arkhe-offline-web-policy-<versao>.tgz` em `frontend/package.json`.
4. Regenere `frontend/package-lock.json` e execute as validações:
   ```bash
   cd frontend
   npm install
   npm run check:offline-policy
   npm run build
   ```
