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

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => ({
    mode: 'live' as const,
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
    worksError: null,
    refreshWorks: vi.fn(),
    network: 'devnet' as const,
    programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
    getRecordExplorerUrl: ({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
      isDemo ? null : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
  }),
}));

describe('CreatorDashboard IconAction accessibility', () => {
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
});
