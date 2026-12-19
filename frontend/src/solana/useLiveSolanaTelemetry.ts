import { type Connection, LAMPORTS_PER_SOL, type PublicKey } from '@solana/web3.js';
import { useCallback, useEffect, useState } from 'react';
import {
  fetchAnchoredMemoRecords,
  fetchMmrRootCheckpoint,
  formatSolanaError,
  type MmrRootCheckpointAccount,
} from '../anchor/client';
import type { WorkspaceMode, WorkspaceWorkRecord } from './demoWorkspace';

export interface RpcTelemetry {
  slot: number | null;
  latencyMs: number | null;
  status: 'connecting' | 'online' | 'error' | 'paused';
  lastUpdated: number | null;
  error: string | null;
}

export const PAUSED_TELEMETRY: RpcTelemetry = {
  slot: null,
  latencyMs: null,
  status: 'paused',
  lastUpdated: null,
  error: null,
};

export interface UseLiveSolanaTelemetryOptions {
  mode: WorkspaceMode;
  connection: Connection;
  publicKey: PublicKey | null;
  programIdObj: PublicKey;
  endpoint?: string;
  reportRpcSuccess?: (endpoint: string, slot: number, latencyMs: number) => void;
  reportRpcFailure?: (
    endpoint: string,
    error: unknown,
    autoFailover: boolean,
  ) => Promise<string | null>;
}

export interface UseLiveSolanaTelemetryResult {
  liveTelemetry: RpcTelemetry;
  resetTelemetryForLive: () => void;
  refreshTelemetry: () => Promise<void>;
  liveBalanceSol: number | null;
  refreshBalance: () => Promise<void>;
  liveWorks: WorkspaceWorkRecord[];
  isLoadingLiveWorks: boolean;
  liveWorksError: string | null;
  refreshWorks: () => Promise<void>;
  liveMmrCheckpoint: MmrRootCheckpointAccount | null;
  isLoadingLiveCheckpoint: boolean;
  refreshMmrCheckpoint: () => Promise<void>;
}

export function useLiveSolanaTelemetry({
  mode,
  connection,
  publicKey,
  programIdObj,
  endpoint,
  reportRpcSuccess,
  reportRpcFailure,
}: UseLiveSolanaTelemetryOptions): UseLiveSolanaTelemetryResult {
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

  const resetTelemetryForLive = useCallback(() => {
    setLiveTelemetry((prev) => ({
      ...prev,
      status: prev.slot !== null ? 'online' : 'connecting',
      error: null,
    }));
  }, []);

  const refreshTelemetry = useCallback(async () => {
    if (mode === 'demo') return;
    const start = performance.now();
    try {
      const slot = await connection.getSlot('confirmed');
      const latencyMs = Math.max(1, Math.round(performance.now() - start));
      if (endpoint) {
        reportRpcSuccess?.(endpoint, slot, latencyMs);
      }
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
      if (endpoint) {
        await reportRpcFailure?.(endpoint, err, true);
      }
    }
  }, [connection, mode, endpoint, reportRpcSuccess, reportRpcFailure]);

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
      if (endpoint) {
        void reportRpcFailure?.(endpoint, err, true);
      }
    } finally {
      setIsLoadingLiveWorks(false);
    }
  }, [connection, publicKey, mode, endpoint, reportRpcFailure]);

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

  return {
    liveTelemetry,
    resetTelemetryForLive,
    refreshTelemetry,
    liveBalanceSol,
    refreshBalance,
    liveWorks,
    isLoadingLiveWorks,
    liveWorksError,
    refreshWorks,
    liveMmrCheckpoint,
    isLoadingLiveCheckpoint,
    refreshMmrCheckpoint,
  };
}
