// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SolanaNetworkId } from '../solana/config';
import CreatorDashboard from './CreatorDashboard';

const SAMPLE_HASH = 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90';
const SAMPLE_SIG = '5xJ2k9mNpQrStUvWxYz1234567890AbCdEfGhIjKlMnOpQrStUvWxYz1234567890';

const mockRefreshWorks = vi.fn();
const mockSetMode = vi.fn();
const mockSetNetwork = vi.fn();
const mockOpenCustomRpcEditor = vi.fn();
let currentWorksError: string | null = null;
let currentNetwork: SolanaNetworkId = 'devnet';
let currentCustomRpcUrl = '';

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
    worksError: currentWorksError,
    refreshWorks: mockRefreshWorks,
    network: currentNetwork,
    customRpcUrl: currentCustomRpcUrl,
    setNetwork: mockSetNetwork,
    openCustomRpcEditor: mockOpenCustomRpcEditor,
    programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
  }),
}));

describe('CreatorDashboard IconAction accessibility', () => {
  beforeEach(() => {
    currentWorksError = null;
    currentNetwork = 'devnet';
    currentCustomRpcUrl = '';
    mockRefreshWorks.mockReset();
    mockSetMode.mockReset();
    mockSetNetwork.mockReset();
    mockOpenCustomRpcEditor.mockReset();
  });

  afterEach(() => {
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

  it('offers custom RPC and Demo Offline recovery actions inside RpcErrorBanner on RPC failure', async () => {
    currentWorksError =
      'Limite de requisições (HTTP 429) atingido no RPC público da Solana. Configure um RPC Personalizado.';
    currentNetwork = 'custom';
    currentCustomRpcUrl = 'https://devnet-custom.arkhe.example';

    const user = userEvent.setup();
    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('Erro de conexão com o RPC Solana');
    expect(alert.textContent).toContain('HTTP 429');

    await user.click(screen.getByRole('button', { name: 'Tentar novamente' }));
    expect(mockRefreshWorks).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole('button', { name: 'Usar RPC Personalizado' }));
    expect(mockOpenCustomRpcEditor).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole('button', { name: 'Explorar Demo Offline' }));
    expect(mockSetMode).toHaveBeenCalledWith('demo');

    const explorerLink = screen.getByRole('link', {
      name: 'Abrir transação no Solana Explorer',
    });
    expect(explorerLink.getAttribute('href')).toBe(
      `https://explorer.solana.com/tx/${SAMPLE_SIG}?cluster=custom&customUrl=https%3A%2F%2Fdevnet-custom.arkhe.example`,
    );
  });
});
