import type { WalletContextState } from '@solana/wallet-adapter-react';
import type { Connection, PublicKey, Transaction } from '@solana/web3.js';
import { useCallback, useState } from 'react';
import { type AnchorInstructionName, formatSolanaError } from '../anchor/client';
import {
  type ChainRecoveryUiState,
  formatSafeHoldBlockMessage,
  isOnChainMutationBlocked,
} from './chainRecoveryState';
import type { WorkspaceMode } from './demoWorkspace';
import { formatTransactionFailedOnChain, SOLANA_STATUS_MESSAGES } from './statusMessages';

export type ActivityStatus = 'pending' | 'confirmed' | 'error';

export interface ActivityItem {
  id: string;
  instruction: AnchorInstructionName;
  status: ActivityStatus;
  summary: string;
  signature?: string;
  slot?: number;
  errorMessage?: string;
  timestamp: number;
  amountLamports?: string;
  isDemo?: boolean;
  retry?: () => Promise<void>;
}

export interface ExecuteAnchorTransactionParams {
  instruction: AnchorInstructionName;
  summary: string;
  amountLamports?: string;
  buildTransaction: () => Promise<Transaction>;
  onConfirmed?: (signature: string, slot?: number) => void;
}

export interface UseAnchorExecutorOptions {
  mode: WorkspaceMode;
  connection: Connection;
  publicKey: PublicKey | null;
  sendTransaction: WalletContextState['sendTransaction'];
  settleDemoRoyalty: (params: {
    summary: string;
    recordHashHex?: string;
    amountLamports?: string;
  }) => { signature: string; slot: number };
  onTransactionConfirmedRefresh: () => void;
  setTransactionInFlight?: (inFlight: boolean) => void;
  chainRecovery?: ChainRecoveryUiState;
}

export interface ExecuteAnchorTransactionResult {
  signature: string | null;
  slot?: number;
  error: string | null;
}

export interface TransactionPreviewOptions {
  rentAccountDataLength?: number;
}

export interface TransactionPreviewResult {
  feeLamports: number;
  rentLamports: number;
  simulationError: string | null;
}

export interface UseAnchorExecutorResult {
  liveActivities: ActivityItem[];
  executeAnchorTransaction: (
    params: ExecuteAnchorTransactionParams,
  ) => Promise<ExecuteAnchorTransactionResult>;
  previewTransaction: (
    tx: Transaction,
    options?: TransactionPreviewOptions,
  ) => Promise<TransactionPreviewResult>;
  clearLiveActivities: () => void;
}

export function useAnchorExecutor({
  mode,
  connection,
  publicKey,
  sendTransaction,
  settleDemoRoyalty,
  onTransactionConfirmedRefresh,
  setTransactionInFlight,
  chainRecovery,
}: UseAnchorExecutorOptions): UseAnchorExecutorResult {
  const [liveActivities, setLiveActivities] = useState<ActivityItem[]>([]);

  const previewTransaction = useCallback(
    async (
      tx: Transaction,
      options?: TransactionPreviewOptions,
    ): Promise<TransactionPreviewResult> => {
      if (mode === 'demo') {
        return { feeLamports: 0, rentLamports: 0, simulationError: null };
      }

      if (!publicKey) {
        return {
          feeLamports: 0,
          rentLamports: 0,
          simulationError: SOLANA_STATUS_MESSAGES.executor.walletRequiredForSimulation,
        };
      }

      try {
        const { blockhash } = await connection.getLatestBlockhash('confirmed');
        tx.recentBlockhash = blockhash;
        tx.feePayer = publicKey;

        const rentBytes = options?.rentAccountDataLength ?? 0;
        const [feeResp, rentLamports, simulation] = await Promise.all([
          connection.getFeeForMessage(tx.compileMessage(), 'confirmed'),
          rentBytes > 0
            ? connection.getMinimumBalanceForRentExemption(rentBytes, 'confirmed')
            : Promise.resolve(0),
          connection.simulateTransaction(tx),
        ]);

        const feeLamports = feeResp.value ?? 5_000;

        if (simulation.value.err) {
          const logHint = simulation.value.logs?.slice(-3).join(' | ');
          const rawErr =
            typeof simulation.value.err === 'string'
              ? simulation.value.err
              : JSON.stringify(simulation.value.err);
          const detail = logHint ? `${rawErr} (${logHint})` : rawErr;
          return {
            feeLamports,
            rentLamports,
            simulationError: formatSolanaError(new Error(detail)),
          };
        }

        return {
          feeLamports,
          rentLamports,
          simulationError: null,
        };
      } catch (err) {
        return {
          feeLamports: 0,
          rentLamports: 0,
          simulationError: formatSolanaError(err),
        };
      }
    },
    [mode, connection, publicKey],
  );

  const executeAnchorTransaction = useCallback(
    async (params: ExecuteAnchorTransactionParams): Promise<ExecuteAnchorTransactionResult> => {
      if (mode === 'demo') {
        const demoResult = settleDemoRoyalty({
          summary: params.summary,
          amountLamports: params.amountLamports,
        });
        params.onConfirmed?.(demoResult.signature, demoResult.slot);
        return {
          signature: demoResult.signature,
          slot: demoResult.slot,
          error: null,
        };
      }

      if (chainRecovery && isOnChainMutationBlocked(chainRecovery)) {
        const errorMessage = formatSafeHoldBlockMessage(chainRecovery);
        const blockedId = `${params.instruction}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
        setLiveActivities((prev) => [
          {
            id: blockedId,
            instruction: params.instruction,
            status: 'error',
            summary: params.summary,
            amountLamports: params.amountLamports,
            errorMessage,
            timestamp: Date.now(),
          },
          ...prev,
        ]);
        return { signature: null, error: errorMessage };
      }

      const id = `${params.instruction}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;

      const runTx = async (): Promise<ExecuteAnchorTransactionResult> => {
        setLiveActivities((prev) => [
          {
            id,
            instruction: params.instruction,
            status: 'pending',
            summary: params.summary,
            amountLamports: params.amountLamports,
            timestamp: Date.now(),
          },
          ...prev.filter((item) => item.id !== id),
        ]);

        setTransactionInFlight?.(true);
        try {
          if (!publicKey) {
            throw new Error(SOLANA_STATUS_MESSAGES.executor.walletRequiredForSigning);
          }
          const tx = await params.buildTransaction();
          const { blockhash, lastValidBlockHeight } =
            await connection.getLatestBlockhash('confirmed');
          tx.recentBlockhash = blockhash;
          tx.feePayer = publicKey;

          const signature = await sendTransaction(tx, connection);

          const confirmation = await connection.confirmTransaction(
            { signature, blockhash, lastValidBlockHeight },
            'confirmed',
          );

          if (confirmation.value.err) {
            throw new Error(formatTransactionFailedOnChain(JSON.stringify(confirmation.value.err)));
          }

          const confirmedSlot = confirmation.context.slot;

          setLiveActivities((prev) =>
            prev.map((item) =>
              item.id === id
                ? {
                    ...item,
                    status: 'confirmed',
                    signature,
                    slot: confirmedSlot,
                    errorMessage: undefined,
                    retry: undefined,
                  }
                : item,
            ),
          );

          params.onConfirmed?.(signature, confirmedSlot);
          onTransactionConfirmedRefresh();

          return { signature, slot: confirmedSlot, error: null };
        } catch (err) {
          const errorMessage = formatSolanaError(err);
          setLiveActivities((prev) =>
            prev.map((item) =>
              item.id === id
                ? {
                    ...item,
                    status: 'error',
                    errorMessage,
                    retry: async () => {
                      await runTx();
                    },
                  }
                : item,
            ),
          );
          return { signature: null, error: errorMessage };
        } finally {
          setTransactionInFlight?.(false);
        }
      };

      return runTx();
    },
    [
      mode,
      settleDemoRoyalty,
      connection,
      publicKey,
      sendTransaction,
      onTransactionConfirmedRefresh,
      setTransactionInFlight,
      chainRecovery,
    ],
  );

  const clearLiveActivities = useCallback(() => {
    setLiveActivities([]);
  }, []);

  return {
    liveActivities,
    executeAnchorTransaction,
    previewTransaction,
    clearLiveActivities,
  };
}
