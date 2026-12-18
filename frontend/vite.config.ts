import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';

/**
 * Remove diretivas `@import url(...)` de CDNs de fontes remotas embutidas por
 * dependências de terceiros (ex.: `@solana/wallet-adapter-react-ui/styles.css`),
 * preservando CSP estrita (`font-src 'self'`) e zero requisições externas.
 */
function stripRemoteFontImports(): Plugin {
  const remoteFontImportRe =
    /@import\s+(?:url\(\s*["']?https?:\/\/(?:fonts\.googleapis\.com|fonts\.gstatic\.com)[^)]*\)|["']https?:\/\/(?:fonts\.googleapis\.com|fonts\.gstatic\.com)[^"']*["'])\s*;\s*/gi;
  return {
    name: 'arkhe-strip-remote-font-imports',
    enforce: 'pre',
    transform(code, id) {
      if (!id.endsWith('.css')) {
        return null;
      }
      const next = code.replace(remoteFontImportRe, '');
      if (next === code) {
        return null;
      }
      return {
        code: next,
        map: null,
      };
    },
  };
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [stripRemoteFontImports(), react(), tailwindcss()],
  build: {
    assetsInlineLimit: 0,
    rollupOptions: {
      output: {
        manualChunks(id) {
          const normalizedId = id.replace(/\\/g, '/');
          if (normalizedId.includes('vite/preload-helper')) {
            return 'vite-preload';
          }
          if (
            normalizedId.includes('/@arkhe/mmr-wasm/') ||
            normalizedId.includes('/blake3-wasm-rs/') ||
            normalizedId.includes('/src/mmr/verifier') ||
            normalizedId.includes('/src/gpu/hash')
          ) {
            return 'wasm-crypto';
          }
          if (normalizedId.includes('/src/anchor/arkhe_verify')) {
            return 'anchor-idl';
          }
          if (normalizedId.includes('/node_modules/@solana/')) {
            return 'solana-vendor';
          }
          return undefined;
        },
      },
    },
  },
});
