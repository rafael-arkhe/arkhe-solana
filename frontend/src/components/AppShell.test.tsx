// @vitest-environment jsdom

import { LAMPORTS_PER_SOL, PublicKey } from '@solana/web3.js';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { MemoryRouter, Route, Routes, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoutes, RouteLoadingFallback } from '../App';
import {
  DEFAULT_DEVNET_RPC,
  getNetworkOptions,
  type RpcPoolState,
  type SolanaNetworkId,
} from '../solana/config';
import {
  createInitialRpcPoolState,
  markEndpointFailure,
  selectNextHealthyEndpoint,
} from '../solana/rpcPool';
import type { WorkspaceMode } from '../solana/SolanaWorkspaceContext';
import { AppShell } from './AppShell';

const mockSetNetwork = vi.fn();
const mockSetMode = vi.fn();
const mockResetDemoWorkspace = vi.fn();
const mockRequestAirdrop = vi.fn();
const mockRefreshBalance = vi.fn();
const mockFailoverToNextHealthyRpc = vi.fn();
const mockSetCustomRpcUrl = vi.fn();
const mockSelectRpcEndpoint = vi.fn();
const mockWalletModalSetVisible = vi.fn();

const TEST_PUBKEY = new PublicKey('85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY');
let currentNetwork: SolanaNetworkId = 'devnet';
let currentMode: WorkspaceMode = 'live';
let currentBalanceSol: number | null = 1.234;
let currentPublicKey: PublicKey | null = null;
let currentRpcPool: RpcPoolState | undefined;

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: true,
    publicKey: currentPublicKey,
  }),
  useConnection: () => ({
    connection: {
      requestAirdrop: mockRequestAirdrop,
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
  useWalletModal: () => ({
    setVisible: mockWalletModalSetVisible,
  }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => {
    const options = getNetworkOptions();
    const activeEndpoint = currentRpcPool?.activeEndpoint ?? options[currentNetwork].endpoint;
    return {
      mode: currentMode,
      setMode: (next: WorkspaceMode) => {
        currentMode = next;
        mockSetMode(next);
      },
      resetDemoWorkspace: mockResetDemoWorkspace,
      network: currentNetwork,
      networkOption: {
        ...options[currentNetwork],
        endpoint: activeEndpoint,
      },
      setNetwork: (next: SolanaNetworkId) => {
        currentNetwork = next;
        mockSetNetwork(next);
      },
      rpcPool: currentRpcPool,
      failoverToNextHealthyRpc: mockFailoverToNextHealthyRpc,
      setCustomRpcUrl: mockSetCustomRpcUrl,
      selectRpcEndpoint: mockSelectRpcEndpoint,
      refreshBalance: mockRefreshBalance,
      telemetry: {
        slot: 312_450_000,
        latencyMs: 42,
        status: 'online' as const,
        lastUpdated: Date.now(),
        error: null,
      },
      refreshTelemetry: vi.fn(),
      balanceSol: currentBalanceSol,
      programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
      works: [],
      isLoadingWorks: false,
      worksError: null,
      refreshWorks: vi.fn(),
      mmrCheckpoint: null,
      isLoadingCheckpoint: false,
      refreshMmrCheckpoint: vi.fn(),
      activities: [],
      clearActivities: vi.fn(),
      executeAnchorTransaction: vi.fn(),
      registerDemoWork: vi.fn(),
      settleDemoRoyalty: vi.fn(),
      getDemoProofForWork: () => null,
      getRecordExplorerUrl: () => null,
    };
  },
}));

function RouteProbe() {
  const navigate = useNavigate();
  return (
    <div>
      <h1>Conteúdo Principal</h1>
      <button type="button" onClick={() => navigate('/royalties')}>
        Ir para Royalties
      </button>
    </div>
  );
}

function StatefulAppShellHarness({ initialEntries = ['/creator'] }: { initialEntries?: string[] }) {
  const [, setTick] = useState(0);
  mockSetNetwork.mockImplementation(() => {
    setTick((n) => n + 1);
  });

  return (
    <MemoryRouter initialEntries={initialEntries}>
      <Routes>
        <Route element={<AppShell />}>
          <Route path="/creator" element={<RouteProbe />} />
          <Route path="/royalties" element={<h1>Página de Royalties</h1>} />
        </Route>
      </Routes>
    </MemoryRouter>
  );
}

describe('AppShell accessibility', () => {
  beforeEach(() => {
    currentNetwork = 'devnet';
    currentMode = 'live';
    currentBalanceSol = 1.234;
    currentPublicKey = null;
    currentRpcPool = undefined;
    mockSetNetwork.mockReset();
    mockSetMode.mockReset();
    mockResetDemoWorkspace.mockReset();
    mockRequestAirdrop.mockReset();
    mockRefreshBalance.mockReset();
    mockFailoverToNextHealthyRpc.mockReset();
    mockSetCustomRpcUrl.mockReset();
    mockSelectRpcEndpoint.mockReset();
    mockWalletModalSetVisible.mockReset();
    if (typeof globalThis.ResizeObserver === 'undefined') {
      globalThis.ResizeObserver = class ResizeObserver {
        observe() {}
        unobserve() {}
        disconnect() {}
      };
    }
  });

  afterEach(() => {
    cleanup();
  });

  it('renders a skip link as the first focusable element that moves focus to #main-content', async () => {
    const user = userEvent.setup();
    render(<StatefulAppShellHarness />);

    await user.tab();
    const skipLink = screen.getByRole('link', { name: 'Pular para o conteúdo principal' });
    expect(document.activeElement).toBe(skipLink);
    expect(skipLink.getAttribute('href')).toBe('#main-content');

    const main = screen.getByRole('main');
    expect(main.getAttribute('id')).toBe('main-content');
    expect(main.getAttribute('tabindex')).toBe('-1');

    await user.click(skipLink);
    expect(document.activeElement).toBe(main);
  });

  it('exposes valid listbox ARIA attributes, supports keyboard navigation/typeahead, and restores focus on Escape', async () => {
    const user = userEvent.setup();
    render(<StatefulAppShellHarness />);

    const trigger = screen.getByRole('button', { name: /Solana Devnet/i });
    expect(trigger.getAttribute('aria-haspopup')).toBe('listbox');
    expect(trigger.getAttribute('aria-expanded')).toBe('false');

    // Open with Enter
    trigger.focus();
    await user.keyboard('{Enter}');

    const listbox = await screen.findByRole('listbox');
    expect(listbox.getAttribute('aria-label')).toBe('Selecionar rede Solana');
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    expect(trigger.getAttribute('aria-controls')).toBe(listbox.getAttribute('id'));

    const options = screen.getAllByRole('option');
    expect(options).toHaveLength(2);
    expect(options[0].getAttribute('aria-selected')).toBe('true');
    expect(options[1].getAttribute('aria-selected')).toBe('false');

    // Navigate with ArrowDown / End / Home
    await user.keyboard('{End}');
    await waitFor(() => {
      expect(listbox.getAttribute('aria-activedescendant')).toBe(options[1].getAttribute('id'));
    });

    await user.keyboard('{Home}');
    await waitFor(() => {
      expect(listbox.getAttribute('aria-activedescendant')).toBe(options[0].getAttribute('id'));
    });

    // Escape closes listbox and restores focus to trigger
    await user.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('listbox')).toBeNull();
    });
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(trigger);

    // Re-open with Space, typeahead "solana l", and select with Enter
    await user.keyboard(' ');
    const reopenedListbox = await screen.findByRole('listbox');
    const reopenedOptions = screen.getAllByRole('option');

    await user.keyboard('solana l');
    await waitFor(() => {
      expect(reopenedListbox.getAttribute('aria-activedescendant')).toBe(
        reopenedOptions[1].getAttribute('id'),
      );
    });

    await user.keyboard('{Enter}');
    await waitFor(() => {
      expect(screen.queryByRole('listbox')).toBeNull();
    });
    expect(mockSetNetwork).toHaveBeenCalledWith('localnet');
    expect(document.activeElement).toBe(trigger);
  });

  it('wires mobile disclosure aria-expanded/aria-controls, restores focus on Escape, and closes on route change', async () => {
    const user = userEvent.setup();
    render(<StatefulAppShellHarness />);

    const toggle = screen.getByRole('button', { name: 'Abrir menu de navegação' });
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByRole('navigation', { name: 'Navegação Mobile' })).toBeNull();

    // Open mobile disclosure
    await user.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(toggle.getAttribute('aria-label')).toBe('Fechar menu de navegação');

    const mobileNav = screen.getByRole('navigation', { name: 'Navegação Mobile' });
    expect(toggle.getAttribute('aria-controls')).toBe(mobileNav.getAttribute('id'));

    // Press Escape -> closes and restores focus to toggle
    await user.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('navigation', { name: 'Navegação Mobile' })).toBeNull();
    });
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(toggle);

    // Open again and trigger a route change -> drawer closes cleanly
    await user.click(toggle);
    expect(screen.getByRole('navigation', { name: 'Navegação Mobile' })).toBeTruthy();

    await user.click(screen.getByRole('button', { name: 'Ir para Royalties' }));
    await waitFor(() => {
      expect(screen.queryByRole('navigation', { name: 'Navegação Mobile' })).toBeNull();
    });
    expect(screen.getByRole('heading', { name: 'Página de Royalties' })).toBeTruthy();
  });

  it('programmatically disables the network ShellListbox trigger in Demo mode and ignores keyboard activation', async () => {
    currentMode = 'demo';
    const user = userEvent.setup();
    render(<StatefulAppShellHarness />);

    const trigger = screen.getByRole('button', { name: /Solana Devnet/i }) as HTMLButtonElement;
    expect(trigger.disabled).toBe(true);
    expect(trigger.hasAttribute('disabled')).toBe(true);
    expect(trigger.className).not.toContain('pointer-events-none');

    // Attempt keyboard activation and pointer click — listbox must remain closed
    trigger.focus();
    await user.keyboard('{Enter}');
    await user.keyboard(' ');
    await user.keyboard('{ArrowDown}');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(mockSetNetwork).not.toHaveBeenCalled();

    // ThemeToggle is mounted with accessible theme buttons
    const themeToggle = document.querySelector('[data-slot="theme-toggle"]');
    expect(themeToggle).not.toBeNull();
    expect(screen.getByTestId('theme-light')).toBeTruthy();
    expect(screen.getByTestId('theme-dark')).toBeTruthy();
  });

  it('renders opaque high-contrast active mode pill and syncs header height CSS variable', () => {
    const originalResizeObserver = globalThis.ResizeObserver;
    let resizeCallback: ResizeObserverCallback | null = null;
    const observedElements: Element[] = [];
    const disconnectSpy = vi.fn();

    class MockResizeObserver implements ResizeObserver {
      constructor(callback: ResizeObserverCallback) {
        resizeCallback = callback;
      }
      observe(target: Element) {
        observedElements.push(target);
      }
      unobserve() {}
      disconnect() {
        disconnectSpy();
      }
    }

    globalThis.ResizeObserver = MockResizeObserver;
    document.documentElement.style.removeProperty('--arkhe-header-height');

    try {
      const { unmount } = render(<StatefulAppShellHarness />);

      const liveBtn = screen.getByTestId('mode-live-btn');
      expect(liveBtn.getAttribute('aria-pressed')).toBe('true');
      expect(liveBtn.className).toContain('bg-secondary-container');
      expect(liveBtn.className).toContain('border-secondary-fixed');
      expect(liveBtn.className).toContain('text-on-secondary-container');
      expect(liveBtn.className).not.toContain('bg-secondary-fixed/15');
      expect(liveBtn.className).not.toContain('border-secondary-fixed/40');

      const header = document.querySelector('header');
      expect(header).not.toBeNull();
      expect(header?.textContent).toContain('#312.450.000');
      expect(header?.textContent).not.toContain('#312,450,000');
      expect(observedElements).toContain(header!);
      expect(resizeCallback).not.toBeNull();

      resizeCallback!(
        [
          {
            target: header!,
            contentRect: { height: 112 } as DOMRectReadOnly,
            borderBoxSize: [{ blockSize: 112, inlineSize: 390 } as ResizeObserverSize],
            contentBoxSize: [{ blockSize: 112, inlineSize: 390 } as ResizeObserverSize],
            devicePixelContentBoxSize: [],
          },
        ],
        {} as ResizeObserver,
      );

      expect(document.documentElement.style.getPropertyValue('--arkhe-header-height')).toBe(
        '112px',
      );

      unmount();
      expect(disconnectSpy).toHaveBeenCalled();
      expect(document.documentElement.style.getPropertyValue('--arkhe-header-height')).toBe('');
    } finally {
      globalThis.ResizeObserver = originalResizeObserver;
      document.documentElement.style.removeProperty('--arkhe-header-height');
    }
  });

  it('fails over to the next healthy RPC endpoint on HTTP 429 and opens the Devnet onboarding wizard for 0 SOL wallets', async () => {
    const user = userEvent.setup();
    const fallbackUrl = 'https://rpc-fallback.arkhe.example';
    const initialPool = createInitialRpcPoolState('devnet', {
      envFallbacks: fallbackUrl,
      customRpcUrl: null,
    });
    // Ensure default Devnet is active first
    const poolWithDefaultActive: RpcPoolState = {
      ...initialPool,
      activeEndpoint: DEFAULT_DEVNET_RPC,
    };

    const degradedPool = markEndpointFailure(
      poolWithDefaultActive,
      DEFAULT_DEVNET_RPC,
      new Error('429 Too Many Requests'),
    );
    const probeFn = vi.fn(async (url: string) => {
      if (url === fallbackUrl) return 312_999_001;
      throw new Error('429 Too Many Requests');
    });

    const { nextState, selectedEndpoint } = await selectNextHealthyEndpoint(degradedPool, {
      probeFn,
    });
    expect(selectedEndpoint).toBe(fallbackUrl);
    expect(nextState.activeEndpoint).toBe(fallbackUrl);
    expect(nextState.endpoints.find((ep) => ep.url === DEFAULT_DEVNET_RPC)?.status).toBe(
      'degraded',
    );
    expect(nextState.endpoints.find((ep) => ep.url === fallbackUrl)?.status).toBe('healthy');

    // Render AppShell with 0.000 SOL balance and the failed-over RPC pool
    currentRpcPool = nextState;
    currentBalanceSol = 0;
    currentPublicKey = TEST_PUBKEY;
    mockRequestAirdrop.mockResolvedValue('5xAirdropSignature111111111111111111111111111111111');
    mockRefreshBalance.mockResolvedValue(undefined);

    render(<StatefulAppShellHarness />);

    const zeroBalancePill = screen.getByTestId('sol-balance-pill');
    expect(zeroBalancePill.textContent).toContain('0.000 SOL');
    expect(zeroBalancePill.textContent).toContain('Obter SOL');

    await user.click(zeroBalancePill);

    const modal = await screen.findByTestId('devnet-onboarding-modal');
    expect(modal.getAttribute('role')).toBe('dialog');
    expect(modal.getAttribute('aria-modal')).toBe('true');

    // Step 3 is active directly for 0 SOL wallets
    const airdropButton = screen.getByTestId('request-airdrop-btn');
    await user.click(airdropButton);

    await waitFor(() => {
      expect(mockRequestAirdrop).toHaveBeenCalledWith(TEST_PUBKEY, LAMPORTS_PER_SOL);
    });
    expect(mockRefreshBalance).toHaveBeenCalled();

    const faucetLink = screen.getByRole('link', { name: /Abrir Faucet Oficial/i });
    expect(faucetLink.getAttribute('href')).toBe('https://faucet.solana.com/');
  });

  it('traps focus inside DevnetOnboardingModal while open and restores focus to its trigger on Escape', async () => {
    const user = userEvent.setup();
    currentRpcPool = createInitialRpcPoolState('devnet', {
      envFallbacks: 'https://rpc-fallback.arkhe.example',
      customRpcUrl: null,
    });
    render(<StatefulAppShellHarness />);

    const trigger = screen.getByTestId('devnet-onboarding-trigger');
    trigger.focus();
    await user.click(trigger);

    const dialog = await screen.findByRole('dialog');
    expect(dialog.contains(document.activeElement)).toBe(true);

    // Tab forward multiple times — focus must never leave the dialog
    for (let i = 0; i < 15; i++) {
      await user.tab();
      expect(dialog.contains(document.activeElement)).toBe(true);
    }

    // Shift+Tab backward — focus must stay trapped inside the dialog
    for (let i = 0; i < 5; i++) {
      await user.tab({ shift: true });
      expect(dialog.contains(document.activeElement)).toBe(true);
    }

    // Escape closes modal and restores focus to the trigger
    await user.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).toBeNull();
    });
    expect(document.activeElement).toBe(trigger);
  });

  it('blocks automatic failover while a transaction signature is in flight and hides RPC wizard in Demo mode', async () => {
    const probeFn = vi.fn(async () => 312_555_000);
    const pool = createInitialRpcPoolState('devnet', {
      envFallbacks: 'https://rpc-fallback.arkhe.example',
      customRpcUrl: null,
    });
    const blockedPool: RpcPoolState = {
      ...pool,
      isFailoverBlocked: true,
    };

    const { selectedEndpoint } = await selectNextHealthyEndpoint(blockedPool, { probeFn });
    expect(selectedEndpoint).toBeNull();
    expect(probeFn).not.toHaveBeenCalled();

    currentMode = 'demo';
    render(<StatefulAppShellHarness />);
    expect(screen.queryByTestId('devnet-onboarding-trigger')).toBeNull();
    expect(screen.queryByTestId('sol-balance-pill')).toBeNull();
  });

  it('formats telemetry slot with pt-BR thousands separators', () => {
    const { container } = render(<StatefulAppShellHarness />);

    const header = container.querySelector('header');
    expect(header).not.toBeNull();
    expect(header?.textContent).toContain('#312.450.000');
    expect(header?.textContent).not.toContain('#312,450,000');
  });

  it('exposes accessible role="status" and aria-busy="true" on RouteLoadingFallback', () => {
    render(<RouteLoadingFallback label="Carregando Arquitetura..." />);

    const status = screen.getByRole('status');
    expect(status.getAttribute('aria-busy')).toBe('true');
    expect(status.getAttribute('aria-live')).toBe('polite');
    expect(status.textContent).toContain('Carregando Arquitetura...');
  });

  it('renders /creator synchronously and lazy-loads all secondary routes offline', async () => {
    currentMode = 'demo';

    // /creator must render synchronously without waiting for React.lazy Suspense
    const creatorRender = render(
      <MemoryRouter initialEntries={['/creator']}>
        <AppRoutes />
      </MemoryRouter>,
    );
    expect(
      screen.getByRole('heading', { level: 1, name: /Obras Ancoradas na Solana/i }),
    ).toBeTruthy();
    creatorRender.unmount();

    const lazyRouteExpectations: Array<{ path: string; heading: RegExp }> = [
      { path: '/', heading: /Obras Ancoradas na Solana/i },
      { path: '/architecture', heading: /Arquitetura do Protocolo Arkhe/i },
      { path: '/wormgraph', heading: /WormGraph|Proveniência/i },
      { path: '/royalties', heading: /Royalties|Liquidação/i },
      { path: '/registration', heading: /Registrar|Registro/i },
      { path: '/benchmark', heading: /Benchmark BLAKE3/i },
    ];

    for (const { path, heading } of lazyRouteExpectations) {
      const { unmount } = render(
        <MemoryRouter initialEntries={[path]}>
          <AppRoutes />
        </MemoryRouter>,
      );

      const h1 = await screen.findByRole('heading', { level: 1, name: heading });
      expect(h1).toBeTruthy();
      unmount();
    }
  });
});
