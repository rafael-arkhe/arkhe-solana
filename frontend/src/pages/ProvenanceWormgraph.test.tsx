// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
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

const INITIAL_DEMO_STATE = createInitialDemoState(1_765_464_000_000);
const DEMO_WORKS = toWorkspaceWorkRecords(INITIAL_DEMO_STATE.works);
const DEMO_CHECKPOINT = toDemoMmrCheckpoint(INITIAL_DEMO_STATE);

const mockWorkspaceState = {
  mode: 'demo' as 'live' | 'demo',
  works: DEMO_WORKS,
  network: 'devnet' as const,
  mmrCheckpoint: DEMO_CHECKPOINT as ReturnType<typeof toDemoMmrCheckpoint> | null,
  isLoadingCheckpoint: false,
  refreshMmrCheckpoint: vi.fn(),
  getDemoProofForWork: vi.fn(() => null),
  getRecordExplorerUrl: vi.fn(() => null),
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({
    connection: {},
  }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

function renderWormgraph(initialEntry = '/wormgraph?mode=demo') {
  return render(
    <MemoryRouter initialEntries={[initialEntry]}>
      <ProvenanceWormgraph />
    </MemoryRouter>,
  );
}

describe('ProvenanceWormgraph local proof file picker and Demo Offline sample', () => {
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
});
