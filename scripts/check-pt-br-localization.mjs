#!/usr/bin/env node
/**
 * CI guardrail for pt-BR localization across arkhe-solana web surfaces:
 * 1. Rejects `<html lang="en">` in active web app HTML files.
 * 2. Rejects European Portuguese (pt-PT) terms in active UI source files.
 */
import fs from 'node:fs';
import path from 'node:path';

const ROOT = process.cwd();

const HTML_LANG_TARGETS = [
  'frontend/index.html',
  'arkhe-preflight-verifier/src/index.html',
];

const PT_PT_SCAN_ROOTS = [
  'frontend/index.html',
  'frontend/src',
  'arkhe-preflight-verifier/src',
];

const FORBIDDEN_PT_PT = [
  { label: 'ficheiro(s)', regex: /\bficheiros?\b/gi },
  { label: 'artefacto(s)', regex: /\bartefactos?\b/gi },
  { label: 'descarregar', regex: /\bdescarregar\b/gi },
  { label: 'registado(a)(s)', regex: /\bregistad[oa]s?\b/gi },
  { label: 'a verificar', regex: /\ba verificar\b/gi },
];

const ALLOWED_EXTS = new Set(['.html', '.ts', '.tsx', '.js', '.mjs', '.json']);
const IGNORE_DIRS = new Set(['node_modules', 'dist', '.next', '.angular', 'pkg']);

function collectFiles(relPath) {
  const full = path.join(ROOT, relPath);
  if (!fs.existsSync(full)) return [];
  const stat = fs.statSync(full);
  if (stat.isFile()) return [full];
  const results = [];
  for (const entry of fs.readdirSync(full, { withFileTypes: true })) {
    if (IGNORE_DIRS.has(entry.name)) continue;
    const child = path.join(full, entry.name);
    if (entry.isDirectory()) {
      results.push(...collectFiles(path.relative(ROOT, child)));
    } else if (ALLOWED_EXTS.has(path.extname(entry.name))) {
      results.push(child);
    }
  }
  return results;
}

const errors = [];

for (const rel of HTML_LANG_TARGETS) {
  const full = path.join(ROOT, rel);
  if (!fs.existsSync(full)) {
    errors.push(`[missing] ${rel}`);
    continue;
  }
  const content = fs.readFileSync(full, 'utf8');
  if (/<html\b[^>]*\blang\s*=\s*["']en(?:-[^"']*)?["']/i.test(content)) {
    errors.push(`[lang=en] ${rel} still declares <html lang="en">`);
  }
  if (!/<html\b[^>]*\blang\s*=\s*["']pt-BR["']/i.test(content)) {
    errors.push(`[lang!=pt-BR] ${rel} does not declare <html lang="pt-BR">`);
  }
}

for (const scanRoot of PT_PT_SCAN_ROOTS) {
  for (const file of collectFiles(scanRoot)) {
    const content = fs.readFileSync(file, 'utf8');
    const lines = content.split(/\r?\n/);
    const rel = path.relative(ROOT, file);
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      for (const rule of FORBIDDEN_PT_PT) {
        rule.regex.lastIndex = 0;
        if (rule.regex.test(line)) {
          errors.push(`[pt-PT:${rule.label}] ${rel}:${i + 1}: ${line.trim()}`);
        }
      }
    }
  }
}

if (errors.length > 0) {
  console.error(`pt-BR localization check failed with ${errors.length} issue(s):\n`);
  for (const msg of errors) {
    console.error(`  - ${msg}`);
  }
  process.exit(1);
}

console.log('pt-BR localization check passed (arkhe-solana).');
