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
