import { useConnection, useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, type Transaction } from '@solana/web3.js';
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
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
import { formatSolanaError, type MmrRootCheckpointAccount } from '../anchor/client';
import {
  type ChainRecoveryUiState,
  deriveChainRecoveryUiState,
  formatSafeHoldBlockMessage,
  isOnChainMutationBlocked,
} from './chainRecoveryState';
import {
  type CustomRpcValidationResult,
  type DevnetOnboardingStep,
  getArkheProgramId,
  getNetworkOptions,
  type NetworkOption,
  type RpcEndpointHealth,
  type RpcPoolState,
  type SolanaNetworkId,
  validateCustomRpcUrl,
} from './config';
import type { WorkspaceMode, WorkspaceWorkRecord } from './demoWorkspace';
import type { ExplorerRecordRef } from './demoWorkspaceAdapter';
import {
  type ActivityItem,
  type ExecuteAnchorTransactionParams,
  type ExecuteAnchorTransactionResult,
  type TransactionPreviewOptions,
  type TransactionPreviewResult,
  useAnchorExecutor,
} from './useAnchorExecutor';
import { useDemoWorkspaceState } from './useDemoWorkspaceState';
import {
  PAUSED_TELEMETRY,
  type RpcTelemetry,
  useLiveSolanaTelemetry,
} from './useLiveSolanaTelemetry';
import { useWorkspaceModeSync } from './useWorkspaceModeSync';

export type {
  ChainOodReasonCode,
  ChainRecoveryBadgeLabel,
  ChainRecoveryMode,
  ChainRecoveryUiState,
} from './chainRecoveryState';
export type {
  DevnetOnboardingModalProps,
  DevnetOnboardingStep,
  RpcEndpointHealth,
  RpcPoolState,
} from './config';
export type { WorkspaceMode, WorkspaceWorkRecord } from './demoWorkspace';
export type {
  ActivityItem,
  ActivityStatus,
  ExecuteAnchorTransactionResult,
  TransactionPreviewOptions,
  TransactionPreviewResult,
} from './useAnchorExecutor';
export type { RpcTelemetry } from './useLiveSolanaTelemetry';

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
  }) => { signature: string; slot: number };
  getDemoProofForWork: (recordHashHexOrSignature: string) => string | null;
  getRecordExplorerUrl: (record: ExplorerRecordRef) => string | null;
  network: SolanaNetworkId;
  networkOption: NetworkOption;
  setNetwork: (network: SolanaNetworkId) => void;
  customRpcUrl: string;
  setCustomRpcUrl: (url: string | null) => CustomRpcValidationResult & { ok?: boolean };
  isCustomRpcEditorOpen: boolean;
  openCustomRpcEditor: () => void;
  closeCustomRpcEditor: () => void;
  rpcPool?: RpcPoolState;
  chainRecovery?: ChainRecoveryUiState;
  triggerChainRecovery?: () => Promise<void>;
  probeRpcEndpoint?: (endpoint?: string) => Promise<RpcEndpointHealth | null>;
  failoverToNextHealthyRpc?: (reason?: string) => Promise<string | null>;
  selectRpcEndpoint?: (endpoint: string) => void;
  isTransactionInFlight?: boolean;
  onboardingOpen?: boolean;
  onboardingStep?: DevnetOnboardingStep;
  openDevnetOnboarding?: (step?: DevnetOnboardingStep, trigger?: HTMLElement | null) => void;
  closeDevnetOnboarding?: () => void;
  programId: string;
  telemetry: RpcTelemetry;
  refreshTelemetry: () => Promise<void>;
  refreshBalance?: () => Promise<void>;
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
  executeAnchorTransaction: (
    params: ExecuteAnchorTransactionParams,
  ) => Promise<ExecuteAnchorTransactionResult>;
  previewTransaction?: (
    tx: Transaction,
    options?: TransactionPreviewOptions,
  ) => Promise<TransactionPreviewResult>;
  clearActivities: () => void;
}

const SolanaWorkspaceContext = createContext<SolanaWorkspaceContextValue | null>(null);

export interface SolanaWorkspaceProviderProps {
  network: SolanaNetworkId;
  setNetwork: (network: SolanaNetworkId) => void;
  customRpcUrl?: string;
  setCustomRpcUrl?: (url: string | null) => CustomRpcValidationResult & { ok?: boolean };
  rpcPool?: RpcPoolState;
  probeRpcEndpoint?: (endpoint?: string) => Promise<RpcEndpointHealth | null>;
  failoverToNextHealthyRpc?: (reason?: string) => Promise<string | null>;
  selectRpcEndpoint?: (endpoint: string) => void;
  reportRpcSuccess?: (endpoint: string, slot: number, latencyMs: number) => void;
  reportRpcFailure?: (
    endpoint: string,
    error: unknown,
    autoFailover: boolean,
  ) => Promise<string | null>;
  isTransactionInFlight?: boolean;
  setTransactionInFlight?: (inFlight: boolean) => void;
  children: ReactNode;
}

interface SolanaWorkspaceProviderInnerProps extends SolanaWorkspaceProviderProps {
  routerLocation?: Location;
  routerNavigate?: NavigateFunction;
}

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
  rpcPool,
  probeRpcEndpoint,
  failoverToNextHealthyRpc,
  selectRpcEndpoint,
  reportRpcSuccess,
  reportRpcFailure,
  isTransactionInFlight = false,
  setTransactionInFlight,
  children,
  routerLocation,
  routerNavigate,
}: SolanaWorkspaceProviderInnerProps) {
  const { connection } = useConnection();
  const { publicKey, sendTransaction } = useWallet();
  const setCustomRpcUrl = useCallback(
    (url: string | null): CustomRpcValidationResult & { ok?: boolean } => {
      if (setCustomRpcUrlProp) {
        return setCustomRpcUrlProp(url);
      }
      if (url === null || url.trim() === '') {
        return { valid: true, ok: true };
      }
      const res = validateCustomRpcUrl(url);
      return { ...res, ok: res.valid };
    },
    [setCustomRpcUrlProp],
  );
  const [isCustomRpcEditorOpen, setIsCustomRpcEditorOpen] = useState(false);
  const openCustomRpcEditor = useCallback(() => setIsCustomRpcEditorOpen(true), []);
  const closeCustomRpcEditor = useCallback(() => setIsCustomRpcEditorOpen(false), []);
  const [airdropStatus, setAirdropStatus] = useState<AirdropStatus>(IDLE_AIRDROP_STATUS);
  const [isRecoveringChain, setIsRecoveringChain] = useState(false);

  const onEnterLiveModeRef = useRef<() => void>(() => {});
  const handleEnterLiveMode = useCallback(() => {
    onEnterLiveModeRef.current();
  }, []);

  const { mode, setMode } = useWorkspaceModeSync({
    routerLocation,
    routerNavigate,
    onEnterLiveMode: handleEnterLiveMode,
  });

  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const [onboardingStep, setOnboardingStep] = useState<DevnetOnboardingStep>(1);

  const openDevnetOnboarding = useCallback((step: DevnetOnboardingStep = 1) => {
    setOnboardingStep(step);
    setOnboardingOpen(true);
  }, []);

  const closeDevnetOnboarding = useCallback(() => {
    setOnboardingOpen(false);
  }, []);

  const networkOption = useMemo(() => {
    const base = getNetworkOptions(customRpcUrl)[network];
    if (!rpcPool || rpcPool.activeEndpoint === base.endpoint) {
      return base;
    }
    return {
      ...base,
      endpoint: rpcPool.activeEndpoint,
      explorerClusterParam: `?cluster=custom&customUrl=${encodeURIComponent(rpcPool.activeEndpoint)}`,
    };
  }, [network, customRpcUrl, rpcPool]);
  const programIdObj = useMemo(() => getArkheProgramId(), []);
  const programId = programIdObj.toBase58();

  const live = useLiveSolanaTelemetry({
    mode,
    connection,
    publicKey,
    programIdObj,
    endpoint: networkOption.endpoint,
    reportRpcSuccess,
    reportRpcFailure,
  });
  onEnterLiveModeRef.current = live.resetTelemetryForLive;

  const demo = useDemoWorkspaceState(mode, network, networkOption.endpoint);

  const effectiveTelemetry = mode === 'demo' ? PAUSED_TELEMETRY : live.liveTelemetry;
  const chainRecovery = useMemo<ChainRecoveryUiState>(() => {
    if (mode === 'demo') {
      return deriveChainRecoveryUiState({
        telemetry: PAUSED_TELEMETRY,
      });
    }
    return deriveChainRecoveryUiState({
      telemetry: effectiveTelemetry,
      rpcPool,
      isRecovering: isRecoveringChain,
    });
  }, [mode, effectiveTelemetry, rpcPool, isRecoveringChain]);

  const onTransactionConfirmedRefresh = useCallback(() => {
    void live.refreshBalance();
    void live.refreshWorks();
    void live.refreshMmrCheckpoint();
    void live.refreshTelemetry();
  }, [live.refreshBalance, live.refreshWorks, live.refreshMmrCheckpoint, live.refreshTelemetry]);

  const { liveActivities, executeAnchorTransaction, previewTransaction, clearLiveActivities } =
    useAnchorExecutor({
      mode,
      connection,
      publicKey,
      sendTransaction,
      settleDemoRoyalty: demo.settleDemoRoyalty,
      onTransactionConfirmedRefresh,
      setTransactionInFlight,
      chainRecovery,
    });

  const safeProbeRpcEndpoint = useCallback(
    async (endpoint?: string): Promise<RpcEndpointHealth | null> => {
      if (mode === 'demo' || !probeRpcEndpoint) return null;
      return probeRpcEndpoint(endpoint);
    },
    [mode, probeRpcEndpoint],
  );

  const safeFailoverToNextHealthyRpc = useCallback(
    async (reason?: string): Promise<string | null> => {
      if (mode === 'demo' || !failoverToNextHealthyRpc) return null;
      setIsRecoveringChain(true);
      try {
        return await failoverToNextHealthyRpc(reason);
      } finally {
        setIsRecoveringChain(false);
      }
    },
    [mode, failoverToNextHealthyRpc],
  );

  const triggerChainRecovery = useCallback(async (): Promise<void> => {
    if (mode === 'demo') return;
    setIsRecoveringChain(true);
    try {
      if (failoverToNextHealthyRpc) {
        await failoverToNextHealthyRpc('Recuperação autônoma acionada após HOLD seguro (OOD).');
      }
      await live.refreshTelemetry();
    } finally {
      setIsRecoveringChain(false);
    }
  }, [mode, failoverToNextHealthyRpc, live.refreshTelemetry]);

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
    if (isOnChainMutationBlocked(chainRecovery)) {
      setAirdropStatus({
        state: 'error',
        message: formatSafeHoldBlockMessage(chainRecovery),
        signature: null,
      });
      return null;
    }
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
      await live.refreshBalance();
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
  }, [mode, chainRecovery, publicKey, connection, live.refreshBalance]);

  const clearActivities = useCallback(() => {
    if (mode === 'demo') {
      demo.clearDemoActivities();
      return;
    }
    clearLiveActivities();
  }, [mode, demo.clearDemoActivities, clearLiveActivities]);

  const value = useMemo<SolanaWorkspaceContextValue>(
    () => ({
      mode,
      setMode,
      resetDemoWorkspace: demo.resetDemoWorkspace,
      registerDemoWork: demo.registerDemoWork,
      settleDemoRoyalty: demo.settleDemoRoyalty,
      getDemoProofForWork: demo.getDemoProofForWork,
      getRecordExplorerUrl: demo.getRecordExplorerUrl,
      network,
      networkOption,
      setNetwork,
      customRpcUrl,
      setCustomRpcUrl,
      isCustomRpcEditorOpen: mode === 'demo' ? false : isCustomRpcEditorOpen,
      openCustomRpcEditor,
      closeCustomRpcEditor,
      rpcPool,
      chainRecovery,
      triggerChainRecovery,
      probeRpcEndpoint: safeProbeRpcEndpoint,
      failoverToNextHealthyRpc: safeFailoverToNextHealthyRpc,
      selectRpcEndpoint,
      isTransactionInFlight,
      onboardingOpen,
      onboardingStep,
      openDevnetOnboarding,
      closeDevnetOnboarding,
      programId,
      telemetry: mode === 'demo' ? PAUSED_TELEMETRY : live.liveTelemetry,
      refreshTelemetry: live.refreshTelemetry,
      refreshBalance: live.refreshBalance,
      balanceSol: mode === 'demo' ? null : live.liveBalanceSol,
      airdropStatus: mode === 'demo' ? IDLE_AIRDROP_STATUS : airdropStatus,
      requestDevnetAirdrop,
      works: mode === 'demo' ? demo.demoWorks : live.liveWorks,
      isLoadingWorks: mode === 'demo' ? false : live.isLoadingLiveWorks,
      worksError: mode === 'demo' ? null : live.liveWorksError,
      refreshWorks: live.refreshWorks,
      mmrCheckpoint: mode === 'demo' ? demo.demoMmrCheckpoint : live.liveMmrCheckpoint,
      isLoadingCheckpoint: mode === 'demo' ? false : live.isLoadingLiveCheckpoint,
      refreshMmrCheckpoint: live.refreshMmrCheckpoint,
      activities: mode === 'demo' ? demo.demoActivities : liveActivities,
      executeAnchorTransaction,
      previewTransaction,
      clearActivities,
    }),
    [
      mode,
      setMode,
      demo.resetDemoWorkspace,
      demo.registerDemoWork,
      demo.settleDemoRoyalty,
      demo.getDemoProofForWork,
      demo.getRecordExplorerUrl,
      demo.demoWorks,
      demo.demoMmrCheckpoint,
      demo.demoActivities,
      network,
      networkOption,
      setNetwork,
      customRpcUrl,
      setCustomRpcUrl,
      isCustomRpcEditorOpen,
      openCustomRpcEditor,
      closeCustomRpcEditor,
      rpcPool,
      chainRecovery,
      triggerChainRecovery,
      safeProbeRpcEndpoint,
      safeFailoverToNextHealthyRpc,
      selectRpcEndpoint,
      isTransactionInFlight,
      onboardingOpen,
      onboardingStep,
      openDevnetOnboarding,
      closeDevnetOnboarding,
      programId,
      live.liveTelemetry,
      live.refreshTelemetry,
      live.refreshBalance,
      live.liveBalanceSol,
      airdropStatus,
      requestDevnetAirdrop,
      live.liveWorks,
      live.isLoadingLiveWorks,
      live.liveWorksError,
      live.refreshWorks,
      live.liveMmrCheckpoint,
      live.isLoadingLiveCheckpoint,
      live.refreshMmrCheckpoint,
      liveActivities,
      executeAnchorTransaction,
      previewTransaction,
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
