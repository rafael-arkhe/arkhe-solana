import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'

const REMOTE_FONT_IMPORT_RE =
  /@import\s+url\(\s*['"]?https?:\/\/fonts\.(?:googleapis|gstatic)\.com[^)]*['"]?\s*\)\s*;?/gi

function stripRemoteFontImports(): Plugin {
  return {
    name: 'strip-remote-font-imports',
    enforce: 'pre',
    transform(code, id) {
      if (!id.endsWith('.css') || !REMOTE_FONT_IMPORT_RE.test(code)) {
        return null
      }
      REMOTE_FONT_IMPORT_RE.lastIndex = 0
      return {
        code: code.replace(REMOTE_FONT_IMPORT_RE, ''),
        map: null,
      }
    },
  }
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [stripRemoteFontImports(), react()],
  build: {
    assetsInlineLimit: (filePath) =>
      filePath.endsWith('.woff2') || filePath.endsWith('.woff') ? false : undefined,
  },
})
