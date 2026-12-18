// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import CreatorDashboard from './CreatorDashboard';

const SAMPLE_HASH = 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90';
const SAMPLE_SIG = '5xJ2k9mNpQrStUvWxYz1234567890AbCdEfGhIjKlMnOpQrStUvWxYz1234567890';

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: true,
    publicKey: {
      toBase58: () => '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
    },
  }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

const mockRefreshWorks = vi.fn();
const mockFailoverToNextHealthyRpc = vi.fn();
const mockOpenDevnetOnboarding = vi.fn();
const mockSetMode = vi.fn();
let mockWorksError: string | null = null;

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => ({
    mode: 'live' as const,
    setMode: mockSetMode,
    works: [
      {
        signature: SAMPLE_SIG,
        slot: 312_450_100,
        blockTime: 1_735_000_000,
        version: 'v2',
        recordHashHex: SAMPLE_HASH,
        metadataUri: 'ipfs://arkhe-demo-obra',
        title: 'Sinfonia C2PA #1',
        rawMemo: '',
        isDemo: false,
      },
    ],
    isLoadingWorks: false,
    worksError: mockWorksError,
    refreshWorks: mockRefreshWorks,
    failoverToNextHealthyRpc: mockFailoverToNextHealthyRpc,
    openDevnetOnboarding: mockOpenDevnetOnboarding,
    network: 'devnet' as const,
    networkOption: {
      id: 'devnet' as const,
      label: 'Solana Devnet',
      shortLabel: 'Devnet',
      endpoint: 'https://api.devnet.solana.com',
      explorerClusterParam: '?cluster=devnet',
    },
    programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
  }),
}));

describe('CreatorDashboard IconAction accessibility', () => {
  afterEach(() => {
    mockWorksError = null;
    mockRefreshWorks.mockReset();
    mockFailoverToNextHealthyRpc.mockReset();
    mockOpenDevnetOnboarding.mockReset();
    mockSetMode.mockReset();
    cleanup();
  });

  it('renders all three work card icon controls with >= 24x24 target classes and explicit aria-labels', () => {
    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const copyHashBtn = screen.getByRole('button', {
      name: 'Copiar hash BLAKE3',
    });
    const copyTxBtn = screen.getByRole('button', {
      name: 'Copiar assinatura da transação',
    });
    const explorerLink = screen.getByRole('link', {
      name: 'Abrir transação no Solana Explorer',
    });

    for (const control of [copyHashBtn, copyTxBtn, explorerLink]) {
      expect(control.className).toContain('min-w-6');
      expect(control.className).toContain('min-h-6');
    }

    expect(explorerLink.getAttribute('href')).toContain(SAMPLE_SIG);
    expect(explorerLink.getAttribute('target')).toBe('_blank');
    expect(explorerLink.getAttribute('rel')).toBe('noopener noreferrer');
  });

  it('announces clipboard copy actions in a polite aria-live status region', async () => {
    const user = userEvent.setup();
    const writeTextSpy = vi.spyOn(navigator.clipboard, 'writeText');
    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const liveRegion = screen.getByRole('status');
    expect(liveRegion.getAttribute('aria-live')).toBe('polite');
    expect(liveRegion.textContent).toBe('');

    await user.click(screen.getByRole('button', { name: 'Copiar hash BLAKE3' }));
    expect(writeTextSpy).toHaveBeenCalledWith(SAMPLE_HASH);
    await waitFor(() => {
      expect(liveRegion.textContent).toContain('Hash BLAKE3 de Sinfonia C2PA #1 copiado');
    });

    await user.click(screen.getByRole('button', { name: 'Copiar assinatura da transação' }));
    expect(writeTextSpy).toHaveBeenCalledWith(SAMPLE_SIG);
    await waitFor(() => {
      expect(liveRegion.textContent).toContain(
        'Assinatura da transação de Sinfonia C2PA #1 copiada',
      );
    });
  });

  it('recovers from RPC errors via failover or Demo Offline from RpcErrorBanner', async () => {
    const user = userEvent.setup();
    mockWorksError = 'HTTP 429 Too Many Requests no RPC Solana';
    mockFailoverToNextHealthyRpc.mockResolvedValue('https://rpc-fallback.arkhe.example');

    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('HTTP 429');

    const failoverBtn = screen.getByTestId('rpc-error-failover-btn');
    await user.click(failoverBtn);
    await waitFor(() => {
      expect(mockFailoverToNextHealthyRpc).toHaveBeenCalledTimes(1);
      expect(mockRefreshWorks).toHaveBeenCalledTimes(1);
    });

    const onboardingBtn = screen.getByTestId('rpc-error-onboarding-btn');
    await user.click(onboardingBtn);
    expect(mockOpenDevnetOnboarding).toHaveBeenCalledWith(1, onboardingBtn);

    const demoBtn = screen.getByTestId('rpc-error-demo-btn');
    await user.click(demoBtn);
    expect(mockSetMode).toHaveBeenCalledWith('demo');
  });
});
