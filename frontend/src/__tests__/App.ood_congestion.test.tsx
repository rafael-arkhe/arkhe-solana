// @vitest-environment jsdom

import {
  ComputeBudgetProgram,
  PublicKey,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from '@solana/web3.js';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { Buffer } from 'buffer';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '../App';
import {
  applyAdaptivePriorityFee,
  type CongestionPolicy,
  classifySolanaError,
  computeExponentialBackoffMs,
  createAdaptiveCongestionController,
  type FeeTelemetryProvider,
  type RecentPrioritizationFeeSample,
} from '../anchor/client';
import { getNetworkOptions } from '../solana/config';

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
      Conectar Carteira
    </button>
  ),
  useWalletModal: () => ({ setVisible: vi.fn() }),
}));

vi.mock('../solana/SolanaProvider', () => ({
  SolanaProvider: ({ children }: { children: ReactNode }) => <>{children}</>,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => ({
    mode: 'demo',
    setMode: vi.fn(),
    resetDemoWorkspace: vi.fn(),
    network: 'devnet',
    networkOption: getNetworkOptions().devnet,
    setNetwork: vi.fn(),
    customRpcUrl: '',
    setCustomRpcUrl: vi.fn(() => ({ valid: true, ok: true })),
    isCustomRpcEditorOpen: false,
    openCustomRpcEditor: vi.fn(),
    closeCustomRpcEditor: vi.fn(),
    telemetry: {
      status: 'online',
      slot: 312_450_000,
      latencyMs: 32,
      error: null,
    },
    balanceSol: null,
    works: [],
    isLoadingWorks: false,
    worksError: null,
    refreshWorks: vi.fn(),
    programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
    getDemoProofForWork: vi.fn(() => null),
    getRecordExplorerUrl: () => null,
    activities: [],
    isLoadingActivities: false,
    activitiesError: null,
    refreshActivities: vi.fn(),
    airdropStatus: { state: 'idle', message: null, signature: null },
    requestDevnetAirdrop: vi.fn(),
  }),
}));

function makeSamples(
  fees: readonly number[],
  baseSlot = 312_450_000,
): RecentPrioritizationFeeSample[] {
  return fees.map((prioritizationFee, idx) => ({
    slot: baseSlot + idx,
    prioritizationFee,
  }));
}

function makeDummyTransferTx(): Transaction {
  const payer = new PublicKey(new Uint8Array(32).fill(1));
  const recipient = new PublicKey(new Uint8Array(32).fill(2));
  const tx = new Transaction({
    feePayer: payer,
    recentBlockhash: '11111111111111111111111111111111',
  });
  tx.add(
    new TransactionInstruction({
      programId: SystemProgram.programId,
      keys: [
        { pubkey: payer, isSigner: true, isWritable: true },
        { pubkey: recipient, isSigner: false, isWritable: true },
      ],
      data: Buffer.from([2, 0, 0, 0, 0xe8, 0x03, 0, 0, 0, 0, 0, 0]),
    }),
  );
  return tx;
}

describe('Adaptive OOD congestion policy and UI feedback', () => {
  beforeEach(() => {
    window.history.replaceState({}, '', '/creator');
  });

  afterEach(() => {
    vi.useRealTimers();
    cleanup();
  });

  it('handles_unseen_fee_spike_with_safe_backoff_and_recovery', async () => {
    // Deterministic injectable jitter returning 0.5 for every attempt
    const deterministicJitter = vi.fn(() => 0.5);

    const policy: Partial<CongestionPolicy> = {
      percentile: 75,
      maxMicroLamportsPerCu: 50_000,
      backoffThresholdMicroLamportsPerCu: 40_000,
      baseBackoffMs: 100,
      maxBackoffMs: 1_000,
      maxBackoffAttempts: 3,
      jitterFactor: 0.2,
      jitterProvider: deterministicJitter,
    };

    // Sequence of fee regimes:
    // 1. Unseen OOD fee spike (p75 = 2_500_000 >> 50_000 cap) -> HOLD_OOD_FEE_CAP
    // 2. Sustained OOD spike (p75 = 1_800_000 >> 50_000 cap) -> HOLD_OOD_FEE_CAP with exponential backoff
    // 3. Elevated congestion inside cap (p75 = 45_000 > 40_000 threshold) -> BACKOFF
    // 4. Congestion normalized (p75 = 5_000 <= 40_000 threshold) -> SEND (automatic recovery)
    const regimes: RecentPrioritizationFeeSample[][] = [
      makeSamples([900_000, 1_500_000, 2_500_000, 4_000_000]),
      makeSamples([1_000_000, 1_400_000, 1_800_000, 2_200_000]),
      makeSamples([30_000, 42_000, 45_000, 48_000]),
      makeSamples([1_000, 2_500, 5_000, 6_000]),
    ];

    let controllerCall = 0;
    const controllerProvider: FeeTelemetryProvider = {
      getRecentPrioritizationFees: vi.fn(async () => {
        const samples = regimes[Math.min(controllerCall, regimes.length - 1)];
        controllerCall += 1;
        return samples;
      }),
    };

    // 1) Verify controller state machine, strict cap enforcement, deterministic exponential backoff, and fail-closed send guard
    const controller = createAdaptiveCongestionController(controllerProvider, policy);
    const baseTx = makeDummyTransferTx();

    const first = await controller.evaluate();
    expect(first.decision).toBe('HOLD_OOD_FEE_CAP');
    expect(first.allowSend).toBe(false);
    expect(first.observedPercentileMicroLamportsPerCu).toBe(2_500_000);
    expect(first.recommendedMicroLamportsPerCu).toBeLessThanOrEqual(50_000);
    expect(first.recommendedMicroLamportsPerCu).toBe(0);
    // attempt 1: 100 * (1 + 0.5 * 0.2) = 110ms
    expect(first.backoffMs).toBe(110);
    expect(first.attempt).toBe(1);
    expect(() => applyAdaptivePriorityFee(baseTx, first)).toThrow(/HOLD_OOD_FEE_CAP/);
    expect(classifySolanaError(new Error(first.reason)).category).toBe('ood_congestion');
    expect(classifySolanaError(new Error(first.reason)).recoveryAction).toBe('hold_ood_fee_cap');

    const second = await controller.evaluate();
    expect(second.decision).toBe('HOLD_OOD_FEE_CAP');
    expect(second.allowSend).toBe(false);
    expect(second.observedPercentileMicroLamportsPerCu).toBe(1_800_000);
    expect(second.recommendedMicroLamportsPerCu).toBe(0);
    // attempt 2: 200 * (1 + 0.5 * 0.2) = 220ms > first.backoffMs
    expect(second.backoffMs).toBe(220);
    expect(second.backoffMs).toBeGreaterThan(first.backoffMs);
    expect(second.attempt).toBe(2);
    expect(() => applyAdaptivePriorityFee(baseTx, second)).toThrow(/HOLD_OOD_FEE_CAP/);

    const third = await controller.evaluate();
    expect(third.decision).toBe('BACKOFF');
    expect(third.allowSend).toBe(false);
    expect(third.observedPercentileMicroLamportsPerCu).toBe(45_000);
    expect(third.recommendedMicroLamportsPerCu).toBe(45_000);
    expect(third.recommendedMicroLamportsPerCu).toBeLessThanOrEqual(50_000);
    // attempt 3: 400 * (1 + 0.5 * 0.2) = 440ms
    expect(third.backoffMs).toBe(440);
    expect(third.attempt).toBe(3);
    expect(() => applyAdaptivePriorityFee(baseTx, third)).toThrow(/BACKOFF/);

    const recovered = await controller.evaluate();
    expect(recovered.decision).toBe('SEND');
    expect(recovered.allowSend).toBe(true);
    expect(recovered.recoveredFromHold).toBe(true);
    expect(recovered.observedPercentileMicroLamportsPerCu).toBe(5_000);
    expect(recovered.recommendedMicroLamportsPerCu).toBe(5_000);
    expect(recovered.recommendedMicroLamportsPerCu).toBeLessThanOrEqual(50_000);
    expect(recovered.backoffMs).toBe(0);
    expect(recovered.attempt).toBe(0);

    const prioritizedTx = applyAdaptivePriorityFee(baseTx, recovered, 200_000);
    expect(prioritizedTx.instructions.length).toBe(baseTx.instructions.length + 2);
    expect(prioritizedTx.instructions[0].programId.equals(ComputeBudgetProgram.programId)).toBe(
      true,
    );
    expect(prioritizedTx.instructions[1].programId.equals(ComputeBudgetProgram.programId)).toBe(
      true,
    );

    // 2) Verify App.tsx renders safe HOLD -> BACKOFF -> automatic SEND recovery using scheduled backoff timers
    vi.useFakeTimers();

    const uiRegimes: RecentPrioritizationFeeSample[][] = [
      makeSamples([1_200_000, 2_500_000, 3_000_000, 5_000_000]),
      makeSamples([35_000, 42_000, 45_000, 49_000]),
      makeSamples([2_000, 4_000, 5_000, 7_000]),
    ];
    let uiCall = 0;
    const uiProvider: FeeTelemetryProvider = {
      getRecentPrioritizationFees: vi.fn(async () => {
        const samples = uiRegimes[Math.min(uiCall, uiRegimes.length - 1)];
        uiCall += 1;
        return samples;
      }),
    };

    render(<App congestionProvider={uiProvider} congestionPolicy={policy} />);

    // Flush initial async evaluate() microtasks
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Step 1: UI displays HOLD_OOD_FEE_CAP alert without force-sending
    const holdBanner = screen.getByTestId('congestion-status-banner');
    expect(holdBanner.getAttribute('role')).toBe('alert');
    expect(holdBanner.textContent).toContain('HOLD');
    expect(holdBanner.textContent).toContain('HOLD_OOD_FEE_CAP');
    expect(holdBanner.textContent).toContain('50.000');
    expect(holdBanner.textContent).toContain('Backoff: 110 ms');

    // Advance deterministic backoff timer (110 ms) -> evaluates regime 2 (BACKOFF)
    await act(async () => {
      await vi.advanceTimersByTimeAsync(110);
    });

    const backoffBanner = screen.getByTestId('congestion-status-banner');
    expect(backoffBanner.getAttribute('role')).toBe('status');
    expect(backoffBanner.textContent).toContain('BACKOFF');
    expect(backoffBanner.textContent).toContain('45.000');
    expect(backoffBanner.textContent).toContain('Backoff: 220 ms');

    // Advance deterministic backoff timer (220 ms) -> evaluates regime 3 (SEND recovery)
    await act(async () => {
      await vi.advanceTimersByTimeAsync(220);
    });

    const recoveredBanner = screen.getByTestId('congestion-status-banner');
    expect(recoveredBanner.getAttribute('role')).toBe('status');
    expect(recoveredBanner.textContent).toContain('Congestionamento normalizado');
    expect(recoveredBanner.textContent).toContain('Estado: SEND');
    expect(recoveredBanner.textContent).toContain('Taxa aplicada: 5.000 µLamports/CU');
    expect(uiProvider.getRecentPrioritizationFees).toHaveBeenCalledTimes(3);
  });

  it('produces reproducible deterministic backoff capped at maxBackoffMs and fails closed on RPC telemetry errors', async () => {
    const policy: CongestionPolicy = {
      percentile: 90,
      maxMicroLamportsPerCu: 25_000,
      baseBackoffMs: 250,
      maxBackoffMs: 1_000,
      maxBackoffAttempts: 2,
      jitterFactor: 0.25,
    };

    const delayA = computeExponentialBackoffMs(policy, 1);
    const delayB = computeExponentialBackoffMs(policy, 1);
    expect(delayA).toBe(delayB);
    expect(delayA).toBeGreaterThanOrEqual(250);
    expect(delayA).toBeLessThanOrEqual(1_000);

    const cappedDelay = computeExponentialBackoffMs(policy, 10);
    expect(cappedDelay).toBe(1_000);

    const failingProvider: FeeTelemetryProvider = {
      getRecentPrioritizationFees: vi.fn(async () => {
        throw new Error('503 Service Unavailable');
      }),
    };

    const controller = createAdaptiveCongestionController(failingProvider, policy);
    const decision = await controller.evaluate();
    expect(decision.decision).toBe('HOLD_OOD_FEE_CAP');
    expect(decision.allowSend).toBe(false);
    expect(decision.recommendedMicroLamportsPerCu).toBe(0);
    expect(decision.reason).toContain('503 Service Unavailable');

    render(<App congestionProvider={failingProvider} congestionPolicy={policy} />);
    await waitFor(() => {
      const banner = screen.getByTestId('congestion-status-banner');
      expect(banner.textContent).toContain('HOLD_OOD_FEE_CAP');
    });
  });
});
