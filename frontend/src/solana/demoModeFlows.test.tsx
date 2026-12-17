// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { StrictMode } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import ProvenanceWormgraph from '../pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from '../pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from '../pages/WorkRegistrationC2Pa';
import {
  createInitialDemoState,
  DEMO_AUTHORITY_ADDRESS,
  DEMO_WORKSPACE_STORAGE_KEY,
  WORKSPACE_MODE_SESSION_KEY,
} from './demoWorkspace';
import { SolanaWorkspaceProvider } from './SolanaWorkspaceContext';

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

function renderInStrictMode(initialEntries: string[]) {
  return render(
    <StrictMode>
      <MemoryRouter initialEntries={initialEntries}>
        <SolanaWorkspaceProvider network="devnet" setNetwork={vi.fn()}>
          <Routes>
            <Route path="/register" element={<WorkRegistrationC2Pa />} />
            <Route path="/royalties" element={<RoyaltiesSolanaBlinks />} />
            <Route path="/wormgraph" element={<ProvenanceWormgraph />} />
          </Routes>
        </SolanaWorkspaceProvider>
      </MemoryRouter>
    </StrictMode>,
  );
}

function getExplorerLinks(): HTMLAnchorElement[] {
  return Array.from(document.querySelectorAll('a[href*="explorer.solana.com"]'));
}

describe('Demo Offline StrictMode consumer flows', () => {
  beforeEach(() => {
    window.localStorage.clear();
    window.sessionStorage.clear();
    window.history.replaceState({}, '', '/');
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
    window.localStorage.clear();
    window.sessionStorage.clear();
    vi.clearAllMocks();
  });

  it('renders non-empty success banners on repeated WorkRegistrationC2Pa submissions under React 19 StrictMode with zero Explorer links', async () => {
    const user = userEvent.setup();
    renderInStrictMode(['/register?mode=demo']);

    // Recent demo works must never link to explorer.solana.com
    expect(getExplorerLinks()).toHaveLength(0);
    expect(screen.getAllByText('Simulação local').length).toBeGreaterThanOrEqual(2);

    // Hash payload locally
    const textInput = screen.getByLabelText(/calcule o resumo diretamente/i);
    await user.type(textInput, 'urn:c2pa:claim:demo-strictmode-01');
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));

    await waitFor(() => {
      expect(screen.getByText(/BLAKE3 calculado/i)).toBeTruthy();
    });

    const uriInput = screen.getByLabelText(/URI de Metadados/i);
    await user.type(uriInput, 'ipfs://bafybeidemostrictmodework01');

    const submitButton = screen.getByRole('button', {
      name: /Registrar Obra Localmente \(Demo\)/i,
    });

    // Submission 1
    await user.click(submitButton);

    let firstSig = '';
    await waitFor(() => {
      const bannerText = screen.getByText(/Obra registrada localmente em Modo Demo! Referência:/i);
      const code = bannerText.querySelector('code');
      expect(code?.textContent?.trim()).toMatch(/^Demo[0-9a-f]+ArkheLocal/);
      firstSig = code?.textContent?.trim() ?? '';
    });
    expect(firstSig.length).toBeGreaterThan(0);
    expect(getExplorerLinks()).toHaveLength(0);

    // Submission 2 (consecutive submit under StrictMode)
    await user.clear(uriInput);
    await user.type(uriInput, 'ipfs://bafybeidemostrictmodework02');
    await user.click(submitButton);

    let secondSig = '';
    await waitFor(() => {
      const bannerText = screen.getByText(/Obra registrada localmente em Modo Demo! Referência:/i);
      const code = bannerText.querySelector('code');
      const sig = code?.textContent?.trim() ?? '';
      expect(sig).toMatch(/^Demo[0-9a-f]+ArkheLocal/);
      expect(sig).not.toBe(firstSig);
      secondSig = sig;
    });
    expect(secondSig.length).toBeGreaterThan(0);
    expect(getExplorerLinks()).toHaveLength(0);

    // Verify localStorage persisted both works outside updater
    const persistedRaw = window.localStorage.getItem(DEMO_WORKSPACE_STORAGE_KEY);
    expect(persistedRaw).toBeTruthy();
    const persisted = JSON.parse(persistedRaw!) as { works: Array<{ signature: string }> };
    expect(persisted.works.some((w) => w.signature === firstSig)).toBe(true);
    expect(persisted.works.some((w) => w.signature === secondSig)).toBe(true);
  });

  it('renders non-empty success banners on repeated RoyaltiesSolanaBlinks submissions under React 19 StrictMode', async () => {
    const user = userEvent.setup();
    renderInStrictMode(['/royalties?mode=demo']);

    const initialDemo = createInitialDemoState();
    const workHash = initialDemo.works[0].recordHashHex;

    // Step 1: Work, recipient, amount
    await user.type(screen.getByLabelText(/Identificador da Obra/i), workHash);
    await user.type(screen.getByLabelText(/Destinatário do Royalty/i), DEMO_AUTHORITY_ADDRESS);
    const amountInput = screen.getByLabelText(/Valor \(SOL\)/i);
    await user.clear(amountInput);
    await user.type(amountInput, '0.25');

    await user.click(screen.getByRole('button', { name: /Continuar para Voucher/i }));

    // Step 2: Demo mode allows advancing directly to review
    await user.click(screen.getByRole('button', { name: /Continuar para Revisão/i }));

    // Step 3: Submit twice in a row
    const submitButton = screen.getByRole('button', {
      name: /Simular Liquidação Local \(Demo\)/i,
    });

    await user.click(submitButton);

    let firstSig = '';
    await waitFor(() => {
      const bannerText = screen.getByText(/Royalty simulado localmente em Modo Demo! Referência:/i);
      const code = bannerText.querySelector('code');
      expect(code?.textContent?.trim()).toMatch(/^DemoRoyalty/);
      firstSig = code?.textContent?.trim() ?? '';
    });
    expect(firstSig.length).toBeGreaterThan(0);
    expect(getExplorerLinks()).toHaveLength(0);

    // Second consecutive submission
    await user.click(submitButton);

    await waitFor(() => {
      const bannerText = screen.getByText(/Royalty simulado localmente em Modo Demo! Referência:/i);
      const code = bannerText.querySelector('code');
      const sig = code?.textContent?.trim() ?? '';
      expect(sig).toMatch(/^DemoRoyalty/);
      expect(sig).not.toBe(firstSig);
    });
    expect(getExplorerLinks()).toHaveLength(0);
  });

  it('auto-populates a valid AKG-MMR-v2 proof in ProvenanceWormgraph for ?sig=<demoSig>&mode=demo, suppresses Explorer links, and verifies locally via WASM', async () => {
    const user = userEvent.setup();
    const initialDemo = createInitialDemoState();
    const demoSig = initialDemo.works[0].signature;

    renderInStrictMode([`/wormgraph?sig=${encodeURIComponent(demoSig)}&mode=demo`]);

    // Selected work card renders local-simulation badge and zero Explorer links
    await waitFor(() => {
      expect(screen.getByText('Simulação local (Demo)')).toBeTruthy();
    });
    expect(getExplorerLinks()).toHaveLength(0);

    // Proof textarea and expected root are auto-populated with real AKG-MMR-v2 data
    const verifyButton = screen.getByRole('button', { name: /Verificar Inclusão/i });
    await waitFor(() => {
      expect((verifyButton as HTMLButtonElement).disabled).toBe(false);
    });

    const proofField = screen.getByLabelText(/Prova de Inclusão/i) as HTMLTextAreaElement;
    const rootField = screen.getByLabelText(/Raiz MMR Esperada/i) as HTMLInputElement;
    expect(proofField.value).toContain('"profile": "AKG-MMR-v2"');
    expect(rootField.value).toBe(initialDemo.mmrRootHex);

    // Submit local WASM verification for the work opened via ?sig=
    await user.click(verifyButton);

    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM contra a raiz/i)).toBeTruthy();
    });
    expect(window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY)).toBe('demo');
    expect(getExplorerLinks()).toHaveLength(0);

    // Switch to the second demo work via quick-select button and verify its proof too
    const secondDemoWork = initialDemo.works[1];
    const quickSelectBtn = screen.getByRole('button', {
      name: new RegExp(secondDemoWork.signature.slice(0, 6)),
    });
    await user.click(quickSelectBtn);

    await waitFor(() => {
      expect((screen.getByLabelText(/Resumo BLAKE3 da Obra/i) as HTMLInputElement).value).toBe(
        secondDemoWork.recordHashHex,
      );
      expect((verifyButton as HTMLButtonElement).disabled).toBe(false);
    });

    await user.click(verifyButton);
    await waitFor(() => {
      expect(screen.getByText(/verificada localmente via WASM contra a raiz/i)).toBeTruthy();
    });
    expect(getExplorerLinks()).toHaveLength(0);
  });
});
