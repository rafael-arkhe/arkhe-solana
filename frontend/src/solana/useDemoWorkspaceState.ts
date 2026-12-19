import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { SolanaNetworkId } from './config';
import {
  type PersistedDemoWorkspaceState,
  toDemoMmrCheckpoint,
  toWorkspaceWorkRecords,
  type WorkspaceMode,
} from './demoWorkspace';
import { DemoWorkspaceAdapter, type ExplorerRecordRef } from './demoWorkspaceAdapter';

export function useDemoWorkspaceState(
  mode: WorkspaceMode,
  network: SolanaNetworkId,
  activeEndpoint?: string,
) {
  const demoAdapterRef = useRef<DemoWorkspaceAdapter | null>(null);
  if (!demoAdapterRef.current) {
    demoAdapterRef.current = new DemoWorkspaceAdapter();
  }
  const demoAdapter = demoAdapterRef.current;

  const [demoState, setDemoState] = useState<PersistedDemoWorkspaceState>(() =>
    demoAdapter.getState(),
  );
  const [demoRevision, setDemoRevision] = useState(0);

  useEffect(() => {
    const unsubscribe = demoAdapter.subscribe((nextState) => {
      setDemoState(nextState);
      setDemoRevision((rev) => rev + 1);
    });
    if (mode === 'demo') {
      void demoAdapter.ensureMmrProofs();
    }
    return unsubscribe;
  }, [demoAdapter, mode]);

  const resetDemoWorkspace = useCallback(() => {
    const fresh = demoAdapter.reset();
    setDemoState(fresh);
  }, [demoAdapter]);

  const registerDemoWork = useCallback(
    (params: {
      recordHashHex: string;
      metadataUri: string;
      title?: string;
      royaltyPercent?: number;
    }) => {
      const result = demoAdapter.registerWork(params);
      setDemoState(demoAdapter.getState());
      return result;
    },
    [demoAdapter],
  );

  const settleDemoRoyalty = useCallback(
    (params: { summary: string; recordHashHex?: string; amountLamports?: string }) => {
      const result = demoAdapter.settleRoyalty(params);
      setDemoState(demoAdapter.getState());
      return result;
    },
    [demoAdapter],
  );

  const clearDemoActivities = useCallback(() => {
    setDemoState(demoAdapter.clearActivities());
  }, [demoAdapter]);

  const getDemoProofForWork = useCallback(
    (recordHashHexOrSignature: string): string | null => {
      void demoRevision;
      return demoAdapter.getProofForWork(recordHashHexOrSignature);
    },
    [demoAdapter, demoRevision],
  );

  const getRecordExplorerUrl = useCallback(
    (record: ExplorerRecordRef): string | null => {
      if (mode === 'demo' || record.isDemo) {
        return null;
      }
      return demoAdapter.getExplorerUrl(record, network, activeEndpoint);
    },
    [demoAdapter, mode, network, activeEndpoint],
  );

  const demoWorks = useMemo(() => toWorkspaceWorkRecords(demoState.works), [demoState.works]);
  const demoMmrCheckpoint = useMemo(() => toDemoMmrCheckpoint(demoState), [demoState]);

  return {
    demoActivities: demoState.activities,
    demoWorks,
    demoMmrCheckpoint,
    resetDemoWorkspace,
    registerDemoWork,
    settleDemoRoyalty,
    clearDemoActivities,
    getDemoProofForWork,
    getRecordExplorerUrl,
  };
}
