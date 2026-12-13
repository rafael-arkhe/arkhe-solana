// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SolanaWorkspaceContextValue, WorkspaceMode } from '../solana/SolanaWorkspaceContext';

// Enable React act environment for Vitest + happy-dom
(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mockState = vi.hoisted(() => ({
  connected: true,
  mode: 'live' as WorkspaceMode,
  setMode: vi.fn(),
  resetDemoWorkspace: vi.fn(),
  setNetwork: vi.fn(),
  setWalletModalVisible: vi.fn(),
}));

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: mockState.connected,
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" data-testid="wallet-multi-btn" className={className}>
      Select Wallet
    </button>
  ),
  useWalletModal: () => ({
    setVisible: mockState.setWalletModalVisible,
  }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: (): Partial<SolanaWorkspaceContextValue> => ({
    mode: mockState.mode,
    setMode: mockState.setMode,
    resetDemoWorkspace: mockState.resetDemoWorkspace,
    network: 'devnet',
    networkOption: {
      id: 'devnet',
      label: 'Solana Devnet',
      shortLabel: 'Devnet',
      endpoint: 'https://api.devnet.solana.com',
      explorerClusterParam: '?cluster=devnet',
    },
    setNetwork: mockState.setNetwork,
    telemetry:
      mockState.mode === 'demo'
        ? { slot: null, latencyMs: null, status: 'paused', lastUpdated: null, error: null }
        : { slot: 312_450_100, latencyMs: 42, status: 'online', lastUpdated: Date.now(), error: null },
    balanceSol: mockState.mode === 'demo' ? null : 2.5,
  }),
}));

import { AppShell } from './AppShell';
import { ConnectWalletBanner } from './WalletPromptBanner';

describe('AppShell', () => {
  let container: HTMLDivElement;
  let root: Root;

  const renderShell = (outletContent = <div data-testid="route-outlet">Creator Content</div>) => {
    act(() => {
      root.render(
        <MemoryRouter initialEntries={['/creator']}>
          <Routes>
            <Route element={<AppShell />}>
              <Route path="/creator" element={outletContent} />
            </Route>
          </Routes>
        </MemoryRouter>
      );
    });
  };

  beforeEach(() => {
    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);
    mockState.connected = true;
    mockState.mode = 'live';
    mockState.setMode.mockReset();
    mockState.resetDemoWorkspace.mockReset();
    mockState.setNetwork.mockReset();
    mockState.setWalletModalVisible.mockReset();
  });

  afterEach(() => {
    act(() => {
      root.unmount();
    });
    container.remove();
  });

  it('renders a closed header landmark with exactly one WalletMultiButton and live telemetry', () => {
    renderShell();

    const header = container.querySelector('header');
    const main = container.querySelector('main');
    expect(header).not.toBeNull();
    expect(main).not.toBeNull();
    expect(header?.contains(main)).toBe(false);

    const walletButtons = container.querySelectorAll('[data-testid="wallet-multi-btn"]');
    expect(walletButtons.length).toBe(1);

    const networkButton = container.querySelector<HTMLButtonElement>(
      '[data-testid="network-selector-btn"]'
    );
    expect(networkButton).not.toBeNull();
    expect(networkButton?.disabled).toBe(false);

    const balancePill = container.querySelector('[data-testid="sol-balance-pill"]');
    expect(balancePill?.textContent).toContain('2.500 SOL');

    expect(container.querySelector('[data-testid="offline-demo-banner"]')).toBeNull();
  });

  it('switches modes via the top bar toggle and disables network selector in demo mode', () => {
    renderShell();

    const demoBtn = container.querySelector<HTMLButtonElement>('[data-testid="mode-demo-btn"]');
    const liveBtn = container.querySelector<HTMLButtonElement>('[data-testid="mode-live-btn"]');
    expect(demoBtn).not.toBeNull();
    expect(liveBtn).not.toBeNull();
    expect(liveBtn?.getAttribute('aria-pressed')).toBe('true');
    expect(demoBtn?.getAttribute('aria-pressed')).toBe('false');

    act(() => {
      demoBtn?.click();
    });
    expect(mockState.setMode).toHaveBeenCalledWith('demo');

    // Re-render in demo mode
    mockState.mode = 'demo';
    renderShell();

    const networkButton = container.querySelector<HTMLButtonElement>(
      '[data-testid="network-selector-btn"]'
    );
    expect(networkButton?.disabled).toBe(true);
    expect(container.querySelector('[data-testid="sol-balance-pill"]')).toBeNull();
    expect(container.querySelector('[data-testid="offline-demo-banner"]')).not.toBeNull();

    act(() => {
      container.querySelector<HTMLButtonElement>('[data-testid="mode-live-btn"]')?.click();
    });
    expect(mockState.setMode).toHaveBeenCalledWith('live');
  });

  it('invokes resetDemoWorkspace and shows Demo Restaurada feedback when clicking Restaurar Demo', () => {
    mockState.mode = 'demo';
    renderShell();

    const restoreBtn = container.querySelector<HTMLButtonElement>(
      '[data-testid="restore-demo-btn"]'
    );
    expect(restoreBtn).not.toBeNull();
    expect(restoreBtn?.textContent).toContain('Restaurar Demo');

    act(() => {
      restoreBtn?.click();
    });

    expect(mockState.resetDemoWorkspace).toHaveBeenCalledTimes(1);
    expect(restoreBtn?.textContent).toContain('Demo Restaurada');
  });

  it('enters demo mode from ConnectWalletBanner Usar Demo Offline button', () => {
    mockState.connected = false;
    mockState.mode = 'live';
    renderShell(<ConnectWalletBanner actionLabel="assinar transações" />);

    const bannerDemoBtn = container.querySelector<HTMLButtonElement>(
      '[data-testid="banner-demo-btn"]'
    );
    expect(bannerDemoBtn).not.toBeNull();
    expect(bannerDemoBtn?.textContent).toContain('Usar Demo Offline');

    act(() => {
      bannerDemoBtn?.click();
    });

    expect(mockState.setMode).toHaveBeenCalledWith('demo');
  });
});
