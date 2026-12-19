// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Link, MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppShell } from '../components/AppShell';
import { WORKSPACE_MODE_SESSION_KEY } from './demoWorkspace';
import { SolanaWorkspaceProvider, useSolanaWorkspace } from './SolanaWorkspaceContext';

const mockConnection = {
  getSlot: vi.fn().mockResolvedValue(532_876_487),
  getBalance: vi.fn().mockResolvedValue(0),
  getSignaturesForAddress: vi.fn().mockResolvedValue([]),
  getAccountInfo: vi.fn().mockResolvedValue(null),
};

const mockSendTransaction = vi.fn();

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({
    connection: mockConnection,
  }),
  useWallet: () => ({
    connected: false,
    publicKey: null,
    sendTransaction: mockSendTransaction,
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" className={className}>
      Select Wallet
    </button>
  ),
}));

function LocationProbe({ pageName }: { pageName: string }) {
  const location = useLocation();
  const { mode } = useSolanaWorkspace();
  return (
    <div>
      <h1>{pageName}</h1>
      <p data-testid="probe-mode">{mode}</p>
      <p data-testid="probe-url">{`${location.pathname}${location.search}`}</p>
      <Link to="/architecture">Ir para Arquitetura</Link>
      <Link to="/benchmark">Ir para Benchmark</Link>
      <Link to="/creator">Voltar ao Painel</Link>
      <Link to="/wormgraph?sig=demo-sig">Ver WormGraph</Link>
      <Link to="/creator?mode=live">Forçar Modo Ao Vivo</Link>
    </div>
  );
}

function DemoProbeTrigger() {
  const { refreshTelemetry, probeRpcEndpoint, failoverToNextHealthyRpc } = useSolanaWorkspace();
  return (
    <button
      type="button"
      data-testid="trigger-demo-probes"
      onClick={() => {
        void refreshTelemetry();
        void probeRpcEndpoint?.();
        void failoverToNextHealthyRpc?.();
      }}
    >
      Testar probes
    </button>
  );
}

function Harness({ initialEntries }: { initialEntries: string[] }) {
  return (
    <MemoryRouter initialEntries={initialEntries}>
      <SolanaWorkspaceProvider network="devnet" setNetwork={vi.fn()}>
        <Routes>
          <Route element={<AppShell />}>
            <Route path="/creator" element={<LocationProbe pageName="Creator" />} />
            <Route path="/architecture" element={<LocationProbe pageName="Architecture" />} />
            <Route path="/benchmark" element={<LocationProbe pageName="Benchmark" />} />
            <Route path="/wormgraph" element={<LocationProbe pageName="WormGraph" />} />
          </Route>
        </Routes>
      </SolanaWorkspaceProvider>
    </MemoryRouter>
  );
}

describe('Demo Offline session persistence and URL synchronization', () => {
  beforeEach(() => {
    window.sessionStorage.clear();
    window.history.replaceState({}, '', '/creator');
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
    window.sessionStorage.clear();
  });

  it('persists Demo Offline across bare in-page links, preserves query params, and syncs ?mode=demo to the URL', async () => {
    const user = userEvent.setup();
    render(<Harness initialEntries={['/creator']} />);

    expect(screen.getByTestId('probe-mode').textContent).toBe('live');

    // Switch to Demo Offline via AppShell toggle
    await user.click(screen.getByTestId('mode-demo-btn'));

    await waitFor(() => {
      expect(screen.getByTestId('probe-mode').textContent).toBe('demo');
      expect(screen.getByTestId('probe-url').textContent).toBe('/creator?mode=demo');
    });
    expect(window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY)).toBe('demo');

    // Navigate via bare in-page links (/architecture -> /benchmark -> /wormgraph?sig=demo-sig -> /creator)
    await user.click(screen.getByRole('link', { name: 'Ir para Arquitetura' }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'Architecture' })).toBeTruthy();
      expect(screen.getByTestId('probe-mode').textContent).toBe('demo');
      expect(screen.getByTestId('probe-url').textContent).toBe('/architecture?mode=demo');
    });

    await user.click(screen.getByRole('link', { name: 'Ir para Benchmark' }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'Benchmark' })).toBeTruthy();
      expect(screen.getByTestId('probe-mode').textContent).toBe('demo');
      expect(screen.getByTestId('probe-url').textContent).toBe('/benchmark?mode=demo');
    });

    await user.click(screen.getByRole('link', { name: 'Ver WormGraph' }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'WormGraph' })).toBeTruthy();
      expect(screen.getByTestId('probe-mode').textContent).toBe('demo');
      expect(screen.getByTestId('probe-url').textContent).toBe('/wormgraph?sig=demo-sig&mode=demo');
    });

    // Opening ?mode=live explicitly overrides the stored demo session
    await user.click(screen.getByRole('link', { name: 'Forçar Modo Ao Vivo' }));
    await waitFor(() => {
      expect(screen.getByTestId('probe-mode').textContent).toBe('live');
    });
    expect(window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY)).toBe('live');
  });

  it('restores Demo Offline from sessionStorage on full reload of a bare route', () => {
    window.sessionStorage.setItem(WORKSPACE_MODE_SESSION_KEY, 'demo');
    window.history.replaceState({}, '', '/architecture');

    render(<Harness initialEntries={['/architecture']} />);

    expect(screen.getByTestId('probe-mode').textContent).toBe('demo');
  });

  it('overrides stored demo session when opening a URL with ?mode=live directly', () => {
    window.sessionStorage.setItem(WORKSPACE_MODE_SESSION_KEY, 'demo');
    window.history.replaceState({}, '', '/creator?mode=live');

    render(<Harness initialEntries={['/creator?mode=live']} />);

    expect(screen.getByTestId('probe-mode').textContent).toBe('live');
    expect(window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY)).toBe('live');
  });

  it('executes zero RPC health probes when mode === "demo"', async () => {
    mockConnection.getSlot.mockClear();
    const probeSpy = vi.fn().mockResolvedValue(null);
    const failoverSpy = vi.fn().mockResolvedValue(null);

    const user = userEvent.setup();
    render(
      <MemoryRouter initialEntries={['/creator?mode=demo']}>
        <SolanaWorkspaceProvider
          network="devnet"
          setNetwork={vi.fn()}
          probeRpcEndpoint={probeSpy}
          failoverToNextHealthyRpc={failoverSpy}
        >
          <DemoProbeTrigger />
        </SolanaWorkspaceProvider>
      </MemoryRouter>,
    );

    await user.click(screen.getByTestId('trigger-demo-probes'));

    expect(mockConnection.getSlot).not.toHaveBeenCalled();
    expect(probeSpy).not.toHaveBeenCalled();
    expect(failoverSpy).not.toHaveBeenCalled();
  });
});
