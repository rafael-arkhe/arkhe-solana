import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { describe, expect, it, vi } from 'vitest';
import ProvenanceWormgraph from '../pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from '../pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from '../pages/WorkRegistrationC2Pa';
import HashBenchmarkUI from '../ui/components/HashBenchmarkUI';
import { ActivityFeedPanel } from './ActivityFeedPanel';
import { FileDropzone } from './FileDropzone';
import { FormField } from './FormField';
import { getFormControlClassName } from './formStyles';
import { StatusBanner } from './StatusBanner';
import { ConnectWalletBanner, RpcErrorBanner } from './WalletPromptBanner';

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: false,
    publicKey: null,
  }),
  useConnection: () => ({
    connection: {},
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  useWalletModal: () => ({
    setVisible: vi.fn(),
  }),
  WalletMultiButton: () => null,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => ({
    mode: 'live',
    works: [],
    activities: [],
    network: 'devnet',
    networkOption: {
      id: 'devnet',
      label: 'Solana Devnet',
      shortLabel: 'Devnet',
      endpoint: 'https://api.devnet.solana.com',
    },
    telemetry: {
      status: 'online',
      slot: 123456,
      latencyMs: 42,
    },
    mmrCheckpoint: null,
    isLoadingCheckpoint: false,
    isLoadingWorks: false,
    worksError: null,
    balanceSol: null,
    programId: '11111111111111111111111111111111',
    setNetwork: vi.fn(),
    refreshWorks: vi.fn(),
    refreshTelemetry: vi.fn(),
    refreshMmrCheckpoint: vi.fn(),
    executeAnchorTransaction: vi.fn(),
    registerDemoWork: vi.fn(),
    settleDemoRoyalty: vi.fn(),
  }),
}));

function hexToRelativeLuminance(hex: string): number {
  const normalized = hex.replace('#', '');
  const r = parseInt(normalized.slice(0, 2), 16) / 255;
  const g = parseInt(normalized.slice(2, 4), 16) / 255;
  const b = parseInt(normalized.slice(4, 6), 16) / 255;

  const toLinear = (channel: number) =>
    channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;

  return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
}

function contrastRatio(hexA: string, hexB: string): number {
  const lumA = hexToRelativeLuminance(hexA);
  const lumB = hexToRelativeLuminance(hexB);
  const lighter = Math.max(lumA, lumB);
  const darker = Math.min(lumA, lumB);
  return (lighter + 0.05) / (darker + 0.05);
}

function extractCssVars(cssBlock: string): Record<string, string> {
  const vars: Record<string, string> = {};
  const matches = cssBlock.matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g);
  for (const match of matches) {
    vars[match[1]] = match[2].trim();
  }
  return vars;
}

function resolveCssColor(value: string, vars: Record<string, string>, depth = 0): string {
  if (depth > 8) return value;
  const varMatch = value.match(/^var\((--[a-z0-9-]+)\)$/);
  if (varMatch && vars[varMatch[1]]) {
    return resolveCssColor(vars[varMatch[1]], vars, depth + 1);
  }
  return value;
}

type ThemeMode = 'dark' | 'light';

interface ResolvedThemeTokens {
  colors: Record<string, string>;
  vars: Record<string, string>;
}

function extractAllMatchingBlocks(css: string, pattern: RegExp): Record<string, string> {
  const vars: Record<string, string> = {};
  for (const match of css.matchAll(pattern)) {
    Object.assign(vars, extractCssVars(match[1]));
  }
  return vars;
}

function extractTailwindColorsForTheme(
  theme: ThemeMode,
  bridgeCss: string,
  designTokensCss: string,
): {
  colors: Record<string, string>;
  lightColors: Record<string, string>;
  darkVars: Record<string, string>;
  lightVars: Record<string, string>;
  bridgeLightVars: Record<string, string>;
  bridgeDarkVars: Record<string, string>;
  bridgeCssRaw: string;
} {
  const designLightMatch = designTokensCss.match(/:root\s*\{([^}]*)\}/);
  const designLightVars = designLightMatch ? extractCssVars(designLightMatch[1]) : {};
  const designDarkMatch = designTokensCss.match(/\[data-theme=['"]dark['"]\]\s*\{([^}]*)\}/);
  const designDarkVars = designDarkMatch ? extractCssVars(designDarkMatch[1]) : {};

  const bridgeLightMatch = bridgeCss.match(/:root\s*\{([^}]*)\}/);
  const bridgeLightVars = bridgeLightMatch ? extractCssVars(bridgeLightMatch[1]) : {};
  const bridgeDarkMatch = bridgeCss.match(/\[data-theme=['"]dark['"]\]\s*\{([^}]*)\}/);
  const bridgeDarkVars = bridgeDarkMatch ? extractCssVars(bridgeDarkMatch[1]) : {};
  const themeBlockMatch = bridgeCss.match(/@theme\s+inline\s*\{([^}]*)\}/);
  const themeVars = themeBlockMatch ? extractCssVars(themeBlockMatch[1]) : {};

  const lightVars = { ...designLightVars, ...bridgeLightVars, ...themeVars };
  const darkVars = { ...designDarkVars, ...bridgeDarkVars, ...themeVars };

  const resolveColors = (vars: Record<string, string>): Record<string, string> => {
    const resolvedMap: Record<string, string> = {};
    for (const [key, rawValue] of Object.entries(themeVars)) {
      if (!key.startsWith('--color-')) continue;
      const resolved = resolveCssColor(rawValue, vars);
      if (/^#[0-9a-fA-F]{6}$/.test(resolved)) {
        resolvedMap[key.slice('--color-'.length)] = resolved;
      }
    }
    return resolvedMap;
  };

  return {
    colors: resolveColors(darkVars),
    lightColors: resolveColors(lightVars),
    darkVars,
    lightVars,
    bridgeLightVars,
    bridgeDarkVars,
    bridgeCssRaw: bridgeCss,
  };
}

async function loadThemeTokens(): Promise<{
  colors: Record<string, string>;
  lightColors: Record<string, string>;
  darkVars: Record<string, string>;
  lightVars: Record<string, string>;
  bridgeLightVars: Record<string, string>;
  bridgeDarkVars: Record<string, string>;
  bridgeCssRaw: string;
  indexCssRaw: string;
}> {
  const fsModuleName: string = 'node:fs';
  const { readFileSync } = (await import(/* @vite-ignore */ fsModuleName)) as {
    readFileSync: (path: URL, encoding: 'utf-8') => string;
  };
  const bridgeCss = readFileSync(new URL('../tokens/arkhe-bridge.css', import.meta.url), 'utf-8');
  const designTokensCss = readFileSync(
    new URL('../../node_modules/@arkhe/design-system/styles/tokens.css', import.meta.url),
    'utf-8',
  );
  const indexCssRaw = readFileSync(new URL('../index.css', import.meta.url), 'utf-8');

  const importsArkheUiTheme = /@import\s+['"]@arkhe\/ui\/theme\.css['"]\s*;/.test(indexCssRaw);
  const uiTokensCss = importsArkheUiTheme
    ? readFileSync(
        new URL('../../node_modules/@arkhe/ui/dist/tokens.css', import.meta.url),
        'utf-8',
      )
    : null;

  return {
    themes: {
      dark: extractTailwindColorsForTheme('dark', bridgeCss, designTokensCss, uiTokensCss),
      light: extractTailwindColorsForTheme('light', bridgeCss, designTokensCss, uiTokensCss),
    },
    indexCssRaw,
  };
}

describe('WCAG 2.2 border token, text contrast, and focus indicator contrast', () => {
  it('imports @arkhe/ui/theme.css before ./tokens/arkhe-bridge.css in index.css', async () => {
    const { indexCssRaw } = await loadThemeTokens();
    const uiThemeImportIdx = indexCssRaw.search(/@import\s+['"]@arkhe\/ui\/theme\.css['"]\s*;/);
    const bridgeImportIdx = indexCssRaw.search(
      /@import\s+['"]\.\/tokens\/arkhe-bridge\.css['"]\s*;/,
    );

    expect(uiThemeImportIdx).toBeGreaterThan(-1);
    expect(bridgeImportIdx).toBeGreaterThan(-1);
    expect(uiThemeImportIdx).toBeLessThan(bridgeImportIdx);
  });

  it.each<ThemeMode>(['dark', 'light'])(
    'meets >= 4.5:1 text and status accent contrast in [data-theme="%s"]',
    async (theme) => {
      const { themes } = await loadThemeTokens();
      const { colors } = themes[theme];
      const baseSurfaces = [colors['surface-container-low'], colors['surface-container']];

      for (const token of [
        'on-surface',
        'on-surface-variant',
        'primary',
        'secondary-fixed',
        'tertiary',
        'warning',
        'error',
      ]) {
        expect(colors[token], `Missing token --color-${token} in ${theme}`).toMatch(
          /^#[0-9a-fA-F]{6}$/,
        );
        for (const surface of baseSurfaces) {
          expect(
            contrastRatio(colors[token], surface),
            `Expected ${token} (${colors[token]}) on ${surface} in ${theme} >= 4.5:1`,
          ).toBeGreaterThanOrEqual(4.5);
        }
      }

      // Active navigation links render text-tertiary on surface-container-high
      expect(
        contrastRatio(colors.tertiary, colors['surface-container-high']),
      ).toBeGreaterThanOrEqual(4.5);

      // Demo warning pill/banner renders text-warning on bg-warning-soft
      expect(colors['warning-soft']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(colors['warning-border']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(contrastRatio(colors.warning, colors['warning-soft'])).toBeGreaterThanOrEqual(4.5);
    },
  );

  it('keeps @arkhe/design-system/tokens.css as the sole external import in arkhe-bridge.css', async () => {
    const { bridgeCssRaw } = await loadThemeTokens();
    const imports = [...bridgeCssRaw.matchAll(/@import\s+['"]([^'"]+)['"]\s*;/g)].map((m) => m[1]);
    expect(imports).toEqual(['@arkhe/design-system/tokens.css']);
    expect(imports).not.toContain('@arkhe/ui/theme.css');
  });

  it('meets >= 4.5:1 text contrast and >= 3:1 focus-ring contrast in both light and dark blocks of arkhe-bridge.css', async () => {
    const {
      colors,
      lightColors,
      bridgeLightVars,
      bridgeDarkVars,
      lightVars,
      darkVars,
      indexCssRaw,
    } = await loadThemeTokens();

    const requiredLocalVars = [
      '--solana-secondary-accent',
      '--solana-tertiary-accent',
      '--solana-warning',
      '--solana-warning-soft',
      '--solana-warning-border',
      '--focus-ring',
      '--brand-strong',
      '--control',
      '--border-default',
      '--border-strong',
      '--border-control',
    ];

    for (const token of requiredLocalVars) {
      expect(bridgeLightVars[token], `missing ${token} in :root`).toBeDefined();
      expect(bridgeDarkVars[token], `missing ${token} in [data-theme='dark']`).toBeDefined();
    }

    const lightSurfaces = [
      lightColors['surface-container-low'],
      lightColors['surface-container'],
      lightColors['surface-container-high'],
    ];
    const darkSurfaces = [
      colors['surface-container-low'],
      colors['surface-container'],
      colors['surface-container-high'],
    ];

    for (const surface of lightSurfaces) {
      expect(contrastRatio(lightColors['secondary-fixed'], surface)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(lightColors.tertiary, surface)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(lightColors['solana-warning'], surface)).toBeGreaterThanOrEqual(4.5);
      expect(
        contrastRatio(resolveCssColor(bridgeLightVars['--focus-ring'], lightVars), surface),
      ).toBeGreaterThanOrEqual(3);
      expect(
        contrastRatio(resolveCssColor(bridgeLightVars['--border-control'], lightVars), surface),
      ).toBeGreaterThanOrEqual(3);
    }
    expect(
      contrastRatio(lightColors['solana-warning'], lightColors['solana-warning-soft']),
    ).toBeGreaterThanOrEqual(4.5);

    for (const surface of darkSurfaces) {
      expect(contrastRatio(colors['secondary-fixed'], surface)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(colors.tertiary, surface)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(colors['solana-warning'], surface)).toBeGreaterThanOrEqual(4.5);
      expect(
        contrastRatio(resolveCssColor(bridgeDarkVars['--focus-ring'], darkVars), surface),
      ).toBeGreaterThanOrEqual(3);
      expect(
        contrastRatio(resolveCssColor(bridgeDarkVars['--border-control'], darkVars), surface),
      ).toBeGreaterThanOrEqual(3);
    }
    expect(
      contrastRatio(colors['solana-warning'], colors['solana-warning-soft']),
    ).toBeGreaterThanOrEqual(4.5);

    expect(indexCssRaw).toContain(
      'outline: 2px solid var(--focus-ring, var(--arkhe-focus-ring)) !important;',
    );
    expect(indexCssRaw).toContain('outline-offset: 2px !important;');
    expect(indexCssRaw).toMatch(/\[data-slot=['"]theme-toggle['"]\]/);
  });

  it('uses >= 3:1 border colors for wallet adapter modal overrides in index.css', async () => {
    const { colors, darkVars, indexCssRaw } = await loadThemeTokens();
    const modalWrapperMatch = indexCssRaw.match(/\.wallet-adapter-modal-wrapper\s*\{[^}]*\}/);
    const modalButtonMatch = indexCssRaw.match(
      /\.wallet-adapter-modal-list\s+\.wallet-adapter-button\s*\{[^}]*\}/,
    );

  it.each<ThemeMode>(['dark', 'light'])(
    'meets >= 3:1 contrast for --focus-ring, primary, and tertiary focus rings in [data-theme="%s"]',
    async (theme) => {
      const { themes, indexCssRaw } = await loadThemeTokens();
      const { colors, vars } = themes[theme];
      const focusRingHex = resolveCssColor('var(--focus-ring)', vars);

      expect(focusRingHex).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(indexCssRaw).toMatch(/outline:\s*2px solid var\(--focus-ring\)\s*!important;/);
      expect(indexCssRaw).toMatch(/outline-offset:\s*2px\s*!important;/);

      for (const surface of [colors['surface-container-low'], colors['surface-container']]) {
        expect(contrastRatio(focusRingHex, surface)).toBeGreaterThanOrEqual(3);
        expect(contrastRatio(colors.tertiary, surface)).toBeGreaterThanOrEqual(3);
        expect(contrastRatio(colors.primary, surface)).toBeGreaterThanOrEqual(3);
      }
    },
  );

  it.each<ThemeMode>(['dark', 'light'])(
    'uses >= 3:1 border colors for wallet adapter modal overrides in index.css in [data-theme="%s"]',
    async (theme) => {
      const { themes, indexCssRaw } = await loadThemeTokens();
      const { colors, vars } = themes[theme];
      const modalWrapperMatch = indexCssRaw.match(/\.wallet-adapter-modal-wrapper\s*\{[^}]*\}/);
      const modalButtonMatch = indexCssRaw.match(
        /\.wallet-adapter-modal-list\s+\.wallet-adapter-button\s*\{[^}]*\}/,
      );

      expect(modalWrapperMatch?.[0]).toBeTruthy();
      expect(modalButtonMatch?.[0]).toBeTruthy();

      const wrapperBorderRaw = modalWrapperMatch?.[0]
        .match(/border:\s*1px solid ([^;!]+?)(?:\s*!important)?;/)?.[1]
        ?.trim();
      const buttonBorderRaw = modalButtonMatch?.[0]
        .match(/border:\s*1px solid ([^;!]+?)(?:\s*!important)?;/)?.[1]
        ?.trim();

      const wrapperBorderHex = wrapperBorderRaw
        ? resolveCssColor(wrapperBorderRaw, vars)
        : undefined;
      const buttonBorderHex = buttonBorderRaw ? resolveCssColor(buttonBorderRaw, vars) : undefined;

      expect(wrapperBorderHex).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(buttonBorderHex).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(
        contrastRatio(wrapperBorderHex!, colors['surface-container-low']),
      ).toBeGreaterThanOrEqual(3);
      expect(contrastRatio(buttonBorderHex!, colors['surface-container'])).toBeGreaterThanOrEqual(
        3,
      );
      expect(
        contrastRatio(buttonBorderHex!, colors['surface-container-high']),
      ).toBeGreaterThanOrEqual(3);
    },
  );
});

describe('Accessible shared primitives', () => {
  it('StatusBanner maps error to role="alert" and status/success/info to role="status" with aria-live="polite"', () => {
    const errorHtml = renderToStaticMarkup(
      <StatusBanner variant="error">Erro de validação</StatusBanner>,
    );
    expect(errorHtml).toContain('role="alert"');
    expect(errorHtml).not.toContain('aria-live="polite"');

    for (const variant of ['success', 'status', 'info'] as const) {
      const html = renderToStaticMarkup(
        <StatusBanner variant={variant}>Operação concluída</StatusBanner>,
      );
      expect(html).toContain('role="status"');
      expect(html).toContain('aria-live="polite"');
    }
  });

  it('FileDropzone pairs label htmlFor with sr-only file input and exposes high-contrast focus-within styling', () => {
    const html = renderToStaticMarkup(
      <FileDropzone
        id="test-file-input"
        onChange={() => {}}
        title="Selecionar arquivo"
        description="Apenas hash local"
      />,
    );

    expect(html).toContain('for="test-file-input"');
    expect(html).toContain('id="test-file-input"');
    expect(html).toContain('type="file"');
    expect(html).toContain('sr-only');
    expect(html).toContain('border-outline-interactive');
    expect(html).toContain('focus-within:ring-2');
    expect(html).toContain('focus-within:ring-tertiary');
  });

  it('FormField enforces explicit label htmlFor association and high-contrast control styles', () => {
    const html = renderToStaticMarkup(
      <FormField id="sample-field" label="Campo de teste">
        <input id="sample-field" type="text" className={getFormControlClassName('tertiary')} />
      </FormField>,
    );

    expect(html).toContain('<label for="sample-field"');
    expect(html).toContain('id="sample-field"');
    expect(html).toContain('border-outline-interactive');
    expect(html).toContain('focus:ring-2');
    expect(html).toContain('focus:ring-tertiary');
  });
});

describe('Component and page accessibility integration', () => {
  it('WalletPromptBanner uses status and alert roles appropriately', () => {
    const connectHtml = renderToStaticMarkup(
      <ConnectWalletBanner actionLabel="assinar transações" />,
    );
    expect(connectHtml).toContain('role="status"');
    expect(connectHtml).toContain('aria-live="polite"');

    const errorHtml = renderToStaticMarkup(
      <RpcErrorBanner message="Timeout RPC" onRetry={() => {}} />,
    );
    expect(errorHtml).toContain('role="alert"');
  });

  it('ActivityFeedPanel exposes role="log" and role="status" with polite announcements only', () => {
    const html = renderToStaticMarkup(<ActivityFeedPanel />);
    expect(html).toContain('role="log"');
    expect(html).toContain('aria-live="polite"');
    expect(html).toContain('role="status"');
    expect(html).not.toContain('aria-live="assertive"');
    expect(html).toContain('border-outline-interactive');
  });

  it('HashBenchmarkUI mounts a polite role="status" summary region without live-region table noise', () => {
    const html = renderToStaticMarkup(<HashBenchmarkUI />);
    expect(html).toContain('data-testid="benchmark-latest-status"');
    expect(html).toContain('role="status"');
    expect(html).toContain('aria-live="polite"');
  });

  it('ProvenanceWormgraph associates explicit labels with SPL Memo lookup and MMR verification inputs', () => {
    const html = renderToStaticMarkup(
      <MemoryRouter>
        <ProvenanceWormgraph />
      </MemoryRouter>,
    );

    for (const id of ['wormgraph-lookup', 'verify-hash', 'verify-root', 'verify-proof']) {
      expect(html).toContain(`for="${id}"`);
      expect(html).toContain(`id="${id}"`);
    }
    expect(html).toContain('border-outline-interactive');
  });

  it('WorkRegistrationC2Pa uses FileDropzone and explicit FormField labels', () => {
    const html = renderToStaticMarkup(
      <MemoryRouter>
        <WorkRegistrationC2Pa />
      </MemoryRouter>,
    );

    for (const id of ['c2pa-file-upload', 'payload-text', 'metadata-uri']) {
      expect(html).toContain(`for="${id}"`);
      expect(html).toContain(`id="${id}"`);
    }
    expect(html).toContain('focus-within:ring-tertiary');
    expect(html).toContain('border-outline-interactive');
  });

  it('RoyaltiesSolanaBlinks associates explicit labels and upgraded control borders and focus rings on all inputs including Ed25519 voucher fields', () => {
    const step1Html = renderToStaticMarkup(
      <MemoryRouter>
        <RoyaltiesSolanaBlinks />
      </MemoryRouter>,
    );

    const allInputIds = [
      'royalty-record-hash',
      'royalty-recipient',
      'royalty-amount',
      'voucher-authority',
      'voucher-expiry-slot',
      'voucher-settlement-id',
      'voucher-signature',
    ];

    for (const id of allInputIds) {
      expect(html).toContain(`for="${id}"`);
      const inputMatch = html.match(new RegExp(`<input[^>]*id="${id}"[^>]*>`));
      expect(inputMatch?.[0], `Expected input#${id} to render`).toBeTruthy();
      expect(inputMatch![0]).toContain('focus:ring-2');
      expect(inputMatch![0]).toContain('focus:ring-primary');
      expect(inputMatch![0]).toContain('border-outline-interactive');
    }

    const step2Html = renderToStaticMarkup(
      <MemoryRouter>
        <RoyaltiesSolanaBlinks initialStep={2} initialShowManualFields />
      </MemoryRouter>,
    );

    for (const voucherId of [
      'voucher-authority',
      'voucher-expiry-slot',
      'voucher-settlement-id',
      'voucher-signature',
    ]) {
      expect(step2Html).toContain(`for="${voucherId}"`);
      expect(step2Html).toContain(`id="${voucherId}"`);
      const inputMatch = step2Html.match(new RegExp(`<input[^>]*id="${voucherId}"[^>]*>`));
      expect(inputMatch?.[0], `missing input #${voucherId}`).toBeTruthy();
      expect(inputMatch?.[0]).toContain('focus:ring-2');
      expect(inputMatch?.[0]).toContain('focus:ring-primary');
      expect(inputMatch?.[0]).toContain('border-outline-interactive');
    }
  });
});
