#!/usr/bin/env node
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const LOCALES_DIR = path.resolve(__dirname, "..", "locales");
const ptBr = JSON.parse(fs.readFileSync(path.join(LOCALES_DIR, "pt-BR.json"), "utf8"));
const enUs = JSON.parse(fs.readFileSync(path.join(LOCALES_DIR, "en-US.json"), "utf8"));

function normalizeLocaleTag(raw) {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const base = trimmed.split(/[.@]/)[0].trim().replace(/_/g, "-").toLowerCase();
  if (!base || base === "c" || base === "posix") return null;
  if (base === "en" || base.startsWith("en-")) return "en-US";
  if (base === "pt" || base.startsWith("pt-")) return "pt-BR";
  return null;
}

function resolveLocale(arkheLang, lang) {
  return normalizeLocaleTag(arkheLang) ?? normalizeLocaleTag(lang) ?? "pt-BR";
}

test("precedence ARKHE_LANG -> LANG -> pt-BR", () => {
  assert.equal(resolveLocale(undefined, undefined), "pt-BR");
  assert.equal(resolveLocale(undefined, "C.UTF-8"), "pt-BR");
  assert.equal(resolveLocale(undefined, "en_US.UTF-8"), "en-US");
  assert.equal(resolveLocale("pt-BR", "en_US.UTF-8"), "pt-BR");
  assert.equal(resolveLocale("en-US", "pt_BR.UTF-8"), "en-US");
});

test("pt-BR and en-US catalogs have 100% key parity and distinct localized messages", () => {
  assert.deepEqual(Object.keys(ptBr).sort(), Object.keys(enUs).sort());
  assert.match(ptBr["mcp.afir.unsupported_version"], /AFiR não suportada/);
  assert.match(enUs["mcp.afir.unsupported_version"], /Unsupported AFiR/);
  assert.match(ptBr["mcp.afir.empty_signature"], /ML-DSA-65/);
  assert.match(enUs["mcp.afir.empty_signature"], /Empty ML-DSA-65/);
});
