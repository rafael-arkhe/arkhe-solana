// @vitest-environment jsdom

import { PublicKey } from '@solana/web3.js';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import RoyaltiesSolanaBlinks from './RoyaltiesSolanaBlinks';

const CHECKPOINT_AUTHORITY = new PublicKey(new Uint8Array(32).fill(5)).toBase58();
const OTHER_AUTHORITY = new PublicKey(new Uint8Array(32).fill(9)).toBase58();
const RECIPIENT_KEY = new PublicKey(new Uint8Array(32).fill(3)).toBase58();
const PAYER_KEY = new PublicKey(new Uint8Array(32).fill(2));
const RECORD_HASH = 'a1'.repeat(32);
const SETTLEMENT_ID = 'b2'.repeat(32);
const SIGNATURE_HEX = 'c3'.repeat(64);
const CURRENT_SLOT = 532_876_487;

const mockExecuteAnchorTransaction = vi.fn();
const mockSettleDemoRoyalty = vi.fn();

const mockWorkspaceState = {
  mode: 'live' as 'live' | 'demo',
  works: [
    {
      signature: 'sig-work-1',
      slot: 532_876_000,
      blockTime: 1_765_463_528,
      version: 'arkhe-memo-v1' as const,
      authority: RECIPIENT_KEY,
      recordHash: new Uint8Array(32).fill(0xa1),
      recordHashHex: RECORD_HASH,
      metadataUri: 'ipfs://obra-teste',
      title: 'Sinfonia Criptográfica #014',
    },
  ],
  activities: [],
  network: 'devnet' as const,
  networkOption: {
    id: 'devnet' as const,
    label: 'Solana Devnet',
    shortLabel: 'Devnet',
    endpoint: 'https://api.devnet.solana.com',
  },
  telemetry: {
    slot: CURRENT_SLOT,
    latencyMs: 278,
    status: 'online' as const,
    lastUpdated: Date.now(),
    error: null,
  },
  mmrCheckpoint: {
    pda: 'CheckpointPDA1111111111111111111111111111111',
    authority: CHECKPOINT_AUTHORITY,
    root: new Uint8Array(32).fill(1),
    rootHex: '01'.repeat(32),
    leafCount: 42n,
    updatedAtSlot: BigInt(CURRENT_SLOT),
    bump: 255,
  },
  programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
  isLoadingWorks: false,
  refreshWorks: vi.fn(),
  refreshTelemetry: vi.fn(),
  executeAnchorTransaction: mockExecuteAnchorTransaction,
  settleDemoRoyalty: mockSettleDemoRoyalty,
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => ({
    connected: true,
    publicKey: PAYER_KEY,
  }),
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

describe('RoyaltiesSolanaBlinks guided 3-step settlement stepper', () => {
  beforeEach(() => {
    mockWorkspaceState.mode = 'live';
    mockExecuteAnchorTransaction.mockReset();
    mockSettleDemoRoyalty.mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it('advances across all 3 steps without losing entered data and exposes Detalhes técnicos only on demand', async () => {
    const user = userEvent.setup();
    render(<RoyaltiesSolanaBlinks />);

    // Primary heading uses plain Portuguese without raw Anchor symbols
    const h1 = screen.getByRole('heading', { level: 1 });
    expect(h1.textContent).toBe('Liquidação de Royalties');
    expect(h1.textContent).not.toContain('settleRoyalty');

    // Step 1: Select work via quick-select and set amount
    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    const amountInput = screen.getByLabelText('Valor (SOL)') as HTMLInputElement;
    expect(amountInput.value).toBe('0.05');

    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
    expect(screen.getByTestId('settlement-step-2')).toBeTruthy();

    // Navigate back to Step 1 and verify entered data is preserved
    await user.click(screen.getByRole('button', { name: 'Voltar' }));
    expect((screen.getByLabelText(/Identificador da Obra/i) as HTMLInputElement).value).toBe(
      RECORD_HASH,
    );
    expect((screen.getByLabelText(/Destinatário do Royalty/i) as HTMLInputElement).value).toBe(
      RECIPIENT_KEY,
    );

    // Return to Step 2 and paste a valid voucher JSON
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
    const validVoucherJson = JSON.stringify({
      authority: CHECKPOINT_AUTHORITY,
      settlementId: SETTLEMENT_ID,
      expirySlot: CURRENT_SLOT + 142,
      signature: SIGNATURE_HEX,
    });

    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: { getData: () => validVoucherJson },
    });

    // Live verification rows show valid authority and 142 remaining slots
    expect(screen.getByText('Autoridade compatível com o checkpoint ativo')).toBeTruthy();
    expect(screen.getByText(/Validade confirmada · expira em 142 slots/i)).toBeTruthy();

    // Advance to Step 3
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-3')).toBeTruthy();

    // Technical details are collapsed by default (no raw Anchor symbols visible)
    expect(screen.queryByTestId('step3-technical-details')).toBeNull();
    expect(screen.getByRole('button', { name: 'Confirmar e Assinar Transferência' })).toBeTruthy();

    // Expanding Detalhes técnicos reveals settleRoyalty and lamports
    const techToggle = screen.getByRole('button', { name: 'Detalhes técnicos' });
    expect(techToggle.getAttribute('aria-expanded')).toBe('false');
    await user.click(techToggle);
    expect(techToggle.getAttribute('aria-expanded')).toBe('true');

    const techDetails = screen.getByTestId('step3-technical-details');
    expect(techDetails.textContent).toContain('settleRoyalty');
    expect(techDetails.textContent).toContain('50.000.000 lamports');
  });

  it('blocks Step 2 progression on malformed JSON, mismatched authority, and expired voucher', async () => {
    const user = userEvent.setup();
    render(<RoyaltiesSolanaBlinks />);

    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));

    // 1. Malformed JSON
    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: { getData: () => '{broken json' },
    });
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-2')).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toMatch(/malformado/i);

    // 2. Mismatched authority
    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: {
        getData: () =>
          JSON.stringify({
            authority: OTHER_AUTHORITY,
            settlementId: SETTLEMENT_ID,
            expirySlot: CURRENT_SLOT + 50,
            signature: SIGNATURE_HEX,
          }),
      },
    });
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-2')).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toMatch(/não corresponde ao checkpoint ativo/i);

    // 3. Expired slot
    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: {
        getData: () =>
          JSON.stringify({
            authority: CHECKPOINT_AUTHORITY,
            settlementId: SETTLEMENT_ID,
            expirySlot: CURRENT_SLOT - 10,
            signature: SIGNATURE_HEX,
          }),
      },
    });
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-2')).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toMatch(/expirado/i);

    // 4. Manual override fixes expirySlot and allows progression
    await user.click(screen.getByRole('button', { name: 'Ajustar campos manuais' }));
    for (const id of [
      'voucher-authority',
      'voucher-expiry-slot',
      'voucher-settlement-id',
      'voucher-signature',
    ]) {
      const input = document.getElementById(id);
      expect(input, `Expected input#${id} to render`).not.toBeNull();
      expect(document.querySelector(`label[for="${id}"]`)).not.toBeNull();
      expect(input?.className).toContain('focus:ring-2');
      expect(input?.className).toContain('focus:ring-primary');
      expect(input?.className).toContain('border-outline-interactive');
    }
    const expiryInput = screen.getByLabelText('Slot de expiração');
    await user.clear(expiryInput);
    await user.type(expiryInput, String(CURRENT_SLOT + 25));

    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-3')).toBeTruthy();
  });
});
