import { renderToStaticMarkup } from 'react-dom/server';
import { MemoryRouter } from 'react-router-dom';
import { describe, expect, it, vi } from 'vitest';
import { getNetworkOptions } from '../solana/config';
import { IconActionButton, IconActionLink } from './IconAction';
import { NetworkListbox } from './NetworkListbox';
import { resolveListboxKeyAction, resolveTriggerKeyAction } from './networkListboxKeyboard';

const mockUseWallet = vi.fn();
const mockUseSolanaWorkspace = vi.fn();

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => mockUseWallet(),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  WalletMultiButton: ({ className }: { className?: string }) => (
    <button type="button" className={className}>
      Conectar Carteira
    </button>
  ),
  useWalletModal: () => ({ setVisible: vi.fn() }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockUseSolanaWorkspace(),
}));

import CreatorDashboard from '../pages/CreatorDashboard';
import { AppShell } from './AppShell';

const NETWORK_OPTIONS = Object.values(getNetworkOptions());

function setupMockWorkspace(overrides: Record<string, unknown> = {}) {
  mockUseWallet.mockReturnValue({
    connected: false,
    publicKey: null,
  });

  mockUseSolanaWorkspace.mockReturnValue({
    mode: 'live',
    network: 'devnet',
    networkOption: NETWORK_OPTIONS[0],
    setNetwork: vi.fn(),
    telemetry: {
      status: 'online',
      slot: 123456,
      latencyMs: 42,
    },
    balanceSol: null,
    works: [
      {
        signature: '5abc1234567890signature1234567890abcdef',
        recordHashHex: 'a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2',
        title: 'Obra Ancorada On-Chain',
        version: 'v1',
        isDemo: false,
      },
    ],
    isLoadingWorks: false,
    worksError: null,
    refreshWorks: vi.fn(),
    programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
    getDemoProofForWork: vi.fn(() => null),
    getRecordExplorerUrl: ({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
      isDemo ? null : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
    activities: [],
    isLoadingActivities: false,
    activitiesError: null,
    refreshActivities: vi.fn(),
    ...overrides,
  });
}

describe('AppShell accessibility landmarks and controls', () => {
  it('renders a Portuguese skip link as the first anchor targeting #main-content and sets tabIndex=-1 on main', () => {
    setupMockWorkspace();
    const html = renderToStaticMarkup(
      <MemoryRouter initialEntries={['/creator']}>
        <AppShell />
      </MemoryRouter>,
    );

    const skipLinkIndex = html.indexOf('href="#main-content"');
    const headerIndex = html.indexOf('<header');
    expect(skipLinkIndex).toBeGreaterThan(-1);
    expect(headerIndex).toBeGreaterThan(skipLinkIndex);
    expect(html).toContain('Pular para o conteúdo principal');
    expect(html).toMatch(/<main[^>]*id="main-content"[^>]*tabindex="-1"/);
  });

  it('links mobile toggle aria-expanded and aria-controls to #mobile-nav-drawer', () => {
    setupMockWorkspace();
    const closedHtml = renderToStaticMarkup(
      <MemoryRouter initialEntries={['/creator']}>
        <AppShell defaultMobileNavOpen={false} />
      </MemoryRouter>,
    );

    expect(closedHtml).toContain('aria-expanded="false"');
    expect(closedHtml).toContain('aria-controls="mobile-nav-drawer"');
    expect(closedHtml).toContain('aria-label="Abrir menu de navegação"');
    expect(closedHtml).not.toContain('id="mobile-nav-drawer"');

    const openHtml = renderToStaticMarkup(
      <MemoryRouter initialEntries={['/creator']}>
        <AppShell defaultMobileNavOpen={true} />
      </MemoryRouter>,
    );

    expect(openHtml).toContain('aria-expanded="true"');
    expect(openHtml).toContain('aria-controls="mobile-nav-drawer"');
    expect(openHtml).toContain('aria-label="Fechar menu de navegação"');
    expect(openHtml).toMatch(/<nav[^>]*id="mobile-nav-drawer"[^>]*aria-label="Navegação Mobile"/);
  });
});

describe('NetworkListbox ARIA semantics and keyboard navigation', () => {
  it('binds aria-controls on trigger to the open listbox id and exposes aria-selected on options', () => {
    const html = renderToStaticMarkup(
      <NetworkListbox
        network="devnet"
        networkOption={NETWORK_OPTIONS[0]}
        options={NETWORK_OPTIONS}
        statusDotClass="bg-secondary-fixed"
        slotLabel="Slot 123,456"
        latencyMs={42}
        onSelect={vi.fn()}
        defaultOpen={true}
      />,
    );

    expect(html).toContain('aria-haspopup="listbox"');
    expect(html).toContain('aria-expanded="true"');

    const controlsMatch = html.match(/aria-controls="([^"]+)"/);
    expect(controlsMatch).not.toBeNull();
    const listboxId = controlsMatch![1];
    expect(html).toContain(`id="${listboxId}" role="listbox"`);
    expect(html).toContain('role="option" aria-selected="true"');
    expect(html).toContain('role="option" aria-selected="false"');
  });

  it('supports ArrowDown, ArrowUp, Home, End, Enter, Space, Escape, and Tab keyboard transitions', () => {
    expect(resolveTriggerKeyAction('ArrowDown', 1, 2)).toEqual({ type: 'open', focusIndex: 1 });
    expect(resolveTriggerKeyAction('ArrowUp', 0, 2)).toEqual({ type: 'open', focusIndex: 0 });
    expect(resolveTriggerKeyAction('Home', 1, 2)).toEqual({ type: 'open', focusIndex: 0 });
    expect(resolveTriggerKeyAction('End', 0, 2)).toEqual({ type: 'open', focusIndex: 1 });

    expect(resolveListboxKeyAction('ArrowDown', 0, 2)).toEqual({ type: 'move', nextIndex: 1 });
    expect(resolveListboxKeyAction('ArrowDown', 1, 2)).toEqual({ type: 'move', nextIndex: 0 });
    expect(resolveListboxKeyAction('ArrowUp', 0, 2)).toEqual({ type: 'move', nextIndex: 1 });
    expect(resolveListboxKeyAction('Home', 1, 2)).toEqual({ type: 'move', nextIndex: 0 });
    expect(resolveListboxKeyAction('End', 0, 2)).toEqual({ type: 'move', nextIndex: 1 });

    expect(resolveListboxKeyAction('Enter', 1, 2)).toEqual({
      type: 'select',
      index: 1,
      restoreFocus: true,
    });
    expect(resolveListboxKeyAction(' ', 0, 2)).toEqual({
      type: 'select',
      index: 0,
      restoreFocus: true,
    });
    expect(resolveListboxKeyAction('Escape', 0, 2)).toEqual({
      type: 'close',
      restoreFocus: true,
    });
    expect(resolveListboxKeyAction('Tab', 0, 2)).toEqual({
      type: 'close',
      restoreFocus: false,
    });
  });
});

describe('IconAction primitives and CreatorDashboard integration', () => {
  it('enforces minimum 24x24 target size utilities and explicit aria-label on IconActionButton and IconActionLink', () => {
    const buttonHtml = renderToStaticMarkup(
      <IconActionButton aria-label="Copiar hash BLAKE3">
        <span aria-hidden="true" />
      </IconActionButton>,
    );
    expect(buttonHtml).toContain('aria-label="Copiar hash BLAKE3"');
    expect(buttonHtml).toContain('min-w-6 min-h-6 p-1.5');
    expect(buttonHtml).toContain('type="button"');

    const linkHtml = renderToStaticMarkup(
      <IconActionLink
        href="https://explorer.solana.com/tx/abc?cluster=devnet"
        aria-label="Abrir transação no Solana Explorer"
      >
        <span aria-hidden="true" />
      </IconActionLink>,
    );
    expect(linkHtml).toContain('aria-label="Abrir transação no Solana Explorer"');
    expect(linkHtml).toContain('min-w-6 min-h-6 p-1.5');
    expect(linkHtml).toContain('href="https://explorer.solana.com/tx/abc?cluster=devnet"');
  });

  it('renders accessible icon actions and a polite aria-live status region in CreatorDashboard', () => {
    setupMockWorkspace();
    const html = renderToStaticMarkup(
      <MemoryRouter>
        <CreatorDashboard />
      </MemoryRouter>,
    );

    expect(html).toContain('aria-label="Copiar hash BLAKE3"');
    expect(html).toContain('aria-label="Copiar assinatura da transação"');
    expect(html).toContain('aria-label="Abrir transação no Solana Explorer"');
    expect(html).toContain('min-w-6 min-h-6 p-1.5');
    expect(html).toMatch(/role="status"[^>]*aria-live="polite"/);
  });
});
