import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const frontendRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const srcRoot = resolve(frontendRoot, 'src');

function collectCssFiles(dir: string): string[] {
  const results: string[] = [];
  for (const entry of readdirSync(dir)) {
    const fullPath = join(dir, entry);
    const stat = statSync(fullPath);
    if (stat.isDirectory()) {
      results.push(...collectCssFiles(fullPath));
    } else if (entry.endsWith('.css')) {
      results.push(fullPath);
    }
  }
  return results;
}

describe('CSS token import guardrail', () => {
  it('forbids importing @arkhe/ui/theme.css in frontend stylesheets', () => {
    const cssFiles = collectCssFiles(srcRoot);
    expect(cssFiles.length).toBeGreaterThan(0);

    for (const cssFile of cssFiles) {
      const contents = readFileSync(cssFile, 'utf-8');
      expect(contents, `${cssFile} must not import @arkhe/ui/theme.css`).not.toMatch(
        /@import\s+["']@arkhe\/ui\/theme\.css["']/,
      );
    }
  });

  it('imports canonical @arkhe/tokens/tailwind-v4.css in src/index.css', () => {
    const indexCss = readFileSync(resolve(srcRoot, 'index.css'), 'utf-8');
    expect(indexCss).toMatch(/@import\s+["']@arkhe\/tokens\/tailwind-v4\.css["'];/);
  });
});
