// @vitest-environment jsdom

import { Transaction } from '@solana/web3.js';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { StrictMode, useEffect } from 'react';
import { MemoryRouter, Route, Routes, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { verifyAkgMmrV2InclusionProof } from '../mmr/verifier';
import ProvenanceWormgraph from '../pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from '../pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from '../pages/WorkRegistrationC2Pa';
import {
  createInitialDemoState,
  DEMO_WORKSPACE_STORAGE_KEY,
  WORKSPACE_MODE_SESSION_KEY,
} from './demoWorkspace';
import {
  type SolanaWorkspaceContextValue,
  SolanaWorkspaceProvider,
  useSolanaWorkspace,
} from './SolanaWorkspaceContext';

const mockConnection = {
  getSlot: vi.fn().mockResolvedValue(532_876_487),
  getBalance: vi.fn().mockResolvedValue(0),
  getSignaturesForAddress: vi.fn().mockResolvedValue([]),
  getAccountInfo: vi.fn().mockResolvedValue(null),
  getParsedTransaction: vi.fn().mockResolvedValue(null),
};

const mockSendTransaction = vi.fn();

vi.mock('@solana/wallet-adapter-react', () => ({
  useConnection: () => ({
    connection: mockConnection,
  }),
  useWallet: () => ({
    connected: false,
    publicKey: null,
    sendTransaction: mockSendTransaction,
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" className={className}>
      Select Wallet
    </button>
  ),
}));

function WorkspaceBridge({
  onContext,
}: {
  onContext: (ctx: SolanaWorkspaceContextValue, navigate: ReturnType<typeof useNavigate>) => void;
}) {
  const ctx = useSolanaWorkspace();
  const navigate = useNavigate();

  useEffect(() => {
    onContext(ctx, navigate);
  }, [ctx, navigate, onContext]);

  return null;
}

function StrictDemoApp({
  initialEntries,
  onContext,
}: {
  initialEntries: string[];
  onContext?: (ctx: SolanaWorkspaceContextValue, navigate: ReturnType<typeof useNavigate>) => void;
}) {
  return (
    <StrictMode>
      <MemoryRouter initialEntries={initialEntries}>
        <SolanaWorkspaceProvider network="devnet" setNetwork={vi.fn()}>
          {onContext ? <WorkspaceBridge onContext={onContext} /> : null}
          <Routes>
            <Route path="/registration" element={<WorkRegistrationC2Pa />} />
            <Route path="/royalties" element={<RoyaltiesSolanaBlinks />} />
            <Route path="/wormgraph" element={<ProvenanceWormgraph />} />
          </Routes>
        </SolanaWorkspaceProvider>
      </MemoryRouter>
    </StrictMode>
  );
}

describe('Demo Offline end-to-end consumer flows under React 19 StrictMode', () => {
  beforeEach(() => {
    window.localStorage.removeItem(DEMO_WORKSPACE_STORAGE_KEY);
    window.sessionStorage.removeItem(WORKSPACE_MODE_SESSION_KEY);
    if (typeof globalThis.ResizeObserver === 'undefined') {
      globalThis.ResizeObserver = class ResizeObserver {
        observe() {}
        unobserve() {}
        disconnect() {}
      };
    }
  });

  afterEach(() => {
    cleanup();
    window.localStorage.removeItem(DEMO_WORKSPACE_STORAGE_KEY);
    window.sessionStorage.removeItem(WORKSPACE_MODE_SESSION_KEY);
    vi.clearAllMocks();
  });

  it('registers C2PA works on repeated submissions in Demo Offline under StrictMode with synchronous signatures, confirmation banners, localStorage persistence, and zero Explorer 404 links', async () => {
    const user = userEvent.setup();
    const { container } = render(<StrictDemoApp initialEntries={['/registration?mode=demo']} />);

    // Recent seeded demo works must never render explorer.solana.com links
    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);
    expect(screen.getAllByText('Registro local (Demo)').length).toBeGreaterThanOrEqual(2);

    // Step 1: Compute real BLAKE3 hash
    const textInput = screen.getByLabelText(/calcule o resumo diretamente/i);
    await user.type(textInput, 'urn:c2pa:claim:strictmode-demo-001');
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));

    await waitFor(() => {
      expect(screen.getByText(/BLAKE3 calculado/i)).toBeTruthy();
    });

    // Step 2: Fill metadata URI and submit twice consecutively under StrictMode
    const uriInput = screen.getByLabelText(/URI de Metadados/i);
    await user.type(uriInput, 'ipfs://bafybeistrictmodedemowork001');
    const submitButton = screen.getByRole('button', {
      name: /Registrar Obra Localmente \(Demo\)/i,
    });
    await user.click(submitButton);

    let firstSig = '';
    await waitFor(() => {
      const banner = screen.getByText(/Obra registrada localmente em Modo Demo! Referência:/i);
      const sigCode = banner.querySelector('code');
      expect(sigCode?.textContent?.trim()).toMatch(/^Demo[0-9a-f]{12}ArkheLocal/);
      firstSig = sigCode?.textContent?.trim() ?? '';
    });

    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);

    await user.clear(uriInput);
    await user.type(uriInput, 'ipfs://bafybeistrictmodedemowork002');
    await user.click(submitButton);

    let secondSig = '';
    await waitFor(() => {
      const banner = screen.getByText(/Obra registrada localmente em Modo Demo! Referência:/i);
      const sigCode = banner.querySelector('code');
      const sig = sigCode?.textContent?.trim() ?? '';
      expect(sig).toMatch(/^Demo[0-9a-f]{12}ArkheLocal/);
      expect(sig).not.toBe(firstSig);
      secondSig = sig;
    });

    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);

    const persistedRaw = window.localStorage.getItem(DEMO_WORKSPACE_STORAGE_KEY);
    expect(persistedRaw).toBeTruthy();
    const persisted = JSON.parse(persistedRaw!) as { works: Array<{ signature: string }> };
    expect(persisted.works.some((w) => w.signature === firstSig)).toBe(true);
    expect(persisted.works.some((w) => w.signature === secondSig)).toBe(true);
  });

  it('settles royalties on repeated submissions in Demo Offline under StrictMode and renders confirmation banners with synchronous signatures', async () => {
    const user = userEvent.setup();
    const { container } = render(<StrictDemoApp initialEntries={['/royalties?mode=demo']} />);

    // Step 1: Quick-select a seeded work
    const quickSelectButtons = screen.getAllByRole('button', {
      name: /Sinfonia Criptográfica #014/i,
    });
    await user.click(quickSelectButtons[0]);

    // Continue Step 1 -> Step 2 -> Step 3
    await user.click(screen.getByRole('button', { name: /Continuar para Voucher/i }));
    await user.click(screen.getByRole('button', { name: /Continuar para Revisão/i }));

    // Submit simulated royalty settlement twice in a row
    const submitButton = screen.getByRole('button', {
      name: /Simular Liquidação Local \(Demo\)/i,
    });
    await user.click(submitButton);

    let firstSig = '';
    await waitFor(() => {
      const banner = screen.getByText(/Royalty simulado localmente em Modo Demo! Referência:/i);
      const sigCode = banner.querySelector('code');
      expect(sigCode?.textContent?.trim()).toMatch(/^DemoRoyalty/);
      firstSig = sigCode?.textContent?.trim() ?? '';
    });

    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);

    await user.click(submitButton);

    await waitFor(() => {
      const banner = screen.getByText(/Royalty simulado localmente em Modo Demo! Referência:/i);
      const sigCode = banner.querySelector('code');
      const sig = sigCode?.textContent?.trim() ?? '';
      expect(sig).toMatch(/^DemoRoyalty/);
      expect(sig).not.toBe(firstSig);
    });

    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);
  });

  it('returns non-empty synchronous signatures from executeAnchorTransaction in Demo Offline under StrictMode', async () => {
    let latestCtx: SolanaWorkspaceContextValue | null = null;
    render(
      <StrictDemoApp
        initialEntries={['/registration?mode=demo']}
        onContext={(ctx) => {
          latestCtx = ctx;
        }}
      />,
    );

    await waitFor(() => {
      expect(latestCtx).not.toBeNull();
    });

    const onConfirmed = vi.fn();
    const result = await latestCtx!.executeAnchorTransaction({
      instruction: 'settleRoyalty',
      summary: 'Liquidação via executeAnchorTransaction em StrictMode',
      amountLamports: '100000000',
      buildTransaction: async () => new Transaction(),
      onConfirmed,
    });

    expect(result).not.toBeNull();
    expect(result?.signature).toMatch(/^DemoRoyalty/);
    expect(result?.slot).toBeGreaterThan(0);
    expect(onConfirmed).toHaveBeenCalledWith(result?.signature, result?.slot);
  });

  it('generates and verifies real AKG-MMR-v2 proofs in ProvenanceWormgraph for seeded works, ?sig= deep links, newly registered works, and after reset', async () => {
    const user = userEvent.setup();
    const initialDemo = createInitialDemoState();
    const firstDemoSig = initialDemo.works[0].signature;
    let latestCtx: SolanaWorkspaceContextValue | null = null;
    let navigateFn: ReturnType<typeof useNavigate> | null = null;

    const { container } = render(
      <StrictDemoApp
        initialEntries={[`/wormgraph?sig=${encodeURIComponent(firstDemoSig)}&mode=demo`]}
        onContext={(ctx, nav) => {
          latestCtx = ctx;
          navigateFn = nav;
        }}
      />,
    );

    // Wait for WASM AKG-MMR-v2 root & proofs for seeded works to compute
    await waitFor(() => {
      expect(latestCtx?.works.length).toBe(2);
      const seeded = latestCtx!.works[0];
      expect(latestCtx?.getDemoProofForWork(seeded.recordHashHex)).toBeTruthy();
    });

    // Selected work card from ?sig= renders local demo badge and zero explorer.solana.com links
    const seededWork = latestCtx!.works[0];
    expect(latestCtx!.getRecordExplorerUrl(seededWork)).toBeNull();
    expect(screen.getByText('Simulado localmente (Demo)')).toBeTruthy();
    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);

    // Proof textarea auto-populated and Verificar Inclusão enabled
    const verifyBtn = screen.getByRole('button', { name: /Verificar Inclusão/i });
    await waitFor(() => {
      expect((verifyBtn as HTMLButtonElement).disabled).toBe(false);
    });

    await user.click(verifyBtn);

    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM contra a raiz/i)).toBeTruthy();
    });

    // Register a brand new work synchronously and verify it against the updated AKG-MMR-v2 root
    const newHash = 'ef'.repeat(32);
    const registered = latestCtx!.registerDemoWork({
      recordHashHex: newHash,
      metadataUri: 'ipfs://bafybeinewdemoworkmmrproof',
      title: 'Obra Nova MMR',
    });
    expect(registered.signature).toMatch(/^DemoefefefefefefArkheLocal/);

    await waitFor(() => {
      expect(latestCtx?.works.length).toBe(3);
      expect(latestCtx?.getDemoProofForWork(newHash)).toBeTruthy();
    });

    // Navigate to /wormgraph?sig=<newSig>&mode=demo and verify via UI
    navigateFn!(`/wormgraph?sig=${encodeURIComponent(registered.signature)}&mode=demo`);

    await waitFor(() => {
      const hashInput = screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement;
      expect(hashInput.value).toBe(newHash);
      const proofTextarea = screen.getByLabelText(/Prova de Inclusão/i) as HTMLTextAreaElement;
      expect(proofTextarea.value).toContain('"profile":"AKG-MMR-v2"');
      expect(proofTextarea.value).toContain('"leaf_index":2');
      expect(proofTextarea.value).toContain('"total_leaves":3');
    });

    expect(container.querySelectorAll('a[href*="explorer.solana.com"]').length).toBe(0);

    await user.click(screen.getByRole('button', { name: /Verificar Inclusão/i }));

    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM contra a raiz/i)).toBeTruthy();
    });

    // Reset Demo Offline workspace and verify seeded works still have valid AKG-MMR-v2 proofs
    latestCtx!.resetDemoWorkspace();

    await waitFor(() => {
      expect(latestCtx?.works.length).toBe(2);
      const restored = latestCtx!.works[0];
      const restoredProof = latestCtx?.getDemoProofForWork(restored.recordHashHex);
      expect(restoredProof).toBeTruthy();
      expect(restoredProof).toContain('"total_leaves":2');
    });

    const activeRoot = latestCtx!.mmrCheckpoint!.rootHex;
    for (const work of latestCtx!.works) {
      const proofJson = latestCtx!.getDemoProofForWork(work.recordHashHex);
      expect(proofJson).toBeTruthy();
      const verification = await verifyAkgMmrV2InclusionProof({
        leafHex: work.recordHashHex,
        proofJson: proofJson!,
        expectedRootHex: activeRoot,
      });
      expect(verification.valid).toBe(true);
    }
  });
});
