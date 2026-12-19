// @vitest-environment jsdom

import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ActivityItem } from '../solana/SolanaWorkspaceContext';
import { ActivityFeedPanel } from './ActivityFeedPanel';

const DEFAULT_ACTIVITIES: ActivityItem[] = [
  {
    id: 'act-1',
    instruction: 'settleRoyalty',
    status: 'confirmed',
    summary: 'Liquidação de 0,05 SOL para 3xK9...a1b2',
    signature: '5xJ2k9mNpQrStUvWxYz1234567890AbCdEfGhIjKlMnOpQrStUvWxYz1234567890',
    slot: 532_876_487,
    amountLamports: '50000000',
    timestamp: Date.now() - 10_000,
  },
];

const mockWorkspaceState = {
  mode: 'live' as 'live' | 'demo',
  activities: [...DEFAULT_ACTIVITIES],
  network: 'devnet' as const,
  networkOption: {
    id: 'devnet' as const,
    label: 'Solana Devnet',
    shortLabel: 'Devnet',
    endpoint: 'https://api.devnet.solana.com',
  },
  telemetry: {
    slot: 532_876_487,
    latencyMs: 278,
    status: 'online' as const,
    lastUpdated: Date.now(),
    error: null,
  },
  refreshWorks: vi.fn(),
  refreshTelemetry: vi.fn(),
  isLoadingWorks: false,
  getRecordExplorerUrl: ({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
    mockWorkspaceState.mode === 'demo' || isDemo
      ? null
      : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
};

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

describe('ActivityFeedPanel copy catalog and Detalhes técnicos toggle', () => {
  beforeEach(() => {
    mockWorkspaceState.mode = 'live';
    mockWorkspaceState.activities = [...DEFAULT_ACTIVITIES];
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('hides raw Anchor instruction identifiers by default and reveals them when Detalhes técnicos is enabled', async () => {
    const user = userEvent.setup();
    render(<ActivityFeedPanel />);

    // Plain-language heading and item label by default
    expect(screen.getByRole('heading', { name: 'Atividade da Carteira' })).toBeTruthy();
    expect(screen.getByText('Liquidação de Royalty · Confirmado')).toBeTruthy();
    expect(screen.queryByText('settleRoyalty')).toBeNull();
    expect(screen.queryByText('Anchor v0.30')).toBeNull();

    // Toggle Detalhes técnicos switch
    const techSwitch = screen.getByRole('switch', { name: 'Detalhes técnicos' });
    expect(techSwitch.getAttribute('aria-checked')).toBe('false');
    await user.click(techSwitch);
    expect(techSwitch.getAttribute('aria-checked')).toBe('true');

    // Technical metadata is now visible
    expect(screen.getByText('Anchor v0.30')).toBeTruthy();
    const meta = screen.getByTestId('activity-technical-meta');
    expect(meta.textContent).toContain('settleRoyalty');
    expect(meta.textContent).toContain('50.000.000 lamports');
  });

  it('exposes high-contrast demo icon, sr-only offline demo status text, and role="img" on paused RPC icon in demo mode', () => {
    mockWorkspaceState.mode = 'demo';
    const { container } = render(<ActivityFeedPanel />);

    // Demo Zap icon uses semantic text-solana-warning (not hardcoded text-amber-300)
    const zapSvg = container.querySelector('svg.text-solana-warning');
    expect(zapSvg).toBeTruthy();
    expect(container.innerHTML).not.toContain('text-amber-300');

    // Offline demo dot exposes readable sr-only text inside role="status" instead of title alone
    const demoSrText = screen.getByText('Modo Demo Offline');
    expect(demoSrText.className).toContain('sr-only');
    const demoStatusWrapper = demoSrText.closest('[role="status"]');
    expect(demoStatusWrapper).toBeTruthy();
    const visualDot = demoStatusWrapper?.querySelector('[aria-hidden="true"]');
    expect(visualDot).toBeTruthy();
    expect(container.querySelector('[title="Modo Demo Offline"]')).toBeNull();

    // PauseCircle SVG exposes role="img" with aria-label="RPC pausado"
    const pausedIcon = screen.getByRole('img', { name: 'RPC pausado' });
    expect(pausedIcon.tagName.toLowerCase()).toBe('svg');
  });

  it('filters wallet activities by status and instruction and exports escaped CSV and JSON', async () => {
    const user = userEvent.setup();
    const capturedBlobs: Blob[] = [];
    const originalCreateObjectURL = URL.createObjectURL;
    const originalRevokeObjectURL = URL.revokeObjectURL;

    Object.defineProperty(URL, 'createObjectURL', {
      configurable: true,
      writable: true,
      value: vi.fn((blob: Blob) => {
        capturedBlobs.push(blob);
        return `blob:activity-${capturedBlobs.length}`;
      }),
    });
    const revokeObjectUrlMock = vi.fn();
    Object.defineProperty(URL, 'revokeObjectURL', {
      configurable: true,
      writable: true,
      value: revokeObjectUrlMock,
    });
    const anchorClickSpy = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(() => {});

    try {
      const now = Date.now();
      mockWorkspaceState.activities = [
        {
          id: 'act-confirmed-royalty',
          instruction: 'settleRoyalty',
          status: 'confirmed',
          summary: 'Liquidação de 0,25 SOL confirmada.',
          signature: '5xJ2k9mNpQrStUvWxYz1234567890AbCdEfGhIjKlMnOpQrStUvWxYz1234567890',
          slot: 532_876_487,
          amountLamports: '250000000',
          timestamp: now - 10_000,
        },
        {
          id: 'act-pending-memo',
          instruction: 'anchorMemo',
          status: 'pending',
          summary: 'Aguardando confirmação do manifesto C2PA.',
          timestamp: now - 5_000,
        },
        {
          id: 'act-error-memo',
          instruction: 'anchorMemo',
          status: 'error',
          summary: '=HYPERLINK("https://evil.example","Detalhes")',
          errorMessage: 'RPC indisponível',
          timestamp: now - 2_000,
        },
      ];

      render(<ActivityFeedPanel />);

      // Initially all 3 activities are visible
      expect(screen.getByText('Liquidação de 0,25 SOL confirmada.')).toBeTruthy();
      expect(screen.getByText('Aguardando confirmação do manifesto C2PA.')).toBeTruthy();
      expect(screen.getByText('=HYPERLINK("https://evil.example","Detalhes")')).toBeTruthy();

      // Filter by status: Falhou (error)
      await user.click(screen.getByRole('button', { name: 'Falhou' }));
      expect(screen.queryByText('Liquidação de 0,25 SOL confirmada.')).toBeNull();
      expect(screen.queryByText('Aguardando confirmação do manifesto C2PA.')).toBeNull();
      expect(screen.getByText('=HYPERLINK("https://evil.example","Detalhes")')).toBeTruthy();

      // Filter by instruction: anchorMemo (still matches error item)
      const instructionSelect = screen.getByLabelText('Filtrar por operação');
      await user.selectOptions(instructionSelect, 'anchorMemo');
      expect(screen.getByText('=HYPERLINK("https://evil.example","Detalhes")')).toBeTruthy();

      // Export filtered CSV and JSON
      const exportCsvBtn = screen.getByRole('button', { name: 'Exportar atividades em CSV' });
      const exportJsonBtn = screen.getByRole('button', { name: 'Exportar atividades em JSON' });
      expect(exportCsvBtn.className).toContain('min-w-6');
      expect(exportCsvBtn.className).toContain('min-h-6');

      await user.click(exportCsvBtn);
      expect(anchorClickSpy).toHaveBeenCalledTimes(1);
      expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:activity-1');
      const csvText = await capturedBlobs[0].text();
      expect(csvText).toContain('id,instruction,status,summary,signature,slot,timestamp');
      expect(csvText).toContain('"\'=HYPERLINK(""https://evil.example"",""Detalhes"")"');
      expect(csvText).not.toContain('act-confirmed-royalty');

      await user.click(exportJsonBtn);
      expect(anchorClickSpy).toHaveBeenCalledTimes(2);
      expect(revokeObjectUrlMock).toHaveBeenCalledWith('blob:activity-2');
      const parsedJson = JSON.parse(await capturedBlobs[1].text()) as Array<{
        id: string;
        status: string;
        instruction: string;
      }>;
      expect(parsedJson).toHaveLength(1);
      expect(parsedJson[0].id).toBe('act-error-memo');
      expect(parsedJson[0].status).toBe('error');
      expect(parsedJson[0].instruction).toBe('anchorMemo');

      // Non-matching filter combination shows empty-filter state and disables export
      await user.selectOptions(instructionSelect, 'settleRoyalty');
      expect(
        screen.getByText('Nenhuma atividade corresponde aos filtros selecionados.'),
      ).toBeTruthy();
      expect((exportCsvBtn as HTMLButtonElement).disabled).toBe(true);
      expect((exportJsonBtn as HTMLButtonElement).disabled).toBe(true);

      // Reset filters restores all activities
      await user.click(screen.getByRole('button', { name: 'Limpar filtros' }));
      expect(screen.getByText('Liquidação de 0,25 SOL confirmada.')).toBeTruthy();
      expect(screen.getByText('Aguardando confirmação do manifesto C2PA.')).toBeTruthy();
      expect(screen.getByText('=HYPERLINK("https://evil.example","Detalhes")')).toBeTruthy();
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

  it('makes the scrollable role="log" container keyboard-focusable and uses high-contrast classes on selected filter pills', async () => {
    const user = userEvent.setup();
    render(<ActivityFeedPanel />);

    const logRegion = screen.getByRole('log', { name: 'Histórico de atividade da carteira' });
    expect(logRegion.tabIndex).toBe(0);
    expect(logRegion.className).toContain('overflow-y-auto');
    expect(logRegion.className).toContain('focus-visible:ring-2');

    logRegion.focus();
    expect(document.activeElement).toBe(logRegion);

    const allFilterBtn = screen.getByRole('button', { name: 'Todas' });
    const confirmedFilterBtn = screen.getByRole('button', { name: 'Confirmado' });

    expect(allFilterBtn.getAttribute('aria-pressed')).toBe('true');
    expect(allFilterBtn.className).toContain('bg-primary-container');
    expect(allFilterBtn.className).toContain('text-on-primary-container');
    expect(allFilterBtn.className).not.toContain('bg-tertiary/15');

    await user.click(confirmedFilterBtn);
    expect(confirmedFilterBtn.getAttribute('aria-pressed')).toBe('true');
    expect(confirmedFilterBtn.className).toContain('bg-primary-container');
    expect(confirmedFilterBtn.className).toContain('text-on-primary-container');
    expect(confirmedFilterBtn.className).not.toContain('bg-tertiary/15');
    expect(allFilterBtn.getAttribute('aria-pressed')).toBe('false');
  });
});
