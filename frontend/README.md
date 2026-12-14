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

## Artefatos WASM pré-compilados de `arkhe-mmr` (`src/mmr/pkg/`)

Os artefatos WebAssembly em `src/mmr/pkg/` são versionados no repositório para manter o build Node/Vite rápido sem exigir `wasm-pack` em tempo de execução. A fonte canônica de `arkhe-mmr` reside em `rafael-arkhe/arkhe` (`safe-core-monorepo/crates/arkhe-mmr`).

Para recompilar `src/mmr/pkg/` a partir do commit fixado (`b15c6cd1ab427234b3c9e12ae2cc2945a56f61c5`):

```bash
git clone https://github.com/rafael-arkhe/arkhe.git /tmp/arkhe-canonical
git -C /tmp/arkhe-canonical checkout b15c6cd1ab427234b3c9e12ae2cc2945a56f61c5
wasm-pack build \
  /tmp/arkhe-canonical/safe-core-monorepo/crates/arkhe-mmr \
  --target web \
  --out-dir "$PWD/src/mmr/pkg" \
  -- --features wasm
```

