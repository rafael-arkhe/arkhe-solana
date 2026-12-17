// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AnchoredMemoRecord } from '../anchor/client';
import ProvenanceWormgraph from './ProvenanceWormgraph';

const mockFetchAnchoredMemoBySignature = vi.fn();
const mockVerifyAkgMmrV2InclusionProof = vi.fn();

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

const CHECKPOINT_ROOT = 'cc'.repeat(32);

const mockWorkspaceState = {
  mode: 'live' as 'live' | 'demo',
  works: [WORK_1, WORK_2],
  network: 'devnet' as const,
  mmrCheckpoint: {
    pda: 'CheckpointPDA1111111111111111111111111111111',
    authority: 'Auth111111111111111111111111111111111111111',
    root: new Uint8Array(32).fill(0xcc),
    rootHex: CHECKPOINT_ROOT,
    leafCount: 2n,
    updatedAtSlot: 500_005n,
    bump: 255,
  },
  isLoadingCheckpoint: false,
  refreshMmrCheckpoint: vi.fn(),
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

vi.mock('../anchor/client', () => ({
  fetchAnchoredMemoBySignature: (...args: unknown[]) => mockFetchAnchoredMemoBySignature(...args),
  formatSolanaError: (err: unknown) => (err instanceof Error ? err.message : String(err)),
}));

vi.mock('../mmr/verifier', () => ({
  verifyAkgMmrV2InclusionProof: (...args: unknown[]) => mockVerifyAkgMmrV2InclusionProof(...args),
}));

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

describe('ProvenanceWormgraph input-bound verification and deep-link lookup', () => {
  beforeEach(() => {
    mockWorkspaceState.mode = 'live';
    mockWorkspaceState.works = [WORK_1, WORK_2];
    mockFetchAnchoredMemoBySignature.mockReset();
    mockVerifyAkgMmrV2InclusionProof.mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it('hides the verification success banner immediately when hash, root, proof, or selected work changes', async () => {
    mockVerifyAkgMmrV2InclusionProof.mockResolvedValue({
      valid: true,
      profile: 'AKG-MMR-v2',
      expectedRootHex: CHECKPOINT_ROOT,
      computedRootHex: CHECKPOINT_ROOT,
    });

    const user = userEvent.setup();
    render(
      <MemoryRouter initialEntries={['/wormgraph']}>
        <ProvenanceWormgraph />
      </MemoryRouter>,
    );

    // Select first work chip and submit a valid proof
    await user.click(screen.getByRole('button', { name: /sig-wo.*1111/i }));
    const proofField = screen.getByLabelText(/Prova de Inclusão/i);
    await user.type(proofField, '{{"profile":"AKG-MMR-v2"}}');
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });

    // Editing recordHashHex invalidates the stale green banner
    const hashField = screen.getByLabelText(/Resumo BLAKE3 da Obra/i);
    await user.type(hashField, '1');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // Re-verify, then edit expectedRootHex -> banner hides
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });
    const rootField = screen.getByLabelText(/Raiz MMR Esperada/i);
    await user.type(rootField, 'f');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // Re-verify, then edit proofInput -> banner hides
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });
    await user.type(proofField, ' ');
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();

    // Re-verify, then switch work chip -> banner hides
    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM/i)).toBeTruthy();
    });
    await user.click(screen.getByRole('button', { name: /sig-wo.*2222/i }));
    expect(screen.queryByText(/verificada localmente via WASM/i)).toBeNull();
  });

  it('syncs lookupInput with searchParams and toggles isSearching while deep-linked RPC fetch is pending', async () => {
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
