// @vitest-environment jsdom

import { cleanup, createEvent, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AnchoredMemoRecord } from '../anchor/client';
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

const mockFetchAnchoredMemoBySignature = vi.fn();
const mockUseSolanaWorkspace = vi.fn();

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

const mockConnection = {};

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({ connection: mockConnection }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockUseSolanaWorkspace(),
}));

vi.mock('../anchor/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../anchor/client')>();
  return {
    ...actual,
    fetchAnchoredMemoBySignature: (...args: unknown[]) => mockFetchAnchoredMemoBySignature(...args),
    formatSolanaError: (err: unknown) => (err instanceof Error ? err.message : String(err)),
  };
});

function setupWorkspace(
  mode: 'demo' | 'live' = 'demo',
  overrides?: Partial<{
    works: AnchoredMemoRecord[];
    mmrCheckpoint: ReturnType<typeof toDemoMmrCheckpoint> | null;
  }>,
) {
  const demoState = createInitialDemoState();
  const works = overrides?.works ?? toWorkspaceWorkRecords(demoState.works);
  const mmrCheckpoint =
    overrides && 'mmrCheckpoint' in overrides
      ? overrides.mmrCheckpoint
      : toDemoMmrCheckpoint(demoState);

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

describe('ProvenanceWormgraph AKG-MMR-v2 file upload, Demo Offline proof, and receipt export', () => {
  beforeEach(() => {
    mockFetchAnchoredMemoBySignature.mockReset();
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

    const copyReceiptButton = screen.getByRole('button', { name: /Copiar recibo JSON/i });
    const downloadReceiptButton = screen.getByRole('button', { name: /Baixar recibo \.json/i });
    expect(copyReceiptButton.className).toContain('border-outline-interactive');
    expect(copyReceiptButton.className).not.toContain('border-secondary-fixed/40');
    expect(downloadReceiptButton.className).toContain('border-outline-interactive');
    expect(downloadReceiptButton.className).not.toContain('border-secondary-fixed/40');

    await user.click(copyReceiptButton);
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

  it('hides the verification success banner immediately when hash, root, proof, or selected work changes', async () => {
    const leaves = [WORK_1.recordHashHex, WORK_2.recordHashHex];
    const generated = await generateAkgMmrV2RootAndProof(leaves, 0);
    const proofJson = JSON.stringify({
      profile: generated.profile,
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    });
    setupWorkspace('live', {
      works: [WORK_1, WORK_2],
      mmrCheckpoint: {
        pda: 'CheckpointPDA1111111111111111111111111111111',
        authority: WORK_1.authority,
        root: new Uint8Array(32).fill(0xcc),
        rootHex: generated.root_hash_hex,
        leafCount: 2n,
        updatedAtSlot: 500_005n,
        bump: 255,
      },
    });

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
    setupWorkspace('live', { works: [WORK_1, WORK_2] });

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
