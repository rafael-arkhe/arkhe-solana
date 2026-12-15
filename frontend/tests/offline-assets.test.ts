import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const frontendRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const indexHtml = readFileSync(resolve(frontendRoot, "index.html"), "utf-8");
const prototypeHtml = readFileSync(
    resolve(frontendRoot, "prototipo", "registrar.html"),
    "utf-8",
);
const indexCss = readFileSync(
    resolve(frontendRoot, "src", "index.css"),
    "utf-8",
);
const mainTsx = readFileSync(resolve(frontendRoot, "src", "main.tsx"), "utf-8");
const bridgeCss = readFileSync(
    resolve(frontendRoot, "src", "tokens", "arkhe-bridge.css"),
    "utf-8",
);
const designTokensCss = readFileSync(
    resolve(
        frontendRoot,
        "node_modules",
        "@arkhe",
        "design-system",
        "styles",
        "tokens.css",
    ),
    "utf-8",
);
const packageJson = JSON.parse(
    readFileSync(resolve(frontendRoot, "package.json"), "utf-8"),
) as {
    dependencies?: Record<string, string>;
    devDependencies?: Record<string, string>;
};
const vercelJson = JSON.parse(
    readFileSync(resolve(frontendRoot, "vercel.json"), "utf-8"),
) as {
    headers?: Array<{
        source: string;
        headers: Array<{ key: string; value: string }>;
    }>;
};

function parseCsp(header: string): Map<string, string[]> {
    const directives = new Map<string, string[]>();
    for (const part of header.split(";")) {
        const trimmed = part.trim();
        if (!trimmed) continue;
        const [name, ...values] = trimmed.split(/\s+/);
        directives.set(name.toLowerCase(), values);
    }
    return directives;
}

describe("arkhe-solana frontend offline assets, typography, and CSP guardrails", () => {
    it("blocks external font CDNs and remote <link> tags in HTML and CSS", () => {
        for (const html of [indexHtml, prototypeHtml]) {
            expect(html).not.toMatch(/fonts\.googleapis\.com/i);
            expect(html).not.toMatch(/fonts\.gstatic\.com/i);
            expect(html).not.toMatch(
                /<link\b[^>]*\bhref\s*=\s*["']https?:\/\//i,
            );
        }

        expect(indexCss).not.toMatch(/fonts\.googleapis\.com/i);
        expect(indexCss).not.toMatch(/fonts\.gstatic\.com/i);
        expect(mainTsx).toMatch(
            /import\s+['"]@arkhe\/offline-web-policy\/fonts\/solana\.css['"];/,
        );
    });

    it("removes @vercel/analytics from dependencies and runtime entrypoint", () => {
        expect(packageJson.dependencies?.["@vercel/analytics"]).toBeUndefined();
        expect(
            packageJson.devDependencies?.["@vercel/analytics"],
        ).toBeUndefined();
        expect(mainTsx).not.toMatch(/@vercel\/analytics/i);
        expect(mainTsx).not.toMatch(/<Analytics\b/);

        expect(
            packageJson.dependencies?.["@arkhe/offline-web-policy"],
        ).toBeDefined();
    });

    it("maps Tailwind body font tokens to bundled Inter with system fallbacks rather than Geist", () => {
        expect(bridgeCss).not.toMatch(/\bGeist\b/);
        expect(designTokensCss).not.toMatch(/\bGeist\b/);

        const fontSansMatch = designTokensCss.match(
            /--arkhe-font-sans\s*:\s*([^;]+);/,
        );
        expect(fontSansMatch?.[1]).toBeTruthy();
        const fontSansStack = fontSansMatch![1];
        expect(fontSansStack).toMatch(/\bInter\b/);
        expect(fontSansStack).toMatch(/\bsystem-ui\b/);
        expect(fontSansStack).toMatch(/-apple-system/);
        expect(fontSansStack).toMatch(/\bsans-serif\b/);

        for (const token of ["body-sm", "body-md", "body-lg"]) {
            const pattern = new RegExp(
                `--font-${token}\\s*:\\s*var\\(--arkhe-font-sans\\);`,
            );
            expect(bridgeCss).toMatch(pattern);
        }
    });

    it("configures strict Content-Security-Policy headers in vercel.json", () => {
        const rootHeaderRule = vercelJson.headers?.find(
            (rule) => rule.source === "/(.*)",
        );
        expect(rootHeaderRule).toBeDefined();

        const cspEntry = rootHeaderRule?.headers.find(
            (header) => header.key.toLowerCase() === "content-security-policy",
        );
        expect(cspEntry?.value).toBeTruthy();

        const csp = cspEntry!.value;
        expect(csp).not.toMatch(
            /fonts\.googleapis\.com|fonts\.gstatic\.com|vitals\.vercel-insights\.com/i,
        );

        const directives = parseCsp(csp);
        expect(directives.get("default-src")).toEqual(["'self'"]);
        expect(directives.get("font-src")).toEqual(["'self'"]);
        expect(directives.get("script-src")).toEqual(
            expect.arrayContaining(["'self'", "'wasm-unsafe-eval'"]),
        );
        expect(directives.get("style-src")).toEqual(
            expect.arrayContaining(["'self'", "'unsafe-inline'"]),
        );
        expect(directives.get("connect-src")).toEqual(
            expect.arrayContaining([
                "'self'",
                "http://127.0.0.1:*",
                "http://localhost:*",
                "https://api.devnet.solana.com",
            ]),
        );
    });
});
