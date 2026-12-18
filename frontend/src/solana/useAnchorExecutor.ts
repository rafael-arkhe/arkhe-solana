import type { WalletContextState } from '@solana/wallet-adapter-react';
import type { Connection, PublicKey, Transaction } from '@solana/web3.js';
import { useCallback, useState } from 'react';
import { type AnchorInstructionName, formatSolanaError } from '../anchor/client';
import type { WorkspaceMode } from './demoWorkspace';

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
}

export interface UseAnchorExecutorResult {
  liveActivities: ActivityItem[];
  executeAnchorTransaction: (
    params: ExecuteAnchorTransactionParams,
  ) => Promise<{ signature: string; slot?: number } | null>;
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
}: UseAnchorExecutorOptions): UseAnchorExecutorResult {
  const [liveActivities, setLiveActivities] = useState<ActivityItem[]>([]);

  const executeAnchorTransaction = useCallback(
    async (
      params: ExecuteAnchorTransactionParams,
    ): Promise<{ signature: string; slot?: number } | null> => {
      if (mode === 'demo') {
        const demoResult = settleDemoRoyalty({
          summary: params.summary,
          amountLamports: params.amountLamports,
        });
        params.onConfirmed?.(demoResult.signature, demoResult.slot);
        return demoResult;
      }

      const id = `${params.instruction}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;

      const runTx = async (): Promise<{ signature: string; slot?: number } | null> => {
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
            throw new Error('Conecte uma carteira Solana para assinar esta transação.');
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
            throw new Error(`Transação falhou on-chain: ${JSON.stringify(confirmation.value.err)}`);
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

          return { signature, slot: confirmedSlot };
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
          return null;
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
    ],
  );

  const clearLiveActivities = useCallback(() => {
    setLiveActivities([]);
  }, []);

  return {
    liveActivities,
    executeAnchorTransaction,
    clearLiveActivities,
  };
}
