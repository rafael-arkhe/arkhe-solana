import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build as viteBuild } from 'vite';
import { describe, expect, it } from 'vitest';

const frontendRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const indexHtml = readFileSync(resolve(frontendRoot, 'index.html'), 'utf-8');
const prototypeHtml = readFileSync(resolve(frontendRoot, 'prototipo', 'registrar.html'), 'utf-8');
const indexCss = readFileSync(resolve(frontendRoot, 'src', 'index.css'), 'utf-8');
const mainTsx = readFileSync(resolve(frontendRoot, 'src', 'main.tsx'), 'utf-8');
const tokensCss = readFileSync(
  resolve(frontendRoot, 'node_modules', '@arkhe', 'tokens', 'dist', 'tailwind-v4.css'),
  'utf-8',
);
const packageJson = JSON.parse(readFileSync(resolve(frontendRoot, 'package.json'), 'utf-8')) as {
  dependencies?: Record<string, string>;
  devDependencies?: Record<string, string>;
};
const vercelJson = JSON.parse(readFileSync(resolve(frontendRoot, 'vercel.json'), 'utf-8')) as {
  headers?: Array<{
    source: string;
    headers: Array<{ key: string; value: string }>;
  }>;
};

function parseCsp(header: string): Map<string, string[]> {
  const directives = new Map<string, string[]>();
  for (const part of header.split(';')) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const [name, ...values] = trimmed.split(/\s+/);
    directives.set(name.toLowerCase(), values);
  }
  return directives;
}

describe('arkhe-solana frontend offline assets, typography, and CSP guardrails', () => {
  it('blocks external font CDNs and remote <link> tags in HTML and CSS', () => {
    for (const html of [indexHtml, prototypeHtml]) {
      expect(html).not.toMatch(/fonts\.googleapis\.com/i);
      expect(html).not.toMatch(/fonts\.gstatic\.com/i);
      expect(html).not.toMatch(/<link\b[^>]*\bhref\s*=\s*["']https?:\/\//i);
    }

    expect(indexCss).not.toMatch(/fonts\.googleapis\.com/i);
    expect(indexCss).not.toMatch(/fonts\.gstatic\.com/i);
    expect(mainTsx).toMatch(/import\s+['"]@arkhe\/offline-web-policy\/fonts\/solana\.css['"];/);
  });

  it('removes @vercel/analytics from dependencies and runtime entrypoint', () => {
    expect(packageJson.dependencies?.['@vercel/analytics']).toBeUndefined();
    expect(packageJson.devDependencies?.['@vercel/analytics']).toBeUndefined();
    expect(mainTsx).not.toMatch(/@vercel\/analytics/i);
    expect(mainTsx).not.toMatch(/<Analytics\b/);

    expect(packageJson.dependencies?.['@arkhe/offline-web-policy']).toBeDefined();
  });

  it('maps Tailwind body font tokens to bundled Inter with system fallbacks rather than Geist', () => {
    expect(indexCss).not.toMatch(/\bGeist\b/);
    expect(tokensCss).not.toMatch(/\bGeist\b/);
    expect(indexCss).toMatch(/@import\s+["']@fontsource-variable\/inter["'];/);
    expect(indexCss).toMatch(/@import\s+["']@arkhe\/tokens\/tailwind-v4\.css["'];/);
    for (const token of ['body-sm', 'body-md', 'body-lg']) {
      const pattern = new RegExp(`--font-${token}\\s*:\\s*var\\(--arkhe-font-sans\\);`);
      expect(indexCss).toMatch(pattern);
    }
    expect(tokensCss).toMatch(
      /--font-sans\s*:\s*[^;]*"Inter Variable"[^;]*"Inter"[^;]*system-ui[^;]*-apple-system[^;]*sans-serif/,
    );
  });

  it('configures strict Content-Security-Policy headers in vercel.json', () => {
    const rootHeaderRule = vercelJson.headers?.find((rule) => rule.source === '/(.*)');
    expect(rootHeaderRule).toBeDefined();

    const cspEntry = rootHeaderRule?.headers.find(
      (header) => header.key.toLowerCase() === 'content-security-policy',
    );
    expect(cspEntry?.value).toBeTruthy();

    const csp = cspEntry!.value;
    expect(csp).not.toMatch(
      /fonts\.googleapis\.com|fonts\.gstatic\.com|vitals\.vercel-insights\.com/i,
    );
    const directives = parseCsp(csp);
    expect(directives.get('default-src')).toEqual(["'self'"]);
    expect(directives.get('font-src')).toEqual(["'self'"]);
    expect(directives.get('script-src')).toEqual(
      expect.arrayContaining(["'self'", "'wasm-unsafe-eval'"]),
    );
    expect(directives.get('style-src')).toEqual(
      expect.arrayContaining(["'self'", "'unsafe-inline'"]),
    );
    expect(directives.get('connect-src')).toEqual(
      expect.arrayContaining([
        "'self'",
        'http://127.0.0.1:*',
        'http://localhost:*',
        'https://api.devnet.solana.com',
      ]),
    );
  });

  it('isolates WASM crypto, Anchor IDL, Solana vendor, and secondary routes out of the initial entry chunk', async () => {
    const distDir = resolve(frontendRoot, 'dist');
    const distIndexHtmlPath = resolve(distDir, 'index.html');
    if (!existsSync(distIndexHtmlPath)) {
      await viteBuild({
        root: frontendRoot,
        configFile: resolve(frontendRoot, 'vite.config.ts'),
        logLevel: 'silent',
      });
    }

    const builtHtml = readFileSync(distIndexHtmlPath, 'utf-8');
    const entryMatch = builtHtml.match(
      /<script\b[^>]*type=["']module["'][^>]*src=["']\/?(assets\/index-[^"']+\.js)["']/i,
    );
    expect(entryMatch?.[1]).toBeTruthy();

    // Initial HTML must not modulepreload on-demand WASM or Anchor IDL chunks
    expect(builtHtml).not.toMatch(/href=["'][^"']*wasm-crypto[^"']*["']/i);
    expect(builtHtml).not.toMatch(/href=["'][^"']*anchor-idl[^"']*["']/i);

    const entryChunkCode = readFileSync(resolve(distDir, entryMatch![1]), 'utf-8');

    // Entry chunk must not statically import wasm-crypto or anchor-idl chunks
    const staticImports = [
      ...entryChunkCode.matchAll(/import\s*[^;]*?\s*from\s*["']([^"']+)["']/g),
    ].map((match) => match[1]);
    for (const importedPath of staticImports) {
      expect(importedPath).not.toMatch(/wasm-crypto|anchor-idl/i);
    }

    // Entry chunk must not inline @arkhe/mmr-wasm or blake3-wasm-rs binaries/wrappers
    expect(entryChunkCode).not.toMatch(
      /@arkhe\/mmr-wasm|arkhe_mmr_bg|blake3-wasm-rs|blake3_wasm_rs_bg/i,
    );

    // On-demand vendor/crypto/IDL and lazy route chunks must be emitted separately
    const assetFiles = readdirSync(resolve(distDir, 'assets'));
    for (const expectedPrefix of [
      'wasm-crypto-',
      'anchor-idl-',
      'solana-vendor-',
      'FullstackArchitecture-',
      'ProvenanceWormgraph-',
      'RoyaltiesSolanaBlinks-',
      'WorkRegistrationC2Pa-',
      'WebGPUBenchmarkPage-',
    ]) {
      expect(
        assetFiles.some((file) => file.startsWith(expectedPrefix) && file.endsWith('.js')),
      ).toBe(true);
    }
  });
});
