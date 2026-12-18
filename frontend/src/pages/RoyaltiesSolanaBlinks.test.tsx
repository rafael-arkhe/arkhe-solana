// @vitest-environment jsdom

import { PublicKey, Transaction } from '@solana/web3.js';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as anchorClient from '../anchor/client';
import { bytesToHex } from '../solana/config';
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
  isLoadingWorks: boolean;
  refreshWorks: ReturnType<typeof vi.fn>;
  refreshTelemetry: ReturnType<typeof vi.fn>;
  executeAnchorTransaction: ReturnType<typeof vi.fn>;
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
    mockWorkspaceState.mmrCheckpoint = DEFAULT_MMR_CHECKPOINT;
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

  it('invalidates the settlement success banner when Step 1 or Step 2 inputs change after submission', async () => {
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
});
