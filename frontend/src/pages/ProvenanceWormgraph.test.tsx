// @vitest-environment jsdom

import { PublicKey } from '@solana/web3.js';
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
import type { WorkspaceWorkRecord } from '../solana/SolanaWorkspaceContext';
import ProvenanceWormgraph from './ProvenanceWormgraph';

const AUTHORITY_A = new PublicKey(new Uint8Array(32).fill(4)).toBase58();
const AUTHORITY_B = new PublicKey(new Uint8Array(32).fill(7)).toBase58();
const HASH_A = 'aa'.repeat(32);
const HASH_B = 'bb'.repeat(32);
const HASH_RPC = 'cc'.repeat(32);
const ROOT_HEX = '11'.repeat(32);
const SIG_A = 'SigWorkA1111111111111111111111111111111111111111111111111111111';
const SIG_B = 'SigWorkB2222222222222222222222222222222222222222222222222222222';
const SIG_RPC_1 = 'SigRpc111111111111111111111111111111111111111111111111111111111';
const SIG_RPC_2 = 'SigRpc222222222222222222222222222222222222222222222222222222222';

const WORK_A: AnchoredMemoRecord = {
  signature: SIG_A,
  slot: 100,
  blockTime: 1_765_000_000,
  version: 'arkhe-memo-v1',
  authority: AUTHORITY_A,
  recordHash: new Uint8Array(32).fill(0xaa),
  recordHashHex: HASH_A,
  metadataUri: 'ipfs://obra-a',
  rawMemo: '',
};

const WORK_B: AnchoredMemoRecord = {
  signature: SIG_B,
  slot: 101,
  blockTime: 1_765_000_010,
  version: 'arkhe-memo-v1',
  authority: AUTHORITY_B,
  recordHash: new Uint8Array(32).fill(0xbb),
  recordHashHex: HASH_B,
  metadataUri: 'ipfs://obra-b',
  rawMemo: '',
};

const RPC_RECORD: AnchoredMemoRecord = {
  signature: SIG_RPC_1,
  slot: 102,
  blockTime: 1_765_000_020,
  version: 'arkhe-memo-v1',
  authority: AUTHORITY_A,
  recordHash: new Uint8Array(32).fill(0xcc),
  recordHashHex: HASH_RPC,
  metadataUri: 'ipfs://obra-rpc',
  rawMemo: '',
};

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

const LIVE_CHECKPOINT = {
  pda: 'CheckpointPDA1111111111111111111111111111111',
  authority: AUTHORITY_A,
  root: new Uint8Array(32).fill(0x11),
  rootHex: ROOT_HEX,
  leafCount: 12n,
  updatedAtSlot: 102n,
  bump: 255,
};

let useMockVerifier = false;
const mockFetchAnchoredMemoBySignature = vi.fn();
const mockVerifyAkgMmrV2InclusionProof = vi.fn();
const mockUseSolanaWorkspace = vi.fn();

const mockConnection = {};

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({
    connection: mockConnection,
  }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockUseSolanaWorkspace(),
}));

vi.mock('../anchor/client', async () => {
  const actual = await vi.importActual<typeof import('../anchor/client')>('../anchor/client');
  return {
    ...actual,
    fetchAnchoredMemoBySignature: (...args: unknown[]) => mockFetchAnchoredMemoBySignature(...args),
  };
});

vi.mock('../mmr/verifier', async () => {
  const actual = await vi.importActual<typeof import('../mmr/verifier')>('../mmr/verifier');
  return {
    ...actual,
    verifyAkgMmrV2InclusionProof: (
      ...args: Parameters<typeof actual.verifyAkgMmrV2InclusionProof>
    ) =>
      useMockVerifier
        ? mockVerifyAkgMmrV2InclusionProof(...args)
        : actual.verifyAkgMmrV2InclusionProof(...args),
  };
});

function WormgraphWithNavControls() {
  const navigate = useNavigate();
  return (
    <>
      <button type="button" onClick={() => navigate(`/wormgraph?sig=${SIG_RPC_2}`)}>
        Navegar para sig 2
      </button>
      <ProvenanceWormgraph />
    </>
  );
}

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

async function runSuccessfulVerification(user: ReturnType<typeof userEvent.setup>) {
  const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i);
  const proofInput = screen.getByLabelText(/Prova de Inclusão/i);

  if ((hashInput as HTMLInputElement).value !== HASH_A) {
    await user.clear(hashInput);
    await user.type(hashInput, HASH_A);
  }
  if (!(proofInput as HTMLTextAreaElement).value) {
    fireEvent.change(proofInput, {
      target: { value: '{"profile":"AKG-MMR-v2","leaf_index":0,"total_leaves":1}' },
    });
  }

  await user.click(screen.getByRole('button', { name: 'Verificar Inclusão' }));

  await waitFor(() => {
    expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
  });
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

describe('ProvenanceWormgraph verdict invalidation and deep-link loader', () => {
  beforeEach(() => {
    useMockVerifier = true;
    mockUseSolanaWorkspace.mockReturnValue({
      mode: 'live' as const,
      works: [WORK_A, WORK_B] as WorkspaceWorkRecord[],
      network: 'devnet' as const,
      mmrCheckpoint: LIVE_CHECKPOINT,
      isLoadingCheckpoint: false,
      refreshMmrCheckpoint: vi.fn(),
      getDemoProofForWork: vi.fn(() => null),
      getRecordExplorerUrl: vi.fn(() => null),
    });
    mockFetchAnchoredMemoBySignature.mockReset();
    mockVerifyAkgMmrV2InclusionProof.mockReset();
    mockVerifyAkgMmrV2InclusionProof.mockResolvedValue({
      valid: true,
      profile: 'AKG-MMR-v2',
      leafHex: HASH_A,
      expectedRootHex: ROOT_HEX,
    });
  });

  afterEach(() => {
    useMockVerifier = false;
    cleanup();
  });

  it('clears verificationResult when editing recordHashHex, expectedRootOverride, checkpoint reset, proofInput, or clicking another work chip', async () => {
    const user = userEvent.setup();
    render(
      <MemoryRouter initialEntries={['/wormgraph']}>
        <ProvenanceWormgraph />
      </MemoryRouter>,
    );

    // 1. Verify and then edit recordHashHex -> green banner must clear
    await runSuccessfulVerification(user);
    await user.type(screen.getByLabelText(/Resumo BLAKE3 da Obra/i), 'f');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // 2. Verify and then edit expectedRootOverride -> green banner must clear
    await runSuccessfulVerification(user);
    await user.type(screen.getByLabelText(/Raiz MMR Esperada/i), '0');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // 3. Verify and then click checkpoint root reset button -> green banner must clear
    await runSuccessfulVerification(user);
    await user.click(screen.getByRole('button', { name: 'Usar raiz do checkpoint ativo' }));
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // 4. Verify and then edit proofInput -> green banner must clear
    await runSuccessfulVerification(user);
    await user.type(screen.getByLabelText(/Prova de Inclusão/i), ' ');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // 5. Verify and then click a quick-select work chip -> green banner must clear
    await runSuccessfulVerification(user);
    await user.click(screen.getByRole('button', { name: /SigWor.*2222/i }));
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();
  });

  it('shows isSearching loader during deep-linked /wormgraph?sig=... lookup, syncs lookupInput on searchParams change, and clears stale verdicts', async () => {
    let resolveFirstLookup!: (value: AnchoredMemoRecord | null) => void;
    let resolveSecondLookup!: (value: AnchoredMemoRecord | null) => void;

    mockFetchAnchoredMemoBySignature
      .mockImplementationOnce(
        () =>
          new Promise<AnchoredMemoRecord | null>((resolve) => {
            resolveFirstLookup = resolve;
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<AnchoredMemoRecord | null>((resolve) => {
            resolveSecondLookup = resolve;
          }),
      );

    const user = userEvent.setup();
    render(
      <MemoryRouter initialEntries={[`/wormgraph?sig=${SIG_RPC_1}`]}>
        <WormgraphWithNavControls />
      </MemoryRouter>,
    );

    const lookupInput = screen.getByLabelText(
      /Assinatura da transação ou resumo BLAKE3/i,
    ) as HTMLInputElement;
    expect(lookupInput.value).toBe(SIG_RPC_1);

    // Loading indicator must be visible while RPC lookup is pending
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Consultando/i })).toBeTruthy();
    });

    resolveFirstLookup(RPC_RECORD);

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Buscar Obra/i })).toBeTruthy();
      expect(screen.getByText('ipfs://obra-rpc')).toBeTruthy();
    });

    // Run a verification so a green verdict is visible before searchParams changes
    await runSuccessfulVerification(user);

    // Navigate to a new ?sig=... query param
    await user.click(screen.getByRole('button', { name: 'Navegar para sig 2' }));

    await waitFor(() => {
      expect(lookupInput.value).toBe(SIG_RPC_2);
      expect(screen.getByRole('button', { name: /Consultando/i })).toBeTruthy();
      expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();
    });

    resolveSecondLookup({
      ...RPC_RECORD,
      signature: SIG_RPC_2,
      metadataUri: 'ipfs://obra-rpc-2',
    });

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Buscar Obra/i })).toBeTruthy();
      expect(screen.getByText('ipfs://obra-rpc-2')).toBeTruthy();
    });
  });
});

describe('ProvenanceWormgraph AKG-MMR-v2 file upload, Demo Offline proof, and receipt export', () => {
  beforeEach(() => {
    useMockVerifier = false;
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
