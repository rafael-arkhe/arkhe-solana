import { useConnection, useWallet } from '@solana/wallet-adapter-react';
import type { Transaction } from '@solana/web3.js';
import { createContext, type ReactNode, useCallback, useContext, useMemo, useRef } from 'react';
import {
  type Location,
  type NavigateFunction,
  useInRouterContext,
  useLocation,
  useNavigate,
} from 'react-router-dom';
import type { MmrRootCheckpointAccount } from '../anchor/client';
import {
  getArkheProgramId,
  getNetworkOptions,
  type NetworkOption,
  type SolanaNetworkId,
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

export type { WorkspaceMode, WorkspaceWorkRecord } from './demoWorkspace';
export type {
  ActivityItem,
  ActivityStatus,
  ExecuteAnchorTransactionResult,
  TransactionPreviewOptions,
  TransactionPreviewResult,
} from './useAnchorExecutor';
export type { RpcTelemetry } from './useLiveSolanaTelemetry';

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
  programId: string;
  telemetry: RpcTelemetry;
  refreshTelemetry: () => Promise<void>;
  balanceSol: number | null;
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

interface SolanaWorkspaceProviderProps {
  network: SolanaNetworkId;
  setNetwork: (network: SolanaNetworkId) => void;
  children: ReactNode;
}

interface SolanaWorkspaceProviderInnerProps extends SolanaWorkspaceProviderProps {
  routerLocation?: Location;
  routerNavigate?: NavigateFunction;
}

function SolanaWorkspaceProviderInner({
  network,
  setNetwork,
  children,
  routerLocation,
  routerNavigate,
}: SolanaWorkspaceProviderInnerProps) {
  const { connection } = useConnection();
  const { publicKey, sendTransaction } = useWallet();

  const onEnterLiveModeRef = useRef<() => void>(() => {});
  const handleEnterLiveMode = useCallback(() => {
    onEnterLiveModeRef.current();
  }, []);

  const { mode, setMode } = useWorkspaceModeSync({
    routerLocation,
    routerNavigate,
    onEnterLiveMode: handleEnterLiveMode,
  });

  const networkOption = useMemo(() => getNetworkOptions()[network], [network]);
  const programIdObj = useMemo(() => getArkheProgramId(), []);
  const programId = programIdObj.toBase58();

  const live = useLiveSolanaTelemetry({ mode, connection, publicKey, programIdObj });
  onEnterLiveModeRef.current = live.resetTelemetryForLive;

  const demo = useDemoWorkspaceState(mode, network);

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
    });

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
      programId,
      telemetry: mode === 'demo' ? PAUSED_TELEMETRY : live.liveTelemetry,
      refreshTelemetry: live.refreshTelemetry,
      balanceSol: mode === 'demo' ? null : live.liveBalanceSol,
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
      programId,
      live.liveTelemetry,
      live.refreshTelemetry,
      live.liveBalanceSol,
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
