// @vitest-environment jsdom

import { type Connection, PublicKey, Transaction } from '@solana/web3.js';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoutes, LAZY_ROUTES, RouteLoadingFallback } from '../App';
import { classifySolanaError, formatSolanaError } from '../anchor/client';
import { getNetworkOptions } from '../solana/config';
import {
  formatRouteLoadingLabel,
  formatRpcFailoverSwitched,
  formatTransactionFailedOnChain,
  formatWalletPromptDescription,
  SOLANA_STATUS_MESSAGES,
} from '../solana/statusMessages';
import {
  type UseAnchorExecutorOptions,
  type UseAnchorExecutorResult,
  useAnchorExecutor,
} from '../solana/useAnchorExecutor';
import { ConnectWalletBanner, RpcErrorBanner } from './WalletPromptBanner';

const mockWalletModalSetVisible = vi.fn();
const mockSetMode = vi.fn();
const mockFailoverToNextHealthyRpc = vi.fn();
const mockOpenDevnetOnboarding = vi.fn();
const mockOpenCustomRpcEditor = vi.fn();

const TEST_PUBKEY = new PublicKey('85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY');

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: false,
    publicKey: null,
  }),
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
      {SOLANA_STATUS_MESSAGES.walletPrompt.connectCta}
    </button>
  ),
  useWalletModal: () => ({
    setVisible: mockWalletModalSetVisible,
  }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => {
    const options = getNetworkOptions('');
    return {
      mode: 'live' as const,
      setMode: mockSetMode,
      resetDemoWorkspace: vi.fn(),
      network: 'devnet' as const,
      networkOption: options.devnet,
      setNetwork: vi.fn(),
      rpcPool: undefined,
      failoverToNextHealthyRpc: mockFailoverToNextHealthyRpc,
      selectRpcEndpoint: vi.fn(),
      refreshBalance: vi.fn(),
      customRpcUrl: '',
      setCustomRpcUrl: vi.fn(),
      isCustomRpcEditorOpen: false,
      openCustomRpcEditor: mockOpenCustomRpcEditor,
      closeCustomRpcEditor: vi.fn(),
      openDevnetOnboarding: mockOpenDevnetOnboarding,
      telemetry: {
        slot: 312_450_000,
        latencyMs: 42,
        status: 'online' as const,
        lastUpdated: Date.now(),
        error: null,
      },
      refreshTelemetry: vi.fn(),
      balanceSol: null,
      airdropStatus: { state: 'idle' as const, message: null, signature: null },
      requestDevnetAirdrop: vi.fn(),
      programId: TEST_PUBKEY.toBase58(),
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

const FORBIDDEN_ENGLISH_REGRESSIONS: ReadonlyArray<{ label: string; pattern: RegExp }> = [
  { label: 'loading', pattern: /\bloading\b/i },
  { label: 'connect wallet', pattern: /\bconnect wallet\b/i },
  { label: 'wallet disconnected', pattern: /\bwallet disconnected\b/i },
  { label: 'try again', pattern: /\btry again\b/i },
  { label: 'retry', pattern: /\bretry\b/i },
  { label: 'switch rpc', pattern: /\bswitch rpc\b/i },
  { label: 'custom rpc', pattern: /\bcustom rpc\b/i },
  { label: 'configure rpc', pattern: /\bconfigure rpc\b/i },
  { label: 'explore demo', pattern: /\bexplore demo\b/i },
  { label: 'get devnet sol', pattern: /\bget devnet sol\b/i },
  { label: 'insufficient funds', pattern: /\binsufficient funds\b/i },
  { label: 'user rejected', pattern: /\buser rejected\b/i },
  { label: 'too many requests', pattern: /\btoo many requests\b/i },
  { label: 'timed out', pattern: /\btimed out\b/i },
  { label: 'failed to fetch', pattern: /\bfailed to fetch\b/i },
  { label: 'unknown error', pattern: /\bunknown error\b/i },
  { label: 'transaction failed', pattern: /\btransaction failed\b/i },
];

// Built dynamically to avoid triggering static pt-PT source scanners on this test file itself.
const FORBIDDEN_PT_PT_REGRESSIONS: ReadonlyArray<{ label: string; pattern: RegExp }> = [
  { label: 'pt-PT file term', pattern: new RegExp(`\\b${'fich'}${'eiros?'}\\b`, 'i') },
  { label: 'pt-PT artifact term', pattern: new RegExp(`\\b${'artef'}${'actos?'}\\b`, 'i') },
  { label: 'pt-PT download term', pattern: new RegExp(`\\b${'descar'}${'regar'}\\b`, 'i') },
  { label: 'pt-PT registered term', pattern: new RegExp(`\\b${'regis'}${'tad[oa]s?'}\\b`, 'i') },
  { label: 'pt-PT verifying term', pattern: new RegExp(`\\b${'a '}${'verificar'}\\b`, 'i') },
  { label: 'pt-PT user term', pattern: /\butilizador(?:es)?\b/i },
  { label: 'pt-PT screen term', pattern: /\becrã(?:s)?\b/i },
];

function assertPtBrUserCopy(text: string, context: string): void {
  expect(text.trim().length, `${context}: texto não pode ser vazio`).toBeGreaterThan(0);

  for (const { label, pattern } of FORBIDDEN_ENGLISH_REGRESSIONS) {
    expect(pattern.test(text), `${context}: regressão para inglês (${label}) em "${text}"`).toBe(
      false,
    );
  }

  for (const { label, pattern } of FORBIDDEN_PT_PT_REGRESSIONS) {
    expect(pattern.test(text), `${context}: regressão para pt-PT (${label}) em "${text}"`).toBe(
      false,
    );
  }
}

function collectCatalogStrings(
  value: unknown,
  prefix = 'SOLANA_STATUS_MESSAGES',
): Array<[string, string]> {
  if (typeof value === 'string') {
    return [[prefix, value]];
  }
  if (value && typeof value === 'object') {
    return Object.entries(value).flatMap(([key, nested]) =>
      collectCatalogStrings(nested, `${prefix}.${key}`),
    );
  }
  return [];
}

function ExecutorHarness({
  options,
  onReady,
}: {
  options: UseAnchorExecutorOptions;
  onReady: (api: UseAnchorExecutorResult) => void;
}) {
  const api = useAnchorExecutor(options);
  onReady(api);
  return null;
}

describe('pt-BR wallet, route loading, and transaction status copy guard', () => {
  beforeEach(() => {
    mockWalletModalSetVisible.mockReset();
    mockSetMode.mockReset();
    mockFailoverToNextHealthyRpc.mockReset();
    mockOpenDevnetOnboarding.mockReset();
    mockOpenCustomRpcEditor.mockReset();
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

  it('enforces_ptbr_wallet_and_transaction_status_copy', async () => {
    const user = userEvent.setup();

    // 1. Validate every entry in the typed pt-BR catalog itself
    const catalogEntries = collectCatalogStrings(SOLANA_STATUS_MESSAGES);
    expect(catalogEntries.length).toBeGreaterThan(15);
    for (const [key, value] of catalogEntries) {
      assertPtBrUserCopy(value, key);
    }

    // 2. Render RouteLoadingFallback (default + every lazy route) and AppRoutes
    const defaultFallback = render(<RouteLoadingFallback />);
    const defaultStatus = screen.getByRole('status');
    expect(defaultStatus.textContent).toBe(SOLANA_STATUS_MESSAGES.routing.defaultLoadingLabel);
    assertPtBrUserCopy(defaultStatus.textContent ?? '', 'RouteLoadingFallback(default)');
    defaultFallback.unmount();

    for (const route of LAZY_ROUTES) {
      const expectedLabel = formatRouteLoadingLabel(route.label);
      const rendered = render(<RouteLoadingFallback label={expectedLabel} />);
      const status = screen.getByRole('status');
      expect(status.textContent).toBe(expectedLabel);
      assertPtBrUserCopy(status.textContent ?? '', `RouteLoadingFallback(${route.path})`);
      rendered.unmount();
    }

    const appRender = render(
      <MemoryRouter initialEntries={['/creator']}>
        <AppRoutes />
      </MemoryRouter>,
    );
    expect(screen.getByText(SOLANA_STATUS_MESSAGES.walletPrompt.disconnectedTitle)).toBeTruthy();
    const appMain = screen.getByRole('main');
    assertPtBrUserCopy(appMain.textContent ?? '', 'AppRoutes(/creator)');
    appRender.unmount();

    // 3. Render ConnectWalletBanner and verify pt-BR prompt copy
    const actionLabel = 'assinar e registrar obras na Solana';
    const connectRender = render(<ConnectWalletBanner actionLabel={actionLabel} />);
    expect(screen.getByText(SOLANA_STATUS_MESSAGES.walletPrompt.disconnectedTitle)).toBeTruthy();
    expect(screen.getByText(formatWalletPromptDescription(actionLabel))).toBeTruthy();
    expect(
      screen.getByRole('button', { name: SOLANA_STATUS_MESSAGES.walletPrompt.connectCta }),
    ).toBeTruthy();
    expect(
      screen.getByRole('button', { name: SOLANA_STATUS_MESSAGES.walletPrompt.exploreDemoCta }),
    ).toBeTruthy();
    assertPtBrUserCopy(connectRender.container.textContent ?? '', 'ConnectWalletBanner');
    connectRender.unmount();

    // 4. Render RpcErrorBanner across rate_limited, insufficient_funds, and rpc_unreachable
    const onRetry = vi.fn();
    const rateLimitedRender = render(
      <RpcErrorBanner
        message={formatSolanaError(new Error('429 Too Many Requests'))}
        onRetry={onRetry}
        onFailover={async () => 'https://rpc-fallback.arkhe.example'}
      />,
    );
    const rateLimitedAlert = screen.getByRole('alert');
    expect(rateLimitedAlert.textContent).toContain(
      SOLANA_STATUS_MESSAGES.rpcError.titles.rateLimited,
    );
    assertPtBrUserCopy(rateLimitedAlert.textContent ?? '', 'RpcErrorBanner(rate_limited)');

    await user.click(screen.getByTestId('rpc-error-failover-btn'));
    await waitFor(() => {
      expect(rateLimitedAlert.textContent).toContain(
        formatRpcFailoverSwitched('https://rpc-fallback.arkhe.example'),
      );
    });
    assertPtBrUserCopy(rateLimitedAlert.textContent ?? '', 'RpcErrorBanner(failover_success)');
    rateLimitedRender.unmount();

    const noFallbackRender = render(
      <RpcErrorBanner
        message={formatSolanaError(new Error('Failed to fetch'))}
        onRetry={onRetry}
        onFailover={async () => null}
      />,
    );
    const unreachableAlert = screen.getByRole('alert');
    expect(unreachableAlert.textContent).toContain(SOLANA_STATUS_MESSAGES.rpcError.titles.default);
    await user.click(screen.getByTestId('rpc-error-failover-btn'));
    await waitFor(() => {
      expect(unreachableAlert.textContent).toContain(
        SOLANA_STATUS_MESSAGES.rpcError.failoverNoHealthyFallback,
      );
    });
    assertPtBrUserCopy(unreachableAlert.textContent ?? '', 'RpcErrorBanner(failover_empty)');
    noFallbackRender.unmount();

    const insufficientRender = render(
      <RpcErrorBanner
        message={formatSolanaError(new Error('Insufficient funds for fee'))}
        onRetry={onRetry}
      />,
    );
    const insufficientAlert = screen.getByRole('alert');
    expect(insufficientAlert.textContent).toContain(
      SOLANA_STATUS_MESSAGES.rpcError.titles.insufficientFunds,
    );
    expect(insufficientAlert.textContent).toContain(
      SOLANA_STATUS_MESSAGES.rpcError.actions.getDevnetSol,
    );
    assertPtBrUserCopy(insufficientAlert.textContent ?? '', 'RpcErrorBanner(insufficient_funds)');
    insufficientRender.unmount();

    // 5. Verify useAnchorExecutor messages (disconnected wallet, on-chain failure, raw English errors)
    let disconnectedApi: UseAnchorExecutorResult | null = null;
    const mockConnection = {
      getLatestBlockhash: vi.fn(async () => ({
        blockhash: '11111111111111111111111111111111',
        lastValidBlockHeight: 123_456,
      })),
      confirmTransaction: vi.fn(async () => ({
        context: { slot: 312_450_001 },
        value: { err: { InstructionError: [0, 'Custom'] } },
      })),
    } as unknown as Connection;

    const disconnectedHarness = render(
      <ExecutorHarness
        options={{
          mode: 'live',
          connection: mockConnection,
          publicKey: null,
          sendTransaction: vi.fn(),
          settleDemoRoyalty: vi.fn(),
          onTransactionConfirmedRefresh: vi.fn(),
        }}
        onReady={(api) => {
          disconnectedApi = api;
        }}
      />,
    );

    const previewRes = await disconnectedApi!.previewTransaction(new Transaction());
    expect(previewRes.simulationError).toBe(
      SOLANA_STATUS_MESSAGES.executor.walletRequiredForSimulation,
    );
    assertPtBrUserCopy(previewRes.simulationError ?? '', 'useAnchorExecutor.previewTransaction');

    let signResError: string | null = null;
    await act(async () => {
      const signRes = await disconnectedApi!.executeAnchorTransaction({
        instruction: 'anchorMemo',
        summary: 'Registro de teste',
        buildTransaction: async () => new Transaction(),
      });
      signResError = signRes.error;
    });
    expect(signResError).toBe(SOLANA_STATUS_MESSAGES.executor.walletRequiredForSigning);
    assertPtBrUserCopy(signResError ?? '', 'useAnchorExecutor.executeAnchorTransaction(no_wallet)');
    disconnectedHarness.unmount();

    let connectedApi: UseAnchorExecutorResult | null = null;
    const mockSendTransaction = vi.fn(async () => '5xMockSignature11111111111111111111111111111');
    const connectedHarness = render(
      <ExecutorHarness
        options={{
          mode: 'live',
          connection: mockConnection,
          publicKey: TEST_PUBKEY,
          sendTransaction: mockSendTransaction,
          settleDemoRoyalty: vi.fn(),
          onTransactionConfirmedRefresh: vi.fn(),
        }}
        onReady={(api) => {
          connectedApi = api;
        }}
      />,
    );

    let onChainErr: string | null = null;
    await act(async () => {
      const res = await connectedApi!.executeAnchorTransaction({
        instruction: 'settleRoyalty',
        summary: 'Liquidação de teste',
        buildTransaction: async () => new Transaction(),
      });
      onChainErr = res.error;
    });
    expect(onChainErr).toBe(
      formatTransactionFailedOnChain(JSON.stringify({ InstructionError: [0, 'Custom'] })),
    );
    assertPtBrUserCopy(
      onChainErr ?? '',
      'useAnchorExecutor.executeAnchorTransaction(on_chain_err)',
    );

    mockSendTransaction.mockRejectedValueOnce(new Error('User rejected the request'));
    let rejectedErr: string | null = null;
    await act(async () => {
      const res = await connectedApi!.executeAnchorTransaction({
        instruction: 'settleRoyalty',
        summary: 'Liquidação cancelada',
        buildTransaction: async () => new Transaction(),
      });
      rejectedErr = res.error;
    });
    expect(rejectedErr).toBe(SOLANA_STATUS_MESSAGES.errors.userRejected);
    assertPtBrUserCopy(
      rejectedErr ?? '',
      'useAnchorExecutor.executeAnchorTransaction(user_rejected)',
    );
    connectedHarness.unmount();

    // 6. Verify classifySolanaError & formatSolanaError in anchor/client.ts
    const errorCases: ReadonlyArray<{
      input: unknown;
      expectedCategory: ReturnType<typeof classifySolanaError>['category'];
      expectedMessage: string;
    }> = [
      {
        input: new Error('User rejected the request'),
        expectedCategory: 'user_rejected',
        expectedMessage: SOLANA_STATUS_MESSAGES.errors.userRejected,
      },
      {
        input: new Error('429 Too Many Requests'),
        expectedCategory: 'rate_limited',
        expectedMessage: SOLANA_STATUS_MESSAGES.errors.rateLimited,
      },
      {
        input: new Error('Insufficient funds for fee'),
        expectedCategory: 'insufficient_funds',
        expectedMessage: SOLANA_STATUS_MESSAGES.errors.insufficientFunds,
      },
      {
        input: new Error('RPC request timed out'),
        expectedCategory: 'rpc_unreachable',
        expectedMessage: SOLANA_STATUS_MESSAGES.errors.rpcUnreachable,
      },
      {
        input: new Error('Attempt to load a program that does not exist'),
        expectedCategory: 'program_missing',
        expectedMessage: SOLANA_STATUS_MESSAGES.errors.programMissing,
      },
      {
        input: undefined,
        expectedCategory: 'unknown',
        expectedMessage: SOLANA_STATUS_MESSAGES.errors.unknownFallback,
      },
    ];

    for (const { input, expectedCategory, expectedMessage } of errorCases) {
      const classified = classifySolanaError(input);
      expect(classified.category).toBe(expectedCategory);
      expect(classified.message).toBe(expectedMessage);
      expect(formatSolanaError(input)).toBe(expectedMessage);
      assertPtBrUserCopy(classified.message, `classifySolanaError(${expectedCategory})`);
    }
  });
});
