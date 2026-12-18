import { useConnection, useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, type Transaction } from '@solana/web3.js';
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import {
  type Location,
  type NavigateFunction,
  useInRouterContext,
  useLocation,
  useNavigate,
} from 'react-router-dom';
import {
  type AnchorInstructionName,
  fetchAnchoredMemoRecords,
  fetchMmrRootCheckpoint,
  formatSolanaError,
  type MmrRootCheckpointAccount,
} from '../anchor/client';
import {
  type CustomRpcValidationResult,
  getArkheProgramId,
  getNetworkOptions,
  type NetworkOption,
  type SolanaNetworkId,
  validateCustomRpcUrl,
} from './config';
import {
  appendDemoRoyaltyActivity,
  appendDemoWork,
  buildUrlWithWorkspaceMode,
  clearDemoWorkspaceState,
  computeDemoMmrRootHex,
  loadDemoWorkspaceState,
  type PersistedDemoWorkspaceState,
  parseExplicitWorkspaceModeFromSearch,
  resolveWorkspaceMode,
  saveDemoWorkspaceState,
  toDemoMmrCheckpoint,
  toWorkspaceWorkRecords,
  type WorkspaceMode,
  type WorkspaceWorkRecord,
  writeSessionWorkspaceMode,
} from './demoWorkspace';

export type { WorkspaceMode, WorkspaceWorkRecord } from './demoWorkspace';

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

export interface RpcTelemetry {
  slot: number | null;
  latencyMs: number | null;
  status: 'connecting' | 'online' | 'error' | 'paused';
  lastUpdated: number | null;
  error: string | null;
}

export interface AirdropStatus {
  state: 'idle' | 'requesting' | 'success' | 'error';
  message: string | null;
  signature: string | null;
}

export interface SolanaWorkspaceContextValue {
  mode: WorkspaceMode;
  setMode: (mode: WorkspaceMode) => void;
  resetDemoWorkspace: () => void;
  registerDemoWork: (params: {
    recordHashHex: string;
    metadataUri: string;
    title?: string;
    royaltyPercent?: number;
  }) => { signature: string; slot: number };
  settleDemoRoyalty: (params: {
    summary: string;
    recordHashHex?: string;
    amountLamports?: string;
  }) => {
    signature: string;
    slot: number;
  };
  network: SolanaNetworkId;
  networkOption: NetworkOption;
  setNetwork: (network: SolanaNetworkId) => void;
  customRpcUrl: string;
  setCustomRpcUrl: (url: string) => CustomRpcValidationResult;
  isCustomRpcEditorOpen: boolean;
  openCustomRpcEditor: () => void;
  closeCustomRpcEditor: () => void;
  programId: string;
  telemetry: RpcTelemetry;
  refreshTelemetry: () => Promise<void>;
  balanceSol: number | null;
  airdropStatus: AirdropStatus;
  requestDevnetAirdrop: () => Promise<{ signature: string } | null>;
  works: WorkspaceWorkRecord[];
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
    amountLamports?: string;
    buildTransaction: () => Promise<Transaction>;
    onConfirmed?: (signature: string, slot?: number) => void;
  }) => Promise<{ signature: string; slot?: number } | null>;
  clearActivities: () => void;
}

const SolanaWorkspaceContext = createContext<SolanaWorkspaceContextValue | null>(null);

export interface SolanaWorkspaceProviderProps {
  network: SolanaNetworkId;
  setNetwork: (network: SolanaNetworkId) => void;
  customRpcUrl?: string;
  setCustomRpcUrl?: (url: string) => CustomRpcValidationResult;
  children: ReactNode;
}

interface SolanaWorkspaceProviderInnerProps extends SolanaWorkspaceProviderProps {
  routerLocation?: Location;
  routerNavigate?: NavigateFunction;
}

const PAUSED_TELEMETRY: RpcTelemetry = {
  slot: null,
  latencyMs: null,
  status: 'paused',
  lastUpdated: null,
  error: null,
};

const IDLE_AIRDROP_STATUS: AirdropStatus = {
  state: 'idle',
  message: null,
  signature: null,
};

function SolanaWorkspaceProviderInner({
  network,
  setNetwork,
  customRpcUrl = '',
  setCustomRpcUrl: setCustomRpcUrlProp,
  children,
  routerLocation,
  routerNavigate,
}: SolanaWorkspaceProviderInnerProps) {
  const { connection } = useConnection();
  const { publicKey, sendTransaction } = useWallet();
  const setCustomRpcUrl = useCallback(
    (url: string): CustomRpcValidationResult => {
      if (setCustomRpcUrlProp) {
        return setCustomRpcUrlProp(url);
      }
      return validateCustomRpcUrl(url);
    },
    [setCustomRpcUrlProp],
  );
  const [isCustomRpcEditorOpen, setIsCustomRpcEditorOpen] = useState(false);
  const openCustomRpcEditor = useCallback(() => setIsCustomRpcEditorOpen(true), []);
  const closeCustomRpcEditor = useCallback(() => setIsCustomRpcEditorOpen(false), []);
  const [airdropStatus, setAirdropStatus] = useState<AirdropStatus>(IDLE_AIRDROP_STATUS);

  // Resolve initial mode: explicit ?mode=demo|live overrides sessionStorage; bare routes inherit session mode.
  const [mode, setModeState] = useState<WorkspaceMode>(() => {
    if (routerLocation) {
      return resolveWorkspaceMode(routerLocation.search);
    }
    return typeof window !== 'undefined' ? resolveWorkspaceMode(window.location.search) : 'live';
  });

  const networkOption = useMemo(
    () => getNetworkOptions(customRpcUrl)[network],
    [network, customRpcUrl],
  );
  const programIdObj = useMemo(() => getArkheProgramId(), []);
  const programId = programIdObj.toBase58();

  // Live Solana state
  const [liveTelemetry, setLiveTelemetry] = useState<RpcTelemetry>({
    slot: null,
    latencyMs: null,
    status: 'connecting',
    lastUpdated: null,
    error: null,
  });
  const [liveBalanceSol, setLiveBalanceSol] = useState<number | null>(null);
  const [liveWorks, setLiveWorks] = useState<WorkspaceWorkRecord[]>([]);
  const [isLoadingLiveWorks, setIsLoadingLiveWorks] = useState(false);
  const [liveWorksError, setLiveWorksError] = useState<string | null>(null);
  const [liveMmrCheckpoint, setLiveMmrCheckpoint] = useState<MmrRootCheckpointAccount | null>(null);
  const [isLoadingLiveCheckpoint, setIsLoadingLiveCheckpoint] = useState(false);
  const [liveActivities, setLiveActivities] = useState<ActivityItem[]>([]);

  // Strictly isolated localStorage-backed demo state
  const [demoState, setDemoState] = useState<PersistedDemoWorkspaceState>(() =>
    loadDemoWorkspaceState(),
  );
  const demoStateRef = useRef<PersistedDemoWorkspaceState>(demoState);

  useEffect(() => {
    demoStateRef.current = demoState;
  }, [demoState]);

  // Keep the local Demo MMR checkpoint root synchronized with the real AKG-MMR-v2 root of demo works.
  useEffect(() => {
    if (mode !== 'demo' || demoState.works.length === 0) return;
    let cancelled = false;
    void computeDemoMmrRootHex(demoState.works)
      .then((computedRootHex) => {
        if (cancelled || !computedRootHex) return;
        const current = demoStateRef.current;
        if (current.mmrRootHex === computedRootHex) return;
        const nextState: PersistedDemoWorkspaceState = {
          ...current,
          mmrRootHex: computedRootHex,
        };
        demoStateRef.current = nextState;
        saveDemoWorkspaceState(nextState);
        setDemoState(nextState);
      })
      .catch(() => {
        // Keep existing root if WASM initialization is unavailable in the current environment
      });
    return () => {
      cancelled = true;
    };
  }, [mode, demoState.works]);

  const setMode = useCallback(
    (nextMode: WorkspaceMode) => {
      writeSessionWorkspaceMode(nextMode);
      setModeState(nextMode);
      if (routerLocation && routerNavigate) {
        const currentUrl = `${routerLocation.pathname}${routerLocation.search}${routerLocation.hash}`;
        const nextUrl = buildUrlWithWorkspaceMode(currentUrl, nextMode);
        if (nextUrl !== currentUrl) {
          routerNavigate(nextUrl, { replace: true });
        }
      } else if (typeof window !== 'undefined') {
        const nextUrl = buildUrlWithWorkspaceMode(window.location.href, nextMode);
        const currentUrl = `${window.location.pathname}${window.location.search}${window.location.hash}`;
        if (nextUrl !== currentUrl) {
          window.history.replaceState(window.history.state, '', nextUrl);
        }
      }
      if (nextMode === 'live') {
        setLiveTelemetry((prev) => ({
          ...prev,
          status: prev.slot !== null ? 'online' : 'connecting',
          error: null,
        }));
      }
    },
    [routerLocation, routerNavigate],
  );

  const syncModeFromSearch = useCallback((search: string) => {
    const explicitMode = parseExplicitWorkspaceModeFromSearch(search);
    if (explicitMode === null) {
      return;
    }
    writeSessionWorkspaceMode(explicitMode);
    setModeState((prev) => {
      if (prev === explicitMode) return prev;
      return explicitMode;
    });
    if (explicitMode === 'live') {
      setLiveTelemetry((prev) => ({
        ...prev,
        status: prev.slot !== null ? 'online' : 'connecting',
        error: null,
      }));
    }
  }, []);

  const lastRouterSearchRef = useRef<string | undefined>(routerLocation?.search);

  // Synchronize mode with react-router location changes and keep ?mode=demo on bare links when in demo mode.
  useEffect(() => {
    if (!routerLocation || !routerNavigate) return;
    const searchChanged = lastRouterSearchRef.current !== routerLocation.search;
    lastRouterSearchRef.current = routerLocation.search;

    if (searchChanged) {
      const explicitMode = parseExplicitWorkspaceModeFromSearch(routerLocation.search);
      if (explicitMode !== null) {
        syncModeFromSearch(routerLocation.search);
        return;
      }
    }
    if (mode === 'demo') {
      const currentUrl = `${routerLocation.pathname}${routerLocation.search}${routerLocation.hash}`;
      const nextUrl = buildUrlWithWorkspaceMode(currentUrl, 'demo');
      if (nextUrl !== currentUrl) {
        routerNavigate(nextUrl, { replace: true });
      }
    }
  }, [routerLocation, routerNavigate, mode, syncModeFromSearch]);

  // Keep workspace mode synchronized with browser history navigation (back/forward).
  useEffect(() => {
    if (typeof window === 'undefined') return;
    const handlePopState = () => {
      syncModeFromSearch(window.location.search);
    };
    window.addEventListener('popstate', handlePopState);
    return () => {
      window.removeEventListener('popstate', handlePopState);
    };
  }, [syncModeFromSearch]);

  const refreshTelemetry = useCallback(async () => {
    if (mode === 'demo') return;
    const start = performance.now();
    try {
      const slot = await connection.getSlot('confirmed');
      const latencyMs = Math.max(1, Math.round(performance.now() - start));
      setLiveTelemetry({
        slot,
        latencyMs,
        status: 'online',
        lastUpdated: Date.now(),
        error: null,
      });
    } catch (err) {
      setLiveTelemetry((prev) => ({
        ...prev,
        status: 'error',
        error: formatSolanaError(err),
      }));
    }
  }, [connection, mode]);

  const refreshBalance = useCallback(async () => {
    if (mode === 'demo') return;
    if (!publicKey) {
      setLiveBalanceSol(null);
      return;
    }
    try {
      const lamports = await connection.getBalance(publicKey, 'confirmed');
      setLiveBalanceSol(lamports / LAMPORTS_PER_SOL);
    } catch {
      setLiveBalanceSol(null);
    }
  }, [connection, publicKey, mode]);

  const airdropScopeKey = `${mode}:${network}:${customRpcUrl}:${publicKey?.toBase58() ?? ''}`;
  const [prevAirdropScopeKey, setPrevAirdropScopeKey] = useState(airdropScopeKey);
  if (airdropScopeKey !== prevAirdropScopeKey) {
    setPrevAirdropScopeKey(airdropScopeKey);
    if (airdropStatus.state !== 'idle') {
      setAirdropStatus(IDLE_AIRDROP_STATUS);
    }
    if (mode === 'demo' && isCustomRpcEditorOpen) {
      setIsCustomRpcEditorOpen(false);
    }
  }

  const requestDevnetAirdrop = useCallback(async (): Promise<{ signature: string } | null> => {
    if (mode === 'demo') return null;
    if (!publicKey) {
      setAirdropStatus({
        state: 'error',
        message: 'Conecte uma carteira Solana para solicitar 1 SOL de teste.',
        signature: null,
      });
      return null;
    }

    setAirdropStatus({
      state: 'requesting',
      message: 'Solicitando 1 SOL no RPC Solana...',
      signature: null,
    });

    try {
      const signature = await connection.requestAirdrop(publicKey, LAMPORTS_PER_SOL);
      const { blockhash, lastValidBlockHeight } = await connection.getLatestBlockhash('confirmed');
      await connection.confirmTransaction(
        { signature, blockhash, lastValidBlockHeight },
        'confirmed',
      );
      await refreshBalance();
      setAirdropStatus({
        state: 'success',
        message: '1 SOL recebido com sucesso na carteira.',
        signature,
      });
      return { signature };
    } catch (err) {
      setAirdropStatus({
        state: 'error',
        message: formatSolanaError(err),
        signature: null,
      });
      return null;
    }
  }, [mode, publicKey, connection, refreshBalance]);

  const refreshWorks = useCallback(async () => {
    if (mode === 'demo') return;
    if (!publicKey) {
      setLiveWorks([]);
      setLiveWorksError(null);
      setIsLoadingLiveWorks(false);
      return;
    }
    setIsLoadingLiveWorks(true);
    setLiveWorksError(null);
    try {
      const fetched = await fetchAnchoredMemoRecords(connection, publicKey);
      setLiveWorks(fetched);
    } catch (err) {
      setLiveWorks([]);
      setLiveWorksError(formatSolanaError(err));
    } finally {
      setIsLoadingLiveWorks(false);
    }
  }, [connection, publicKey, mode]);

  const refreshMmrCheckpoint = useCallback(async () => {
    if (mode === 'demo') return;
    setIsLoadingLiveCheckpoint(true);
    try {
      const checkpoint = await fetchMmrRootCheckpoint(connection, programIdObj);
      setLiveMmrCheckpoint(checkpoint);
    } catch {
      setLiveMmrCheckpoint(null);
    } finally {
      setIsLoadingLiveCheckpoint(false);
    }
  }, [connection, programIdObj, mode]);

  // Poll live Solana slot & RPC latency every 15s ONLY in live mode; paused completely in demo mode.
  useEffect(() => {
    if (mode === 'demo') return;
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
  }, [mode, refreshTelemetry]);

  // Fetch wallet SOL balance, wallet-scoped SPL Memo records, and on-chain MMR root checkpoint ONLY in live mode.
  useEffect(() => {
    if (mode === 'demo') return;
    void refreshBalance();
    void refreshWorks();
    void refreshMmrCheckpoint();
  }, [mode, refreshBalance, refreshWorks, refreshMmrCheckpoint]);

  const resetDemoWorkspace = useCallback(() => {
    const fresh = clearDemoWorkspaceState();
    demoStateRef.current = fresh;
    setDemoState(fresh);
  }, []);

  const registerDemoWork = useCallback(
    (params: {
      recordHashHex: string;
      metadataUri: string;
      title?: string;
      royaltyPercent?: number;
    }) => {
      const appended = appendDemoWork(demoStateRef.current, params);
      demoStateRef.current = appended.nextState;
      saveDemoWorkspaceState(appended.nextState);
      setDemoState(appended.nextState);
      return { signature: appended.signature, slot: appended.slot };
    },
    [],
  );

  const settleDemoRoyalty = useCallback(
    (params: { summary: string; recordHashHex?: string; amountLamports?: string }) => {
      const appended = appendDemoRoyaltyActivity(demoStateRef.current, params);
      demoStateRef.current = appended.nextState;
      saveDemoWorkspaceState(appended.nextState);
      setDemoState(appended.nextState);
      return { signature: appended.signature, slot: appended.slot };
    },
    [],
  );

  const executeAnchorTransaction = useCallback(
    async (params: {
      instruction: AnchorInstructionName;
      summary: string;
      amountLamports?: string;
      buildTransaction: () => Promise<Transaction>;
      onConfirmed?: (signature: string, slot?: number) => void;
    }): Promise<{ signature: string; slot?: number } | null> => {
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
          void refreshBalance();
          void refreshWorks();
          void refreshMmrCheckpoint();
          void refreshTelemetry();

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
      refreshBalance,
      refreshWorks,
      refreshMmrCheckpoint,
      refreshTelemetry,
    ],
  );

  const clearActivities = useCallback(() => {
    if (mode === 'demo') {
      const next: PersistedDemoWorkspaceState = { ...demoStateRef.current, activities: [] };
      demoStateRef.current = next;
      saveDemoWorkspaceState(next);
      setDemoState(next);
      return;
    }
    setLiveActivities([]);
  }, [mode]);

  const demoWorks = useMemo(() => toWorkspaceWorkRecords(demoState.works), [demoState.works]);

  const demoMmrCheckpoint = useMemo(() => toDemoMmrCheckpoint(demoState), [demoState]);

  const value = useMemo<SolanaWorkspaceContextValue>(
    () => ({
      mode,
      setMode,
      resetDemoWorkspace,
      registerDemoWork,
      settleDemoRoyalty,
      network,
      networkOption,
      setNetwork,
      customRpcUrl,
      setCustomRpcUrl,
      isCustomRpcEditorOpen: mode === 'demo' ? false : isCustomRpcEditorOpen,
      openCustomRpcEditor,
      closeCustomRpcEditor,
      programId,
      telemetry: mode === 'demo' ? PAUSED_TELEMETRY : liveTelemetry,
      refreshTelemetry,
      balanceSol: mode === 'demo' ? null : liveBalanceSol,
      airdropStatus: mode === 'demo' ? IDLE_AIRDROP_STATUS : airdropStatus,
      requestDevnetAirdrop,
      works: mode === 'demo' ? demoWorks : liveWorks,
      isLoadingWorks: mode === 'demo' ? false : isLoadingLiveWorks,
      worksError: mode === 'demo' ? null : liveWorksError,
      refreshWorks,
      mmrCheckpoint: mode === 'demo' ? demoMmrCheckpoint : liveMmrCheckpoint,
      isLoadingCheckpoint: mode === 'demo' ? false : isLoadingLiveCheckpoint,
      refreshMmrCheckpoint,
      activities: mode === 'demo' ? demoState.activities : liveActivities,
      executeAnchorTransaction,
      clearActivities,
    }),
    [
      mode,
      setMode,
      resetDemoWorkspace,
      registerDemoWork,
      settleDemoRoyalty,
      network,
      networkOption,
      setNetwork,
      customRpcUrl,
      setCustomRpcUrl,
      isCustomRpcEditorOpen,
      openCustomRpcEditor,
      closeCustomRpcEditor,
      programId,
      liveTelemetry,
      refreshTelemetry,
      liveBalanceSol,
      airdropStatus,
      requestDevnetAirdrop,
      demoWorks,
      liveWorks,
      isLoadingLiveWorks,
      liveWorksError,
      refreshWorks,
      demoMmrCheckpoint,
      liveMmrCheckpoint,
      isLoadingLiveCheckpoint,
      refreshMmrCheckpoint,
      demoState.activities,
      liveActivities,
      executeAnchorTransaction,
      clearActivities,
    ],
  );

  return (
    <SolanaWorkspaceContext.Provider value={value}>{children}</SolanaWorkspaceContext.Provider>
  );
}

function RouterAwareSolanaWorkspaceProvider(props: SolanaWorkspaceProviderProps) {
  const routerLocation = useLocation();
  const routerNavigate = useNavigate();
  return (
    <SolanaWorkspaceProviderInner
      {...props}
      routerLocation={routerLocation}
      routerNavigate={routerNavigate}
    />
  );
}

export function SolanaWorkspaceProvider(props: SolanaWorkspaceProviderProps) {
  const inRouter = useInRouterContext();
  if (inRouter) {
    return <RouterAwareSolanaWorkspaceProvider {...props} />;
  }
  return <SolanaWorkspaceProviderInner {...props} />;
}

export function useSolanaWorkspace(): SolanaWorkspaceContextValue {
  const ctx = useContext(SolanaWorkspaceContext);
  if (!ctx) {
    throw new Error('useSolanaWorkspace deve ser usado dentro de SolanaWorkspaceProvider.');
  }
  return ctx;
}
