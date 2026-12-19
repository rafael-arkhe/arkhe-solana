// @vitest-environment jsdom

import { PublicKey, Transaction } from '@solana/web3.js';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useEffect } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoutes } from '../App';
import { DEFAULT_DEVNET_RPC, type RpcPoolState } from '../solana/config';
import { createInitialRpcPoolState } from '../solana/rpcPool';
import {
  type SolanaWorkspaceContextValue,
  SolanaWorkspaceProvider,
  useSolanaWorkspace,
} from '../solana/SolanaWorkspaceContext';

const TEST_PUBKEY = new PublicKey('85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY');
const mockGetSlot = vi.fn<() => Promise<number>>();
const mockGetBalance = vi.fn<() => Promise<number>>();
const mockRequestAirdrop = vi.fn<() => Promise<string>>();
const mockSendTransaction = vi.fn<() => Promise<string>>();

const mockConnection = {
  getSlot: mockGetSlot,
  getBalance: mockGetBalance,
  requestAirdrop: mockRequestAirdrop,
  getLatestBlockhash: vi.fn(async () => ({
    blockhash: '11111111111111111111111111111111',
    lastValidBlockHeight: 1000,
  })),
  confirmTransaction: vi.fn(async () => ({
    context: { slot: 315_000_042 },
    value: { err: null },
  })),
};

const mockWallet = {
  connected: true,
  publicKey: TEST_PUBKEY,
  sendTransaction: mockSendTransaction,
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => mockWallet,
  useConnection: () => ({
    connection: mockConnection,
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" className={className}>
      Conectar Carteira
    </button>
  ),
  useWalletModal: () => ({
    setVisible: vi.fn(),
  }),
}));

vi.mock('../anchor/client', async () => {
  const actual = await vi.importActual<typeof import('../anchor/client')>('../anchor/client');
  return {
    ...actual,
    fetchAnchoredMemoRecords: vi.fn(async () => []),
    fetchMmrRootCheckpoint: vi.fn(async () => null),
  };
});

function WorkspaceProbe({ onContext }: { onContext: (ctx: SolanaWorkspaceContextValue) => void }) {
  const ctx = useSolanaWorkspace();
  useEffect(() => {
    onContext(ctx);
  }, [ctx, onContext]);
  return null;
}

describe('App OOD safe-hold and autonomous recovery flow', () => {
  beforeEach(() => {
    window.localStorage.clear();
    mockGetSlot.mockReset();
    mockGetBalance.mockReset();
    mockRequestAirdrop.mockReset();
    mockSendTransaction.mockReset();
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

  it('shows_safe_hold_and_recovery_state_on_unexpected_chain_shift', async () => {
    const user = userEvent.setup();
    const fallbackEndpoint = 'https://rpc-fallback.arkhe.example';
    const initialPool: RpcPoolState = createInitialRpcPoolState('devnet', {
      envFallbacks: fallbackEndpoint,
      customRpcUrl: null,
    });
    const poolWithDefaultActive: RpcPoolState = {
      ...initialPool,
      activeEndpoint: DEFAULT_DEVNET_RPC,
    };

    mockGetSlot.mockResolvedValue(315_000_000);
    mockGetBalance.mockResolvedValue(0);

    let resolveFailover: ((endpoint: string | null) => void) | null = null;
    const mockFailover = vi.fn(
      () =>
        new Promise<string | null>((resolve) => {
          resolveFailover = resolve;
        }),
    );

    let latestCtx: SolanaWorkspaceContextValue | null = null;

    render(
      <MemoryRouter initialEntries={['/creator']}>
        <SolanaWorkspaceProvider
          network="devnet"
          setNetwork={vi.fn()}
          rpcPool={poolWithDefaultActive}
          failoverToNextHealthyRpc={mockFailover}
        >
          <WorkspaceProbe
            onContext={(ctx) => {
              latestCtx = ctx;
            }}
          />
          <AppRoutes />
        </SolanaWorkspaceProvider>
      </MemoryRouter>,
    );

    // 1. Nominal initial state with accessible status region in pt-BR
    const banner = await screen.findByTestId('chain-recovery-banner');
    expect(banner.getAttribute('role')).toBe('status');
    expect(banner.getAttribute('aria-live')).toBe('polite');
    expect(banner.getAttribute('data-recovery-mode')).toBe('nominal');
    expect(screen.getByTestId('chain-recovery-badge').textContent).toContain('NOMINAL');
    expect(document.body.textContent).not.toContain('RPC Indisponível');

    // 2. Unexpected OOD chain shift -> transitions to HOLD SEGURO (OOD)
    mockGetSlot.mockRejectedValueOnce(
      new Error('Desvio OOD de liquidez e latência extrema no RPC Solana (HTTP 429)'),
    );
    await act(async () => {
      await latestCtx!.refreshTelemetry();
    });

    await waitFor(() => {
      expect(screen.getByTestId('chain-recovery-banner').getAttribute('data-recovery-mode')).toBe(
        'safe-hold',
      );
    });

    const holdBanner = screen.getByTestId('chain-recovery-banner');
    expect(holdBanner.getAttribute('role')).toBe('status');
    expect(holdBanner.getAttribute('aria-live')).toBe('polite');
    expect(screen.getByTestId('chain-recovery-badge').textContent).toContain('HOLD SEGURO (OOD)');
    expect(holdBanner.textContent).toContain('Ações mutáveis on-chain bloqueadas');
    expect(holdBanner.textContent).toContain('Causa:');
    expect(holdBanner.textContent).toContain('Critério de retomada:');
    expect(holdBanner.textContent).toContain('Ação recomendada:');
    expect(document.body.textContent).not.toContain('RPC Indisponível');

    // Header mutation button (airdrop) must be disabled in safe-hold
    const airdropBtn = screen.getByTestId('request-airdrop-btn') as HTMLButtonElement;
    expect(airdropBtn.disabled).toBe(true);

    // On-chain transaction execution must fail-closed without building or sending tx
    const buildTxSpy = vi.fn(async () => new Transaction());
    const txResult = await act(async () =>
      latestCtx!.executeAnchorTransaction({
        instruction: 'anchorRecord',
        summary: 'Tentativa bloqueada em HOLD seguro',
        buildTransaction: buildTxSpy,
      }),
    );
    expect(txResult.signature).toBeNull();
    expect(txResult.error).toContain('HOLD SEGURO (OOD)');
    expect(txResult.error).toContain('Critério de retomada:');
    expect(buildTxSpy).not.toHaveBeenCalled();
    expect(mockSendTransaction).not.toHaveBeenCalled();

    // 3. Autonomous recovery -> transitions to RECUPERANDO while failover probes
    mockGetSlot.mockResolvedValue(315_000_042);
    const recoverBtn = screen.getByTestId('chain-recovery-retry-btn');
    await user.click(recoverBtn);

    await waitFor(() => {
      expect(screen.getByTestId('chain-recovery-banner').getAttribute('data-recovery-mode')).toBe(
        'recovering',
      );
    });
    expect(screen.getByTestId('chain-recovery-badge').textContent).toContain('RECUPERANDO');
    expect(screen.getByTestId('chain-recovery-banner').textContent).toContain(
      'Recuperação autônoma da rede em andamento',
    );
    expect(mockFailover).toHaveBeenCalledTimes(1);

    // 4. Recovery completes with healthy slot -> returns to NOMINAL and re-enables actions
    await act(async () => {
      resolveFailover?.(fallbackEndpoint);
    });

    await waitFor(() => {
      expect(screen.getByTestId('chain-recovery-banner').getAttribute('data-recovery-mode')).toBe(
        'nominal',
      );
    });
    expect(screen.getByTestId('chain-recovery-badge').textContent).toContain('NOMINAL');
    expect((screen.getByTestId('request-airdrop-btn') as HTMLButtonElement).disabled).toBe(false);
  });
});
