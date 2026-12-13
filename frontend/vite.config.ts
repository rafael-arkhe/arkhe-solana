import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'

function stripRemoteFontImports(): Plugin {
  return {
    name: 'strip-remote-font-imports',
    transform(code, id) {
      if (id.endsWith('.css') && /fonts\.googleapis\.com|fonts\.gstatic\.com/i.test(code)) {
        return {
          code: code
            .replace(
              /@import\s+(?:url\(\s*["']https?:\/\/fonts\.(?:googleapis|gstatic)\.com[^"']*["']\s*\)|["']https?:\/\/fonts\.(?:googleapis|gstatic)\.com[^"']*["'])\s*;\s*/gi,
              ''
            )
            .replace(
              /'DM Sans',\s*'Roboto',\s*'Helvetica Neue',\s*Helvetica,\s*Arial,\s*sans-serif/g,
              "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif"
            ),
          map: null,
        }
      }
      return null
    },
  }
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [stripRemoteFontImports(), react()],
})
