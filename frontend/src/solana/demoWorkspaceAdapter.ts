import type { SolanaNetworkId } from './config';
import type { PersistedDemoWorkspaceState } from './demoWorkspace';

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
  getExplorerUrl(record: ExplorerRecordRef, network: SolanaNetworkId): string | null;
  getProofForWork(recordHashHexOrSignature: string): string | null;
  ensureMmrProofs(): Promise<DemoMmrProofBundle | null>;
}
