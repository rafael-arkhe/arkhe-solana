import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import CreatorDashboard from '../pages/CreatorDashboard';
import FullstackArchitecture from '../pages/FullstackArchitecture';
import ProvenanceWormgraph from '../pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from '../pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from '../pages/WorkRegistrationC2Pa';
import HashBenchmarkUI from '../ui/components/HashBenchmarkUI';
import WebGPUBenchmarkPage from '../ui/pages/WebGPUBenchmarkPage';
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
    getDemoProofForWork: vi.fn(() => null),
    getRecordExplorerUrl: vi.fn(({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
      isDemo ? null : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
    ),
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

function extractDarkCssVars(tokensCss: string): Record<string, string> {
  const vars: Record<string, string> = {};
  const blockMatches = tokensCss.matchAll(/(?::root|\[data-theme="dark"\])\s*\{([^}]*)\}/g);
  for (const block of blockMatches) {
    const declarations = block[1].matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g);
    for (const [, name, value] of declarations) {
      vars[name] = value.trim();
    }
  }
  return vars;
}

function resolveCssColor(value: string, vars: Record<string, string>, depth = 0): string {
  if (depth > 10) return value;
  const trimmed = value.trim();
  const varMatch = trimmed.match(/^var\((--[a-z0-9-]+)\)$/);
  if (!varMatch) return trimmed;
  const resolved = vars[varMatch[1]];
  if (!resolved) return trimmed;
  return resolveCssColor(resolved, vars, depth + 1);
}

type ThemeMode = 'dark' | 'light';

function extractLightCssVars(tokensCss: string): Record<string, string> {
  const vars: Record<string, string> = {};
  const rootBlocks = tokensCss.matchAll(/:root\s*\{([^}]*)\}/g);
  for (const block of rootBlocks) {
    for (const [, name, value] of block[1].matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
      vars[name] = value.trim();
    }
  }
  const lightBlocks = tokensCss.matchAll(/\[data-theme="light"\]\s*\{([^}]*)\}/g);
  for (const block of lightBlocks) {
    for (const [, name, value] of block[1].matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
      vars[name] = value.trim();
    }
  }
  return vars;
}

function extractThemeColors(
  rawIndexCss: string,
  vars: Record<string, string>,
): Record<string, string> {
  const themeBlock = rawIndexCss.match(/@theme\s+inline\s*\{([\s\S]*?)\n\}/)?.[1] ?? '';
  const colors: Record<string, string> = {};
  const matches = themeBlock.matchAll(/--color-([a-z0-9-]+)\s*:\s*([^;]+);/g);
  for (const [, tokenName, rawValue] of matches) {
    colors[tokenName] = resolveCssColor(rawValue, vars);
  }
  return colors;
}

describe('WCAG 2.2 border token, text contrast, and focus indicator contrast', () => {
  let indexCssRaw = '';
  let themeVars: Record<ThemeMode, Record<string, string>> = { dark: {}, light: {} };
  let themeColors: Record<ThemeMode, Record<string, string>> = { dark: {}, light: {} };

  beforeAll(async () => {
    const fsModuleName: string = 'node:fs';
    const { readFileSync } = (await import(/* @vite-ignore */ fsModuleName)) as {
      readFileSync: (path: URL, encoding: 'utf-8') => string;
    };
    indexCssRaw = readFileSync(new URL('../index.css', import.meta.url), 'utf-8');
    const tokensCssRaw = readFileSync(
      new URL('../../node_modules/@arkhe/tokens/dist/tokens.css', import.meta.url),
      'utf-8',
    );
    const darkVars = extractDarkCssVars(tokensCssRaw);
    const lightVars = extractLightCssVars(tokensCssRaw);
    themeVars = { dark: darkVars, light: lightVars };
    themeColors = {
      dark: extractThemeColors(indexCssRaw, darkVars),
      light: extractThemeColors(indexCssRaw, lightVars),
    };
  });

  it('keeps @arkhe/tokens/tailwind-v4.css as the canonical token import in index.css', () => {
    const imports = [...indexCssRaw.matchAll(/@import\s+['"]([^'"]+)['"]\s*;/g)].map((m) => m[1]);
    expect(imports).toContain('@arkhe/tokens/tailwind-v4.css');
    expect(imports).not.toContain('@arkhe/ui/theme.css');
  });

  it.each<ThemeMode>(['dark', 'light'])(
    'meets >= 3:1 non-text contrast for outline-interactive and outline in [data-theme="%s"]',
    (theme) => {
      const colors = themeColors[theme];
      const surfaces = [
        colors['surface-container-low'],
        colors['surface-container'],
        colors['surface-container-high'],
      ];

      expect(colors['outline-interactive']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(colors.outline).toMatch(/^#[0-9a-fA-F]{6}$/);
      for (const surface of [...surfaces, colors['secondary-container']]) {
        expect(surface).toMatch(/^#[0-9a-fA-F]{6}$/);
        expect(contrastRatio(colors['outline-interactive'], surface)).toBeGreaterThanOrEqual(3);
        expect(contrastRatio(colors.outline, surface)).toBeGreaterThanOrEqual(3);
      }

      // Selected filter pills render text-on-primary-container on bg-primary-container
      expect(colors['primary-container']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(colors['on-primary-container']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(
        contrastRatio(colors['on-primary-container'], colors['primary-container']),
      ).toBeGreaterThanOrEqual(4.5);
      expect(
        contrastRatio(colors['primary-container'], colors['surface-container-low']),
      ).toBeGreaterThanOrEqual(3);
    },
  );

  it.each<ThemeMode>(['dark', 'light'])(
    'meets >= 4.5:1 text contrast for --color-outline and --color-solana-warning on all container surfaces in [data-theme="%s"]',
    (theme) => {
      const colors = themeColors[theme];
      const containerSurfaces = [
        colors['surface-container-low'],
        colors['surface-container'],
        colors['surface-container-high'],
      ];

      expect(colors.outline).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(colors['solana-warning']).toMatch(/^#[0-9a-fA-F]{6}$/);
      for (const surface of containerSurfaces) {
        expect(surface).toMatch(/^#[0-9a-fA-F]{6}$/);
        expect(
          contrastRatio(colors.outline, surface),
          `Expected outline (${colors.outline}) on ${surface} in ${theme} >= 4.5:1`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(colors['solana-warning'], surface),
          `Expected solana-warning (${colors['solana-warning']}) on ${surface} in ${theme} >= 4.5:1`,
        ).toBeGreaterThanOrEqual(4.5);
      }
    },
  );

  it.each<ThemeMode>(['dark', 'light'])(
    'meets >= 4.5:1 text and status accent contrast in [data-theme="%s"]',
    (theme) => {
      const colors = themeColors[theme];
      const baseSurfaces = [colors['surface-container-low'], colors['surface-container']];

      for (const token of [
        'on-surface',
        'on-surface-variant',
        'primary',
        'secondary-fixed',
        'tertiary',
        'warning',
        'solana-warning',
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

      // Demo warning pill/banner renders warning and solana-warning on warning-soft
      expect(colors['warning-soft']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(colors['warning-border']).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(contrastRatio(colors.warning, colors['warning-soft'])).toBeGreaterThanOrEqual(4.5);
      expect(
        contrastRatio(colors['solana-warning'], colors['solana-warning-soft']),
      ).toBeGreaterThanOrEqual(4.5);
    },
  );

  it.each<ThemeMode>(['dark', 'light'])(
    'meets >= 3:1 contrast for --focus-ring, primary, tertiary, and --border-control in [data-theme="%s"]',
    (theme) => {
      const colors = themeColors[theme];
      const vars = themeVars[theme];
      const focusRingHex = resolveCssColor(vars['--focus-ring'], vars);
      const borderControlHex = resolveCssColor(vars['--border-control'], vars);

      expect(focusRingHex).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(borderControlHex).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(indexCssRaw).toContain(
        'outline: 2px solid var(--focus-ring, var(--arkhe-focus-ring)) !important;',
      );
      expect(indexCssRaw).toContain('outline-offset: 2px !important;');
      expect(indexCssRaw).toMatch(/\[data-slot=['"]theme-toggle['"]\]/);

      for (const surface of [
        colors['surface-container-low'],
        colors['surface-container'],
        colors['surface-container-high'],
      ]) {
        expect(contrastRatio(focusRingHex, surface)).toBeGreaterThanOrEqual(3);
        expect(contrastRatio(borderControlHex, surface)).toBeGreaterThanOrEqual(3);
        expect(contrastRatio(colors.tertiary, surface)).toBeGreaterThanOrEqual(3);
        expect(contrastRatio(colors.primary, surface)).toBeGreaterThanOrEqual(3);
      }
    },
  );

  it.each<ThemeMode>(['dark', 'light'])(
    'uses >= 3:1 border colors for wallet adapter modal overrides in index.css in [data-theme="%s"]',
    (theme) => {
      const vars = themeVars[theme];
      const modalWrapperMatch = indexCssRaw.match(/\.wallet-adapter-modal-wrapper\s*\{[^}]*\}/);
      const modalButtonMatch = indexCssRaw.match(
        /\.wallet-adapter-modal-list\s+\.wallet-adapter-button\s*\{[^}]*\}/,
      );
      const modalButtonHoverMatch = indexCssRaw.match(
        /\.wallet-adapter-modal-list\s+\.wallet-adapter-button:hover\s*\{[^}]*\}/,
      );

      expect(modalWrapperMatch?.[0]).toBeTruthy();
      expect(modalButtonMatch?.[0]).toBeTruthy();
      expect(modalButtonHoverMatch?.[0]).toBeTruthy();

      const extractProp = (block: string, prop: string) => {
        const match = block.match(new RegExp(`${prop}:\\s*([^;!]+)`));
        return match ? resolveCssColor(match[1].replace(/^1px solid\s+/, ''), vars) : undefined;
      };

      const wrapperBg = extractProp(modalWrapperMatch![0], 'background-color');
      const wrapperBorder = extractProp(modalWrapperMatch![0], 'border');
      const buttonBg = extractProp(modalButtonMatch![0], 'background-color');
      const buttonBorder = extractProp(modalButtonMatch![0], 'border');
      const buttonHoverBg = extractProp(modalButtonHoverMatch![0], 'background-color');
      const buttonHoverBorder = extractProp(modalButtonHoverMatch![0], 'border-color');

      expect(wrapperBorder).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(buttonBorder).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(buttonHoverBorder).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(contrastRatio(wrapperBorder!, wrapperBg!)).toBeGreaterThanOrEqual(3);
      expect(contrastRatio(buttonBorder!, buttonBg!)).toBeGreaterThanOrEqual(3);
      expect(contrastRatio(buttonHoverBorder!, buttonHoverBg!)).toBeGreaterThanOrEqual(3);
    },
  );

  it('meets >= 3:1 state contrast for pressed theme-toggle buttons and sets html scroll-padding-top', () => {
    const baseLayerMatch = indexCssRaw.match(/@layer\s+base\s*\{([\s\S]*?)\n\}/);
    expect(baseLayerMatch?.[1]).toBeTruthy();
    expect(baseLayerMatch![1]).toContain('--arkhe-header-height: 4rem;');
    expect(baseLayerMatch![1]).toContain('--arkhe-header-height: 7.5rem;');
    expect(baseLayerMatch![1]).toContain('scroll-padding-top: var(--arkhe-header-height, 4rem);');

    const toggleTrackMatch = indexCssRaw.match(/\[data-slot=['"]theme-toggle['"]\]\s*\{([^}]*)\}/);
    const pressedButtonMatch = indexCssRaw.match(
      /\[data-slot=['"]theme-toggle['"]\]\s*>\s*button\[aria-pressed=['"]true['"]\]\s*\{([^}]*)\}/,
    );
    expect(toggleTrackMatch?.[1]).toBeTruthy();
    expect(pressedButtonMatch?.[1]).toBeTruthy();
    expect(pressedButtonMatch![1]).not.toContain('var(--border-strong)');

    const extractColor = (block: string, prop: string, vars: Record<string, string>) => {
      const match = block.match(new RegExp(`(?:^|[;\\s])${prop}:\\s*([^;]+);`));
      return match ? resolveCssColor(match[1], vars) : undefined;
    };

    for (const theme of ['dark', 'light'] as const) {
      const vars = themeVars[theme];
      const trackBg = extractColor(toggleTrackMatch![1], 'background-color', vars);
      const pressedBg = extractColor(pressedButtonMatch![1], 'background-color', vars);
      const pressedBorder = extractColor(pressedButtonMatch![1], 'border-color', vars);
      const pressedColor = extractColor(pressedButtonMatch![1], 'color', vars);

      expect(trackBg, `Missing theme-toggle background in ${theme}`).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(pressedBg, `Missing pressed background in ${theme}`).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(pressedBorder, `Missing pressed border in ${theme}`).toMatch(/^#[0-9a-fA-F]{6}$/);
      expect(pressedColor, `Missing pressed text color in ${theme}`).toMatch(/^#[0-9a-fA-F]{6}$/);

      expect(
        contrastRatio(pressedBg!, trackBg!),
        `Expected pressed fill (${pressedBg}) vs track (${trackBg}) in ${theme} >= 3:1`,
      ).toBeGreaterThanOrEqual(3);
      expect(
        contrastRatio(pressedBorder!, trackBg!),
        `Expected pressed border (${pressedBorder}) vs track (${trackBg}) in ${theme} >= 3:1`,
      ).toBeGreaterThanOrEqual(3);
      expect(
        contrastRatio(pressedColor!, pressedBg!),
        `Expected pressed text (${pressedColor}) on fill (${pressedBg}) in ${theme} >= 4.5:1`,
      ).toBeGreaterThanOrEqual(4.5);
    }

    const successBannerHtml = renderToStaticMarkup(
      <StatusBanner variant="success">Operação concluída</StatusBanner>,
    );
    expect(successBannerHtml).toContain('bg-secondary-container');
    expect(successBannerHtml).toContain('border-secondary-fixed');
    expect(successBannerHtml).toContain('text-on-secondary-container');
    expect(successBannerHtml).not.toContain('bg-secondary-fixed/10');
    expect(successBannerHtml).not.toContain('border-secondary-fixed/40');

    const statusBannerHtml = renderToStaticMarkup(
      <StatusBanner variant="status">Sincronizado</StatusBanner>,
    );
    expect(statusBannerHtml).toContain('border-secondary-fixed');
    expect(statusBannerHtml).not.toContain('border-secondary-fixed/40');
  });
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
        <StatusBanner variant={variant} dataTestId={`banner-${variant}`}>
          Operação concluída
        </StatusBanner>,
      );
      expect(html).toContain(`data-testid="banner-${variant}"`);
      expect(html).toContain('role="status"');
      expect(html).toContain('aria-live="polite"');
      expect(html).toContain('aria-atomic="true"');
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

    const withActionsHtml = renderToStaticMarkup(
      <FileDropzone
        id="voucher-file-input"
        onChange={() => {}}
        title="Arraste voucher.json"
        dataTestId="voucher-dropzone-test"
        actions={<button type="button">Colar</button>}
      />,
    );
    expect(withActionsHtml).toContain('data-testid="voucher-dropzone-test"');
    const labelEndIdx = withActionsHtml.indexOf('</label>');
    const buttonIdx = withActionsHtml.indexOf('<button type="button">Colar</button>');
    expect(labelEndIdx).toBeGreaterThan(-1);
    expect(buttonIdx).toBeGreaterThan(labelEndIdx);
  });

  it('FileDropzone exposes drag-over feedback and invokes onFileSelect on drop', async () => {
    const { JSDOM } = await import('jsdom');
    const dom = new JSDOM('<!doctype html><html><body></body></html>');
    const prevGlobals = {
      window: globalThis.window,
      document: globalThis.document,
      HTMLElement: globalThis.HTMLElement,
      Node: globalThis.Node,
      Event: globalThis.Event,
      File: globalThis.File,
    };

    Object.assign(globalThis, {
      window: dom.window,
      document: dom.window.document,
      HTMLElement: dom.window.HTMLElement,
      Node: dom.window.Node,
      Event: dom.window.Event,
      File: dom.window.File,
    });

    try {
      const { cleanup, createEvent, fireEvent, render } = await import('@testing-library/react');
      const onFileSelect = vi.fn();
      const { container } = render(
        <FileDropzone
          id="drop-feedback-input"
          onFileSelect={onFileSelect}
          title="Arraste um arquivo"
          description="Teste de arrastar e soltar"
        />,
      );

      const label = container.querySelector('label[for="drop-feedback-input"]');
      expect(label).not.toBeNull();
      if (!label) return;

      const dragOverEvent = createEvent.dragOver(label);
      fireEvent(label, dragOverEvent);
      expect(dragOverEvent.defaultPrevented).toBe(true);
      expect(label.className).toContain('border-tertiary');
      expect(label.className).toContain('bg-tertiary/10');

      fireEvent.dragLeave(label);
      expect(label.className).not.toContain('bg-tertiary/10');

      const droppedFile = new dom.window.File(['conteudo-teste'], 'prova.json', {
        type: 'application/json',
      });
      fireEvent.dragOver(label);
      const dropEvent = createEvent.drop(label, {
        dataTransfer: {
          files: [droppedFile],
        },
      });
      fireEvent(label, dropEvent);

      expect(dropEvent.defaultPrevented).toBe(true);
      expect(label.className).not.toContain('bg-tertiary/10');
      expect(onFileSelect).toHaveBeenCalledTimes(1);
      expect(onFileSelect).toHaveBeenCalledWith(droppedFile);

      cleanup();
    } finally {
      Object.assign(globalThis, prevGlobals);
      dom.window.close();
    }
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

    const submitButtons = [...html.matchAll(/<button[^>]*type="submit"[^>]*>/g)];
    expect(submitButtons.length).toBeGreaterThanOrEqual(2);
    for (const [buttonTag] of submitButtons) {
      expect(buttonTag).toContain('focus-visible:ring-2');
      expect(buttonTag).toContain('focus-visible:ring-tertiary');
      expect(buttonTag).toContain('focus-visible:ring-offset-surface-container-low');
    }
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

    const submitButtons = [...html.matchAll(/<button[^>]*type="submit"[^>]*>/g)];
    expect(submitButtons.length).toBeGreaterThanOrEqual(1);
    for (const [buttonTag] of submitButtons) {
      expect(buttonTag).toContain('focus-visible:ring-2');
      expect(buttonTag).toContain('focus-visible:ring-tertiary');
      expect(buttonTag).toContain('focus-visible:ring-offset-surface-container-low');
    }
  });

  it('WebGPUBenchmarkPage exposes a polite atomic role="status" container for async backend detection', () => {
    const html = renderToStaticMarkup(
      <MemoryRouter>
        <WebGPUBenchmarkPage />
      </MemoryRouter>,
    );
    expect(html).toMatch(
      /<div[^>]*role="status"[^>]*aria-live="polite"[^>]*aria-atomic="true"[^>]*>[\s\S]*?Status do Acelerador Local/,
    );
  });

  it('RoyaltiesSolanaBlinks associates explicit labels and upgraded control borders and focus rings on all inputs including Ed25519 voucher fields', () => {
    const step1Html = renderToStaticMarkup(
      <MemoryRouter>
        <RoyaltiesSolanaBlinks />
      </MemoryRouter>,
    );

    for (const id of ['royalty-record-hash', 'royalty-recipient', 'royalty-amount']) {
      expect(step1Html).toContain(`for="${id}"`);
      expect(step1Html).toContain(`id="${id}"`);
      const inputMatch = step1Html.match(new RegExp(`<input[^>]*id="${id}"[^>]*>`));
      expect(inputMatch?.[0], `Expected input#${id} to render`).toBeTruthy();
      expect(inputMatch?.[0]).toContain('focus:ring-2');
      expect(inputMatch?.[0]).toContain('focus:ring-primary');
      expect(inputMatch?.[0]).toContain('border-outline-interactive');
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

  it('WebGPUBenchmarkPage mounts a polite StatusBanner live region for async backend detection', () => {
    const html = renderToStaticMarkup(
      <MemoryRouter>
        <WebGPUBenchmarkPage />
      </MemoryRouter>,
    );
    expect(html).toContain('data-testid="webgpu-accelerator-status"');
    expect(html).toMatch(
      /data-testid="webgpu-accelerator-status"[^>]*role="status"[^>]*aria-live="polite"[^>]*aria-atomic="true"/,
    );
  });

  it('CreatorDashboard and FullstackArchitecture use text-on-surface-variant instead of low-contrast text-outline on 11px metadata', () => {
    const dashboardHtml = renderToStaticMarkup(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );
    expect(dashboardHtml).not.toMatch(/\btext-outline\b/);
    expect(dashboardHtml).toContain('text-on-surface-variant');

    const archHtml = renderToStaticMarkup(
      <MemoryRouter>
        <FullstackArchitecture />
      </MemoryRouter>,
    );
    expect(archHtml).not.toMatch(/\btext-outline\b/);
    expect(archHtml).toContain('text-on-surface-variant');
  });
});

describe('Static WCAG 2.2 lint guardrails across frontend/src', () => {
  async function collectNonTestSourceFiles(): Promise<Array<{ relPath: string; content: string }>> {
    const fsModuleName: string = 'node:fs';
    const pathModuleName: string = 'node:path';
    const urlModuleName: string = 'node:url';
    const fs = (await import(/* @vite-ignore */ fsModuleName)) as {
      readdirSync: (
        dir: string,
        opts: { withFileTypes: true },
      ) => Array<{
        name: string;
        isDirectory: () => boolean;
      }>;
      readFileSync: (filePath: string, encoding: 'utf-8') => string;
    };
    const path = (await import(/* @vite-ignore */ pathModuleName)) as {
      join: (...parts: string[]) => string;
      relative: (from: string, to: string) => string;
    };
    const { fileURLToPath } = (await import(/* @vite-ignore */ urlModuleName)) as {
      fileURLToPath: (url: URL) => string;
    };

    const srcRoot = fileURLToPath(new URL('..', import.meta.url));
    const results: Array<{ relPath: string; content: string }> = [];

    const walk = (dir: string) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const fullPath = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          walk(fullPath);
        } else if (/\.(?:ts|tsx)$/.test(entry.name) && !/\.test\.(?:ts|tsx)$/.test(entry.name)) {
          results.push({
            relPath: path.relative(srcRoot, fullPath),
            content: fs.readFileSync(fullPath, 'utf-8'),
          });
        }
      }
    };

    walk(srcRoot);
    return results;
  }

  it('forbids raw text-amber-300 classes in frontend/src components', async () => {
    const files = await collectNonTestSourceFiles();
    const offenders: string[] = [];

    for (const file of files) {
      if (/\btext-amber-300\b/.test(file.content)) {
        offenders.push(file.relPath);
      }
    }

    expect(
      offenders,
      `Found raw text-amber-300 class (use text-solana-warning instead): ${offenders.join(', ')}`,
    ).toEqual([]);
  });

  it('requires role="img" whenever a Lucide icon carries an aria-label', async () => {
    const files = await collectNonTestSourceFiles();
    const offenders: string[] = [];

    for (const file of files) {
      const lucideImportMatches = file.content.matchAll(
        /import\s*\{([\s\S]*?)\}\s*from\s*['"]lucide-react['"]\s*;/g,
      );
      const iconNames = new Set<string>();
      for (const match of lucideImportMatches) {
        for (const specifier of match[1].split(',')) {
          const cleaned = specifier.trim();
          if (!cleaned) continue;
          const aliasMatch = cleaned.match(/^[A-Za-z0-9_]+\s+as\s+([A-Za-z0-9_]+)$/);
          iconNames.add(aliasMatch ? aliasMatch[1] : cleaned);
        }
      }

      for (const iconName of iconNames) {
        const tagRegex = new RegExp(`<${iconName}\\b([\\s\\S]*?)\\/?>`, 'g');
        for (const tagMatch of file.content.matchAll(tagRegex)) {
          const attrs = tagMatch[1];
          if (/\baria-label\s*=/.test(attrs) && !/\brole\s*=\s*["']img["']/.test(attrs)) {
            offenders.push(`${file.relPath}: <${iconName}>`);
          }
        }
      }
    }

    expect(
      offenders,
      `Found Lucide icon(s) with aria-label missing role="img": ${offenders.join(', ')}`,
    ).toEqual([]);
  });
});
