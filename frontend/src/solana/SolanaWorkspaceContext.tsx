import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import { useConnection, useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, type Transaction } from '@solana/web3.js';
import {
  fetchAnchoredMemoRecords,
  fetchMmrRootCheckpoint,
  formatSolanaError,
  type AnchorInstructionName,
  type AnchoredMemoRecord,
  type MmrRootCheckpointAccount,
} from '../anchor/client';
import {
  getArkheProgramId,
  getNetworkOptions,
  type NetworkOption,
  type SolanaNetworkId,
} from './config';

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
  retry?: () => Promise<void>;
}

export interface RpcTelemetry {
  slot: number | null;
  latencyMs: number | null;
  status: 'connecting' | 'online' | 'error';
  lastUpdated: number | null;
  error: string | null;
}

interface SolanaWorkspaceContextValue {
  network: SolanaNetworkId;
  networkOption: NetworkOption;
  setNetwork: (network: SolanaNetworkId) => void;
  programId: string;
  telemetry: RpcTelemetry;
  refreshTelemetry: () => Promise<void>;
  balanceSol: number | null;
  works: AnchoredMemoRecord[];
  isLoadingWorks: boolean;
  worksError: string | null;
  refreshWorks: () => Promise<void>;
  mmrCheckpoint: MmrRootCheckpointAccount | null;
  isLoadingCheckpoint: boolean;
  refreshMmrCheckpoint: () => Promise<void>;
  activities: ActivityItem[];
  executeAnchorTransaction: (params: {
    instruction: AnchorInstructionName;
    summary: string;
    buildTransaction: () => Promise<Transaction>;
    onConfirmed?: (signature: string, slot?: number) => void;
  }) => Promise<{ signature: string; slot?: number } | null>;
  clearActivities: () => void;
}

const SolanaWorkspaceContext = createContext<SolanaWorkspaceContextValue | null>(null);

interface SolanaWorkspaceProviderProps {
  network: SolanaNetworkId;
  setNetwork: (network: SolanaNetworkId) => void;
  children: ReactNode;
}

export function SolanaWorkspaceProvider({
  network,
  setNetwork,
  children,
}: SolanaWorkspaceProviderProps) {
  const { connection } = useConnection();
  const { publicKey, sendTransaction } = useWallet();

  const networkOption = useMemo(() => getNetworkOptions()[network], [network]);
  const programIdObj = useMemo(() => getArkheProgramId(), []);
  const programId = programIdObj.toBase58();

  const [telemetry, setTelemetry] = useState<RpcTelemetry>({
    slot: null,
    latencyMs: null,
    status: 'connecting',
    lastUpdated: null,
    error: null,
  });

  const [balanceSol, setBalanceSol] = useState<number | null>(null);
  const [works, setWorks] = useState<AnchoredMemoRecord[]>([]);
  const [isLoadingWorks, setIsLoadingWorks] = useState(false);
  const [worksError, setWorksError] = useState<string | null>(null);
  const [mmrCheckpoint, setMmrCheckpoint] = useState<MmrRootCheckpointAccount | null>(null);
  const [isLoadingCheckpoint, setIsLoadingCheckpoint] = useState(false);
  const [activities, setActivities] = useState<ActivityItem[]>([]);

  const refreshTelemetry = useCallback(async () => {
    const start = performance.now();
    try {
      const slot = await connection.getSlot('confirmed');
      const latencyMs = Math.max(1, Math.round(performance.now() - start));
      setTelemetry({
        slot,
        latencyMs,
        status: 'online',
        lastUpdated: Date.now(),
        error: null,
      });
    } catch (err) {
      setTelemetry((prev) => ({
        ...prev,
        status: 'error',
        error: formatSolanaError(err),
      }));
    }
  }, [connection]);

  const refreshBalance = useCallback(async () => {
    if (!publicKey) {
      setBalanceSol(null);
      return;
    }
    try {
      const lamports = await connection.getBalance(publicKey, 'confirmed');
      setBalanceSol(lamports / LAMPORTS_PER_SOL);
    } catch {
      setBalanceSol(null);
    }
  }, [connection, publicKey]);

  const refreshWorks = useCallback(async () => {
    if (!publicKey) {
      setWorks([]);
      setWorksError(null);
      setIsLoadingWorks(false);
      return;
    }
    setIsLoadingWorks(true);
    setWorksError(null);
    try {
      const fetched = await fetchAnchoredMemoRecords(connection, publicKey);
      setWorks(fetched);
    } catch (err) {
      setWorks([]);
      setWorksError(formatSolanaError(err));
    } finally {
      setIsLoadingWorks(false);
    }
  }, [connection, publicKey]);

  const refreshMmrCheckpoint = useCallback(async () => {
    setIsLoadingCheckpoint(true);
    try {
      const checkpoint = await fetchMmrRootCheckpoint(connection, programIdObj);
      setMmrCheckpoint(checkpoint);
    } catch {
      setMmrCheckpoint(null);
    } finally {
      setIsLoadingCheckpoint(false);
    }
  }, [connection, programIdObj]);

  // Poll live Solana slot & RPC latency every 15s (and immediately on network change)
  useEffect(() => {
    let active = true;
    const run = async () => {
      if (!active) return;
      await refreshTelemetry();
    };
    void run();
    const timer = window.setInterval(() => {
      void run();
    }, 15_000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [refreshTelemetry]);

  // Fetch wallet SOL balance, wallet-scoped SPL Memo records, and on-chain MMR root checkpoint
  useEffect(() => {
    void refreshBalance();
    void refreshWorks();
    void refreshMmrCheckpoint();
  }, [refreshBalance, refreshWorks, refreshMmrCheckpoint]);

  const executeAnchorTransaction = useCallback(
    async (params: {
      instruction: AnchorInstructionName;
      summary: string;
      buildTransaction: () => Promise<Transaction>;
      onConfirmed?: (signature: string, slot?: number) => void;
    }): Promise<{ signature: string; slot?: number } | null> => {
      const id = `${params.instruction}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;

      const runTx = async (): Promise<{ signature: string; slot?: number } | null> => {
        setActivities((prev) => [
          {
            id,
            instruction: params.instruction,
            status: 'pending',
            summary: params.summary,
            timestamp: Date.now(),
          },
          ...prev.filter((item) => item.id !== id),
        ]);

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
            'confirmed'
          );

          if (confirmation.value.err) {
            throw new Error(
              `Transação falhou on-chain: ${JSON.stringify(confirmation.value.err)}`
            );
          }

          const confirmedSlot = confirmation.context.slot;

          setActivities((prev) =>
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
                : item
            )
          );

          params.onConfirmed?.(signature, confirmedSlot);
          void refreshBalance();
          void refreshWorks();
          void refreshMmrCheckpoint();
          void refreshTelemetry();

          return { signature, slot: confirmedSlot };
        } catch (err) {
          const errorMessage = formatSolanaError(err);
          setActivities((prev) =>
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
                : item
            )
          );
          return null;
        }
      };

      return runTx();
    },
    [
      connection,
      publicKey,
      sendTransaction,
      refreshBalance,
      refreshWorks,
      refreshMmrCheckpoint,
      refreshTelemetry,
    ]
  );

  const clearActivities = useCallback(() => {
    setActivities([]);
  }, []);

  const value = useMemo<SolanaWorkspaceContextValue>(
    () => ({
      network,
      networkOption,
      setNetwork,
      programId,
      telemetry,
      refreshTelemetry,
      balanceSol,
      works,
      isLoadingWorks,
      worksError,
      refreshWorks,
      mmrCheckpoint,
      isLoadingCheckpoint,
      refreshMmrCheckpoint,
      activities,
      executeAnchorTransaction,
      clearActivities,
    }),
    [
      network,
      networkOption,
      setNetwork,
      programId,
      telemetry,
      refreshTelemetry,
      balanceSol,
      works,
      isLoadingWorks,
      worksError,
      refreshWorks,
      mmrCheckpoint,
      isLoadingCheckpoint,
      refreshMmrCheckpoint,
      activities,
      executeAnchorTransaction,
      clearActivities,
    ]
  );

  return (
    <SolanaWorkspaceContext.Provider value={value}>
      {children}
    </SolanaWorkspaceContext.Provider>
  );
}

export function useSolanaWorkspace(): SolanaWorkspaceContextValue {
  const ctx = useContext(SolanaWorkspaceContext);
  if (!ctx) {
    throw new Error('useSolanaWorkspace deve ser usado dentro de SolanaWorkspaceProvider.');
  }
  return ctx;
}
