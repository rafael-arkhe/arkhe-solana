# React + TypeScript + Vite

Este modelo fornece uma configuração mínima para executar React no Vite com HMR e algumas regras do Oxlint.

Atualmente, dois plugins oficiais estão disponíveis:

- [@vitejs/plugin-react](https://github.com/vitejs/vite-plugin-react/blob/main/packages/plugin-react) utiliza [Oxc](https://oxc.rs)
- [@vitejs/plugin-react-swc](https://github.com/vitejs/vite-plugin-react/blob/main/packages/plugin-react-swc) utiliza [SWC](https://swc.rs/)

## React Compiler

O React Compiler não está habilitado neste modelo devido ao seu impacto no desempenho de desenvolvimento e build. Para adicioná-lo, consulte [esta documentação](https://react.dev/learn/react-compiler/installation).

## Expandindo a configuração do Oxlint

Se você estiver desenvolvendo uma aplicação de produção, recomendamos habilitar regras de lint sensíveis a tipos instalando `oxlint-tsgolint` e editando `.oxlintrc.json`:

```json
{
  "$schema": "./node_modules/oxlint/configuration_schema.json",
  "plugins": ["react", "typescript", "oxc"],
  "options": {
    "typeAware": true
  },
  "rules": {
    "react/rules-of-hooks": "error",
    "react/only-export-components": ["warn", { "allowConstantExport": true }]
  }
}
```

Consulte a [documentação de regras do Oxlint](https://oxc.rs/docs/guide/usage/linter/rules) para a lista completa de regras e categorias.

## Pacote WASM versionado `@arkhe/mmr-wasm` (`../vendor/arkhe-mmr-wasm-0.3.0.tgz`)

Os artefatos WebAssembly de `arkhe-mmr` são consumidos via o pacote versionado `@arkhe/mmr-wasm` (tarball `../vendor/arkhe-mmr-wasm-0.3.0.tgz` declarado em `package.json`), mantendo o build Node/Vite rápido sem exigir `wasm-pack` em tempo de execução. A fonte canônica de `arkhe-mmr` reside em `rafael-arkhe/arkhe` (`safe-core-monorepo/crates/arkhe-mmr`).

Para reconstruir o pacote `@arkhe/mmr-wasm` a partir do commit fixado (`f7652ad735218d38e2cc32b5612381c223e03983`):

```bash
git clone https://github.com/rafael-arkhe/arkhe.git /tmp/arkhe-canonical
git -C /tmp/arkhe-canonical checkout f7652ad735218d38e2cc32b5612381c223e03983
wasm-pack build \
  /tmp/arkhe-canonical/safe-core-monorepo/crates/arkhe-mmr \
  --target web \
  --out-name arkhe_mmr \
  --out-dir /tmp/arkhe-mmr-wasm-pkg \
  -- --no-default-features --features wasm
```
