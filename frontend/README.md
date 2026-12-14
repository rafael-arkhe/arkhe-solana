# React + TypeScript + Vite

This template provides a minimal setup to get React working in Vite with HMR and some Oxlint rules.

Currently, two official plugins are available:

- [@vitejs/plugin-react](https://github.com/vitejs/vite-plugin-react/blob/main/packages/plugin-react) uses [Oxc](https://oxc.rs)
- [@vitejs/plugin-react-swc](https://github.com/vitejs/vite-plugin-react/blob/main/packages/plugin-react-swc) uses [SWC](https://swc.rs/)

## React Compiler

The React Compiler is not enabled on this template because of its impact on dev & build performances. To add it, see [this documentation](https://react.dev/learn/react-compiler/installation).

## Expanding the Oxlint configuration

If you are developing a production application, we recommend enabling type-aware lint rules by installing `oxlint-tsgolint` and editing `.oxlintrc.json`:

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

See the [Oxlint rules documentation](https://oxc.rs/docs/guide/usage/linter/rules) for the full list of rules and categories.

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

