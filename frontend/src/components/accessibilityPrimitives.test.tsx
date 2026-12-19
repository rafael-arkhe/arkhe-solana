// @vitest-environment jsdom

import { cleanup, render } from '@testing-library/react';
import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoutes } from '../App';
import { getNetworkOptions } from '../solana/config';
import { DevnetOnboardingModal } from './DevnetOnboardingModal';
import {
  assertReflowAndTargetSize,
  IconActionButton,
  IconActionLink,
  WCAG_MIN_TARGET_SIZE_PX,
  WCAG_REFLOW_VIEWPORT_WIDTH_PX,
} from './IconAction';
import { NetworkListbox } from './NetworkListbox';
import { resolveListboxKeyAction, resolveTriggerKeyAction } from './networkListboxKeyboard';

const mockUseWallet = vi.fn();
const mockUseSolanaWorkspace = vi.fn();

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => mockUseWallet(),
  useConnection: () => ({
    connection: {
      requestAirdrop: vi.fn(),
      getSlot: vi.fn(),
    },
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" className={className}>
      Conectar Carteira
    </button>
  ),
  useWalletModal: () => ({ setVisible: vi.fn() }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockUseSolanaWorkspace(),
}));

import CreatorDashboard from '../pages/CreatorDashboard';
import { AppShell } from './AppShell';

const NETWORK_OPTIONS = Object.values(getNetworkOptions());

function setupMockWorkspace(overrides: Record<string, unknown> = {}) {
  mockUseWallet.mockReturnValue({
    connected: false,
    publicKey: null,
  });

  mockUseSolanaWorkspace.mockReturnValue({
    mode: 'live',
    network: 'devnet',
    networkOption: NETWORK_OPTIONS[0],
    setNetwork: vi.fn(),
    telemetry: {
      status: 'online',
      slot: 123456,
      latencyMs: 42,
    },
    balanceSol: null,
    works: [
      {
        signature: '5abc1234567890signature1234567890abcdef',
        recordHashHex: 'a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2',
        title: 'Obra Ancorada On-Chain',
        version: 'v1',
        isDemo: false,
      },
    ],
    isLoadingWorks: false,
    worksError: null,
    refreshWorks: vi.fn(),
    programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
    getDemoProofForWork: vi.fn(() => null),
    getRecordExplorerUrl: ({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
      isDemo ? null : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
    activities: [],
    isLoadingActivities: false,
    activitiesError: null,
    refreshActivities: vi.fn(),
    ...overrides,
  });
}

describe('AppShell accessibility landmarks and controls', () => {
  it('renders a Portuguese skip link as the first anchor targeting #main-content and sets tabIndex=-1 on main', () => {
    setupMockWorkspace();
    const html = renderToStaticMarkup(
      <MemoryRouter initialEntries={['/creator']}>
        <AppShell />
      </MemoryRouter>,
    );

    const skipLinkIndex = html.indexOf('href="#main-content"');
    const headerIndex = html.indexOf('<header');
    expect(skipLinkIndex).toBeGreaterThan(-1);
    expect(headerIndex).toBeGreaterThan(skipLinkIndex);
    expect(html).toContain('Pular para o conteúdo principal');
    expect(html).toMatch(/<main[^>]*id="main-content"[^>]*tabindex="-1"/);
  });

  it('links mobile toggle aria-expanded and aria-controls to #mobile-nav-drawer', () => {
    setupMockWorkspace();
    const closedHtml = renderToStaticMarkup(
      <MemoryRouter initialEntries={['/creator']}>
        <AppShell defaultMobileNavOpen={false} />
      </MemoryRouter>,
    );

    expect(closedHtml).toContain('aria-expanded="false"');
    expect(closedHtml).toContain('aria-controls="mobile-nav-drawer"');
    expect(closedHtml).toContain('aria-label="Abrir menu de navegação"');
    expect(closedHtml).not.toContain('id="mobile-nav-drawer"');

    const openHtml = renderToStaticMarkup(
      <MemoryRouter initialEntries={['/creator']}>
        <AppShell defaultMobileNavOpen={true} />
      </MemoryRouter>,
    );

    expect(openHtml).toContain('aria-expanded="true"');
    expect(openHtml).toContain('aria-controls="mobile-nav-drawer"');
    expect(openHtml).toContain('aria-label="Fechar menu de navegação"');
    expect(openHtml).toMatch(/<nav[^>]*id="mobile-nav-drawer"[^>]*aria-label="Navegação Mobile"/);
  });
});

describe('NetworkListbox ARIA semantics and keyboard navigation', () => {
  it('binds aria-controls on trigger to the open listbox id and exposes aria-selected on options', () => {
    const html = renderToStaticMarkup(
      <NetworkListbox
        network="devnet"
        networkOption={NETWORK_OPTIONS[0]}
        options={NETWORK_OPTIONS}
        statusDotClass="bg-secondary-fixed"
        slotLabel="Slot 123,456"
        latencyMs={42}
        onSelect={vi.fn()}
        defaultOpen={true}
      />,
    );

    expect(html).toContain('aria-haspopup="listbox"');
    expect(html).toContain('aria-expanded="true"');

    const controlsMatch = html.match(/aria-controls="([^"]+)"/);
    expect(controlsMatch).not.toBeNull();
    const listboxId = controlsMatch![1];
    expect(html).toContain(`id="${listboxId}" role="listbox"`);
    expect(html).toContain('role="option" aria-selected="true"');
    expect(html).toContain('role="option" aria-selected="false"');
  });

  it('supports ArrowDown, ArrowUp, Home, End, Enter, Space, Escape, and Tab keyboard transitions', () => {
    expect(resolveTriggerKeyAction('ArrowDown', 1, 2)).toEqual({ type: 'open', focusIndex: 1 });
    expect(resolveTriggerKeyAction('ArrowUp', 0, 2)).toEqual({ type: 'open', focusIndex: 0 });
    expect(resolveTriggerKeyAction('Home', 1, 2)).toEqual({ type: 'open', focusIndex: 0 });
    expect(resolveTriggerKeyAction('End', 0, 2)).toEqual({ type: 'open', focusIndex: 1 });

    expect(resolveListboxKeyAction('ArrowDown', 0, 2)).toEqual({ type: 'move', nextIndex: 1 });
    expect(resolveListboxKeyAction('ArrowDown', 1, 2)).toEqual({ type: 'move', nextIndex: 0 });
    expect(resolveListboxKeyAction('ArrowUp', 0, 2)).toEqual({ type: 'move', nextIndex: 1 });
    expect(resolveListboxKeyAction('Home', 1, 2)).toEqual({ type: 'move', nextIndex: 0 });
    expect(resolveListboxKeyAction('End', 0, 2)).toEqual({ type: 'move', nextIndex: 1 });

    expect(resolveListboxKeyAction('Enter', 1, 2)).toEqual({
      type: 'select',
      index: 1,
      restoreFocus: true,
    });
    expect(resolveListboxKeyAction(' ', 0, 2)).toEqual({
      type: 'select',
      index: 0,
      restoreFocus: true,
    });
    expect(resolveListboxKeyAction('Escape', 0, 2)).toEqual({
      type: 'close',
      restoreFocus: true,
    });
    expect(resolveListboxKeyAction('Tab', 0, 2)).toEqual({
      type: 'close',
      restoreFocus: false,
    });
  });
});

describe('IconAction primitives and CreatorDashboard integration', () => {
  it('enforces minimum 24x24 target size utilities and explicit aria-label on IconActionButton and IconActionLink', () => {
    const buttonHtml = renderToStaticMarkup(
      <IconActionButton aria-label="Copiar hash BLAKE3">
        <span aria-hidden="true" />
      </IconActionButton>,
    );
    expect(buttonHtml).toContain('aria-label="Copiar hash BLAKE3"');
    expect(buttonHtml).toContain('min-w-6 min-h-6 p-1.5');
    expect(buttonHtml).toContain('type="button"');

    const linkHtml = renderToStaticMarkup(
      <IconActionLink
        href="https://explorer.solana.com/tx/abc?cluster=devnet"
        aria-label="Abrir transação no Solana Explorer"
      >
        <span aria-hidden="true" />
      </IconActionLink>,
    );
    expect(linkHtml).toContain('aria-label="Abrir transação no Solana Explorer"');
    expect(linkHtml).toContain('min-w-6 min-h-6 p-1.5');
    expect(linkHtml).toContain('href="https://explorer.solana.com/tx/abc?cluster=devnet"');
  });

  it('renders accessible icon actions and a polite aria-live status region in CreatorDashboard', () => {
    setupMockWorkspace();
    const html = renderToStaticMarkup(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    expect(html).toContain('aria-label="Copiar hash BLAKE3"');
    expect(html).toContain('aria-label="Copiar assinatura da transação"');
    expect(html).toContain('aria-label="Abrir transação no Solana Explorer"');
    expect(html).toContain('min-w-6 min-h-6 p-1.5');
    expect(html).toMatch(/role="status"[^>]*aria-live="polite"/);
  });
});

describe('WCAG 2.2 SC 1.4.10 Reflow (320px) and SC 2.5.8 Target Size (24x24px)', () => {
  beforeEach(() => {
    if (typeof globalThis.ResizeObserver === 'undefined') {
      globalThis.ResizeObserver = class ResizeObserver {
        observe() {}
        unobserve() {}
        disconnect() {}
      };
    }
    Object.defineProperty(window, 'innerWidth', {
      configurable: true,
      writable: true,
      value: WCAG_REFLOW_VIEWPORT_WIDTH_PX,
    });
  });

  afterEach(() => {
    cleanup();
  });

  it('enforces_320px_reflow_and_24px_targets_in_app_and_onboarding_modal', () => {
    setupMockWorkspace({
      setMode: vi.fn(),
      resetDemoWorkspace: vi.fn(),
      refreshBalance: vi.fn(),
      probeRpcEndpoint: vi.fn(),
      failoverToNextHealthyRpc: vi.fn(),
      setCustomRpcUrl: vi.fn(() => ({ ok: true, valid: true })),
      selectRpcEndpoint: vi.fn(),
    });

    // 1. Validate App.tsx (AppRoutes -> AppShell + CreatorDashboard) at 320px viewport
    const appRender = render(
      <MemoryRouter initialEntries={['/creator']}>
        <AppRoutes />
      </MemoryRouter>,
    );
    const appResult = assertReflowAndTargetSize(appRender.container, {
      viewportWidth: WCAG_REFLOW_VIEWPORT_WIDTH_PX,
      minTargetSize: WCAG_MIN_TARGET_SIZE_PX,
    });
    expect(appResult.checkedContainers).toBeGreaterThan(0);
    expect(appResult.checkedTargets).toBeGreaterThan(0);
    appRender.unmount();

    // 2. Validate DevnetOnboardingModal across all 3 onboarding steps at 320px viewport
    for (const step of [1, 2, 3] as const) {
      const modalRender = render(
        <DevnetOnboardingModal isOpen={true} onClose={vi.fn()} initialStep={step} />,
      );
      const modalResult = assertReflowAndTargetSize(modalRender.container, {
        viewportWidth: WCAG_REFLOW_VIEWPORT_WIDTH_PX,
        minTargetSize: WCAG_MIN_TARGET_SIZE_PX,
      });
      expect(modalResult.checkedContainers).toBeGreaterThan(0);
      expect(modalResult.checkedTargets).toBeGreaterThan(0);
      modalRender.unmount();
    }

    // 3. Fail-closed verification: horizontal overflow (scrollWidth > clientWidth) MUST fail
    const overflowRoot = document.createElement('div');
    const overflowingSection = document.createElement('section');
    Object.defineProperty(overflowingSection, 'clientWidth', { value: 320 });
    Object.defineProperty(overflowingSection, 'scrollWidth', { value: 420 });
    overflowRoot.appendChild(overflowingSection);
    expect(() =>
      assertReflowAndTargetSize(overflowRoot, {
        viewportWidth: WCAG_REFLOW_VIEWPORT_WIDTH_PX,
        minTargetSize: WCAG_MIN_TARGET_SIZE_PX,
      }),
    ).toThrow(/WCAG 2\.2 SC 1\.4\.10/);

    // 4. 2D layout exception (e.g. data table / overflow-x-auto) is permitted
    const tableExceptionRoot = document.createElement('div');
    const scrollableTable = document.createElement('table');
    Object.defineProperty(scrollableTable, 'clientWidth', { value: 320 });
    Object.defineProperty(scrollableTable, 'scrollWidth', { value: 640 });
    tableExceptionRoot.appendChild(scrollableTable);
    expect(() =>
      assertReflowAndTargetSize(tableExceptionRoot, {
        viewportWidth: WCAG_REFLOW_VIEWPORT_WIDTH_PX,
        minTargetSize: WCAG_MIN_TARGET_SIZE_PX,
      }),
    ).not.toThrow();

    // 5. Fail-closed verification: interactive target < 24x24px MUST fail
    const tinyTargetRoot = document.createElement('div');
    const tinyButton = document.createElement('button');
    tinyButton.type = 'button';
    tinyButton.textContent = 'X';
    tinyButton.getBoundingClientRect = () =>
      ({
        width: 20,
        height: 20,
        top: 0,
        left: 0,
        right: 20,
        bottom: 20,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      }) as DOMRect;
    tinyTargetRoot.appendChild(tinyButton);
    expect(() =>
      assertReflowAndTargetSize(tinyTargetRoot, {
        viewportWidth: WCAG_REFLOW_VIEWPORT_WIDTH_PX,
        minTargetSize: WCAG_MIN_TARGET_SIZE_PX,
      }),
    ).toThrow(/WCAG 2\.2 SC 2\.5\.8/);
  });
});
