// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, useNavigate } from 'react-router-dom';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AnchoredMemoRecord } from '../anchor/client';
import {
  AKG_MMR_PROFILE_ID,
  ensureArkheMmrWasm,
  generateAkgMmrV2RootAndProof,
} from '../mmr/verifier';
import {
  createInitialDemoState,
  toDemoMmrCheckpoint,
  toWorkspaceWorkRecords,
} from '../solana/demoWorkspace';
import ProvenanceWormgraph from './ProvenanceWormgraph';

const mockFetchAnchoredMemoBySignature = vi.fn();

const INITIAL_DEMO_STATE = createInitialDemoState(1_765_464_000_000);
const DEMO_WORKS = toWorkspaceWorkRecords(INITIAL_DEMO_STATE.works);
const DEMO_CHECKPOINT = toDemoMmrCheckpoint(INITIAL_DEMO_STATE);

const WORK_1: AnchoredMemoRecord = {
  signature: 'sig-work-alpha-11111111111111111111',
  slot: 500_001,
  blockTime: 1_765_463_528,
  version: 'arkhe-memo-v1',
  authority: 'Auth111111111111111111111111111111111111111',
  recordHash: new Uint8Array(32).fill(0xaa),
  recordHashHex: 'aa'.repeat(32),
  metadataUri: 'ipfs://obra-alpha',
};

const WORK_2: AnchoredMemoRecord = {
  signature: 'sig-work-beta-222222222222222222222',
  slot: 500_002,
  blockTime: 1_765_463_600,
  version: 'arkhe-memo-v1',
  authority: 'Auth222222222222222222222222222222222222222',
  recordHash: new Uint8Array(32).fill(0xbb),
  recordHashHex: 'bb'.repeat(32),
  metadataUri: 'ipfs://obra-beta',
};

const mockWorkspaceState = {
  mode: 'demo' as 'live' | 'demo',
  works: DEMO_WORKS as AnchoredMemoRecord[],
  network: 'devnet' as const,
  mmrCheckpoint: DEMO_CHECKPOINT as ReturnType<typeof toDemoMmrCheckpoint> | null,
  isLoadingCheckpoint: false,
  refreshMmrCheckpoint: vi.fn(),
  getDemoProofForWork: vi.fn(() => null),
  getRecordExplorerUrl: vi.fn(() => null),
};

const mockConnection = {};

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({ connection: mockConnection }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

vi.mock('../anchor/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../anchor/client')>();
  return {
    ...actual,
    fetchAnchoredMemoBySignature: (...args: unknown[]) => mockFetchAnchoredMemoBySignature(...args),
    formatSolanaError: (err: unknown) => (err instanceof Error ? err.message : String(err)),
  };
});

function renderWormgraph(initialEntry = '/wormgraph?mode=demo') {
  return render(
    <MemoryRouter initialEntries={[initialEntry]}>
      <ProvenanceWormgraph />
    </MemoryRouter>,
  );
}

function DeepLinkHarness({ nextSig }: { nextSig: string }) {
  const navigate = useNavigate();
  return (
    <>
      <button type="button" onClick={() => navigate(`/wormgraph?sig=${nextSig}`)}>
        Ir para segunda assinatura
      </button>
      <ProvenanceWormgraph />
    </>
  );
}

describe('ProvenanceWormgraph', () => {
  beforeAll(async () => {
    // Initialize @arkhe/mmr-wasm via Node fs inside jsdom so tests exercise the real WASM binary.
    const originalWindow = globalThis.window;
    Object.defineProperty(globalThis, 'window', {
      value: undefined,
      writable: true,
      configurable: true,
    });
    try {
      await ensureArkheMmrWasm();
    } finally {
      Object.defineProperty(globalThis, 'window', {
        value: originalWindow,
        writable: true,
        configurable: true,
      });
    }
  });

  beforeEach(() => {
    mockWorkspaceState.mode = 'demo';
    mockWorkspaceState.works = DEMO_WORKS;
    mockWorkspaceState.mmrCheckpoint = DEMO_CHECKPOINT;
    mockWorkspaceState.isLoadingCheckpoint = false;
    mockWorkspaceState.refreshMmrCheckpoint.mockReset();
    mockFetchAnchoredMemoBySignature.mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('loads AKG-MMR-v2 proof from file picker and verifies locally', async () => {
    mockWorkspaceState.mode = 'live';
    const leaves = DEMO_WORKS.map((w) => w.recordHashHex);
    const generated = await generateAkgMmrV2RootAndProof(leaves, 0);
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

    const user = userEvent.setup();
    renderWormgraph('/wormgraph');

    // Demo sample button is hidden outside Demo Offline mode
    expect(screen.queryByRole('button', { name: /Carregar prova de exemplo/i })).toBeNull();

    const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement;
    const rootInput = screen.getByLabelText(/Raiz MMR Esperada/i) as HTMLInputElement;
    const proofTextarea = screen.getByLabelText(/Prova de Inclusão/i) as HTMLTextAreaElement;

    await user.clear(hashInput);
    await user.type(hashInput, leaves[0]);
    await user.clear(rootInput);
    await user.type(rootInput, generated.root_hash_hex);

    const loadFileButton = screen.getByRole('button', { name: /Carregar arquivo \.json/i });
    expect(loadFileButton).toBeTruthy();

    const fileInput = document.getElementById('verify-proof-file') as HTMLInputElement;
    expect(fileInput).toBeTruthy();
    expect(fileInput.type).toBe('file');
    expect(fileInput.accept).toBe('.json,application/json');

    const proofFile = new File([proofJson], 'proof.json', { type: 'application/json' });
    await user.upload(fileInput, proofFile);

    await waitFor(() => {
      expect(proofTextarea.value).toBe(proofJson);
      const loadStatus = screen.getByTestId('wormgraph-proof-load-status');
      expect(loadStatus.getAttribute('role')).toBe('status');
      expect(loadStatus.getAttribute('aria-live')).toBe('polite');
      expect(loadStatus.getAttribute('aria-atomic')).toBe('true');
      expect(loadStatus.textContent).toContain('proof.json');
    });

    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      expect(screen.queryByTestId('wormgraph-proof-load-status')).toBeNull();
      const status = screen.getByRole('status');
      expect(status.textContent).toContain(AKG_MMR_PROFILE_ID);
      expect(status.textContent).toContain('verificada localmente via WASM');
    });
  });

  it('generates and verifies Demo Offline sample proof', async () => {
    const user = userEvent.setup();
    renderWormgraph('/wormgraph?mode=demo');

    const sampleButton = screen.getByRole('button', { name: /Carregar prova de exemplo/i });
    await user.click(sampleButton);

    const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement;
    const rootInput = screen.getByLabelText(/Raiz MMR Esperada/i) as HTMLInputElement;
    const proofTextarea = screen.getByLabelText(/Prova de Inclusão/i) as HTMLTextAreaElement;

    await waitFor(() => {
      expect(hashInput.value).toBe(DEMO_WORKS[0].recordHashHex);
      expect(rootInput.value).toMatch(/^[0-9a-f]{64}$/);
      expect(proofTextarea.value).toContain(`"profile": "${AKG_MMR_PROFILE_ID}"`);
      const loadStatus = screen.getByTestId('wormgraph-proof-load-status');
      expect(loadStatus.getAttribute('role')).toBe('status');
      expect(loadStatus.getAttribute('aria-live')).toBe('polite');
      expect(loadStatus.getAttribute('aria-atomic')).toBe('true');
      expect(loadStatus.textContent).toContain('AKG-MMR-v2');
    });

    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      expect(screen.queryByTestId('wormgraph-proof-load-status')).toBeNull();
      const status = screen.getByRole('status');
      expect(status.textContent).toContain(AKG_MMR_PROFILE_ID);
      expect(status.textContent).toContain('verificada localmente via WASM');
    });
  });

  it('shows pt-BR error banner when reading selected proof file fails', async () => {
    renderWormgraph('/wormgraph?mode=demo');

    const fileInput = document.getElementById('verify-proof-file') as HTMLInputElement;
    const brokenFile = new File(['{}'], 'broken.json', { type: 'application/json' });
    vi.spyOn(brokenFile, 'text').mockRejectedValue(new Error('disk read failure'));

    fireEvent.change(fileInput, { target: { files: [brokenFile] } });

    await waitFor(() => {
      const alert = screen.getByRole('alert');
      expect(alert.textContent).toContain(
        'Não foi possível ler o arquivo de prova .json selecionado.',
      );
      expect(screen.queryByTestId('wormgraph-proof-load-status')).toBeNull();
    });
  });

  it('hides the verification success banner immediately when hash, root, proof, or selected work changes', async () => {
    mockWorkspaceState.mode = 'live';
    mockWorkspaceState.works = [WORK_1, WORK_2];
    const leaves = [WORK_1.recordHashHex, WORK_2.recordHashHex];
    const generated = await generateAkgMmrV2RootAndProof(leaves, 0);
    const proofJson = JSON.stringify({
      profile: generated.profile,
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    });
    mockWorkspaceState.mmrCheckpoint = {
      pda: 'CheckpointPDA1111111111111111111111111111111',
      authority: WORK_1.authority,
      root: new Uint8Array(32).fill(0xcc),
      rootHex: generated.root_hash_hex,
      leafCount: 2n,
      updatedAtSlot: 500_005n,
      bump: 255,
    };

    const user = userEvent.setup();
    renderWormgraph('/wormgraph');

    // Select first work chip and submit a valid proof
    await user.click(screen.getByRole('button', { name: /sig-wo.*1111/i }));
    const proofField = screen.getByLabelText(/Prova de Inclusão/i) as HTMLTextAreaElement;
    fireEvent.change(proofField, { target: { value: proofJson } });
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });

    // Editing recordHashHex invalidates the stale green banner
    const hashField = screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement;
    await user.type(hashField, '1');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // Restore valid hash, re-verify, then edit expectedRootHex -> banner hides
    fireEvent.change(hashField, { target: { value: WORK_1.recordHashHex } });
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });
    const rootField = screen.getByLabelText(/Raiz MMR Esperada/i) as HTMLInputElement;
    await user.type(rootField, 'f');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // Restore valid root, re-verify, then edit proofInput -> banner hides
    fireEvent.change(rootField, { target: { value: generated.root_hash_hex } });
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });
    await user.type(proofField, ' ');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // Re-verify (trailing space is trimmed), then switch work chip -> banner hides
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });
    await user.click(screen.getByRole('button', { name: /sig-wo.*2222/i }));
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();
  });

  it('syncs lookupInput with searchParams and toggles isSearching while deep-linked RPC fetch is pending', async () => {
    mockWorkspaceState.mode = 'live';
    mockWorkspaceState.works = [WORK_1, WORK_2];

    let resolveFirstFetch!: (value: AnchoredMemoRecord | null) => void;
    let resolveSecondFetch!: (value: AnchoredMemoRecord | null) => void;

    mockFetchAnchoredMemoBySignature
      .mockImplementationOnce(
        () =>
          new Promise<AnchoredMemoRecord | null>((resolve) => {
            resolveFirstFetch = resolve;
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<AnchoredMemoRecord | null>((resolve) => {
            resolveSecondFetch = resolve;
          }),
      );

    const firstSig = 'deepLinkSigFirst9999999999999999999';
    const secondSig = 'deepLinkSigSecond888888888888888888';

    const user = userEvent.setup();
    render(
      <MemoryRouter initialEntries={[`/wormgraph?sig=${firstSig}`]}>
        <DeepLinkHarness nextSig={secondSig} />
      </MemoryRouter>,
    );

    const lookupField = screen.getByLabelText(
      /Assinatura da transação ou resumo BLAKE3/i,
    ) as HTMLInputElement;
    expect(lookupField.value).toBe(firstSig);

    // Loading state is active while RPC fetch is pending
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Consultando\.\.\./i })).toBeTruthy();
    });

    resolveFirstFetch({
      signature: firstSig,
      slot: 600_001,
      blockTime: 1_765_464_000,
      version: 'arkhe-memo-v1',
      authority: 'AuthDeep11111111111111111111111111111111111',
      recordHash: new Uint8Array(32).fill(0xee),
      recordHashHex: 'ee'.repeat(32),
      metadataUri: 'ipfs://obra-deeplink-1',
    });

    await waitFor(() => {
      expect(screen.getByText('ipfs://obra-deeplink-1')).toBeTruthy();
      expect(screen.getByRole('button', { name: /Buscar Obra/i })).toBeTruthy();
    });

    // Navigating to a new ?sig=... updates lookupInput and triggers loading again
    await user.click(screen.getByRole('button', { name: 'Ir para segunda assinatura' }));

    await waitFor(() => {
      expect(lookupField.value).toBe(secondSig);
      expect(screen.getByRole('button', { name: /Consultando\.\.\./i })).toBeTruthy();
    });

    resolveSecondFetch({
      signature: secondSig,
      slot: 600_002,
      blockTime: 1_765_464_100,
      version: 'arkhe-memo-v1',
      authority: 'AuthDeep22222222222222222222222222222222222',
      recordHash: new Uint8Array(32).fill(0xff),
      recordHashHex: 'ff'.repeat(32),
      metadataUri: 'ipfs://obra-deeplink-2',
    });

    await waitFor(() => {
      expect(screen.getByText('ipfs://obra-deeplink-2')).toBeTruthy();
      expect(screen.getByRole('button', { name: /Buscar Obra/i })).toBeTruthy();
    });
  });
});
