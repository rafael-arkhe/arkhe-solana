// @vitest-environment jsdom

import { PublicKey } from '@solana/web3.js';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { parseSignedVoucherJson } from '../solana/voucherParser';
import ProvenanceWormgraph from './ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from './RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from './WorkRegistrationC2Pa';

const VALID_AUTHORITY = new PublicKey(new Uint8Array(32).fill(9)).toBase58();
const CHECKPOINT_AUTHORITY = new PublicKey(new Uint8Array(32).fill(3)).toBase58();
const VALID_SETTLEMENT_ID = 'ab'.repeat(32);
const VALID_SIGNATURE = 'cd'.repeat(64);
const VALID_VOUCHER_JSON = JSON.stringify({
  authority: VALID_AUTHORITY,
  settlementId: VALID_SETTLEMENT_ID,
  expirySlot: 295_000_123,
  signature: VALID_SIGNATURE,
});

const mockWorkspaceState = {
  mode: 'live' as 'live' | 'demo',
  works: [],
  activities: [],
  network: 'devnet' as const,
  networkOption: {
    id: 'devnet' as const,
    label: 'Solana Devnet',
    shortLabel: 'Devnet',
    endpoint: 'https://api.devnet.solana.com',
  },
  telemetry: {
    status: 'online' as const,
    slot: 295_000_000,
    latencyMs: 38,
    lastUpdated: Date.now(),
    error: null,
  },
  mmrCheckpoint: {
    pda: CHECKPOINT_AUTHORITY,
    authority: CHECKPOINT_AUTHORITY,
    root: new Uint8Array(32).fill(1),
    rootHex: '01'.repeat(32),
    leafCount: 12n,
    updatedAtSlot: 294_999_999n,
    bump: 255,
  } as {
    pda: string;
    authority: string;
    root: Uint8Array;
    rootHex: string;
    leafCount: bigint;
    updatedAtSlot: bigint;
    bump: number;
  } | null,
  isLoadingCheckpoint: false,
  isLoadingWorks: false,
  worksError: null,
  balanceSol: 1.5,
  programId: CHECKPOINT_AUTHORITY,
  setMode: vi.fn(),
  setNetwork: vi.fn(),
  refreshWorks: vi.fn(),
  refreshTelemetry: vi.fn(),
  refreshMmrCheckpoint: vi.fn(),
  executeAnchorTransaction: vi
    .fn()
    .mockResolvedValue({ signature: 'tx-sig-123', slot: 295_000_001 }),
  registerDemoWork: vi.fn(),
  settleDemoRoyalty: vi.fn(),
  resetDemoWorkspace: vi.fn(),
  clearActivities: vi.fn(),
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: true,
    publicKey: new PublicKey(new Uint8Array(32).fill(5)),
  }),
  useConnection: () => ({
    connection: {},
  }),
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  useWalletModal: () => ({
    setVisible: vi.fn(),
  }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

describe('parseSignedVoucherJson strict client validation', () => {
  it('accepts valid JSON vouchers and normalizes hex fields', () => {
    const result = parseSignedVoucherJson(VALID_VOUCHER_JSON);
    expect(result.valid).toBe(true);
    if (result.valid) {
      expect(result.data.authority.toBase58()).toBe(VALID_AUTHORITY);
      expect(result.data.settlementId.length).toBe(32);
      expect(result.data.expirySlot).toBe(295_000_123n);
      expect(result.data.signature.length).toBe(64);
    }
  });

  it('rejects malformed JSON and invalid public key, settlementId, expirySlot, or signature', () => {
    expect(parseSignedVoucherJson('{not-json').valid).toBe(false);
    expect(
      parseSignedVoucherJson(
        JSON.stringify({
          authority: 'not-a-valid-pubkey',
          settlementId: VALID_SETTLEMENT_ID,
          expirySlot: 100,
          signature: VALID_SIGNATURE,
        }),
      ).valid,
    ).toBe(false);
    expect(
      parseSignedVoucherJson(
        JSON.stringify({
          authority: VALID_AUTHORITY,
          settlementId: 'abcd',
          expirySlot: 100,
          signature: VALID_SIGNATURE,
        }),
      ).valid,
    ).toBe(false);
    expect(
      parseSignedVoucherJson(
        JSON.stringify({
          authority: VALID_AUTHORITY,
          settlementId: VALID_SETTLEMENT_ID,
          expirySlot: 'abc',
          signature: VALID_SIGNATURE,
        }),
      ).valid,
    ).toBe(false);
    expect(
      parseSignedVoucherJson(
        JSON.stringify({
          authority: VALID_AUTHORITY,
          settlementId: VALID_SETTLEMENT_ID,
          expirySlot: 100,
          signature: '1234',
        }),
      ).valid,
    ).toBe(false);
  });
});

describe('RoyaltiesSolanaBlinks voucher import, auto-fill, and manual disclosure', () => {
  beforeEach(() => {
    mockWorkspaceState.mode = 'live';
    mockWorkspaceState.mmrCheckpoint = {
      pda: CHECKPOINT_AUTHORITY,
      authority: CHECKPOINT_AUTHORITY,
      root: new Uint8Array(32).fill(1),
      rootHex: '01'.repeat(32),
      leafCount: 12n,
      updatedAtSlot: 294_999_999n,
      bump: 255,
    };
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it('pre-fills checkpoint authority from mmrCheckpoint and keeps manual fields collapsed initially', async () => {
    const user = userEvent.setup();
    render(
      <MemoryRouter>
        <RoyaltiesSolanaBlinks />
      </MemoryRouter>,
    );

    expect(screen.getByText(/Autoridade do checkpoint preenchida automaticamente/i)).toBeTruthy();
    expect(screen.queryByLabelText(/Autoridade do Checkpoint/i)).toBeNull();

    const submitBtn = screen.getByRole('button', { name: /Assinar e Transferir Royalties/i });
    expect((submitBtn as HTMLButtonElement).disabled).toBe(true);

    await user.click(screen.getByRole('button', { name: /Editar campos manuais/i }));
    const authorityInput = screen.getByLabelText(/Autoridade do Checkpoint/i) as HTMLInputElement;
    expect(authorityInput.value).toBe(CHECKPOINT_AUTHORITY);
  });

  it('imports a valid voucher via JSON paste, shows verified summary card, enables submission, and reflects values in manual fields', async () => {
    const user = userEvent.setup();
    render(
      <MemoryRouter>
        <RoyaltiesSolanaBlinks />
      </MemoryRouter>,
    );

    const dropzone = screen.getByTestId('voucher-dropzone');
    fireEvent.paste(dropzone, {
      clipboardData: {
        getData: () => VALID_VOUCHER_JSON,
      },
    });

    await waitFor(() => {
      expect(screen.getByText(/Voucher verificado/i)).toBeTruthy();
    });

    const submitBtn = screen.getByRole('button', {
      name: /Assinar e Transferir Royalties/i,
    }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(false);

    // Open manual disclosure and verify all 4 imported fields are populated
    await user.click(screen.getByRole('button', { name: /Editar campos manuais/i }));
    expect((screen.getByLabelText(/Autoridade do Checkpoint/i) as HTMLInputElement).value).toBe(
      VALID_AUTHORITY,
    );
    expect((screen.getByLabelText(/Slot de Expiração/i) as HTMLInputElement).value).toBe(
      '295000123',
    );
    expect((screen.getByLabelText(/ID da Liquidação/i) as HTMLInputElement).value).toBe(
      VALID_SETTLEMENT_ID,
    );
    expect((screen.getByLabelText(/Assinatura Ed25519/i) as HTMLInputElement).value).toBe(
      VALID_SIGNATURE,
    );
  });

  it('imports a valid voucher from a .json file upload and rejects invalid JSON payloads', async () => {
    render(
      <MemoryRouter>
        <RoyaltiesSolanaBlinks />
      </MemoryRouter>,
    );

    const fileInput = screen.getByLabelText(
      /Selecionar arquivo JSON do voucher/i,
    ) as HTMLInputElement;

    const badFile = new File(['{"authority":"bad"}'], 'bad.json', { type: 'application/json' });
    Object.defineProperty(badFile, 'text', {
      value: () => Promise.resolve('{"authority":"bad"}'),
    });
    fireEvent.change(fileInput, { target: { files: [badFile] } });

    await waitFor(() => {
      expect(screen.getByRole('alert')).toBeTruthy();
    });

    const submitBtn = screen.getByRole('button', {
      name: /Assinar e Transferir Royalties/i,
    }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    const goodFile = new File([VALID_VOUCHER_JSON], 'voucher.json', { type: 'application/json' });
    Object.defineProperty(goodFile, 'text', {
      value: () => Promise.resolve(VALID_VOUCHER_JSON),
    });
    fireEvent.change(fileInput, { target: { files: [goodFile] } });

    await waitFor(() => {
      expect(screen.getByText(/Voucher verificado \(voucher\.json\)/i)).toBeTruthy();
    });
    expect(submitBtn.disabled).toBe(false);
  });

  it('renders plain Portuguese copy with zero raw Anchor or PDA jargon across royalties, registration, wormgraph, and activity panel', () => {
    const { container } = render(
      <MemoryRouter>
        <div>
          <RoyaltiesSolanaBlinks />
          <WorkRegistrationC2Pa />
          <ProvenanceWormgraph />
          <ActivityFeedPanel />
        </div>
      </MemoryRouter>,
    );

    const text = container.textContent ?? '';
    const forbidden = [
      'settleRoyalty',
      'CPI do System Program',
      'arkhe_verify',
      'RoyaltySettledEvent',
      'u64 lamports',
      'MmrRootCheckpoint PDA',
      'Work PDA (anchor_record)',
      'rent PDA',
    ];

    for (const term of forbidden) {
      expect(text).not.toContain(term);
    }
  });
});
