// @vitest-environment jsdom

import { cleanup, createEvent, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  AKG_MMR_PROFILE_ID,
  generateAkgMmrV2RootAndProof,
  type VerificationReceipt,
} from '../mmr/verifier';
import {
  createInitialDemoState,
  toDemoMmrCheckpoint,
  toWorkspaceWorkRecords,
} from '../solana/demoWorkspace';
import ProvenanceWormgraph from './ProvenanceWormgraph';

const mockUseSolanaWorkspace = vi.fn();

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({
    connection: {},
  }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockUseSolanaWorkspace(),
}));

function setupWorkspace(mode: 'demo' | 'live' = 'demo') {
  const demoState = createInitialDemoState();
  const works = toWorkspaceWorkRecords(demoState.works);
  const mmrCheckpoint = toDemoMmrCheckpoint(demoState);

  mockUseSolanaWorkspace.mockReturnValue({
    mode,
    works,
    network: 'devnet' as const,
    mmrCheckpoint,
    isLoadingCheckpoint: false,
    refreshMmrCheckpoint: vi.fn().mockResolvedValue(undefined),
    getDemoProofForWork: vi.fn(() => null),
    getRecordExplorerUrl: vi.fn(() => null),
  });

  return { demoState, works, mmrCheckpoint };
}

function renderWormgraph(initialRoute = '/wormgraph?mode=demo') {
  return render(
    <MemoryRouter initialEntries={[initialRoute]}>
      <ProvenanceWormgraph />
    </MemoryRouter>,
  );
}

describe('ProvenanceWormgraph AKG-MMR-v2 file upload, Demo Offline proof, and receipt export', () => {
  beforeEach(() => {
    setupWorkspace('demo');
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('imports AKG-MMR-v2 proof JSON file and verifies locally', async () => {
    const { works } = setupWorkspace('live');
    const leaves = works.map((work) => work.recordHashHex);
    const generated = await generateAkgMmrV2RootAndProof(leaves, 0);
    const proofPayload = JSON.stringify(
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
    const { container } = renderWormgraph('/wormgraph');

    // Demo sample button is hidden outside Demo Offline mode
    expect(screen.queryByRole('button', { name: /Carregar prova de exemplo/i })).toBeNull();

    const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i);
    await user.clear(hashInput);
    await user.type(hashInput, leaves[0]);

    const rootInput = screen.getByLabelText(/Raiz MMR Esperada/i);
    await user.clear(rootInput);
    await user.type(rootInput, generated.root_hash_hex);

    const dropLabel = container.querySelector('label[for="verify-proof-file"]');
    expect(dropLabel).not.toBeNull();
    if (!dropLabel) return;

    const proofFile = new File([proofPayload], 'akg-proof.json', { type: 'application/json' });
    const dropEvent = createEvent.drop(dropLabel, {
      dataTransfer: {
        files: [proofFile],
      },
    });
    fireEvent(dropLabel, dropEvent);
    expect(dropEvent.defaultPrevented).toBe(true);

    const proofTextarea = screen.getByLabelText(
      /Prova de Inclusão \(JSON obrigatório\)/i,
    ) as HTMLTextAreaElement;
    await waitFor(() => {
      expect(proofTextarea.value).toBe(proofPayload);
    });
    expect(screen.getByText(/Arquivo de prova carregado: akg-proof\.json/i)).toBeTruthy();

    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      const status = screen.getByRole('status');
      expect(status.textContent).toContain(AKG_MMR_PROFILE_ID);
      expect(status.textContent).toContain('verificada localmente via WASM');
    });
  });

  it('loads AKG-MMR-v2 proof from file picker and verifies locally', async () => {
    const { works } = setupWorkspace('live');
    const leaves = works.map((work) => work.recordHashHex);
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

    const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement;
    const rootInput = screen.getByLabelText(/Raiz MMR Esperada/i) as HTMLInputElement;
    const proofTextarea = screen.getByLabelText(/Prova de Inclusão/i) as HTMLTextAreaElement;

    await user.clear(hashInput);
    await user.type(hashInput, leaves[0]);
    await user.clear(rootInput);
    await user.type(rootInput, generated.root_hash_hex);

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

  it('loads and verifies Demo Offline sample proof in two clicks', async () => {
    const { works } = setupWorkspace('demo');
    const user = userEvent.setup();
    renderWormgraph('/wormgraph?mode=demo');

    // Click 1: Carregar prova de exemplo
    await user.click(screen.getByRole('button', { name: /Carregar prova de exemplo/i }));

    const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement;
    const rootInput = screen.getByLabelText(/Raiz MMR Esperada/i) as HTMLInputElement;
    const proofTextarea = screen.getByLabelText(
      /Prova de Inclusão \(JSON obrigatório\)/i,
    ) as HTMLTextAreaElement;

    await waitFor(() => {
      expect(hashInput.value).toBe(works[0].recordHashHex);
      expect(rootInput.value).toMatch(/^[0-9a-f]{64}$/);
      expect(proofTextarea.value).toContain(`"profile": "${AKG_MMR_PROFILE_ID}"`);
      const loadStatus = screen.getByTestId('wormgraph-proof-load-status');
      expect(loadStatus.getAttribute('role')).toBe('status');
      expect(loadStatus.getAttribute('aria-live')).toBe('polite');
      expect(loadStatus.getAttribute('aria-atomic')).toBe('true');
      expect(loadStatus.textContent).toContain('AKG-MMR-v2');
    });

    // Click 2: Verificar Inclusão
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      expect(screen.queryByTestId('wormgraph-proof-load-status')).toBeNull();
      const status = screen.getByRole('status');
      expect(status.textContent).toContain(AKG_MMR_PROFILE_ID);
      expect(status.textContent).toContain('verificada localmente via WASM');
    });
  });

  it('exports structured JSON verification receipt after valid proof', async () => {
    const { works } = setupWorkspace('demo');
    const user = userEvent.setup();
    const writeText = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);

    let capturedBlob: Blob | null = null;
    const createObjectURLSpy = vi.spyOn(URL, 'createObjectURL').mockImplementation((obj) => {
      capturedBlob = obj as Blob;
      return 'blob:arkhe-receipt-test';
    });
    const revokeObjectURLSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {});
    const anchorClickSpy = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(() => {});

    renderWormgraph('/wormgraph?mode=demo');

    await user.click(screen.getByRole('button', { name: /Carregar prova de exemplo/i }));
    await waitFor(() => {
      expect(
        (screen.getByLabelText(/Prova de Inclusão \(JSON obrigatório\)/i) as HTMLTextAreaElement)
          .value,
      ).toContain(AKG_MMR_PROFILE_ID);
    });

    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Copiar recibo JSON/i })).toBeTruthy();
      expect(screen.getByRole('button', { name: /Baixar recibo \.json/i })).toBeTruthy();
    });

    await user.click(screen.getByRole('button', { name: /Copiar recibo JSON/i }));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledTimes(1);
    });

    const copiedReceipt = JSON.parse(writeText.mock.calls[0][0] as string) as VerificationReceipt;
    expect(copiedReceipt.profile).toBe(AKG_MMR_PROFILE_ID);
    expect(copiedReceipt.valid).toBe(true);
    expect(copiedReceipt.leafHex).toBe(works[0].recordHashHex);
    expect(copiedReceipt.expectedRootHex).toMatch(/^[0-9a-f]{64}$/);
    expect(Number.isNaN(Date.parse(copiedReceipt.verifiedAt))).toBe(false);

    await user.click(screen.getByRole('button', { name: /Baixar recibo \.json/i }));
    expect(createObjectURLSpy).toHaveBeenCalledTimes(1);
    expect(anchorClickSpy).toHaveBeenCalledTimes(1);
    expect(revokeObjectURLSpy).toHaveBeenCalledWith('blob:arkhe-receipt-test');
    expect(capturedBlob).not.toBeNull();
    if (capturedBlob) {
      const downloadedReceipt = JSON.parse(await capturedBlob.text()) as VerificationReceipt;
      expect(downloadedReceipt).toEqual(copiedReceipt);
    }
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
