import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  appendDemoRoyaltyActivity,
  appendDemoWork,
  clearDemoWorkspaceState,
  computeDemoMmrRootHex,
  loadDemoWorkspaceState,
  type PersistedDemoWorkspaceState,
  saveDemoWorkspaceState,
  toDemoMmrCheckpoint,
  toWorkspaceWorkRecords,
  type WorkspaceMode,
} from './demoWorkspace';

export function useDemoWorkspaceState(mode: WorkspaceMode) {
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

  const clearDemoActivities = useCallback(() => {
    const next: PersistedDemoWorkspaceState = { ...demoStateRef.current, activities: [] };
    demoStateRef.current = next;
    saveDemoWorkspaceState(next);
    setDemoState(next);
  }, []);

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
  };
}
