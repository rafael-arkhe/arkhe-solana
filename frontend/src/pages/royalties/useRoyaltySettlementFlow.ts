import { useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, PublicKey } from '@solana/web3.js';
import { type FormEvent, useCallback, useEffect, useMemo, useState } from 'react';
import {
  buildSettleRoyaltyTx,
  buildSettleRoyaltyWithMmrProofTx,
  decodeMmrInclusionProofHex,
  formatSolanaError,
  ROYALTY_RECEIPT_BYTE_LEN,
} from '../../anchor/client';
import { useSolanaCopy } from '../../i18n/solanaCopy';
import { getSolanaExplorerUrl, hexToBytes, truncateAddress } from '../../solana/config';
import { useSolanaWorkspace, type WorkspaceWorkRecord } from '../../solana/SolanaWorkspaceContext';
import {
  parseSettlementVoucherJson,
  validateSettlementVoucher,
} from '../../solana/settlementVoucher';
import { useInputBoundResult } from '../../solana/useInputBoundResult';
import type { RoyaltyTxPreviewState } from './RoyaltyReviewStep';
import type { SettlementStep } from './RoyaltyStepperHeader';
import {
  DEFAULT_ROYALTY_AMOUNT_SOL,
  parseRoyaltyDeepLink,
  type RoyaltyDeepLinkParseResult,
} from './royaltyDeepLink';

export type RoyaltySettlementBranch =
  | {
      mode: 'direct';
      instruction: 'settleRoyalty';
    }
  | {
      mode: 'mmr_proof';
      instruction: 'settleRoyaltyWithMmrProof';
      proofHex: string;
    };

export type ResolveSettlementBranchResult =
  | {
      ok: true;
      branch: RoyaltySettlementBranch;
    }
  | {
      ok: false;
      error: string;
    };

/**
 * Resolves the royalty settlement execution branch (`direct` vs `mmr_proof`)
 * and validates hexadecimal formatting before submission when `proofHexInput` is provided.
 */
export function resolveRoyaltySettlementBranch(
  proofHexInput: string,
): ResolveSettlementBranchResult {
  const trimmed = proofHexInput.trim();
  if (!trimmed) {
    return {
      ok: true,
      branch: {
        mode: 'direct',
        instruction: 'settleRoyalty',
      },
    };
  }

  try {
    hexToBytes(trimmed);
  } catch {
    return {
      ok: false,
      error:
        'A prova de inclusão AKG-MMR-v2 deve estar em formato hexadecimal válido (número par de caracteres 0-9, a-f).',
    };
  }

  return {
    ok: true,
    branch: {
      mode: 'mmr_proof',
      instruction: 'settleRoyaltyWithMmrProof',
      proofHex: trimmed,
    },
  };
}

export function useRoyaltySettlementFlow(initialStep: SettlementStep = 1) {
  const { connected, publicKey } = useWallet();
  const {
    mode,
    network,
    balanceSol,
    works,
    mmrCheckpoint,
    telemetry,
    programId,
    getRecordExplorerUrl,
    executeAnchorTransaction,
    previewTransaction,
    settleDemoRoyalty,
  } = useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const isDemo = mode === 'demo';

  const deepLinkState = useMemo<RoyaltyDeepLinkParseResult>(
    () => parseRoyaltyDeepLink(typeof window !== 'undefined' ? window.location.search : ''),
    [],
  );

  const [currentStep, setCurrentStep] = useState<SettlementStep>(initialStep);
  const [recordHashInput, setRecordHashInput] = useState(
    deepLinkState.status === 'valid' ? (deepLinkState.data.recordHash ?? '') : '',
  );
  const [recipientInput, setRecipientInput] = useState(
    deepLinkState.status === 'valid' ? deepLinkState.data.recipient : '',
  );
  const [amountSol, setAmountSol] = useState(
    deepLinkState.status === 'valid' ? deepLinkState.data.amount : DEFAULT_ROYALTY_AMOUNT_SOL,
  );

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
  const [txPreview, setTxPreview] = useState<RoyaltyTxPreviewState | null>(null);
  const [previewAttempt, setPreviewAttempt] = useState(0);
  const retryPreview = useCallback(() => {
    setPreviewAttempt((prev) => prev + 1);
  }, []);
  const settlementInputKey = JSON.stringify([
    recordHashInput,
    recipientInput,
    amountSol,
    voucherAuthorityInput,
    settlementIdInput,
    expirySlotInput,
    voucherSignatureInput,
    proofHexInput,
  ]);
  const [lastSig, setLastSig] = useInputBoundResult<string>(settlementInputKey);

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
    const branchCheck = resolveRoyaltySettlementBranch(proofHexInput);
    if (!branchCheck.ok) {
      return { ok: false, error: branchCheck.error };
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

  useEffect(() => {
    void previewAttempt;
    if (isDemo || currentStep !== 3 || !connected || !publicKey || !previewTransaction) {
      setTxPreview(null);
      return;
    }

    const parsedVoucher = voucherValidation.parsedVoucher;
    if (!voucherValidation.isValid || !parsedVoucher || lamportsPreview <= 0n) {
      setTxPreview(null);
      return;
    }

    let recordHash: Uint8Array;
    let recipient: PublicKey;
    try {
      recordHash = hexToBytes(recordHashInput);
      if (recordHash.length !== 32) {
        setTxPreview(null);
        return;
      }
      recipient = new PublicKey(recipientInput.trim());
    } catch {
      setTxPreview(null);
      return;
    }

    const branchResult = resolveRoyaltySettlementBranch(proofHexInput);
    if (!branchResult.ok) {
      setTxPreview(null);
      return;
    }

    let cancelled = false;
    setTxPreview({
      isLoading: true,
      feeLamports: null,
      rentLamports: null,
      simulationError: null,
    });

    void (async () => {
      try {
        const transaction =
          branchResult.branch.mode === 'mmr_proof'
            ? (
                await buildSettleRoyaltyWithMmrProofTx({
                  recordHash,
                  payer: publicKey,
                  recipient,
                  amountLamports: lamportsPreview,
                  voucher: parsedVoucher,
                  proof: decodeMmrInclusionProofHex(branchResult.branch.proofHex),
                })
              ).transaction
            : (
                await buildSettleRoyaltyTx({
                  recordHash,
                  payer: publicKey,
                  recipient,
                  amountLamports: lamportsPreview,
                  voucher: parsedVoucher,
                })
              ).transaction;
        const preview = await previewTransaction(transaction, {
          rentAccountDataLength: ROYALTY_RECEIPT_BYTE_LEN,
        });
        if (!cancelled) {
          setTxPreview({
            isLoading: false,
            feeLamports: preview.feeLamports,
            rentLamports: preview.rentLamports,
            simulationError: preview.simulationError,
          });
        }
      } catch (err) {
        if (!cancelled) {
          setTxPreview({
            isLoading: false,
            feeLamports: null,
            rentLamports: null,
            simulationError: formatSolanaError(err),
          });
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [
    isDemo,
    currentStep,
    connected,
    publicKey,
    previewTransaction,
    recordHashInput,
    recipientInput,
    lamportsPreview,
    proofHexInput,
    voucherValidation.isValid,
    voucherValidation.parsedVoucher,
    previewAttempt,
  ]);

  const estimatedTotalLamports = useMemo(() => {
    const fee = BigInt(txPreview?.feeLamports ?? 0);
    const rent = BigInt(txPreview?.rentLamports ?? 0);
    return lamportsPreview + fee + rent;
  }, [lamportsPreview, txPreview?.feeLamports, txPreview?.rentLamports]);

  const hasInsufficientBalance = useMemo(() => {
    if (isDemo || typeof balanceSol !== 'number' || !Number.isFinite(balanceSol)) {
      return false;
    }
    const balanceLamports = BigInt(Math.floor(balanceSol * LAMPORTS_PER_SOL));
    return estimatedTotalLamports > balanceLamports;
  }, [isDemo, balanceSol, estimatedTotalLamports]);

  const explorerUrl = useMemo(() => {
    if (!lastSig || isDemo) return null;
    if (typeof getRecordExplorerUrl === 'function') {
      return getRecordExplorerUrl({ signature: lastSig, isDemo: false });
    }
    return getSolanaExplorerUrl('tx', lastSig, network ?? 'devnet');
  }, [lastSig, isDemo, getRecordExplorerUrl, network]);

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

    const branchResult = resolveRoyaltySettlementBranch(proofHexInput);
    if (!branchResult.ok) {
      setFormError(branchResult.error);
      setCurrentStep(2);
      return;
    }

    if (hasInsufficientBalance && typeof balanceSol === 'number') {
      const formatSol = (value: number) =>
        value.toLocaleString('pt-BR', { minimumFractionDigits: 2, maximumFractionDigits: 6 });
      setFormError(
        t('royalties.reviewInsufficientBalance', {
          balance: formatSol(balanceSol),
          total: formatSol(Number(estimatedTotalLamports) / LAMPORTS_PER_SOL),
        }),
      );
      return;
    }

    if (txPreview?.simulationError) {
      setFormError(
        t('royalties.reviewSimulationFailed', {
          reason: txPreview.simulationError,
        }),
      );
      return;
    }

    const parsedVoucher = voucherValidation.parsedVoucher;
    const settlementBranch = branchResult.branch;

    setIsSubmitting(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: settlementBranch.instruction,
        summary: `Liquidação de ${formattedSol} SOL para ${truncateAddress(recipient.toBase58(), 6, 4)}`,
        amountLamports: lamportsPreview.toString(),
        buildTransaction: async () => {
          if (settlementBranch.mode === 'mmr_proof') {
            const proof = decodeMmrInclusionProofHex(settlementBranch.proofHex);
            const { transaction } = await buildSettleRoyaltyWithMmrProofTx({
              recordHash,
              payer: publicKey,
              recipient,
              amountLamports: lamportsPreview,
              voucher: parsedVoucher,
              proof,
            });
            return transaction;
          }
          const { transaction } = await buildSettleRoyaltyTx({
            recordHash,
            payer: publicKey,
            recipient,
            amountLamports: lamportsPreview,
            voucher: parsedVoucher,
          });
          return transaction;
        },
        onConfirmed: (sig) => setLastSig(sig),
      });
      if (!result) {
        setFormError(t('royalties.errorTxUnconfirmed'));
      } else if (typeof result === 'object' && !result.signature) {
        setFormError(result.error ?? t('royalties.errorTxUnconfirmed'));
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  return {
    connected,
    isDemo,
    balanceSol,
    txPreview,
    retryPreview,
    explorerUrl,
    works,
    currentSlot: telemetry.slot,
    programId,
    deepLinkState,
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
    setProofHexInput,
    settlementInstruction: (proofHexInput.trim() ? 'settleRoyaltyWithMmrProof' : 'settleRoyalty') as
      | 'settleRoyalty'
      | 'settleRoyaltyWithMmrProof',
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
