import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

const frontendRoot = resolve(import.meta.dirname, '..');
const indexHtml = readFileSync(resolve(frontendRoot, 'index.html'), 'utf-8');
const prototypeHtml = readFileSync(resolve(frontendRoot, 'prototipo', 'registrar.html'), 'utf-8');
const indexCss = readFileSync(resolve(frontendRoot, 'src', 'index.css'), 'utf-8');
const prototypeCss = readFileSync(resolve(frontendRoot, 'prototipo', 'style.css'), 'utf-8');
const tailwindConfig = readFileSync(resolve(frontendRoot, 'tailwind.config.js'), 'utf-8');
const mainTsx = readFileSync(resolve(frontendRoot, 'src', 'main.tsx'), 'utf-8');
const packageJson = readFileSync(resolve(frontendRoot, 'package.json'), 'utf-8');
const vercelJson = JSON.parse(
  readFileSync(resolve(frontendRoot, 'vercel.json'), 'utf-8')
) as {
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

describe('offline assets, system fonts, and CSP policy', () => {
  it('blocks external font CDNs and remote link/import tags across HTML and CSS', () => {
    for (const html of [indexHtml, prototypeHtml]) {
      expect(html).not.toMatch(/fonts\.googleapis\.com/i);
      expect(html).not.toMatch(/fonts\.gstatic\.com/i);
      expect(html).not.toMatch(/<link\b[^>]*\bhref\s*=\s*["']https?:\/\//i);
    }

    for (const css of [indexCss, prototypeCss]) {
      expect(css).not.toMatch(/fonts\.googleapis\.com/i);
      expect(css).not.toMatch(/fonts\.gstatic\.com/i);
      expect(css).not.toMatch(/@import\s+(?:url\()?["']?https?:\/\//i);
    }
  });

  it('removes analytics packages and unloaded Geist font tokens', () => {
    expect(packageJson).not.toMatch(/@vercel\/analytics/i);
    expect(mainTsx).not.toMatch(/@vercel\/analytics/i);
    expect(mainTsx).not.toMatch(/<Analytics\b/);
    expect(tailwindConfig).not.toMatch(/\bGeist\b/);
  });

  it('configures strict Content-Security-Policy headers in vercel.json', () => {
    const cspHeader = vercelJson.headers
      ?.flatMap((rule) => rule.headers)
      .find((header) => header.key.toLowerCase() === 'content-security-policy')?.value;

    expect(cspHeader, 'Expected Content-Security-Policy header in vercel.json').toBeTruthy();
    expect(cspHeader).not.toMatch(/fonts\.googleapis\.com|fonts\.gstatic\.com/i);

    const directives = parseCsp(cspHeader!);
    expect(directives.get('default-src')).toEqual(["'self'"]);
    expect(directives.get('font-src')).toEqual(["'none'"]);
    expect(directives.get('script-src')).toEqual(["'self'", "'wasm-unsafe-eval'"]);
    expect(directives.get('style-src')).toEqual(["'self'", "'unsafe-inline'"]);

    const connectSrc = directives.get('connect-src') ?? [];
    expect(connectSrc).toContain("'self'");
    expect(connectSrc).toContain('https://api.devnet.solana.com');
    expect(connectSrc).toContain('http://127.0.0.1:8899');
  });
});
