// @vitest-environment jsdom

import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ActivityFeedPanel } from './ActivityFeedPanel';

const mockWorkspaceState = {
  mode: 'live' as 'live' | 'demo',
  activities: [
    {
      id: 'act-1',
      instruction: 'settleRoyalty' as const,
      status: 'confirmed' as const,
      summary: 'Liquidação de 0,05 SOL para 3xK9...a1b2',
      signature: '5xJ2k9mNpQrStUvWxYz1234567890AbCdEfGhIjKlMnOpQrStUvWxYz1234567890',
      slot: 532_876_487,
      amountLamports: '50000000',
      timestamp: Date.now() - 10_000,
    },
  ],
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
};

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

describe('ActivityFeedPanel copy catalog and Detalhes técnicos toggle', () => {
  beforeEach(() => {
    mockWorkspaceState.mode = 'live';
  });

  afterEach(() => {
    cleanup();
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

  it('exposes sr-only demo text, semantic warning icon token, and role="img" on PauseCircle in demo mode', () => {
    mockWorkspaceState.mode = 'demo';
    const { container } = render(<ActivityFeedPanel />);

    // Demo indicator dot is decorative and paired with sr-only text
    const srOnlyDemoText = screen.getByText('Modo Demo Offline');
    expect(srOnlyDemoText.className).toContain('sr-only');
    const decorativeDot = container.querySelector('span.bg-solana-warning[aria-hidden="true"]');
    expect(decorativeDot).toBeTruthy();

    // Demo Zap icon uses text-solana-warning instead of raw text-amber-300
    expect(container.innerHTML).toContain('text-solana-warning');
    expect(container.innerHTML).not.toContain('text-amber-300');

    // PauseCircle SVG carries role="img" with its accessible label
    const pausedIcon = screen.getByRole('img', { name: 'RPC pausado' });
    expect(pausedIcon.tagName.toLowerCase()).toBe('svg');
  });
});
