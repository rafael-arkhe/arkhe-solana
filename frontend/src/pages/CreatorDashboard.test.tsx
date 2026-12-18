// @vitest-environment jsdom

import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { WorkspaceWorkRecord } from '../solana/demoWorkspace';
import CreatorDashboard from './CreatorDashboard';

const SAMPLE_HASH = 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90';
const SAMPLE_SIG = '5xJ2k9mNpQrStUvWxYz1234567890AbCdEfGhIjKlMnOpQrStUvWxYz1234567890';
const AUTHORITY_ADDR = '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY';

const DEFAULT_WORKS: WorkspaceWorkRecord[] = [
  {
    signature: SAMPLE_SIG,
    slot: 312_450_100,
    blockTime: 1_735_000_000,
    version: 'arkhe-memo-v1',
    authority: AUTHORITY_ADDR,
    recordHash: new Uint8Array(32),
    recordHashHex: SAMPLE_HASH,
    metadataUri: 'ipfs://arkhe-demo-obra',
    title: 'Sinfonia C2PA #1',
    isDemo: false,
  },
];

const mockRefreshWorks = vi.fn();
const mockFailoverToNextHealthyRpc = vi.fn();
const mockOpenDevnetOnboarding = vi.fn();
const mockSetMode = vi.fn();

const mockDashboardState = {
  mode: 'live' as 'live' | 'demo',
  setMode: mockSetMode,
  works: [...DEFAULT_WORKS],
  isLoadingWorks: false,
  worksError: null as string | null,
  refreshWorks: mockRefreshWorks,
  failoverToNextHealthyRpc: mockFailoverToNextHealthyRpc,
  openDevnetOnboarding: mockOpenDevnetOnboarding,
  network: 'devnet' as const,
  networkOption: {
    id: 'devnet' as const,
    label: 'Solana Devnet',
    shortLabel: 'Devnet',
    endpoint: 'https://api.devnet.solana.com',
    explorerClusterParam: '?cluster=devnet',
  },
  programId: AUTHORITY_ADDR,
  getRecordExplorerUrl: ({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
    isDemo ? null : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: true,
    publicKey: {
      toBase58: () => AUTHORITY_ADDR,
    },
  }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockDashboardState,
}));

describe('CreatorDashboard IconAction accessibility', () => {
  beforeEach(() => {
    mockDashboardState.mode = 'live';
    mockDashboardState.works = [...DEFAULT_WORKS];
    mockDashboardState.isLoadingWorks = false;
    mockDashboardState.worksError = null;
  });

  afterEach(() => {
    mockRefreshWorks.mockReset();
    mockFailoverToNextHealthyRpc.mockReset();
    mockOpenDevnetOnboarding.mockReset();
    mockSetMode.mockReset();
    cleanup();
    vi.restoreAllMocks();
  });

  it('renders all three work card icon controls with >= 24x24 target classes and explicit aria-labels', () => {
    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const copyHashBtn = screen.getByRole('button', {
      name: 'Copiar hash BLAKE3',
    });
    const copyTxBtn = screen.getByRole('button', {
      name: 'Copiar assinatura da transação',
    });
    const explorerLink = screen.getByRole('link', {
      name: 'Abrir transação no Solana Explorer',
    });

    for (const control of [copyHashBtn, copyTxBtn, explorerLink]) {
      expect(control.className).toContain('min-w-6');
      expect(control.className).toContain('min-h-6');
    }

    expect(explorerLink.getAttribute('href')).toContain(SAMPLE_SIG);
    expect(explorerLink.getAttribute('target')).toBe('_blank');
    expect(explorerLink.getAttribute('rel')).toBe('noopener noreferrer');
  });

  it('announces clipboard copy actions in a polite aria-live status region', async () => {
    const user = userEvent.setup();
    const writeTextSpy = vi.spyOn(navigator.clipboard, 'writeText');
    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const liveRegion = screen.getByRole('status');
    expect(liveRegion.getAttribute('aria-live')).toBe('polite');
    expect(liveRegion.textContent).toBe('');

    await user.click(screen.getByRole('button', { name: 'Copiar hash BLAKE3' }));
    expect(writeTextSpy).toHaveBeenCalledWith(SAMPLE_HASH);
    await waitFor(() => {
      expect(liveRegion.textContent).toContain('Hash BLAKE3 de Sinfonia C2PA #1 copiado');
    });

    await user.click(screen.getByRole('button', { name: 'Copiar assinatura da transação' }));
    expect(writeTextSpy).toHaveBeenCalledWith(SAMPLE_SIG);
    await waitFor(() => {
      expect(liveRegion.textContent).toContain(
        'Assinatura da transação de Sinfonia C2PA #1 copiada',
      );
    });
  });

  it('recovers from RPC errors via failover or Demo Offline from RpcErrorBanner', async () => {
    const user = userEvent.setup();
    mockDashboardState.worksError = 'HTTP 429 Too Many Requests no RPC Solana';
    mockFailoverToNextHealthyRpc.mockResolvedValue('https://rpc-fallback.arkhe.example');

    render(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('HTTP 429');

    const failoverBtn = screen.getByTestId('rpc-error-failover-btn');
    await user.click(failoverBtn);
    await waitFor(() => {
      expect(mockFailoverToNextHealthyRpc).toHaveBeenCalledTimes(1);
      expect(mockRefreshWorks).toHaveBeenCalledTimes(1);
    });

    const onboardingBtn = screen.getByTestId('rpc-error-onboarding-btn');
    await user.click(onboardingBtn);
    expect(mockOpenDevnetOnboarding).toHaveBeenCalledWith(1, onboardingBtn);

    const demoBtn = screen.getByTestId('rpc-error-demo-btn');
    await user.click(demoBtn);
    expect(mockSetMode).toHaveBeenCalledWith('demo');
  });

  it('filters works by title, BLAKE3 hash, and signature, sorts by slot, and exports escaped CSV and JSON', async () => {
    const user = userEvent.setup();
    const capturedBlobs: Blob[] = [];
    const originalCreateObjectURL = URL.createObjectURL;
    const originalRevokeObjectURL = URL.revokeObjectURL;

    const createObjectUrlMock = vi.fn((blob: Blob) => {
      capturedBlobs.push(blob);
      return `blob:mock-${capturedBlobs.length}`;
    });
    const revokeObjectUrlMock = vi.fn();
    Object.defineProperty(URL, 'createObjectURL', {
      configurable: true,
      writable: true,
      value: createObjectUrlMock,
    });
    Object.defineProperty(URL, 'revokeObjectURL', {
      configurable: true,
      writable: true,
      value: revokeObjectUrlMock,
    });
    const anchorClickSpy = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(() => {});

    try {
      const hashFormula = 'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff';
      const sigFormula = '9zFormulaSig001ArkheTest1111111111111111111111111111111111111111';
      const hashUntitled = '2222222222222222222222222222222222222222222222222222222222222222';
      const sigUntitled = '3aUntitledSig002ArkheTest222222222222222222222222222222222222222';

      mockDashboardState.works = [
        {
          signature: sigUntitled,
          slot: 100_000,
          blockTime: null,
          version: 'arkhe-memo-v1',
          authority: AUTHORITY_ADDR,
          recordHash: new Uint8Array(32),
          recordHashHex: hashUntitled,
          metadataUri: 'ipfs://arkhe-sem-titulo',
          isDemo: false,
        },
        {
          signature: SAMPLE_SIG,
          slot: 312_450_100,
          blockTime: 1_735_000_000,
          version: 'arkhe-memo-v1',
          authority: AUTHORITY_ADDR,
          recordHash: new Uint8Array(32),
          recordHashHex: SAMPLE_HASH,
          metadataUri: 'ipfs://arkhe-demo-obra',
          title: 'Sinfonia C2PA #1',
          isDemo: false,
        },
        {
          signature: sigFormula,
          slot: 200_000,
          blockTime: 1_735_100_000,
          version: 'arkhe-memo-v1',
          authority: AUTHORITY_ADDR,
          recordHash: new Uint8Array(32),
          recordHashHex: hashFormula,
          metadataUri: 'ipfs://arkhe-formula-obra',
          title: '=HYPERLINK("https://evil.example","Abrir")',
          royaltyPercent: 5,
          isDemo: true,
        },
      ];

      render(
        <MemoryRouter>
          <CreatorDashboard />
        </MemoryRouter>,
      );

      const getCardTitles = () =>
        screen
          .getAllByRole('article')
          .map((article) => within(article).getByRole('heading').textContent);

      // Default sort: slot descending (312_450_100 -> 200_000 -> 100_000)
      expect(getCardTitles()).toEqual([
        'Sinfonia C2PA #1',
        '=HYPERLINK("https://evil.example","Abrir")',
        'ipfs://arkhe-sem-titulo',
      ]);

      // Sort by slot ascending
      const sortSelect = screen.getByLabelText('Ordenar obras');
      await user.selectOptions(sortSelect, 'slot-asc');
      expect(getCardTitles()).toEqual([
        'ipfs://arkhe-sem-titulo',
        '=HYPERLINK("https://evil.example","Abrir")',
        'Sinfonia C2PA #1',
      ]);

      // Search by title
      const searchInput = screen.getByRole('searchbox', { name: 'Buscar obras' });
      await user.type(searchInput, 'sinfonia');
      expect(getCardTitles()).toEqual(['Sinfonia C2PA #1']);

      // Search by BLAKE3 hash
      await user.clear(searchInput);
      await user.type(searchInput, hashUntitled.slice(0, 16));
      expect(getCardTitles()).toEqual(['ipfs://arkhe-sem-titulo']);

      // Search by signature (formula work)
      await user.clear(searchInput);
      await user.type(searchInput, '9zFormulaSig001');
      expect(getCardTitles()).toEqual(['=HYPERLINK("https://evil.example","Abrir")']);

      // Export filtered CSV and verify formula neutralization + RFC 4180 quoting
      const exportCsvBtn = screen.getByRole('button', { name: 'Exportar CSV' });
      const exportJsonBtn = screen.getByRole('button', { name: 'Exportar JSON' });
      expect(exportCsvBtn.className).toContain('min-w-6');
      expect(exportCsvBtn.className).toContain('min-h-6');
      expect(exportJsonBtn.className).toContain('min-w-6');
      expect(exportJsonBtn.className).toContain('min-h-6');

      await user.click(exportCsvBtn);
      expect(anchorClickSpy).toHaveBeenCalledTimes(1);
      expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:mock-1');
      const csvText = await capturedBlobs[0].text();
      expect(csvText).toContain('title,metadataUri,recordHashHex,signature,slot,blockTime');
      expect(csvText).toContain('"\'=HYPERLINK(""https://evil.example"",""Abrir"")"');
      expect(csvText).not.toContain('Sinfonia C2PA #1');

      const liveRegion = screen.getByRole('status');
      await waitFor(() => {
        expect(liveRegion.textContent).toContain('Exportação CSV concluída com 1 obra(s).');
      });

      // Export filtered JSON
      await user.click(exportJsonBtn);
      expect(anchorClickSpy).toHaveBeenCalledTimes(2);
      expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:mock-2');
      const jsonText = await capturedBlobs[1].text();
      const parsedJson = JSON.parse(jsonText) as Array<{ signature: string; title: string }>;
      expect(parsedJson).toHaveLength(1);
      expect(parsedJson[0].signature).toBe(sigFormula);
      expect(parsedJson[0].title).toBe('=HYPERLINK("https://evil.example","Abrir")');
      await waitFor(() => {
        expect(liveRegion.textContent).toContain('Exportação JSON concluída com 1 obra(s).');
      });

      // Empty filter state disables export buttons and reset button restores list
      await user.clear(searchInput);
      await user.type(searchInput, 'nao-existe-em-obra-alguma');
      expect(screen.getByText('Nenhuma obra corresponde aos filtros aplicados')).toBeTruthy();
      expect((exportCsvBtn as HTMLButtonElement).disabled).toBe(true);
      expect((exportJsonBtn as HTMLButtonElement).disabled).toBe(true);

      await user.click(screen.getByRole('button', { name: 'Limpar filtros' }));
      expect(getCardTitles()).toHaveLength(3);
      expect((exportCsvBtn as HTMLButtonElement).disabled).toBe(false);
    } finally {
      Object.defineProperty(URL, 'createObjectURL', {
        configurable: true,
        writable: true,
        value: originalCreateObjectURL,
      });
      Object.defineProperty(URL, 'revokeObjectURL', {
        configurable: true,
        writable: true,
        value: originalRevokeObjectURL,
      });
    }
  });
});
