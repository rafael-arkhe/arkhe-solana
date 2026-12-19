// @vitest-environment jsdom

import { PublicKey, Transaction } from '@solana/web3.js';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as anchorClient from '../anchor/client';
import { bytesToHex } from '../solana/config';
import RoyaltiesSolanaBlinks from './RoyaltiesSolanaBlinks';
import {
  buildRoyaltyDeepLink,
  buildSolanaBlinkUrl,
  parseRoyaltyDeepLink,
} from './royalties/royaltyDeepLink';

vi.mock('../anchor/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../anchor/client')>();
  return {
    ...actual,
    buildSettleRoyaltyTx: vi.fn(async () => ({
      transaction: new Transaction(),
    })),
  };
});

const CHECKPOINT_AUTHORITY = new PublicKey(new Uint8Array(32).fill(5)).toBase58();
const OTHER_AUTHORITY = new PublicKey(new Uint8Array(32).fill(9)).toBase58();
const RECIPIENT_KEY = new PublicKey(new Uint8Array(32).fill(3)).toBase58();
const PAYER_KEY = new PublicKey(new Uint8Array(32).fill(2));
const RECORD_HASH = 'a1'.repeat(32);
const SETTLEMENT_ID = 'b2'.repeat(32);
const SIGNATURE_HEX = 'c3'.repeat(64);
const CURRENT_SLOT = 532_876_487;

const mockExecuteAnchorTransaction = vi.fn();
const mockPreviewTransaction = vi.fn();
const mockSettleDemoRoyalty = vi.fn();
const mockGetRecordExplorerUrl = vi.fn(
  ({ signature, isDemo }: { signature: string; isDemo?: boolean }) =>
    isDemo ? null : `https://explorer.solana.com/tx/${signature}?cluster=devnet`,
);

const DEFAULT_MMR_CHECKPOINT = {
  pda: 'CheckpointPDA1111111111111111111111111111111',
  authority: CHECKPOINT_AUTHORITY,
  root: new Uint8Array(32).fill(1),
  rootHex: '01'.repeat(32),
  leafCount: 42n,
  updatedAtSlot: BigInt(CURRENT_SLOT),
  bump: 255,
};

const mockWorkspaceState: {
  mode: 'live' | 'demo';
  works: Array<{
    signature: string;
    slot: number;
    blockTime: number;
    version: 'arkhe-memo-v1';
    authority: string;
    recordHash: Uint8Array;
    recordHashHex: string;
    metadataUri: string;
    title: string;
  }>;
  activities: never[];
  network: 'devnet';
  networkOption: {
    id: 'devnet';
    label: string;
    shortLabel: string;
    endpoint: string;
  };
  telemetry: {
    slot: number;
    latencyMs: number;
    status: 'online';
    lastUpdated: number;
    error: null;
  };
  mmrCheckpoint: typeof DEFAULT_MMR_CHECKPOINT | null;
  programId: string;
  balanceSol: number | null;
  isLoadingWorks: boolean;
  refreshWorks: ReturnType<typeof vi.fn>;
  refreshTelemetry: ReturnType<typeof vi.fn>;
  getRecordExplorerUrl: ReturnType<typeof vi.fn>;
  executeAnchorTransaction: ReturnType<typeof vi.fn>;
  previewTransaction?: ReturnType<typeof vi.fn>;
  settleDemoRoyalty: ReturnType<typeof vi.fn>;
} = {
  mode: 'live',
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
  mmrCheckpoint: DEFAULT_MMR_CHECKPOINT,
  programId: '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY',
  balanceSol: null,
  isLoadingWorks: false,
  refreshWorks: vi.fn(),
  refreshTelemetry: vi.fn(),
  getRecordExplorerUrl: mockGetRecordExplorerUrl,
  executeAnchorTransaction: mockExecuteAnchorTransaction,
  previewTransaction: undefined,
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
    mockWorkspaceState.mmrCheckpoint = DEFAULT_MMR_CHECKPOINT;
    mockWorkspaceState.balanceSol = null;
    mockWorkspaceState.previewTransaction = undefined;
    mockExecuteAnchorTransaction.mockReset();
    mockPreviewTransaction.mockReset();
    mockSettleDemoRoyalty.mockReset();
    mockGetRecordExplorerUrl.mockClear();
    vi.mocked(anchorClient.buildSettleRoyaltyTx).mockClear();
  });

  afterEach(() => {
    cleanup();
    window.history.pushState({}, '', '/');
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
    const expiryInput = screen.getByLabelText('Slot de expiração');
    await user.clear(expiryInput);
    await user.type(expiryInput, String(CURRENT_SLOT + 25));

    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-3')).toBeTruthy();
  });

  it('provides a single keyboard focus stop on Step 2 FileDropzone, polite live verification status, and high-contrast stepper/warning tokens', async () => {
    const user = userEvent.setup();
    const { container } = render(<RoyaltiesSolanaBlinks />);

    // Inactive stepper buttons keep full opacity and use text-on-surface-variant subtitles
    const stepperButtons = container.querySelectorAll('nav ol button');
    expect(stepperButtons.length).toBe(3);
    for (const btn of stepperButtons) {
      expect(btn.className).not.toContain('opacity-70');
    }
    const step2Button = screen.getByRole('button', { name: /2\. Voucher/i });
    expect(step2Button.innerHTML).not.toContain('text-outline');
    expect(step2Button.innerHTML).toContain('text-on-surface-variant');

    // Advance to Step 2
    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));

    // FileDropzone wraps #voucher-file-upload in a focus-within label and places Colar outside the label
    const dropzone = screen.getByTestId('voucher-dropzone');
    const fileInput = dropzone.querySelector<HTMLInputElement>('#voucher-file-upload');
    const dropzoneLabel = dropzone.querySelector('label[for="voucher-file-upload"]');
    const pasteButton = screen.getByRole('button', { name: 'Colar' });

    expect(fileInput).toBeTruthy();
    expect(dropzoneLabel).toBeTruthy();
    expect(dropzoneLabel?.className).toContain('focus-within:ring-2');
    expect(dropzoneLabel?.contains(fileInput!)).toBe(true);
    expect(dropzoneLabel?.contains(pasteButton)).toBe(false);
    // No duplicate upload <button> inside the dropzone
    expect(screen.queryByRole('button', { name: 'Carregar JSON' })).toBeNull();

    // Tabbing from the file input moves directly to the Colar button
    fileInput!.focus();
    expect(document.activeElement).toBe(fileInput);
    await user.tab();
    expect(document.activeElement).toBe(pasteButton);

    // Verification status box is a polite StatusBanner live region
    const statusRegion = screen.getByTestId('voucher-verification-status');
    expect(statusRegion.getAttribute('role')).toBe('status');
    expect(statusRegion.getAttribute('aria-live')).toBe('polite');
    expect(statusRegion.getAttribute('aria-atomic')).toBe('true');

    // Unverified authority uses text-solana-warning (not hardcoded text-amber-300)
    cleanup();
    mockWorkspaceState.mmrCheckpoint = null;
    render(<RoyaltiesSolanaBlinks />);
    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: {
        getData: () =>
          JSON.stringify({
            authority: CHECKPOINT_AUTHORITY,
            settlementId: SETTLEMENT_ID,
            expirySlot: CURRENT_SLOT + 100,
            signature: SIGNATURE_HEX,
          }),
      },
    });
    const unverifiedRow = screen.getByText(/Checkpoint ativo indisponível/i).closest('div');
    expect(unverifiedRow?.className).toContain('text-solana-warning');
    expect(unverifiedRow?.className).not.toContain('text-amber-300');
  });

  it('syncs recipientInput to the selected work authority whenever switching works on Step 1', async () => {
    const secondRecipient = OTHER_AUTHORITY;
    const secondRecordHash = 'd4'.repeat(32);
    const originalWorks = [...mockWorkspaceState.works];
    mockWorkspaceState.works = [
      ...originalWorks,
      {
        signature: 'sig-work-2',
        slot: 532_876_100,
        blockTime: 1_765_463_600,
        version: 'arkhe-memo-v1' as const,
        authority: secondRecipient,
        recordHash: new Uint8Array(32).fill(0xd4),
        recordHashHex: secondRecordHash,
        metadataUri: 'ipfs://obra-teste-2',
        title: 'Partitura Quântica #015',
      },
    ];

    try {
      const user = userEvent.setup();
      render(<RoyaltiesSolanaBlinks />);

      await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
      expect((screen.getByLabelText(/Identificador da Obra/i) as HTMLInputElement).value).toBe(
        RECORD_HASH,
      );
      expect((screen.getByLabelText(/Destinatário do Royalty/i) as HTMLInputElement).value).toBe(
        RECIPIENT_KEY,
      );

      await user.click(screen.getByRole('button', { name: 'Partitura Quântica #015' }));
      expect((screen.getByLabelText(/Identificador da Obra/i) as HTMLInputElement).value).toBe(
        secondRecordHash,
      );
      expect((screen.getByLabelText(/Destinatário do Royalty/i) as HTMLInputElement).value).toBe(
        secondRecipient,
      );
    } finally {
      mockWorkspaceState.works = originalWorks;
    }
  });

  it('clears lastSig when navigating back from Step 3 or editing Step 1 inputs in Demo mode', async () => {
    mockWorkspaceState.mode = 'demo';
    mockSettleDemoRoyalty.mockReturnValue({ signature: 'demo-royalty-sig-1' });

    const user = userEvent.setup();
    render(<RoyaltiesSolanaBlinks />);

    // Complete a Demo settlement on Step 3 so the green confirmation banner is visible
    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    await user.click(screen.getByRole('button', { name: 'Simular Liquidação Local (Demo)' }));
    expect(screen.getByText('demo-royalty-sig-1')).toBeTruthy();

    // Navigate back from Step 3 -> Step 2 -> Step 3: stale banner must be cleared
    await user.click(screen.getByRole('button', { name: 'Voltar' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.queryByText('demo-royalty-sig-1')).toBeNull();

    // Submit again, then jump to Step 1, edit amountSol, and return to Step 3
    mockSettleDemoRoyalty.mockReturnValue({ signature: 'demo-royalty-sig-2' });
    await user.click(screen.getByRole('button', { name: 'Simular Liquidação Local (Demo)' }));
    expect(screen.getByText('demo-royalty-sig-2')).toBeTruthy();

    await user.click(screen.getByRole('button', { name: /1\. Obra e Valor/i }));
    const amountInput = screen.getByLabelText('Valor (SOL)');
    await user.clear(amountInput);
    await user.type(amountInput, '0.15');
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.queryByText('demo-royalty-sig-2')).toBeNull();
  });

  it('invalidates the settlement success banner when Step 1 or Step 2 inputs change after Live submission', async () => {
    mockExecuteAnchorTransaction.mockImplementation(
      async (opts: { onConfirmed?: (sig: string) => void }) => {
        opts.onConfirmed?.('settled-sig-123456');
        return 'settled-sig-123456';
      },
    );

    const user = userEvent.setup();
    render(<RoyaltiesSolanaBlinks />);

    // Complete Step 1 -> Step 2 -> Step 3 and submit
    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));

    const validVoucherJson = JSON.stringify({
      authority: CHECKPOINT_AUTHORITY,
      settlementId: SETTLEMENT_ID,
      expirySlot: CURRENT_SLOT + 142,
      signature: SIGNATURE_HEX,
      inclusionProof: 'aa'.repeat(32),
    });
    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: { getData: () => validVoucherJson },
    });

    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    await user.click(screen.getByRole('button', { name: 'Confirmar e Assinar Transferência' }));

    expect(screen.getByText('settled-sig-123456')).toBeTruthy();

    // Step back to Step 1 and modify amountSol -> banner must be hidden on Step 3
    await user.click(screen.getByRole('button', { name: /1\. Obra e Valor/i }));
    const amountInput = screen.getByLabelText('Valor (SOL)');
    await user.clear(amountInput);
    await user.type(amountInput, '0.10');
    await user.click(screen.getByRole('button', { name: /3\. Revisar e Assinar/i }));
    expect(screen.queryByText('settled-sig-123456')).toBeNull();

    // Re-submit with new amount, then edit a Step 2 voucher field -> banner must hide again
    await user.click(screen.getByRole('button', { name: 'Confirmar e Assinar Transferência' }));
    expect(screen.getByText('settled-sig-123456')).toBeTruthy();

    await user.click(screen.getByRole('button', { name: /2\. Voucher/i }));
    await user.click(screen.getByRole('button', { name: 'Ajustar campos manuais' }));
    const expiryInput = screen.getByLabelText('Slot de expiração');
    await user.clear(expiryInput);
    await user.type(expiryInput, String(CURRENT_SLOT + 200));
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));

    expect(screen.queryByText('settled-sig-123456')).toBeNull();
  });

  it('renders WCAG AA semantic tokens on active and completed settlement step badges', async () => {
    const user = userEvent.setup();
    render(<RoyaltiesSolanaBlinks />);

    const step1Button = screen.getByRole('button', { name: /1\. Obra e Valor/i });
    const step1Badge = step1Button.querySelector('span');
    expect(step1Badge).not.toBeNull();
    expect(step1Button.getAttribute('aria-current')).toBe('step');
    expect(step1Badge?.className).toContain('bg-primary');
    expect(step1Badge?.className).toContain('border-primary');
    expect(step1Badge?.className).toContain('text-on-primary');
    expect(step1Badge?.className).not.toContain('bg-[#7c3aed]/20');
    expect(step1Badge?.className).not.toContain('border-[#7c3aed]');

    // Advance to Step 2 so Step 1 becomes completed and Step 2 becomes active
    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));

    const completedStep1Badge = screen
      .getByRole('button', { name: /1\. Obra e Valor/i })
      .querySelector('span');
    expect(completedStep1Badge?.className).toContain('bg-secondary-container');
    expect(completedStep1Badge?.className).toContain('border-secondary-fixed');
    expect(completedStep1Badge?.className).toContain('text-on-secondary-container');
    expect(completedStep1Badge?.className).not.toContain('bg-secondary-fixed/15');
    expect(completedStep1Badge?.className).not.toContain('border-secondary-fixed/40');

    const activeStep2Button = screen.getByRole('button', { name: /2\. Voucher/i });
    const activeStep2Badge = activeStep2Button.querySelector('span');
    expect(activeStep2Button.getAttribute('aria-current')).toBe('step');
    expect(activeStep2Badge?.className).toContain('bg-primary');
    expect(activeStep2Badge?.className).toContain('border-primary');
    expect(activeStep2Badge?.className).toContain('text-on-primary');
    expect(activeStep2Badge?.className).not.toContain('bg-[#7c3aed]/20');
  });

  it('uses_mmr_proof_builder_when_proof_hex_present', async () => {
    const expectedSibling = new Uint8Array(32).fill(0x21);
    const expectedLeftPeak = new Uint8Array(32).fill(0x31);
    const encodedProof = anchorClient.encodeMmrInclusionProofArgs({
      leafIndex: 1n,
      totalLeaves: 4n,
      siblings: [expectedSibling],
      leftPeaks: [expectedLeftPeak],
      rightPeaks: [],
    });
    const proofHex = bytesToHex(encodedProof);

    const fakeTx = new Transaction();
    const buildDirectSpy = vi.spyOn(anchorClient, 'buildSettleRoyaltyTx');
    const buildMmrSpy = vi
      .spyOn(anchorClient, 'buildSettleRoyaltyWithMmrProofTx')
      .mockResolvedValue({
        transaction: fakeTx,
        checkpointPda: PAYER_KEY,
        workPda: PAYER_KEY,
        receiptPda: PAYER_KEY,
        receiptBump: 255,
        voucherMessage: new Uint8Array(161),
      });

    let builtTransaction: Transaction | null = null;
    mockExecuteAnchorTransaction.mockImplementation(
      async (opts: {
        instruction: string;
        buildTransaction: () => Promise<Transaction>;
        onConfirmed?: (sig: string) => void;
      }) => {
        builtTransaction = await opts.buildTransaction();
        opts.onConfirmed?.('settled-mmr-sig-999');
        return { signature: 'settled-mmr-sig-999' };
      },
    );

    try {
      const user = userEvent.setup();
      render(<RoyaltiesSolanaBlinks />);

      // Step 1
      await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
      await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));

      // Step 2: paste valid voucher and invalid hex first -> blocks before submission
      const validVoucherJson = JSON.stringify({
        authority: CHECKPOINT_AUTHORITY,
        settlementId: SETTLEMENT_ID,
        expirySlot: CURRENT_SLOT + 142,
        signature: SIGNATURE_HEX,
      });
      fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
        clipboardData: { getData: () => validVoucherJson },
      });

      const proofTextarea = screen.getByLabelText(/Prova de Inclusão AKG-MMR-v2/i);
      fireEvent.change(proofTextarea, { target: { value: 'zzz-not-hex' } });
      await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
      expect(screen.getByTestId('settlement-step-2')).toBeTruthy();
      expect(screen.getByRole('alert').textContent).toMatch(/hexadecimal válido/i);
      expect(mockExecuteAnchorTransaction).not.toHaveBeenCalled();

      // Provide valid Borsh-encoded MMR proof hex and submit
      fireEvent.change(proofTextarea, { target: { value: proofHex } });
      await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
      expect(screen.getByTestId('settlement-step-3')).toBeTruthy();

      await user.click(screen.getByRole('button', { name: 'Detalhes técnicos' }));
      expect(screen.getByTestId('step3-technical-details').textContent).toContain(
        'settleRoyaltyWithMmrProof',
      );

      await user.click(screen.getByRole('button', { name: 'Confirmar e Assinar Transferência' }));

      expect(screen.getByText('settled-mmr-sig-999')).toBeTruthy();
      expect(mockExecuteAnchorTransaction).toHaveBeenCalledTimes(1);
      expect(mockExecuteAnchorTransaction.mock.calls[0][0].instruction).toBe(
        'settleRoyaltyWithMmrProof',
      );
      expect(buildDirectSpy).not.toHaveBeenCalled();
      expect(buildMmrSpy).toHaveBeenCalledTimes(1);
      const mmrArgs = buildMmrSpy.mock.calls[0][0];
      expect(mmrArgs.proof.leafIndex).toBe(1n);
      expect(mmrArgs.proof.totalLeaves).toBe(4n);
      expect(mmrArgs.proof.siblings).toEqual([expectedSibling]);
      expect(mmrArgs.proof.leftPeaks).toEqual([expectedLeftPeak]);
      expect(mmrArgs.proof.rightPeaks).toEqual([]);
      expect(builtTransaction).toBe(fakeTx);
    } finally {
      buildDirectSpy.mockRestore();
      buildMmrSpy.mockRestore();
    }
  });

  it('displays fee/rent preview, blocks insufficient balance before signing, surfaces normalized execution error, and links Solana Explorer on confirmation', async () => {
    const user = userEvent.setup();
    const validVoucherJson = JSON.stringify({
      authority: CHECKPOINT_AUTHORITY,
      settlementId: SETTLEMENT_ID,
      expirySlot: CURRENT_SLOT + 142,
      signature: SIGNATURE_HEX,
    });

    const advanceToStep3 = async () => {
      await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
      await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
      if (mockWorkspaceState.mode === 'live') {
        fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
          clipboardData: { getData: () => validVoucherJson },
        });
      }
      await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
      expect(screen.getByTestId('settlement-step-3')).toBeTruthy();
    };

    // 1. Live mode with insufficient balance: shows fee, rent, total, balance and blocks signing
    mockWorkspaceState.balanceSol = 0.01;
    mockWorkspaceState.previewTransaction = mockPreviewTransaction;
    mockPreviewTransaction.mockResolvedValue({
      feeLamports: 5_000,
      rentLamports: 1_956_240,
      simulationError: null,
    });

    render(<RoyaltiesSolanaBlinks />);
    await advanceToStep3();

    await waitFor(() => {
      expect(mockPreviewTransaction).toHaveBeenCalledTimes(1);
      expect(screen.getByTestId('review-estimated-total').textContent).toBe('0,051961 SOL');
    });

    expect(mockPreviewTransaction).toHaveBeenCalledWith(expect.anything(), {
      rentAccountDataLength: 153,
    });
    expect(screen.getByText('0,000005 SOL')).toBeTruthy();
    expect(screen.getByText('0,001956 SOL')).toBeTruthy();
    expect(screen.getByText('0,01 SOL')).toBeTruthy();

    const balanceAlert = screen.getByTestId('review-insufficient-balance-alert');
    expect(balanceAlert.getAttribute('role')).toBe('alert');
    expect(balanceAlert.textContent).toMatch(/Saldo insuficiente em SOL/i);

    const blockedSubmitBtn = screen.getByRole('button', {
      name: 'Confirmar e Assinar Transferência',
    }) as HTMLButtonElement;
    expect(blockedSubmitBtn.disabled).toBe(true);
    expect(mockExecuteAnchorTransaction).not.toHaveBeenCalled();

    // 2. Pre-signature simulation failure blocks signing
    cleanup();
    mockWorkspaceState.balanceSol = 2.0;
    mockPreviewTransaction.mockReset();
    mockPreviewTransaction.mockResolvedValue({
      feeLamports: 5_000,
      rentLamports: 1_956_240,
      simulationError: 'Voucher já utilizado on-chain.',
    });

    render(<RoyaltiesSolanaBlinks />);
    await advanceToStep3();

    await waitFor(() => {
      expect(screen.getByTestId('review-simulation-error-alert').textContent).toContain(
        'Voucher já utilizado on-chain.',
      );
    });
    expect(
      (
        screen.getByRole('button', {
          name: 'Confirmar e Assinar Transferência',
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);

    // 3. Sufficient balance & clean simulation: surfaces normalized inline error, then Explorer link + copy
    cleanup();
    mockWorkspaceState.balanceSol = 2.0;
    mockPreviewTransaction.mockReset();
    mockPreviewTransaction.mockResolvedValue({
      feeLamports: 5_000,
      rentLamports: 1_956_240,
      simulationError: null,
    });

    const normalizedError =
      'Assinatura cancelada pelo usuário na carteira. Nenhuma transação foi enviada.';
    mockExecuteAnchorTransaction.mockResolvedValueOnce({
      signature: null,
      error: normalizedError,
    });

    render(<RoyaltiesSolanaBlinks />);
    await advanceToStep3();

    const submitBtn = screen.getByRole('button', {
      name: 'Confirmar e Assinar Transferência',
    }) as HTMLButtonElement;
    await waitFor(() => {
      expect(submitBtn.disabled).toBe(false);
    });

    await user.click(submitBtn);
    await waitFor(() => {
      expect(screen.getByRole('alert').textContent).toBe(normalizedError);
    });

    // Successful execution renders Explorer link and copy button with aria-live feedback
    const confirmedSig = '5xConfirmedSig123456';
    mockExecuteAnchorTransaction.mockImplementationOnce(
      async (opts: { onConfirmed?: (sig: string, slot?: number) => void }) => {
        opts.onConfirmed?.(confirmedSig, CURRENT_SLOT + 1);
        return { signature: confirmedSig, slot: CURRENT_SLOT + 1, error: null };
      },
    );

    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: writeTextMock },
    });

    await user.click(submitBtn);
    await waitFor(() => {
      expect(screen.getByText(confirmedSig)).toBeTruthy();
    });

    const explorerLink = screen.getByRole('link', {
      name: /Ver no Solana Explorer/i,
    }) as HTMLAnchorElement;
    expect(explorerLink.getAttribute('href')).toBe(
      `https://explorer.solana.com/tx/${confirmedSig}?cluster=devnet`,
    );
    expect(explorerLink.getAttribute('target')).toBe('_blank');

    await user.click(screen.getByRole('button', { name: 'Copiar assinatura' }));
    await waitFor(() => {
      expect(writeTextMock).toHaveBeenCalledWith(confirmedSig);
      expect(screen.getByTestId('copy-signature-status').textContent).toBe(
        'Assinatura da transação copiada para a área de transferência.',
      );
    });
    expect(screen.getByTestId('copy-signature-status').getAttribute('aria-live')).toBe('polite');

    // 4. Demo mode skips RPC preview and never renders Explorer links
    cleanup();
    mockWorkspaceState.mode = 'demo';
    mockWorkspaceState.balanceSol = null;
    mockPreviewTransaction.mockReset();
    mockSettleDemoRoyalty.mockReturnValue({
      signature: 'DemoRoyaltySig1',
      slot: 123,
    });

    render(<RoyaltiesSolanaBlinks />);
    await advanceToStep3();

    expect(mockPreviewTransaction).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Simular Liquidação Local (Demo)' }));
    await waitFor(() => {
      expect(screen.getByText('DemoRoyaltySig1')).toBeTruthy();
    });
    expect(screen.queryByRole('link', { name: /Ver no Solana Explorer/i })).toBeNull();
  });

  it('retries_step3_simulation_after_rpc_error_and_hides_zero_fees', async () => {
    const user = userEvent.setup();
    const validVoucherJson = JSON.stringify({
      authority: CHECKPOINT_AUTHORITY,
      settlementId: SETTLEMENT_ID,
      expirySlot: CURRENT_SLOT + 142,
      signature: SIGNATURE_HEX,
    });

    mockWorkspaceState.balanceSol = 2.0;
    mockWorkspaceState.previewTransaction = mockPreviewTransaction;
    mockPreviewTransaction
      .mockRejectedValueOnce(new Error('RPC 503 temporariamente indisponível'))
      .mockResolvedValueOnce({
        feeLamports: 5_000,
        rentLamports: 1_956_240,
        simulationError: null,
      });

    render(<RoyaltiesSolanaBlinks />);

    await user.click(screen.getByRole('button', { name: 'Sinfonia Criptográfica #014' }));
    await user.click(screen.getByRole('button', { name: 'Continuar para Voucher' }));
    fireEvent.paste(screen.getByTestId('voucher-dropzone'), {
      clipboardData: { getData: () => validVoucherJson },
    });
    await user.click(screen.getByRole('button', { name: 'Continuar para Revisão' }));
    expect(screen.getByTestId('settlement-step-3')).toBeTruthy();

    await waitFor(() => {
      expect(screen.getByTestId('review-simulation-error-alert').textContent).toContain(
        'Falha de comunicação ou tempo limite no RPC Solana',
      );
    });

    expect(screen.getByTestId('review-estimated-fee').textContent).toBe('—');
    expect(screen.getByTestId('review-estimated-rent').textContent).toBe('—');
    expect(screen.getByTestId('review-estimated-total').textContent).toBe('—');
    expect(screen.queryByText('0,00 SOL')).toBeNull();

    const submitBtn = screen.getByRole('button', {
      name: 'Confirmar e Assinar Transferência',
    }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    const retryBtn = screen.getByRole('button', { name: 'Tentar simulação novamente' });
    await user.click(retryBtn);

    await waitFor(() => {
      expect(mockPreviewTransaction).toHaveBeenCalledTimes(2);
      expect(screen.queryByTestId('review-simulation-error-alert')).toBeNull();
      expect(screen.getByTestId('review-estimated-fee').textContent).toBe('0,000005 SOL');
      expect(screen.getByTestId('review-estimated-rent').textContent).toBe('0,001956 SOL');
      expect(screen.getByTestId('review-estimated-total').textContent).toBe('0,051961 SOL');
      expect(submitBtn.disabled).toBe(false);
    });
  });

  it('generates and hydrates validated royalty Blink deep-link without auto-signing', async () => {
    const deepLinkUrl = buildRoyaltyDeepLink(
      {
        recipient: RECIPIENT_KEY,
        amount: '0.25',
        memo: '  Sinfonia <script>alert(1)</script>\n\t #014  ',
        cluster: 'devnet',
        recordHash: RECORD_HASH,
      },
      { origin: window.location.origin },
    );
    const blinkUrl = buildSolanaBlinkUrl(
      {
        recipient: RECIPIENT_KEY,
        amount: '0.25',
        memo: '  Sinfonia <script>alert(1)</script>\n\t #014  ',
        cluster: 'devnet',
        recordHash: RECORD_HASH,
      },
      { origin: window.location.origin },
    );

    expect(blinkUrl).toBe(`solana-action:${deepLinkUrl}`);
    const parsedBlink = parseRoyaltyDeepLink(blinkUrl);
    expect(parsedBlink.status).toBe('valid');
    if (parsedBlink.status === 'valid') {
      expect(parsedBlink.data.recipient).toBe(RECIPIENT_KEY);
      expect(parsedBlink.data.amount).toBe('0.25');
      expect(parsedBlink.data.cluster).toBe('devnet');
      expect(parsedBlink.data.recordHash).toBe(RECORD_HASH);
      expect(parsedBlink.data.memo).toBe('Sinfonia scriptalert(1)/script #014');
      expect(parsedBlink.data.memo).not.toContain('<');
      expect(parsedBlink.data.memo).not.toContain('>');
    }

    const parsedUrl = new URL(deepLinkUrl);
    window.history.pushState({}, '', `${parsedUrl.pathname}${parsedUrl.search}`);

    render(<RoyaltiesSolanaBlinks />);

    expect((screen.getByLabelText(/Identificador da Obra/i) as HTMLInputElement).value).toBe(
      RECORD_HASH,
    );
    expect((screen.getByLabelText(/Destinatário do Royalty/i) as HTMLInputElement).value).toBe(
      RECIPIENT_KEY,
    );
    expect((screen.getByLabelText('Valor (SOL)') as HTMLInputElement).value).toBe('0.25');

    const deepLinkBanner = screen.getByTestId('royalty-deeplink-banner');
    expect(deepLinkBanner.getAttribute('role')).toBe('status');
    expect(deepLinkBanner.textContent).toContain(
      'Dados pré-preenchidos via link compartilhado (Blink)',
    );
    expect(deepLinkBanner.textContent).toContain('Nenhuma transação é assinada automaticamente.');
    expect(deepLinkBanner.textContent).toContain('devnet');
    expect(deepLinkBanner.textContent).toContain('Sinfonia scriptalert(1)/script #014');

    // Never auto-signs or submits transactions on deep-link hydration
    expect(mockExecuteAnchorTransaction).not.toHaveBeenCalled();
    expect(mockSettleDemoRoyalty).not.toHaveBeenCalled();
    expect(screen.getByTestId('settlement-step-1')).toBeTruthy();

    // Fail-closed: malformed query parameters show explicit error without corrupting defaults
    cleanup();
    window.history.pushState(
      {},
      '',
      `/royalties?recipient=${RECIPIENT_KEY}&amount=-1.5&cluster=devnet`,
    );
    render(<RoyaltiesSolanaBlinks />);

    const errorBanner = screen.getByTestId('royalty-deeplink-error');
    expect(errorBanner.getAttribute('role')).toBe('alert');
    expect(errorBanner.textContent).toMatch(/Valor em SOL inválido/i);
    expect((screen.getByLabelText(/Identificador da Obra/i) as HTMLInputElement).value).toBe('');
    expect((screen.getByLabelText(/Destinatário do Royalty/i) as HTMLInputElement).value).toBe('');
    expect((screen.getByLabelText('Valor (SOL)') as HTMLInputElement).value).toBe('0.05');
  });
});
