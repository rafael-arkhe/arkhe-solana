// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import CreatorDashboard from '../pages/CreatorDashboard';
import FullstackArchitecture from '../pages/FullstackArchitecture';
import { SolanaWorkspaceProvider, useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import WebGPUBenchmarkPage from '../ui/pages/WebGPUBenchmarkPage';
import { WorkspaceLink } from './WorkspaceLink';

const mockGetSlot = vi.fn().mockResolvedValue(312_000_000);
const mockGetBalance = vi.fn().mockResolvedValue(1_000_000_000);
const mockGetAccountInfo = vi.fn().mockResolvedValue(null);
const mockGetSignaturesForAddress = vi.fn().mockResolvedValue([]);

const stableConnectionValue = {
  connection: {
    getSlot: mockGetSlot,
    getBalance: mockGetBalance,
    getAccountInfo: mockGetAccountInfo,
    getSignaturesForAddress: mockGetSignaturesForAddress,
  },
};

const stableWalletValue = {
  connected: false,
  publicKey: null,
  sendTransaction: vi.fn(),
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => stableConnectionValue,
  useWallet: () => stableWalletValue,
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  useWalletModal: () => ({
    setVisible: vi.fn(),
  }),
}));

vi.mock('../gpu/backend', () => ({
  detectBackend: vi.fn().mockResolvedValue('wasm'),
}));

vi.mock('../gpu/hash', () => ({
  disposeWebGPUHasher: vi.fn(),
  computeHash: vi.fn(),
}));

vi.mock('../ui/components/HashBenchmarkUI', () => ({
  default: () => <div data-testid="benchmark-stub" />,
}));

function LocationEcho() {
  const location = useLocation();
  const { mode, setMode } = useSolanaWorkspace();
  return (
    <div>
      <span data-testid="location-full">{`${location.pathname}${location.search}`}</span>
      <span data-testid="workspace-mode">{mode}</span>
      <button type="button" onClick={() => setMode('demo')}>
        Ativar Demo
      </button>
      <button type="button" onClick={() => setMode('live')}>
        Ativar Live
      </button>
      <WorkspaceLink to="/wormgraph?sig=sig123">Ir para WormGraph</WorkspaceLink>
    </div>
  );
}

describe('WorkspaceLink and SolanaWorkspaceProvider mode persistence', () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    window.localStorage.clear();
    window.sessionStorage.clear();
  });

  it('preserves ?mode=demo across all 5 in-page links on CreatorDashboard (seeded works + empty state)', () => {
    render(
      <MemoryRouter initialEntries={['/creator?mode=demo']}>
        <SolanaWorkspaceProvider network="devnet" setNetwork={vi.fn()}>
          <CreatorDashboard />
        </SolanaWorkspaceProvider>
      </MemoryRouter>,
    );

    const royaltiesLink = screen.getByRole('link', { name: /Liquidar Royalty/i });
    const registerLink = screen.getByRole('link', { name: /Ancorar Nova Obra/i });
    const verifyLinks = screen.getAllByRole('link', { name: /Verificar Inclusão/i });

    expect(royaltiesLink.getAttribute('href')).toBe('/royalties?mode=demo');
    expect(registerLink.getAttribute('href')).toBe('/registration?mode=demo');
    expect(verifyLinks.length).toBeGreaterThan(0);
    for (const link of verifyLinks) {
      expect(link.getAttribute('href')).toMatch(/^\/wormgraph\?sig=.+&mode=demo$/);
    }

    // Zero live RPC calls should occur in demo mode.
    expect(mockGetSlot).not.toHaveBeenCalled();
    expect(mockGetAccountInfo).not.toHaveBeenCalled();
  });

  it('preserves ?mode=demo across all 3 links on FullstackArchitecture and 1 link on WebGPUBenchmarkPage', () => {
    render(
      <MemoryRouter initialEntries={['/architecture?mode=demo']}>
        <SolanaWorkspaceProvider network="devnet" setNetwork={vi.fn()}>
          <FullstackArchitecture />
          <WebGPUBenchmarkPage />
        </SolanaWorkspaceProvider>
      </MemoryRouter>,
    );

    expect(screen.getByRole('link', { name: /Registrar Obra/i }).getAttribute('href')).toBe(
      '/registration?mode=demo',
    );
    expect(screen.getByRole('link', { name: /Explorar WormGraph/i }).getAttribute('href')).toBe(
      '/wormgraph?mode=demo',
    );
    expect(screen.getByRole('link', { name: /Benchmark BLAKE3/i }).getAttribute('href')).toBe(
      '/benchmark?mode=demo',
    );
    expect(screen.getByRole('link', { name: /Voltar ao Painel/i }).getAttribute('href')).toBe(
      '/creator?mode=demo',
    );
  });

  it('synchronizes SolanaWorkspaceProvider mode with React Router navigation and setMode()', async () => {
    const user = userEvent.setup();
    render(
      <MemoryRouter initialEntries={['/creator']}>
        <SolanaWorkspaceProvider network="devnet" setNetwork={vi.fn()}>
          <Routes>
            <Route path="*" element={<LocationEcho />} />
          </Routes>
        </SolanaWorkspaceProvider>
      </MemoryRouter>,
    );

    expect(screen.getByTestId('workspace-mode').textContent).toBe('live');
    expect(screen.getByRole('link', { name: 'Ir para WormGraph' }).getAttribute('href')).toBe(
      '/wormgraph?sig=sig123',
    );

    await user.click(screen.getByRole('button', { name: 'Ativar Demo' }));

    await waitFor(() => {
      expect(screen.getByTestId('workspace-mode').textContent).toBe('demo');
      expect(screen.getByTestId('location-full').textContent).toBe('/creator?mode=demo');
    });

    const wormgraphLink = screen.getByRole('link', { name: 'Ir para WormGraph' });
    expect(wormgraphLink.getAttribute('href')).toBe('/wormgraph?sig=sig123&mode=demo');

    await user.click(wormgraphLink);

    await waitFor(() => {
      expect(screen.getByTestId('location-full').textContent).toBe(
        '/wormgraph?sig=sig123&mode=demo',
      );
      expect(screen.getByTestId('workspace-mode').textContent).toBe('demo');
    });

    await user.click(screen.getByRole('button', { name: 'Ativar Live' }));

    await waitFor(() => {
      expect(screen.getByTestId('location-full').textContent).toBe('/wormgraph?sig=sig123');
      expect(screen.getByTestId('workspace-mode').textContent).toBe('live');
    });
  });
});
