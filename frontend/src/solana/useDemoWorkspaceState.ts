import { useCallback, useMemo, useState } from 'react';
import {
  appendDemoRoyaltyActivity,
  appendDemoWork,
  clearDemoWorkspaceState,
  loadDemoWorkspaceState,
  type PersistedDemoWorkspaceState,
  saveDemoWorkspaceState,
  toDemoMmrCheckpoint,
  toWorkspaceWorkRecords,
} from './demoWorkspace';

export function useDemoWorkspaceState() {
  const [demoState, setDemoState] = useState<PersistedDemoWorkspaceState>(() =>
    loadDemoWorkspaceState(),
  );

  const resetDemoWorkspace = useCallback(() => {
    setDemoState(clearDemoWorkspaceState());
  }, []);

  const registerDemoWork = useCallback(
    (params: {
      recordHashHex: string;
      metadataUri: string;
      title?: string;
      royaltyPercent?: number;
    }) => {
      let result = { signature: '', slot: 0 };
      setDemoState((prev) => {
        const appended = appendDemoWork(prev, params);
        result = { signature: appended.signature, slot: appended.slot };
        saveDemoWorkspaceState(appended.nextState);
        return appended.nextState;
      });
      return result;
    },
    [],
  );

  const settleDemoRoyalty = useCallback(
    (params: { summary: string; recordHashHex?: string; amountLamports?: string }) => {
      let result = { signature: '', slot: 0 };
      setDemoState((prev) => {
        const appended = appendDemoRoyaltyActivity(prev, params);
        result = { signature: appended.signature, slot: appended.slot };
        saveDemoWorkspaceState(appended.nextState);
        return appended.nextState;
      });
      return result;
    },
    [],
  );

  const clearDemoActivities = useCallback(() => {
    setDemoState((prev) => {
      const next = { ...prev, activities: [] };
      saveDemoWorkspaceState(next);
      return next;
    });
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
