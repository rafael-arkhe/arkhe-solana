import { PublicKey } from '@solana/web3.js';
import {
  type AnchoredMemoRecord,
  type AnchorInstructionName,
  ARKHE_MEMO_VERSION,
  type MmrRootCheckpointAccount,
} from '../anchor/client';
import { hexToBytes } from './config';

export type WorkspaceMode = 'live' | 'demo';

export const WORKSPACE_MODE_QUERY_PARAM = 'mode';
export const DEMO_MODE_QUERY_VALUE = 'demo';
export const LIVE_MODE_QUERY_VALUE = 'live';
export const WORKSPACE_MODE_SESSION_KEY = 'arkhe-solana-workspace-mode-v1';

export function parseExplicitWorkspaceModeFromSearch(search: string): WorkspaceMode | null {
  const params = new URLSearchParams(search);
  const value = params.get(WORKSPACE_MODE_QUERY_PARAM);
  if (value === DEMO_MODE_QUERY_VALUE) return 'demo';
  if (value === LIVE_MODE_QUERY_VALUE) return 'live';
  return null;
}

export function parseWorkspaceModeFromSearch(search: string): WorkspaceMode {
  return parseExplicitWorkspaceModeFromSearch(search) === 'demo' ? 'demo' : 'live';
}

export function readSessionWorkspaceMode(): WorkspaceMode | null {
  if (typeof window === 'undefined') return null;
  try {
    const stored = window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY);
    if (stored === 'demo' || stored === 'live') {
      return stored;
    }
    return null;
  } catch {
    return null;
  }
}

export function writeSessionWorkspaceMode(mode: WorkspaceMode): void {
  if (typeof window === 'undefined') return;
  try {
    window.sessionStorage.setItem(WORKSPACE_MODE_SESSION_KEY, mode);
  } catch {
    // Degrade safely in restricted browser environments (e.g. blocked sessionStorage)
  }
}

export function resolveWorkspaceMode(search: string): WorkspaceMode {
  const explicit = parseExplicitWorkspaceModeFromSearch(search);
  if (explicit !== null) {
    writeSessionWorkspaceMode(explicit);
    return explicit;
  }
  return readSessionWorkspaceMode() ?? 'live';
}

export function buildUrlWithWorkspaceMode(currentHref: string, mode: WorkspaceMode): string {
  const url = new URL(currentHref, 'http://localhost');
  if (mode === 'demo') {
    url.searchParams.set(WORKSPACE_MODE_QUERY_PARAM, DEMO_MODE_QUERY_VALUE);
  } else {
    url.searchParams.delete(WORKSPACE_MODE_QUERY_PARAM);
  }
  return `${url.pathname}${url.search}${url.hash}`;
}
export const DEMO_WORKSPACE_STORAGE_KEY = 'arkhe-solana-demo-workspace-v1';

/**
 * Valid deterministic Solana public key used only for local offline demo records.
 */
export const DEMO_AUTHORITY_ADDRESS = new PublicKey(new Uint8Array(32).fill(7)).toBase58();

export interface WorkspaceWorkRecord extends AnchoredMemoRecord {
  title?: string;
  royaltyPercent?: number;
  isDemo?: boolean;
}

export interface DemoWorkMmrProofBundle {
  rootHex: string;
  proofJson: string;
  leafIndex: number;
  totalLeaves: number;
}

/**
 * Returns true only when an external Solana Explorer link should be rendered
 * (i.e. Live workspace mode and a non-demo record).
 */
export function isLiveExplorerRecord(
  isDemo: boolean,
  record?: { isDemo?: boolean } | null,
): boolean {
  return !isDemo && !record?.isDemo;
}

/**
 * Returns demo work leaf hashes in chronological (oldest-to-newest) append order
 * for deterministic `AKG-MMR-v2` root and inclusion proof computation.
 */
export function getOrderedDemoLeafHashes(
  works: ReadonlyArray<Pick<WorkspaceWorkRecord, 'recordHashHex'>>,
): string[] {
  return [...works].reverse().map((work) => work.recordHashHex.replace(/^0x/i, '').toLowerCase());
}

/**
 * Computes the `AKG-MMR-v2` root hash for the ordered demo works list using
 * `generateAkgMmrV2RootAndProof`.
 */
export async function computeDemoMmrRootHex(
  works: ReadonlyArray<Pick<WorkspaceWorkRecord, 'recordHashHex'>>,
): Promise<string | null> {
  const leavesHex = getOrderedDemoLeafHashes(works);
  if (leavesHex.length === 0) return null;
  const { generateAkgMmrV2RootAndProof } = await import('../mmr/verifier');
  const generated = await generateAkgMmrV2RootAndProof(leavesHex, leavesHex.length - 1);
  return generated.root_hash_hex;
}

/**
 * Generates an `AKG-MMR-v2` root and inclusion proof JSON bundle for `target`
 * within the ordered demo works list.
 */
export async function buildDemoWorkMmrProof(
  works: ReadonlyArray<Pick<WorkspaceWorkRecord, 'signature' | 'recordHashHex'>>,
  target: Pick<WorkspaceWorkRecord, 'signature' | 'recordHashHex'>,
): Promise<DemoWorkMmrProofBundle | null> {
  if (works.length === 0) return null;
  const orderedWorks = [...works].reverse();
  const normalizedTargetHash = target.recordHashHex.replace(/^0x/i, '').toLowerCase();
  const targetIndex = orderedWorks.findIndex(
    (work) =>
      work.signature === target.signature ||
      work.recordHashHex.replace(/^0x/i, '').toLowerCase() === normalizedTargetHash,
  );
  if (targetIndex < 0) return null;

  const leavesHex = orderedWorks.map((work) =>
    work.recordHashHex.replace(/^0x/i, '').toLowerCase(),
  );
  const { generateAkgMmrV2RootAndProof } = await import('../mmr/verifier');
  const generated = await generateAkgMmrV2RootAndProof(leavesHex, targetIndex);
  const proofJson = JSON.stringify(
    {
      profile: generated.profile,
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    },
    null,
    2,
  );

  return {
    rootHex: generated.root_hash_hex,
    proofJson,
    leafIndex: generated.leaf_index,
    totalLeaves: generated.total_leaves,
  };
}

export interface PersistedDemoWork {
  signature: string;
  slot: number;
  blockTime: number | null;
  authority: string;
  recordHashHex: string;
  metadataUri: string;
  title: string;
  royaltyPercent: number;
}

export interface PersistedDemoActivity {
  id: string;
  instruction: AnchorInstructionName;
  status: 'confirmed';
  summary: string;
  signature: string;
  slot: number;
  timestamp: number;
  amountLamports?: string;
  isDemo: true;
}

export interface PersistedDemoWorkspaceState {
  works: PersistedDemoWork[];
  activities: PersistedDemoActivity[];
  mmrRootHex: string;
  leafCount: number;
  checkpointSlot: number;
}

const INITIAL_DEMO_WORKS: PersistedDemoWork[] = [
  {
    signature: '8xK9DemoSig014SinfoniaCriptograficaArkheLocalm4Qp',
    slot: 294_029_103,
    blockTime: 1_765_463_528,
    authority: DEMO_AUTHORITY_ADDRESS,
    recordHashHex: 'b3a9f4c82d1e7094a5b6c3d2e1f08a7b9c4d5e6f1a2b3c4d5e6f7a8b9c0d1e2f',
    metadataUri: 'ipfs://bafybeigarkhesinfoniacriptografica014demo',
    title: 'Sinfonia Criptográfica #014',
    royaltyPercent: 7.5,
  },
  {
    signature: '5tW7DemoSig013MonolitoDeEstadoPdaArkheLocalk1Jx',
    slot: 294_028_980,
    blockTime: 1_765_462_519,
    authority: DEMO_AUTHORITY_ADDRESS,
    recordHashHex: '7e21d9a40f8c3b15e6a2d4f8c9b0a1e3d5f7b9c2a4b6c8d0e2f4a6b8c0d2e4f6',
    metadataUri: 'ipfs://bafybeigarkhemonolitodeestadopda013demo',
    title: 'Monólito de Estado PDA',
    royaltyPercent: 5.0,
  },
];

/**
 * Canonical `AKG-MMR-v2` root hash computed via `generateAkgMmrV2RootAndProof`
 * for `INITIAL_DEMO_WORKS` in chronological append order.
 */
export const INITIAL_DEMO_MMR_ROOT_HEX =
  'cff26d5c570d9927b676308a21a14db7787025a2ecc3d673febf8b35c15ad110';

function createInitialDemoActivities(now = Date.now()): PersistedDemoActivity[] {
  return [
    {
      id: 'demo-act-1',
      instruction: 'anchorMemo',
      status: 'confirmed',
      summary: 'Manifesto C2PA assinado para Sinfonia Criptográfica #014.',
      signature: '8xK9DemoSig014SinfoniaCriptograficaArkheLocalm4Qp',
      slot: 294_029_103,
      timestamp: now - 120_000,
      isDemo: true,
    },
    {
      id: 'demo-act-2',
      instruction: 'settleRoyalty',
      status: 'confirmed',
      summary: 'Liquidação local de 0,42 SOL distribuída ao criador.',
      signature: '3vR2DemoRoyaltySettle042SolArkheLocaln9Lz',
      slot: 294_029_042,
      timestamp: now - 360_000,
      amountLamports: '420000000',
      isDemo: true,
    },
    {
      id: 'demo-act-3',
      instruction: 'anchorMemo',
      status: 'confirmed',
      summary: 'Hash BLAKE3 ancorado para Monólito de Estado PDA.',
      signature: '5tW7DemoSig013MonolitoDeEstadoPdaArkheLocalk1Jx',
      slot: 294_028_980,
      timestamp: now - 900_000,
      isDemo: true,
    },
  ];
}

export function createInitialDemoState(now = Date.now()): PersistedDemoWorkspaceState {
  return {
    works: INITIAL_DEMO_WORKS.map((w) => ({ ...w })),
    activities: createInitialDemoActivities(now),
    mmrRootHex: INITIAL_DEMO_MMR_ROOT_HEX,
    leafCount: 40_192,
    checkpointSlot: 294_029_103,
  };
}

export function loadDemoWorkspaceState(): PersistedDemoWorkspaceState {
  if (typeof window === 'undefined') {
    return createInitialDemoState();
  }
  try {
    const raw = window.localStorage.getItem(DEMO_WORKSPACE_STORAGE_KEY);
    if (!raw) {
      return createInitialDemoState();
    }
    const parsed = JSON.parse(raw) as Partial<PersistedDemoWorkspaceState>;
    if (!Array.isArray(parsed.works) || parsed.works.length === 0) {
      return createInitialDemoState();
    }
    return {
      works: parsed.works,
      activities: Array.isArray(parsed.activities)
        ? parsed.activities
        : createInitialDemoActivities(),
      mmrRootHex:
        typeof parsed.mmrRootHex === 'string' && parsed.mmrRootHex.length === 64
          ? parsed.mmrRootHex
          : INITIAL_DEMO_MMR_ROOT_HEX,
      leafCount: typeof parsed.leafCount === 'number' ? parsed.leafCount : 40_192,
      checkpointSlot:
        typeof parsed.checkpointSlot === 'number' ? parsed.checkpointSlot : 294_029_103,
    };
  } catch {
    return createInitialDemoState();
  }
}

export function saveDemoWorkspaceState(state: PersistedDemoWorkspaceState): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(DEMO_WORKSPACE_STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Ignore storage quota or private browsing errors
  }
}

export function clearDemoWorkspaceState(): PersistedDemoWorkspaceState {
  if (typeof window !== 'undefined') {
    try {
      window.localStorage.removeItem(DEMO_WORKSPACE_STORAGE_KEY);
    } catch {
      // Ignore storage errors
    }
  }
  return createInitialDemoState();
}

export function toWorkspaceWorkRecords(works: PersistedDemoWork[]): WorkspaceWorkRecord[] {
  return works.map((item) => ({
    signature: item.signature,
    slot: item.slot,
    blockTime: item.blockTime,
    version: ARKHE_MEMO_VERSION,
    authority: item.authority,
    recordHash: hexToBytes(item.recordHashHex),
    recordHashHex: item.recordHashHex,
    metadataUri: item.metadataUri,
    title: item.title,
    royaltyPercent: item.royaltyPercent,
    isDemo: true,
  }));
}

export function toDemoMmrCheckpoint(state: PersistedDemoWorkspaceState): MmrRootCheckpointAccount {
  const rootBytes = hexToBytes(state.mmrRootHex);
  return {
    pda: 'DemoMmrRootCheckpointPDA11111111111111111111',
    authority: DEMO_AUTHORITY_ADDRESS,
    pendingAuthority: PublicKey.default.toBase58(),
    root: rootBytes,
    rootHex: state.mmrRootHex,
    leafCount: BigInt(state.leafCount),
    updatedAtSlot: BigInt(state.checkpointSlot),
    rootHistory: [rootBytes],
    rootHistoryHex: [state.mmrRootHex],
    rootHistoryIndex: 1,
    rootHistoryLen: 1,
    slhDsaRootCommitment: new Uint8Array(32),
    slhDsaRootCommitmentHex: '0'.repeat(64),
    bump: 255,
    emergencyRotationEpoch: 0n,
    emergencyVerifierProgram: null,
    pendingVerifierProgram: null,
    verifierActivationSlot: 0n,
  };
}

export function appendDemoWork(
  prev: PersistedDemoWorkspaceState,
  params: {
    recordHashHex: string;
    metadataUri: string;
    title?: string;
    royaltyPercent?: number;
  },
  now = Date.now(),
): { nextState: PersistedDemoWorkspaceState; signature: string; slot: number } {
  const normalizedHex = params.recordHashHex.replace(/^0x/i, '').toLowerCase();
  const nextSlot = prev.checkpointSlot + 1;
  const suffix = `${nextSlot.toString(36).slice(-4)}${now.toString(36).slice(-4)}`;
  const signature = `Demo${normalizedHex.slice(0, 12)}ArkheLocal${suffix}`;
  const cleanUri = params.metadataUri.trim();
  const resolvedTitle =
    params.title?.trim() ||
    (cleanUri.startsWith('ipfs://') || cleanUri.startsWith('https://')
      ? `Obra Local #${prev.works.length + 1}`
      : cleanUri);

  const newWork: PersistedDemoWork = {
    signature,
    slot: nextSlot,
    blockTime: Math.floor(now / 1000),
    authority: DEMO_AUTHORITY_ADDRESS,
    recordHashHex: normalizedHex,
    metadataUri: cleanUri,
    title: resolvedTitle,
    royaltyPercent: params.royaltyPercent ?? 5.0,
  };

  const newActivity: PersistedDemoActivity = {
    id: `demo-anchor-${now}-${Math.random().toString(36).slice(2, 6)}`,
    instruction: 'anchorMemo',
    status: 'confirmed',
    summary: `Hash BLAKE3 ancorado localmente para ${resolvedTitle}.`,
    signature,
    slot: nextSlot,
    timestamp: now,
    isDemo: true,
  };

  return {
    signature,
    slot: nextSlot,
    nextState: {
      works: [newWork, ...prev.works],
      activities: [newActivity, ...prev.activities],
      mmrRootHex: prev.mmrRootHex,
      leafCount: prev.leafCount + 1,
      checkpointSlot: nextSlot,
    },
  };
}

export function appendDemoRoyaltyActivity(
  prev: PersistedDemoWorkspaceState,
  params: {
    summary: string;
    recordHashHex?: string;
    amountLamports?: string;
  },
  now = Date.now(),
): { nextState: PersistedDemoWorkspaceState; signature: string; slot: number } {
  const nextSlot = prev.checkpointSlot + 1;
  const seed = (params.recordHashHex ?? prev.mmrRootHex).slice(0, 10);
  const signature = `DemoRoyalty${seed}${nextSlot.toString(36).slice(-4)}${now.toString(36).slice(-4)}`;

  const newActivity: PersistedDemoActivity = {
    id: `demo-royalty-${now}-${Math.random().toString(36).slice(2, 6)}`,
    instruction: 'settleRoyalty',
    status: 'confirmed',
    summary: params.summary,
    signature,
    slot: nextSlot,
    timestamp: now,
    amountLamports: params.amountLamports,
    isDemo: true,
  };

  return {
    signature,
    slot: nextSlot,
    nextState: {
      ...prev,
      activities: [newActivity, ...prev.activities],
      checkpointSlot: nextSlot,
    },
  };
}
