import { useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, PublicKey } from '@solana/web3.js';
import { type FormEvent, useEffect, useMemo, useState } from 'react';
import { buildSettleRoyaltyTx } from '../../anchor/client';
import { useSolanaCopy } from '../../i18n/solanaCopy';
import { hexToBytes, truncateAddress } from '../../solana/config';
import { useSolanaWorkspace, type WorkspaceWorkRecord } from '../../solana/SolanaWorkspaceContext';
import {
  parseSettlementVoucherJson,
  validateSettlementVoucher,
} from '../../solana/settlementVoucher';
import type { SettlementStep } from './RoyaltyStepperHeader';

export function useRoyaltySettlementFlow(initialStep: SettlementStep = 1) {
  const { connected, publicKey } = useWallet();
  const {
    mode,
    works,
    mmrCheckpoint,
    telemetry,
    programId,
    executeAnchorTransaction,
    settleDemoRoyalty,
  } = useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const isDemo = mode === 'demo';

  const [currentStep, setCurrentStep] = useState<SettlementStep>(initialStep);
  const [recordHashInput, setRecordHashInput] = useState('');
  const [recipientInput, setRecipientInput] = useState('');
  const [amountSol, setAmountSol] = useState('0.05');

  const [voucherAuthorityInput, setVoucherAuthorityInput] = useState('');
  const [authorityTouched, setAuthorityTouched] = useState(false);
  const [settlementIdInput, setSettlementIdInput] = useState('');
  const [expirySlotInput, setExpirySlotInput] = useState('');
  const [voucherSignatureInput, setVoucherSignatureInput] = useState('');
  const [proofHexInput, setProofHexInput] = useState('');
  const [voucherFileName, setVoucherFileName] = useState<string | null>(null);
  const [voucherParseError, setVoucherParseError] = useState<string | null>(null);

  const [formError, setFormError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [lastSig, setLastSig] = useState<string | null>(null);

  useEffect(() => {
    if (!authorityTouched && !voucherAuthorityInput && mmrCheckpoint?.authority) {
      setVoucherAuthorityInput(mmrCheckpoint.authority);
    }
  }, [authorityTouched, voucherAuthorityInput, mmrCheckpoint?.authority]);

  const parsedSol = Number.parseFloat(amountSol);
  const lamportsPreview =
    Number.isFinite(parsedSol) && parsedSol > 0
      ? BigInt(Math.round(parsedSol * LAMPORTS_PER_SOL))
      : 0n;
  const formattedSol = Number.isFinite(parsedSol)
    ? parsedSol.toLocaleString('pt-BR', { minimumFractionDigits: 2, maximumFractionDigits: 6 })
    : amountSol;

  const selectedWorkRecord = useMemo(() => {
    const normalized = recordHashInput.replace(/^0x/i, '').toLowerCase();
    return works.find((w) => w.recordHashHex === normalized) ?? null;
  }, [works, recordHashInput]);

  const voucherValidation = useMemo(
    () =>
      validateSettlementVoucher({
        fields: {
          authority: voucherAuthorityInput,
          settlementId: settlementIdInput,
          expirySlot: expirySlotInput,
          signature: voucherSignatureInput,
        },
        checkpointAuthority: mmrCheckpoint?.authority ?? null,
        currentSlot: telemetry.slot,
      }),
    [
      voucherAuthorityInput,
      settlementIdInput,
      expirySlotInput,
      voucherSignatureInput,
      mmrCheckpoint?.authority,
      telemetry.slot,
    ],
  );

  const validateStep1 = (): {
    ok: boolean;
    recordHash?: Uint8Array;
    recipient?: PublicKey;
    error?: string;
  } => {
    let recordHash: Uint8Array;
    try {
      recordHash = hexToBytes(recordHashInput);
      if (recordHash.length !== 32) {
        return { ok: false, error: t('royalties.errorRecordHashLength') };
      }
    } catch (err) {
      return {
        ok: false,
        error: err instanceof Error ? err.message : t('royalties.errorRecordHashInvalid'),
      };
    }

    let recipient: PublicKey;
    try {
      recipient = new PublicKey(recipientInput.trim());
    } catch {
      return { ok: false, error: t('royalties.errorRecipientInvalid') };
    }

    if (lamportsPreview <= 0n) {
      return { ok: false, error: t('royalties.errorAmountInvalid') };
    }
    return { ok: true, recordHash, recipient };
  };

  const canProceedFromStep2 = (): { ok: boolean; error?: string } => {
    if (voucherParseError) return { ok: false, error: voucherParseError };
    if (isDemo) return { ok: true };
    if (!voucherValidation.isValid) {
      return {
        ok: false,
        error:
          voucherValidation.blockingError ??
          'Anexe um voucher JSON válido antes de avançar para a revisão.',
      };
    }
    return { ok: true };
  };

  const applyVoucherJson = (rawJson: string, sourceFileName?: string) => {
    setFormError(null);
    setLastSig(null);
    const parsed = parseSettlementVoucherJson(rawJson);
    if (!parsed.ok) {
      setVoucherParseError(parsed.error);
      setVoucherFileName(sourceFileName ?? null);
      return;
    }
    setVoucherParseError(null);
    setVoucherAuthorityInput(parsed.fields.authority);
    setAuthorityTouched(true);
    setSettlementIdInput(parsed.fields.settlementId);
    setExpirySlotInput(parsed.fields.expirySlot);
    setVoucherSignatureInput(parsed.fields.signature);
    try {
      const rawObj = JSON.parse(rawJson) as Record<string, unknown>;
      const maybeProof = rawObj.inclusionProof ?? rawObj.inclusion_proof ?? rawObj.proof;
      if (typeof maybeProof === 'string' && maybeProof.trim().length > 0) {
        setProofHexInput(maybeProof.trim());
      }
    } catch {
      // Optional inclusionProof field; already validated JSON above
    }
    setVoucherFileName(sourceFileName ?? null);
  };

  const handleSelectWork = (work: WorkspaceWorkRecord) => {
    setRecordHashInput(work.recordHashHex);
    setRecipientInput(work.authority);
    setFormError(null);
    setLastSig(null);
  };

  const handleAdvanceToStep2 = () => {
    setFormError(null);
    const check = validateStep1();
    if (!check.ok) {
      setFormError(check.error ?? null);
      return;
    }
    setCurrentStep(2);
  };

  const handleAdvanceToStep3 = () => {
    setFormError(null);
    const check = canProceedFromStep2();
    if (!check.ok) {
      setFormError(check.error ?? null);
      return;
    }
    setCurrentStep(3);
  };

  const handleStepHeaderClick = (targetStep: SettlementStep) => {
    setFormError(null);
    if (targetStep === currentStep) return;
    if (targetStep < currentStep) {
      setLastSig(null);
      setCurrentStep(targetStep);
      return;
    }
    if (targetStep === 2) {
      handleAdvanceToStep2();
      return;
    }
    const step1Check = validateStep1();
    if (!step1Check.ok) {
      setFormError(step1Check.error ?? null);
      return;
    }
    const step2Check = canProceedFromStep2();
    if (!step2Check.ok) {
      setFormError(step2Check.error ?? null);
      return;
    }
    setCurrentStep(3);
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    setFormError(null);
    setLastSig(null);

    const step1Check = validateStep1();
    if (!step1Check.ok || !step1Check.recordHash || !step1Check.recipient) {
      setFormError(step1Check.error ?? null);
      setCurrentStep(1);
      return;
    }

    const { recordHash, recipient } = step1Check;
    if (isDemo) {
      const demoRes = settleDemoRoyalty({
        summary: `Liquidação local de ${formattedSol} SOL para ${truncateAddress(recipient.toBase58(), 6, 4)}`,
        recordHashHex: recordHashInput.replace(/^0x/i, '').toLowerCase(),
        amountLamports: lamportsPreview.toString(),
      });
      setLastSig(demoRes.signature);
      return;
    }

    if (!connected || !publicKey) {
      setFormError(t('royalties.errorWalletRequired'));
      return;
    }

    const step2Check = canProceedFromStep2();
    if (!step2Check.ok || !voucherValidation.parsedVoucher) {
      setFormError(step2Check.error ?? null);
      setCurrentStep(2);
      return;
    }

    const parsedVoucher = voucherValidation.parsedVoucher;

    let inclusionProof: Uint8Array;
    try {
      if (!proofHexInput.trim()) {
        throw new Error('Informe a prova de inclusão AKG-MMR-v2 serializada em hexadecimal.');
      }
      inclusionProof = hexToBytes(proofHexInput);
      if (inclusionProof.length === 0) {
        throw new Error('A prova de inclusão AKG-MMR-v2 não pode estar vazia.');
      }
    } catch (err) {
      setFormError(err instanceof Error ? err.message : 'Prova de inclusão AKG-MMR-v2 inválida.');
      setCurrentStep(2);
      return;
    }

    setIsSubmitting(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: 'settleRoyalty',
        summary: `Liquidação de ${formattedSol} SOL para ${truncateAddress(recipient.toBase58(), 6, 4)}`,
        amountLamports: lamportsPreview.toString(),
        buildTransaction: async () => {
          const { transaction } = await buildSettleRoyaltyTx({
            recordHash,
            payer: publicKey,
            recipient,
            amountLamports: lamportsPreview,
            settlementId: parsedVoucher.settlementId,
            inclusionProof,
          });
          return transaction;
        },
        onConfirmed: (sig) => setLastSig(sig),
      });
      if (!result) setFormError(t('royalties.errorTxUnconfirmed'));
    } finally {
      setIsSubmitting(false);
    }
  };

  return {
    connected,
    isDemo,
    works,
    currentSlot: telemetry.slot,
    programId,
    currentStep,
    setCurrentStep,
    recordHashInput,
    setRecordHashInput: (val: string) => {
      setRecordHashInput(val);
      setLastSig(null);
    },
    recipientInput,
    setRecipientInput: (val: string) => {
      setRecipientInput(val);
      setLastSig(null);
    },
    amountSol,
    setAmountSol: (val: string) => {
      setAmountSol(val);
      setLastSig(null);
    },
    formattedSol,
    lamportsPreview,
    selectedWorkTitle: selectedWorkRecord?.title ?? null,
    voucherAuthorityInput,
    settlementIdInput,
    expirySlotInput,
    voucherSignatureInput,
    proofHexInput,
    setProofHexInput: (val: string) => {
      setProofHexInput(val);
      setLastSig(null);
    },
    voucherFileName,
    voucherParseError,
    voucherValidation,
    formError,
    setFormError,
    isSubmitting,
    lastSig,
    setLastSig,
    applyVoucherJson,
    handleSelectWork,
    handleAdvanceToStep2,
    handleAdvanceToStep3,
    handleStepHeaderClick,
    handleSubmit,
    handleAuthorityChange: (val: string) => {
      setAuthorityTouched(true);
      setVoucherParseError(null);
      setLastSig(null);
      setVoucherAuthorityInput(val);
    },
    handleSettlementIdChange: (val: string) => {
      setVoucherParseError(null);
      setLastSig(null);
      setSettlementIdInput(val);
    },
    handleExpirySlotChange: (val: string) => {
      setVoucherParseError(null);
      setLastSig(null);
      setExpirySlotInput(val);
    },
    handleSignatureChange: (val: string) => {
      setVoucherParseError(null);
      setLastSig(null);
      setVoucherSignatureInput(val);
    },
  };
}
