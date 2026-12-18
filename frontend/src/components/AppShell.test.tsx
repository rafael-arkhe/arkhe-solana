// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { MemoryRouter, Route, Routes, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoutes, RouteLoadingFallback } from '../App';
import {
  getNetworkOptions,
  SOLANA_CUSTOM_RPC_STORAGE_KEY,
  SOLANA_FAUCET_URL,
  SOLANA_NETWORK_STORAGE_KEY,
  type SolanaNetworkId,
  validateCustomRpcUrl,
} from '../solana/config';
import type { AirdropStatus, WorkspaceMode } from '../solana/SolanaWorkspaceContext';
import { AppShell } from './AppShell';

const mockSetNetwork = vi.fn();
const mockSetMode = vi.fn();
const mockResetDemoWorkspace = vi.fn();
const mockSetCustomRpcUrl = vi.fn();
const mockRequestDevnetAirdrop = vi.fn();
let currentNetwork: SolanaNetworkId = 'devnet';
let currentMode: WorkspaceMode = 'live';
let currentCustomRpcUrl = '';
let currentBalanceSol: number | null = 1.234;
let currentAirdropStatus: AirdropStatus = { state: 'idle', message: null, signature: null };
let currentCustomRpcEditorOpen = false;

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({
    connection: {},
  }),
  useWallet: () => ({
    connected: true,
    publicKey: null,
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" className={className}>
      Conectar Carteira
    </button>
  ),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => {
    const options = getNetworkOptions(currentCustomRpcUrl);
    return {
      mode: currentMode,
      setMode: (next: WorkspaceMode) => {
        currentMode = next;
        mockSetMode(next);
      },
      resetDemoWorkspace: mockResetDemoWorkspace,
      network: currentNetwork,
      networkOption: options[currentNetwork],
      setNetwork: (next: SolanaNetworkId) => {
        currentNetwork = next;
        window.localStorage.setItem(SOLANA_NETWORK_STORAGE_KEY, next);
        mockSetNetwork(next);
      },
      customRpcUrl: currentCustomRpcUrl,
      setCustomRpcUrl: (url: string) => {
        const result = validateCustomRpcUrl(url);
        if (result.valid && result.normalizedUrl) {
          currentCustomRpcUrl = result.normalizedUrl;
          currentNetwork = 'custom';
          window.localStorage.setItem(SOLANA_CUSTOM_RPC_STORAGE_KEY, result.normalizedUrl);
          window.localStorage.setItem(SOLANA_NETWORK_STORAGE_KEY, 'custom');
        }
        mockSetCustomRpcUrl(url, result);
        return result;
      },
      isCustomRpcEditorOpen: currentMode === 'demo' ? false : currentCustomRpcEditorOpen,
      openCustomRpcEditor: () => {
        currentCustomRpcEditorOpen = true;
        mockSetNetwork('__open_custom_rpc__');
      },
      closeCustomRpcEditor: () => {
        currentCustomRpcEditorOpen = false;
        mockSetNetwork('__close_custom_rpc__');
      },
      telemetry: {
        slot: 312_450_000,
        latencyMs: 42,
        status: 'online' as const,
        lastUpdated: Date.now(),
        error: null,
      },
      refreshTelemetry: vi.fn(),
      balanceSol: currentMode === 'demo' ? null : currentBalanceSol,
      airdropStatus:
        currentMode === 'demo'
          ? { state: 'idle' as const, message: null, signature: null }
          : currentAirdropStatus,
      requestDevnetAirdrop: mockRequestDevnetAirdrop,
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
  const bump = () => setTick((n) => n + 1);
  mockSetNetwork.mockImplementation(bump);
  mockSetMode.mockImplementation(bump);
  mockSetCustomRpcUrl.mockImplementation(bump);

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
    window.localStorage.clear();
    currentNetwork = 'devnet';
    currentMode = 'live';
    currentCustomRpcUrl = '';
    currentBalanceSol = 1.234;
    currentAirdropStatus = { state: 'idle', message: null, signature: null };
    currentCustomRpcEditorOpen = false;
    mockSetNetwork.mockReset();
    mockSetMode.mockReset();
    mockResetDemoWorkspace.mockReset();
    mockSetCustomRpcUrl.mockReset();
    mockRequestDevnetAirdrop.mockReset();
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
    expect(options).toHaveLength(3);
    expect(options[0].getAttribute('aria-selected')).toBe('true');
    expect(options[1].getAttribute('aria-selected')).toBe('false');
    expect(options[2].getAttribute('aria-selected')).toBe('false');

    // Navigate with ArrowDown / End / Home
    await user.keyboard('{End}');
    await waitFor(() => {
      expect(listbox.getAttribute('aria-activedescendant')).toBe(options[2].getAttribute('id'));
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

  it('persists a validated custom RPC URL and renders Devnet airdrop recovery for 0.000 SOL wallets', async () => {
    currentBalanceSol = 0;
    const user = userEvent.setup();
    render(<StatefulAppShellHarness />);

    // Connected 0.000 SOL wallet displays balance pill, Solicitar 1 SOL button, and Faucet fallback
    const balancePill = screen.getByTestId('sol-balance-pill');
    expect(balancePill.textContent).toContain('0.000 SOL');
    const airdropBtn = screen.getByRole('button', { name: 'Solicitar 1 SOL' });
    const faucetLink = screen.getByTestId('solana-faucet-link');
    expect(faucetLink.getAttribute('href')).toBe(SOLANA_FAUCET_URL);

    await user.click(airdropBtn);
    expect(mockRequestDevnetAirdrop).toHaveBeenCalledTimes(1);

    // Open network selector and choose RPC Personalizado
    const trigger = screen.getByRole('button', { name: /Solana Devnet/i });
    await user.click(trigger);
    const customOption = await screen.findByRole('option', { name: 'RPC Personalizado' });
    await user.click(customOption);

    // Inline URL form opens and rejects insecure schemes / remote HTTP
    const input = await screen.findByTestId('custom-rpc-url-input');
    const saveBtn = screen.getByRole('button', { name: 'Salvar RPC' });

    await user.clear(input);
    await user.type(input, 'javascript:alert(1)');
    await user.click(saveBtn);
    expect(screen.getByRole('alert').textContent).toContain('Esquema de URL não suportado');
    expect(window.localStorage.getItem(SOLANA_CUSTOM_RPC_STORAGE_KEY)).toBeNull();

    await user.clear(input);
    await user.type(input, 'http://rpc-remoto.example.com');
    await user.click(saveBtn);
    expect(screen.getByRole('alert').textContent).toContain('URLs HTTP remotas não são permitidas');
    expect(window.localStorage.getItem(SOLANA_CUSTOM_RPC_STORAGE_KEY)).toBeNull();

    // Valid HTTPS URL is persisted to localStorage and activates RPC Personalizado
    await user.clear(input);
    await user.type(input, 'https://devnet-custom.arkhe.example');
    await user.click(saveBtn);

    expect(window.localStorage.getItem(SOLANA_CUSTOM_RPC_STORAGE_KEY)).toBe(
      'https://devnet-custom.arkhe.example',
    );
    expect(window.localStorage.getItem(SOLANA_NETWORK_STORAGE_KEY)).toBe('custom');
    expect(screen.queryByTestId('custom-rpc-form')).toBeNull();
    expect(trigger.textContent).toContain('RPC Personalizado');
    expect(screen.getByTestId('edit-custom-rpc-btn')).toBeTruthy();

    // Switching to Demo Offline hides airdrop controls and keeps network selector disabled
    await user.click(screen.getByTestId('mode-demo-btn'));
    expect(screen.queryByTestId('sol-balance-pill')).toBeNull();
    expect(screen.queryByTestId('request-airdrop-btn')).toBeNull();
    expect(screen.queryByTestId('custom-rpc-form')).toBeNull();
    expect(screen.queryByTestId('edit-custom-rpc-btn')).toBeNull();
    expect((trigger as HTMLButtonElement).disabled).toBe(true);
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
