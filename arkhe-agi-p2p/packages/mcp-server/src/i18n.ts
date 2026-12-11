import fs from "node:fs";
import path from "node:path";

export type Locale = "pt-BR" | "en-US";

type Catalog = Record<string, string>;

const LOCALES_DIR = path.resolve(__dirname, "..", "locales");

let cachedCatalogs: Record<Locale, Catalog> | null = null;

function loadCatalogs(): Record<Locale, Catalog> {
  if (cachedCatalogs) {
    return cachedCatalogs;
  }
  const ptBr: Catalog = JSON.parse(
    fs.readFileSync(path.join(LOCALES_DIR, "pt-BR.json"), "utf8")
  );
  const enUs: Catalog = JSON.parse(
    fs.readFileSync(path.join(LOCALES_DIR, "en-US.json"), "utf8")
  );
  cachedCatalogs = { "pt-BR": ptBr, "en-US": enUs };
  return cachedCatalogs;
}

export function normalizeLocaleTag(raw?: string | null): Locale | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const base = trimmed.split(/[.@]/)[0].trim().replace(/_/g, "-").toLowerCase();
  if (!base || base === "c" || base === "posix") return null;
  if (base === "en" || base.startsWith("en-")) return "en-US";
  if (base === "pt" || base.startsWith("pt-")) return "pt-BR";
  return null;
}

/**
 * Precedência explícita de resolução de idioma:
 *   1. ARKHE_LANG
 *   2. LANG
 *   3. Fallback determinístico para pt-BR
 */
export function resolveLocale(
  arkheLang: string | undefined = process.env.ARKHE_LANG,
  lang: string | undefined = process.env.LANG
): Locale {
  return normalizeLocaleTag(arkheLang) ?? normalizeLocaleTag(lang) ?? "pt-BR";
}

export function t(key: string, locale: Locale = resolveLocale()): string {
  const catalogs = loadCatalogs();
  return catalogs[locale]?.[key] ?? catalogs["pt-BR"]?.[key] ?? key;
}

export function tFmt(
  key: string,
  vars: Record<string, string | number>,
  locale: Locale = resolveLocale()
): string {
  let rendered = t(key, locale);
  for (const [name, value] of Object.entries(vars)) {
    rendered = rendered.split(`{${name}}`).join(String(value));
  }
  return rendered;
}
