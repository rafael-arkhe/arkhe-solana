import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import {
  ArkheWorkspaceContext,
  INITIAL_WORKSPACE_STATE,
  WORKSPACE_STORAGE_KEY,
  type ArkheWork,
  type ArkheWorkspaceState,
  type C2paFilter,
  type MicropaymentRecord,
  type NewWorkInput,
  type RoyaltySplit,
  type WormgraphEvent,
} from './workspaceTypes';

function loadPersistedState(): ArkheWorkspaceState {
  if (typeof window === 'undefined') {
    return INITIAL_WORKSPACE_STATE;
  }
  try {
    const raw = window.localStorage.getItem(WORKSPACE_STORAGE_KEY);
    if (!raw) return INITIAL_WORKSPACE_STATE;
    const parsed = JSON.parse(raw) as Partial<ArkheWorkspaceState>;
    if (!Array.isArray(parsed.works) || parsed.works.length === 0) {
      return INITIAL_WORKSPACE_STATE;
    }
    return {
      studioName: parsed.studioName ?? INITIAL_WORKSPACE_STATE.studioName,
      works: parsed.works,
      royaltySplits:
        Array.isArray(parsed.royaltySplits) && parsed.royaltySplits.length > 0
          ? parsed.royaltySplits
          : INITIAL_WORKSPACE_STATE.royaltySplits,
      micropayments: Array.isArray(parsed.micropayments)
        ? parsed.micropayments
        : INITIAL_WORKSPACE_STATE.micropayments,
      wormgraphEvents: Array.isArray(parsed.wormgraphEvents)
        ? parsed.wormgraphEvents
        : INITIAL_WORKSPACE_STATE.wormgraphEvents,
      mmrRoot: parsed.mmrRoot ?? INITIAL_WORKSPACE_STATE.mmrRoot,
      currentSlot: parsed.currentSlot ?? INITIAL_WORKSPACE_STATE.currentSlot,
    };
  } catch {
    return INITIAL_WORKSPACE_STATE;
  }
}

function deriveDemoMint(blake3Hex: string): string {
  const alphabet = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
  let suffix = '';
  for (let i = 0; i < 34; i += 1) {
    const byteHex = blake3Hex.slice((i * 2) % blake3Hex.length, ((i * 2) % blake3Hex.length) + 2);
    const val = parseInt(byteHex || 'a1', 16);
    suffix += alphabet[val % alphabet.length];
  }
  return `Arkhe${suffix}`;
}

export function ArkheWorkspaceProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<ArkheWorkspaceState>(loadPersistedState);
  const [searchQuery, setSearchQuery] = useState('');
  const [c2paFilter, setC2paFilter] = useState<C2paFilter>('all');
  const [selectedWorkId, setSelectedWorkId] = useState<string | null>(
    () => loadPersistedState().works[0]?.id ?? null,
  );
  const [inspectorOpen, setInspectorOpen] = useState<boolean>(true);

  useEffect(() => {
    try {
      window.localStorage.setItem(WORKSPACE_STORAGE_KEY, JSON.stringify(state));
    } catch {
      // Ignore storage quota / privacy mode errors
    }
  }, [state]);

  const inspectWork = useCallback((workId: string) => {
    setSelectedWorkId(workId);
    setInspectorOpen(true);
  }, []);

  const closeInspector = useCallback(() => {
    setInspectorOpen(false);
  }, []);

  const registerWork = useCallback((input: NewWorkInput): ArkheWork => {
    const nowIso = new Date().toISOString();
    let createdWork!: ArkheWork;

    setState((prev) => {
      const nextLeaf = Math.max(40192, ...prev.works.map((w) => w.mmrLeaf)) + 1;
      createdWork = {
        id: `work-${Date.now().toString(36)}`,
        title: input.title.trim(),
        blake3: input.blake3,
        mmrLeaf: nextLeaf,
        mintAddress: deriveDemoMint(input.blake3),
        royaltiesUsdc: 0,
        hookFeePercent: input.hookFeePercent,
        c2paStatus: 'valid',
        creator: `${prev.studioName} (ed25519)`,
        aiModel: input.aiModel,
        license: input.license,
        createdAt: nowIso,
        promptOrSummary: input.promptOrSummary.trim() || 'Obra registrada localmente com digest BLAKE3.',
        hashBackend: input.hashBackend,
        hashTimeMs: input.hashTimeMs,
      };

      const newEvent: WormgraphEvent = {
        id: `wg-${Date.now().toString(36)}`,
        leafIndex: nextLeaf,
        source: `BLAKE3 (${input.hashBackend.toUpperCase()})`,
        action: `Registro C2PA: ${createdWork.title}`,
        latencyLabel: `${input.hashTimeMs.toFixed(2)} ms`,
        status: 'Válido',
        digest: input.blake3.slice(0, 32),
        timestamp: nowIso,
      };

      return {
        ...prev,
        works: [createdWork, ...prev.works],
        wormgraphEvents: [newEvent, ...prev.wormgraphEvents],
        mmrRoot: `0x${input.blake3}`,
        currentSlot: prev.currentSlot + 1,
      };
    });

    setSelectedWorkId(createdWork.id);
    setInspectorOpen(true);
    return createdWork;
  }, []);

  const updateRoyaltySplits = useCallback((splits: RoyaltySplit[]) => {
    setState((prev) => ({
      ...prev,
      royaltySplits: splits,
    }));
  }, []);

  const recordMicropayment = useCallback(
    (
      workId: string,
      agentName: string,
      amountUsdc: number,
      protocol = 'HTTP x402 → Token-2022',
    ): MicropaymentRecord | null => {
      let created: MicropaymentRecord | null = null;
      const nowIso = new Date().toISOString();

      setState((prev) => {
        const target = prev.works.find((w) => w.id === workId);
        if (!target) return prev;

        const sigSeed = `${Date.now().toString(36)}${target.blake3.slice(0, 8)}`;
        created = {
          id: `pay-${Date.now().toString(36)}`,
          agentName,
          workId: target.id,
          workTitle: target.title,
          protocol,
          amountUsdc,
          signature: `${sigSeed.slice(0, 6)}...${target.blake3.slice(-8)}`,
          status: 'Verificado',
          timestamp: nowIso,
        };

        return {
          ...prev,
          works: prev.works.map((w) =>
            w.id === target.id
              ? { ...w, royaltiesUsdc: Number((w.royaltiesUsdc + amountUsdc).toFixed(2)) }
              : w,
          ),
          micropayments: [created, ...prev.micropayments],
          currentSlot: prev.currentSlot + 1,
        };
      });

      return created;
    },
    [],
  );

  const triggerMerkleSnapshot = useCallback((): WormgraphEvent => {
    const nowIso = new Date().toISOString();
    let createdEvent!: WormgraphEvent;

    setState((prev) => {
      const nextLeaf =
        Math.max(
          40192,
          ...prev.works.map((w) => w.mmrLeaf),
          ...prev.wormgraphEvents.map((e) => e.leafIndex),
        ) + 1;
      const pseudoDigest = `${prev.currentSlot.toString(16)}${prev.mmrRoot.slice(2, 58)}`.slice(0, 64);

      createdEvent = {
        id: `wg-${Date.now().toString(36)}`,
        leafIndex: nextLeaf,
        source: 'Snapshot Merkle Época',
        action: `Commit local MMR Peak #${nextLeaf - 40189} (${prev.works.length} obras)`,
        latencyLabel: '4,80 ms',
        status: 'Confirmado',
        digest: pseudoDigest.slice(0, 32),
        timestamp: nowIso,
      };

      return {
        ...prev,
        wormgraphEvents: [createdEvent, ...prev.wormgraphEvents],
        mmrRoot: `0x${pseudoDigest}`,
        currentSlot: prev.currentSlot + 1,
      };
    });

    return createdEvent;
  }, []);

  const resetWorkspace = useCallback(() => {
    try {
      window.localStorage.removeItem(WORKSPACE_STORAGE_KEY);
    } catch {
      // Ignore storage errors
    }
    setState(INITIAL_WORKSPACE_STATE);
    setSearchQuery('');
    setC2paFilter('all');
    setSelectedWorkId(INITIAL_WORKSPACE_STATE.works[0]?.id ?? null);
    setInspectorOpen(true);
  }, []);

  const selectedWork = useMemo(
    () => state.works.find((w) => w.id === selectedWorkId) ?? state.works[0] ?? null,
    [state.works, selectedWorkId],
  );

  const value = useMemo(
    () => ({
      ...state,
      searchQuery,
      setSearchQuery,
      c2paFilter,
      setC2paFilter,
      selectedWorkId: selectedWork?.id ?? null,
      selectedWork,
      inspectorOpen,
      inspectWork,
      closeInspector,
      registerWork,
      updateRoyaltySplits,
      recordMicropayment,
      triggerMerkleSnapshot,
      resetWorkspace,
    }),
    [
      state,
      searchQuery,
      c2paFilter,
      selectedWork,
      inspectorOpen,
      inspectWork,
      closeInspector,
      registerWork,
      updateRoyaltySplits,
      recordMicropayment,
      triggerMerkleSnapshot,
      resetWorkspace,
    ],
  );

  return <ArkheWorkspaceContext.Provider value={value}>{children}</ArkheWorkspaceContext.Provider>;
}
