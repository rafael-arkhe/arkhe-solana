import { getSolanaExplorerUrl, type SolanaNetworkId } from './config';
import {
  appendDemoRoyaltyActivity,
  appendDemoWork,
  clearDemoWorkspaceState,
  loadDemoWorkspaceState,
  type PersistedDemoWorkspaceState,
  saveDemoWorkspaceState,
} from './demoWorkspace';

export interface RegisterWorkParams {
  recordHashHex: string;
  metadataUri: string;
  title?: string;
  royaltyPercent?: number;
}

export interface SettleRoyaltyParams {
  summary: string;
  recordHashHex?: string;
  amountLamports?: string;
}

export interface DemoExecutionResult {
  signature: string;
  slot: number;
}

export interface ExplorerRecordRef {
  signature: string;
  isDemo?: boolean;
}

export interface DemoMmrProofBundle {
  rootHex: string;
  leafCount: number;
  proofsByHash: Record<string, string>;
  proofsBySignature: Record<string, string>;
}

/**
 * Contrato unificado para execução, persistência local, política de links do
 * Explorer e geração de provas `AKG-MMR-v2` no Modo Demo Offline.
 */
export interface WorkspaceExecutionAdapter {
  getState(): PersistedDemoWorkspaceState;
  subscribe(listener: (state: PersistedDemoWorkspaceState) => void): () => void;
  registerWork(params: RegisterWorkParams): DemoExecutionResult;
  settleRoyalty(params: SettleRoyaltyParams): DemoExecutionResult;
  clearActivities(): PersistedDemoWorkspaceState;
  reset(): PersistedDemoWorkspaceState;
  getExplorerUrl(
    record: ExplorerRecordRef,
    network: SolanaNetworkId,
    activeEndpoint?: string,
  ): string | null;
  getProofForWork(recordHashHexOrSignature: string): string | null;
  ensureMmrProofs(): Promise<DemoMmrProofBundle | null>;
}

function normalizeHashHex(value: string): string {
  return value.trim().replace(/^0x/i, '').toLowerCase();
}

function isValidHashHex(value: string): boolean {
  return /^[0-9a-f]{64}$/.test(value);
}

/**
 * Adaptador stateful do Modo Demo Offline.
 *
 * Centraliza mutações síncronas (compatíveis com React 19 `StrictMode`),
 * persistência em `localStorage`, supressão de links 404 do Solana Explorer
 * e cálculo/cache de raiz e provas de inclusão `AKG-MMR-v2` via WASM.
 */
export class DemoWorkspaceAdapter implements WorkspaceExecutionAdapter {
  private state: PersistedDemoWorkspaceState;
  private listeners = new Set<(state: PersistedDemoWorkspaceState) => void>();
  private cachedLeavesKey: string | null = null;
  private cachedProofBundle: DemoMmrProofBundle | null = null;
  private inFlightLeavesKey: string | null = null;
  private inFlightPromise: Promise<DemoMmrProofBundle | null> | null = null;

  constructor(initialState?: PersistedDemoWorkspaceState) {
    this.state = initialState ?? loadDemoWorkspaceState();
  }

  getState(): PersistedDemoWorkspaceState {
    return this.state;
  }

  subscribe(listener: (state: PersistedDemoWorkspaceState) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private notify(): void {
    for (const listener of this.listeners) {
      listener(this.state);
    }
  }

  private getChronologicalValidWorks() {
    return [...this.state.works]
      .reverse()
      .map((work) => ({
        signature: work.signature,
        recordHashHex: normalizeHashHex(work.recordHashHex),
      }))
      .filter((work) => isValidHashHex(work.recordHashHex));
  }

  private getCurrentLeavesKey(): string {
    return this.getChronologicalValidWorks()
      .map((work) => work.recordHashHex)
      .join(',');
  }

  private invalidateProofCache(): void {
    this.cachedLeavesKey = null;
    this.cachedProofBundle = null;
  }

  registerWork(params: RegisterWorkParams): DemoExecutionResult {
    const appended = appendDemoWork(this.state, params);
    this.state = appended.nextState;
    saveDemoWorkspaceState(this.state);
    this.invalidateProofCache();
    this.notify();
    void this.ensureMmrProofs();
    return {
      signature: appended.signature,
      slot: appended.slot,
    };
  }

  settleRoyalty(params: SettleRoyaltyParams): DemoExecutionResult {
    const appended = appendDemoRoyaltyActivity(this.state, params);
    this.state = appended.nextState;
    saveDemoWorkspaceState(this.state);
    this.notify();
    return {
      signature: appended.signature,
      slot: appended.slot,
    };
  }

  clearActivities(): PersistedDemoWorkspaceState {
    this.state = {
      ...this.state,
      activities: [],
    };
    saveDemoWorkspaceState(this.state);
    this.notify();
    return this.state;
  }

  reset(): PersistedDemoWorkspaceState {
    this.state = clearDemoWorkspaceState();
    this.invalidateProofCache();
    this.notify();
    void this.ensureMmrProofs();
    return this.state;
  }

  getExplorerUrl(
    record: ExplorerRecordRef,
    network: SolanaNetworkId,
    activeEndpoint?: string,
  ): string | null {
    const trimmedSignature = record.signature.trim();
    if (!trimmedSignature || record.isDemo) {
      return null;
    }
    if (
      this.state.works.some((work) => work.signature === trimmedSignature) ||
      this.state.activities.some((activity) => activity.signature === trimmedSignature)
    ) {
      return null;
    }
    return getSolanaExplorerUrl('tx', trimmedSignature, network, activeEndpoint);
  }

  getProofForWork(recordHashHexOrSignature: string): string | null {
    const trimmed = recordHashHexOrSignature.trim();
    if (!trimmed || !this.cachedProofBundle) {
      return null;
    }
    if (this.cachedProofBundle.proofsBySignature[trimmed]) {
      return this.cachedProofBundle.proofsBySignature[trimmed];
    }
    const normalizedHex = normalizeHashHex(trimmed);
    return this.cachedProofBundle.proofsByHash[normalizedHex] ?? null;
  }

  async ensureMmrProofs(): Promise<DemoMmrProofBundle | null> {
    const orderedWorks = this.getChronologicalValidWorks();
    if (orderedWorks.length === 0) {
      this.invalidateProofCache();
      return null;
    }

    const leavesHex = orderedWorks.map((work) => work.recordHashHex);
    const leavesKey = leavesHex.join(',');

    if (this.cachedLeavesKey === leavesKey && this.cachedProofBundle) {
      if (
        this.state.mmrRootHex !== this.cachedProofBundle.rootHex ||
        this.state.leafCount !== this.cachedProofBundle.leafCount
      ) {
        this.state = {
          ...this.state,
          mmrRootHex: this.cachedProofBundle.rootHex,
          leafCount: this.cachedProofBundle.leafCount,
        };
        saveDemoWorkspaceState(this.state);
        this.notify();
      }
      return this.cachedProofBundle;
    }

    if (this.inFlightPromise && this.inFlightLeavesKey === leavesKey) {
      return this.inFlightPromise;
    }

    const computePromise = (async (): Promise<DemoMmrProofBundle | null> => {
      const { generateAkgMmrV2RootAndProof } = await import('../mmr/verifier');
      const generatedProofs = await Promise.all(
        orderedWorks.map((_, index) => generateAkgMmrV2RootAndProof(leavesHex, index)),
      );

      if (this.getCurrentLeavesKey() !== leavesKey) {
        return null;
      }

      const rootHex = generatedProofs[0]?.root_hash_hex;
      if (!rootHex) {
        return null;
      }

      const proofsByHash: Record<string, string> = {};
      const proofsBySignature: Record<string, string> = {};

      orderedWorks.forEach((work, index) => {
        const generated = generatedProofs[index];
        const proofJson = JSON.stringify({
          profile: generated.profile,
          leaf_index: generated.leaf_index,
          total_leaves: generated.total_leaves,
          hashes: generated.inclusion_proof_hashes,
          directions: generated.inclusion_proof_directions,
        });
        proofsByHash[work.recordHashHex] = proofJson;
        proofsBySignature[work.signature] = proofJson;
      });

      const bundle: DemoMmrProofBundle = {
        rootHex,
        leafCount: orderedWorks.length,
        proofsByHash,
        proofsBySignature,
      };

      this.cachedLeavesKey = leavesKey;
      this.cachedProofBundle = bundle;

      if (this.state.mmrRootHex !== rootHex || this.state.leafCount !== orderedWorks.length) {
        this.state = {
          ...this.state,
          mmrRootHex: rootHex,
          leafCount: orderedWorks.length,
        };
        saveDemoWorkspaceState(this.state);
      }

      this.notify();
      return bundle;
    })();

    this.inFlightLeavesKey = leavesKey;
    this.inFlightPromise = computePromise;

    try {
      return await computePromise;
    } finally {
      if (this.inFlightPromise === computePromise) {
        this.inFlightLeavesKey = null;
        this.inFlightPromise = null;
      }
    }
  }
}
