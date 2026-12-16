import { useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, PublicKey } from '@solana/web3.js';
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Loader2,
  Send,
  ShieldCheck,
  UploadCloud,
  XCircle,
} from 'lucide-react';
import {
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { buildSettleRoyaltyTx } from '../anchor/client';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { FormField } from '../components/FormField';
import { getFormControlClassName } from '../components/formStyles';
import { StatusBanner } from '../components/StatusBanner';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';
import { useSolanaCopy } from '../i18n/solanaCopy';
import { hexToBytes, truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { parseSettlementVoucherJson, validateSettlementVoucher } from '../solana/settlementVoucher';

type SettlementStep = 1 | 2 | 3;

export interface RoyaltiesSolanaBlinksProps {
  initialStep?: SettlementStep;
  initialShowManualFields?: boolean;
}

export default function RoyaltiesSolanaBlinks({
  initialStep = 1,
  initialShowManualFields = false,
}: RoyaltiesSolanaBlinksProps = {}) {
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

  // Stepper state
  const [currentStep, setCurrentStep] = useState<SettlementStep>(initialStep);

  // Step 1: Work & Amount
  const [recordHashInput, setRecordHashInput] = useState('');
  const [recipientInput, setRecipientInput] = useState('');
  const [amountSol, setAmountSol] = useState('0.05');

  // Step 2: Voucher
  const [voucherAuthorityInput, setVoucherAuthorityInput] = useState('');
  const [authorityTouched, setAuthorityTouched] = useState(false);
  const [settlementIdInput, setSettlementIdInput] = useState('');
  const [expirySlotInput, setExpirySlotInput] = useState('');
  const [voucherSignatureInput, setVoucherSignatureInput] = useState('');
  const [proofHexInput, setProofHexInput] = useState('');
  const [voucherJsonDraft, setVoucherJsonDraft] = useState('');
  const [showPasteArea, setShowPasteArea] = useState(false);
  const [showManualFields, setShowManualFields] = useState(initialShowManualFields);
  const [isDraggingFile, setIsDraggingFile] = useState(false);
  const [voucherFileName, setVoucherFileName] = useState<string | null>(null);
  const [voucherParseError, setVoucherParseError] = useState<string | null>(null);

  // Step 3: Review & Technical Details
  const [showTechnicalDetails, setShowTechnicalDetails] = useState(false);

  // Form submission state
  const [formError, setFormError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [lastSig, setLastSig] = useState<string | null>(null);

  const fileInputRef = useRef<HTMLInputElement>(null);
  const pasteTextareaRef = useRef<HTMLTextAreaElement>(null);

  // Pre-fill authority from active MMR checkpoint when untouched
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
    if (voucherParseError) {
      return { ok: false, error: voucherParseError };
    }
    if (isDemo) {
      return { ok: true };
    }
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
    setShowPasteArea(false);
  };

  const handleVoucherFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    const text = await file.text();
    setVoucherJsonDraft(text);
    applyVoucherJson(text, file.name);
    event.target.value = '';
  };

  const handleDropzoneDragOver = (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    setIsDraggingFile(true);
  };

  const handleDropzoneDragLeave = () => {
    setIsDraggingFile(false);
  };

  const handleDropzoneDrop = async (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    setIsDraggingFile(false);
    const file = event.dataTransfer.files?.[0];
    if (file) {
      const text = await file.text();
      setVoucherJsonDraft(text);
      applyVoucherJson(text, file.name);
      return;
    }
    const text = event.dataTransfer.getData('text/plain');
    if (text) {
      setVoucherJsonDraft(text);
      applyVoucherJson(text);
    }
  };

  const handleDropzonePaste = (event: ClipboardEvent<HTMLElement>) => {
    const text = event.clipboardData.getData('text/plain');
    if (text) {
      event.preventDefault();
      setVoucherJsonDraft(text);
      applyVoucherJson(text);
    }
  };

  const handlePasteButtonClick = async () => {
    setFormError(null);
    if (typeof navigator !== 'undefined' && navigator.clipboard?.readText) {
      try {
        const text = await navigator.clipboard.readText();
        if (text.trim()) {
          setVoucherJsonDraft(text);
          applyVoucherJson(text);
          return;
        }
      } catch {
        // Fallback to inline paste textarea if clipboard read permission is denied
      }
    }
    setShowPasteArea(true);
    window.setTimeout(() => {
      pasteTextareaRef.current?.focus();
    }, 0);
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
      setCurrentStep(targetStep);
      return;
    }
    if (targetStep === 2) {
      handleAdvanceToStep2();
      return;
    }
    if (targetStep === 3) {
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
    }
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
        onConfirmed: (sig) => {
          setLastSig(sig);
        },
      });
      if (!result) {
        setFormError(t('royalties.errorTxUnconfirmed'));
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  // Status box visuals for Step 2
  const hasBlockingVoucherIssue =
    Boolean(voucherParseError) ||
    voucherValidation.authorityStatus === 'mismatch' ||
    voucherValidation.authorityStatus === 'invalid' ||
    voucherValidation.expiryStatus === 'expired' ||
    voucherValidation.expiryStatus === 'invalid';

  const statusBoxClassName = hasBlockingVoucherIssue
    ? 'rounded-lg border border-error/40 bg-error/10 px-4 py-3 flex flex-col gap-2'
    : voucherValidation.isValid
      ? 'rounded-lg border border-secondary-fixed/30 bg-secondary-fixed/10 px-4 py-3 flex flex-col gap-2'
      : 'rounded-lg border border-outline-variant bg-surface-container px-4 py-3 flex flex-col gap-2';

  const renderAuthorityRow = () => {
    if (voucherValidation.authorityStatus === 'valid') {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-secondary-fixed">
          <CheckCircle2 className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>{t('royalties.authorityValid')}</span>
        </div>
      );
    }
    if (
      voucherValidation.authorityStatus === 'mismatch' ||
      voucherValidation.authorityStatus === 'invalid'
    ) {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-error">
          <XCircle className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>
            {voucherValidation.authorityStatus === 'mismatch'
              ? t('royalties.authorityMismatch')
              : 'A chave pública da autoridade do voucher é inválida.'}
          </span>
        </div>
      );
    }
    if (voucherValidation.authorityStatus === 'unverified') {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-solana-warning">
          <AlertTriangle className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>{t('royalties.authorityUnverified')}</span>
        </div>
      );
    }
    return (
      <div className="flex items-center gap-2.5 text-xs sm:text-sm text-on-surface-variant">
        <Clock className="w-4 h-4 shrink-0" aria-hidden="true" />
        <span>{t('royalties.authorityPending')}</span>
      </div>
    );
  };

  const renderExpiryRow = () => {
    if (voucherValidation.expiryStatus === 'valid' && voucherValidation.remainingSlots !== null) {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-secondary-fixed">
          <CheckCircle2 className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>
            {t('royalties.expiryValidWithSlots', {
              slots: voucherValidation.remainingSlots.toLocaleString('pt-BR'),
            })}
          </span>
        </div>
      );
    }
    if (voucherValidation.expiryStatus === 'expired') {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-error">
          <XCircle className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>
            {t('royalties.expiryExpired', {
              expirySlot: voucherValidation.expirySlot?.toLocaleString('pt-BR') ?? expirySlotInput,
              currentSlot: telemetry.slot?.toLocaleString('pt-BR') ?? '0',
            })}
          </span>
        </div>
      );
    }
    if (voucherValidation.expiryStatus === 'invalid') {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-error">
          <XCircle className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>O slot de expiração deve ser um número inteiro positivo.</span>
        </div>
      );
    }
    if (
      voucherValidation.expiryStatus === 'pending_telemetry' &&
      voucherValidation.expirySlot !== null
    ) {
      return (
        <div className="flex items-center gap-2.5 text-xs sm:text-sm text-on-surface-variant">
          <Clock className="w-4 h-4 shrink-0 text-tertiary" aria-hidden="true" />
          <span>
            {t('royalties.expiryPendingTelemetry', {
              expirySlot: voucherValidation.expirySlot.toLocaleString('pt-BR'),
            })}
          </span>
        </div>
      );
    }
    return (
      <div className="flex items-center gap-2.5 text-xs sm:text-sm text-on-surface-variant">
        <Clock className="w-4 h-4 shrink-0" aria-hidden="true" />
        <span>{t('royalties.expiryPending')}</span>
      </div>
    );
  };

  const stepsMeta: Array<{
    step: SettlementStep;
    title: string;
    subtitle: string;
  }> = [
    {
      step: 1,
      title: t('royalties.step1Title'),
      subtitle: currentStep > 1 ? `${formattedSol} SOL` : t('royalties.stepStatusInProgress'),
    },
    {
      step: 2,
      title: t('royalties.step2Title'),
      subtitle:
        currentStep > 2
          ? isDemo
            ? t('royalties.stepStatusDemo')
            : t('royalties.stepStatusValidated')
          : currentStep === 2
            ? t('royalties.stepStatusInProgress')
            : t('royalties.stepStatusPending'),
    },
    {
      step: 3,
      title: t('royalties.step3Title'),
      subtitle:
        currentStep === 3 ? t('royalties.stepStatusInProgress') : t('royalties.stepStatusPending'),
    },
  ];

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): Guided 3-Step Settlement Workflow */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        {/* Header Card */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            {t('royalties.title')}
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1.5 leading-relaxed">
            {t('royalties.subtitle')}
          </p>
        </div>

        {/* Devnet / Localnet Notice Banner */}
        <div className="bg-surface-container border border-tertiary/30 rounded-xl p-4 flex items-start gap-3">
          <ShieldCheck className="w-4 h-4 text-tertiary shrink-0 mt-0.5" aria-hidden="true" />
          <p className="text-xs text-on-surface-variant leading-relaxed">
            {t('royalties.devnetNoticePrefix')}{' '}
            <strong className="text-on-surface">{t('royalties.devnetNoticeHighlight')}</strong>
            {t('royalties.devnetNoticeSuffix')}
          </p>
        </div>

        {!isDemo && !connected && (
          <ConnectWalletBanner actionLabel={t('royalties.walletActionLabel')} />
        )}

        {/* Guided Stepper Card */}
        <form
          onSubmit={handleSubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl overflow-hidden"
        >
          {/* 3-Step Horizontal Progress Bar */}
          <nav
            aria-label={t('royalties.stepperAriaLabel')}
            className="px-5 sm:px-6 py-4 border-b border-outline-variant bg-surface-container"
          >
            <ol className="grid grid-cols-1 sm:grid-cols-3 gap-4 items-center">
              {stepsMeta.map(({ step, title, subtitle }) => {
                const isCompleted = step < currentStep;
                const isActive = step === currentStep;
                return (
                  <li key={step} className="min-w-0">
                    <button
                      type="button"
                      onClick={() => handleStepHeaderClick(step)}
                      aria-current={isActive ? 'step' : undefined}
                      className="w-full flex items-center gap-3 text-left rounded-lg p-1 -m-1 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
                    >
                      <span
                        className={`w-7 h-7 rounded-full border flex items-center justify-center shrink-0 text-xs font-semibold ${
                          isCompleted
                            ? 'bg-secondary-fixed/15 border-secondary-fixed/40 text-secondary-fixed'
                            : isActive
                              ? 'bg-[#7c3aed]/20 border-[#7c3aed] text-primary'
                              : 'bg-surface-container-high border-outline-variant text-on-surface-variant'
                        }`}
                      >
                        {isCompleted ? <Check className="w-4 h-4" aria-hidden="true" /> : step}
                      </span>
                      <span className="min-w-0">
                        <span
                          className={`block text-xs font-semibold truncate ${
                            isCompleted
                              ? 'text-secondary-fixed'
                              : isActive
                                ? 'text-on-surface'
                                : 'text-on-surface-variant'
                          }`}
                        >
                          {title}
                        </span>
                        <span
                          className={`block text-[11px] truncate ${
                            isActive
                              ? 'text-primary'
                              : isCompleted
                                ? 'text-on-surface-variant font-code-sm'
                                : 'text-outline'
                          }`}
                        >
                          {subtitle}
                        </span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ol>
          </nav>

          {/* Step Body */}
          <div className="p-5 sm:p-6 space-y-5">
            {/* STEP 1: Obra e Valor */}
            {currentStep === 1 && (
              <div className="space-y-4" data-testid="settlement-step-1">
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  {t('royalties.step1Heading')}
                </h2>

                {works.length > 0 && (
                  <div className="space-y-1.5">
                    <span className="block text-xs text-on-surface-variant">
                      {t('royalties.quickSelectLabel')}
                    </span>
                    <div className="flex flex-wrap gap-2">
                      {works.map((w) => (
                        <button
                          key={w.signature}
                          type="button"
                          onClick={() => {
                            setRecordHashInput(w.recordHashHex);
                            if (!recipientInput) {
                              setRecipientInput(w.authority);
                            }
                            setFormError(null);
                          }}
                          className={`px-2.5 py-1.5 rounded-lg border text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low ${
                            recordHashInput.replace(/^0x/i, '').toLowerCase() === w.recordHashHex
                              ? 'bg-surface-container-high border-primary text-primary font-medium'
                              : 'bg-surface-container border-outline-interactive text-on-surface hover:border-outline'
                          }`}
                        >
                          {w.title ? w.title : `0x${w.recordHashHex.slice(0, 8)}...`}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                <FormField id="royalty-record-hash" label={t('royalties.recordHashLabel')}>
                  <input
                    id="royalty-record-hash"
                    type="text"
                    value={recordHashInput}
                    onChange={(e) => setRecordHashInput(e.target.value)}
                    placeholder="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                    className={getFormControlClassName(
                      'primary',
                      'w-full px-3.5 py-2.5 font-code-sm',
                    )}
                  />
                </FormField>

                <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                  <FormField
                    id="royalty-recipient"
                    label={t('royalties.recipientLabel')}
                    className="sm:col-span-2"
                  >
                    <input
                      id="royalty-recipient"
                      type="text"
                      value={recipientInput}
                      onChange={(e) => setRecipientInput(e.target.value)}
                      placeholder={t('royalties.recipientPlaceholder')}
                      className={getFormControlClassName(
                        'primary',
                        'w-full px-3.5 py-2.5 font-code-sm',
                      )}
                    />
                  </FormField>

                  <FormField id="royalty-amount" label={t('royalties.amountLabel')}>
                    <input
                      id="royalty-amount"
                      type="number"
                      min="0.000001"
                      step="0.001"
                      value={amountSol}
                      onChange={(e) => setAmountSol(e.target.value)}
                      className={getFormControlClassName(
                        'primary',
                        'w-full px-3.5 py-2.5 font-code-sm tabular-nums',
                      )}
                    />
                  </FormField>
                </div>

                {formError && (
                  <StatusBanner variant="error">
                    <span>{formError}</span>
                  </StatusBanner>
                )}

                <div className="pt-4 border-t border-outline-variant flex items-center justify-end">
                  <button
                    type="button"
                    onClick={handleAdvanceToStep2}
                    className="px-5 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs sm:text-sm font-semibold transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                  >
                    {t('royalties.continueToVoucher')}
                  </button>
                </div>
              </div>
            )}

            {/* STEP 2: Voucher */}
            {currentStep === 2 && (
              <div className="space-y-5" data-testid="settlement-step-2">
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  {t('royalties.step2Heading')}
                </h2>

                {isDemo && (
                  <StatusBanner variant="info">
                    <span>{t('royalties.demoVoucherNotice')}</span>
                  </StatusBanner>
                )}

                {/* Dashed Upload & Paste Dropzone */}
                <section
                  aria-label={t('royalties.loadJsonButton')}
                  onDragOver={handleDropzoneDragOver}
                  onDragLeave={handleDropzoneDragLeave}
                  onDrop={(e) => void handleDropzoneDrop(e)}
                  onPaste={handleDropzonePaste}
                  data-testid="voucher-dropzone"
                  className={`border-2 border-dashed rounded-xl p-6 sm:p-7 flex flex-col items-center justify-center text-center transition-colors ${
                    isDraggingFile
                      ? 'border-[#7c3aed] bg-[#7c3aed]/10'
                      : 'border-outline-interactive hover:border-[#7c3aed]/60 bg-surface-container'
                  }`}
                >
                  <input
                    ref={fileInputRef}
                    id="voucher-file-upload"
                    type="file"
                    accept=".json,application/json"
                    onChange={(e) => void handleVoucherFileChange(e)}
                    className="sr-only"
                    tabIndex={-1}
                    aria-hidden="true"
                  />
                  <div className="w-10 h-10 rounded-full bg-surface-container-high border border-outline-variant flex items-center justify-center mb-3 text-on-surface-variant">
                    <UploadCloud className="w-5 h-5" aria-hidden="true" />
                  </div>
                  <p className="text-sm text-on-surface font-medium">
                    {t('royalties.dropzonePromptPrefix')}{' '}
                    <span className="font-code-sm text-primary">
                      {voucherFileName ?? t('royalties.dropzonePromptFilename')}
                    </span>{' '}
                    {t('royalties.dropzonePromptSuffix')}
                  </p>
                  <div className="mt-4 flex flex-wrap items-center justify-center gap-2.5">
                    <button
                      type="button"
                      onClick={() => fileInputRef.current?.click()}
                      className="px-3.5 py-1.5 rounded-lg bg-surface-container-high hover:bg-surface-container-highest border border-outline-interactive text-xs font-medium text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      {t('royalties.loadJsonButton')}
                    </button>
                    <button
                      type="button"
                      onClick={() => void handlePasteButtonClick()}
                      className="px-3.5 py-1.5 rounded-lg bg-surface-container-low hover:bg-surface-container-high border border-outline-interactive text-xs font-medium text-on-surface-variant hover:text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      {t('royalties.pasteButton')}
                    </button>
                  </div>
                </section>

                {/* Inline JSON Paste Area */}
                {showPasteArea && (
                  <div className="space-y-2.5 p-4 rounded-xl bg-surface-container border border-outline-variant">
                    <FormField id="voucher-json-paste" label={t('royalties.pasteLabel')}>
                      <textarea
                        ref={pasteTextareaRef}
                        id="voucher-json-paste"
                        rows={4}
                        value={voucherJsonDraft}
                        onChange={(e) => setVoucherJsonDraft(e.target.value)}
                        placeholder={t('royalties.pastePlaceholder')}
                        className={getFormControlClassName(
                          'primary',
                          'w-full px-3.5 py-2 font-code-sm',
                        )}
                      />
                    </FormField>
                    <div className="flex justify-end">
                      <button
                        type="button"
                        onClick={() => applyVoucherJson(voucherJsonDraft)}
                        className="px-3.5 py-1.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors"
                      >
                        {t('royalties.applyPastedJson')}
                      </button>
                    </div>
                  </div>
                )}

                {/* Compact Two-Row Live Verification Status Box */}
                {!isDemo && (
                  <div
                    role="status"
                    aria-live="polite"
                    aria-atomic="true"
                    className={statusBoxClassName}
                    data-testid="voucher-verification-status"
                  >
                    {renderAuthorityRow()}
                    {renderExpiryRow()}
                  </div>
                )}

                {/* AKG-MMR-v2 Serialized Inclusion Proof */}
                <FormField
                  id="royalty-mmr-proof"
                  label="Prova de Inclusão AKG-MMR-v2 Serializada (hexadecimal)"
                >
                  <textarea
                    id="royalty-mmr-proof"
                    rows={3}
                    value={proofHexInput}
                    onChange={(e) => setProofHexInput(e.target.value)}
                    placeholder="Bytes hexadecimais da prova Borsh vinculando (record_hash, recipient)..."
                    className={getFormControlClassName(
                      'primary',
                      'w-full px-3.5 py-2.5 text-xs font-code-sm',
                    )}
                  />
                </FormField>

                {/* Secondary Disclosure for Manual Overrides */}
                <div>
                  <button
                    type="button"
                    aria-expanded={showManualFields}
                    aria-controls="manual-voucher-fields"
                    onClick={() => setShowManualFields((prev) => !prev)}
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-on-surface-variant hover:text-primary underline underline-offset-4 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary rounded"
                  >
                    <span>{t('royalties.manualFieldsToggle')}</span>
                    {showManualFields ? (
                      <ChevronUp className="w-3.5 h-3.5" aria-hidden="true" />
                    ) : (
                      <ChevronDown className="w-3.5 h-3.5" aria-hidden="true" />
                    )}
                  </button>

                  {showManualFields && (
                    <div
                      id="manual-voucher-fields"
                      className="mt-4 pt-4 border-t border-outline-variant/60 space-y-3"
                    >
                      <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                        <FormField
                          id="voucher-authority"
                          label={t('royalties.manualAuthorityLabel')}
                          className="sm:col-span-2"
                        >
                          <input
                            id="voucher-authority"
                            type="text"
                            value={voucherAuthorityInput}
                            onChange={(e) => {
                              setAuthorityTouched(true);
                              setVoucherParseError(null);
                              setVoucherAuthorityInput(e.target.value);
                            }}
                            placeholder={t('royalties.manualAuthorityPlaceholder')}
                            className={getFormControlClassName(
                              'primary',
                              'w-full px-3.5 py-2.5 font-code-sm',
                            )}
                          />
                        </FormField>

                        <FormField
                          id="voucher-expiry-slot"
                          label={t('royalties.manualExpirySlotLabel')}
                        >
                          <input
                            id="voucher-expiry-slot"
                            type="text"
                            inputMode="numeric"
                            value={expirySlotInput}
                            onChange={(e) => {
                              setVoucherParseError(null);
                              setExpirySlotInput(e.target.value);
                            }}
                            placeholder="295000000"
                            className={getFormControlClassName(
                              'primary',
                              'w-full px-3.5 py-2.5 font-code-sm tabular-nums',
                            )}
                          />
                        </FormField>
                      </div>

                      <FormField
                        id="voucher-settlement-id"
                        label={t('royalties.manualSettlementIdLabel')}
                      >
                        <input
                          id="voucher-settlement-id"
                          type="text"
                          value={settlementIdInput}
                          onChange={(e) => {
                            setVoucherParseError(null);
                            setSettlementIdInput(e.target.value);
                          }}
                          placeholder="0123456789abcdef..."
                          className={getFormControlClassName(
                            'primary',
                            'w-full px-3.5 py-2.5 font-code-sm',
                          )}
                        />
                      </FormField>

                      <FormField id="voucher-signature" label={t('royalties.manualSignatureLabel')}>
                        <input
                          id="voucher-signature"
                          type="text"
                          value={voucherSignatureInput}
                          onChange={(e) => {
                            setVoucherParseError(null);
                            setVoucherSignatureInput(e.target.value);
                          }}
                          placeholder="Assinatura Ed25519 de 64 bytes em hexadecimal..."
                          className={getFormControlClassName(
                            'primary',
                            'w-full px-3.5 py-2.5 font-code-sm',
                          )}
                        />
                      </FormField>
                    </div>
                  )}
                </div>

                {(voucherParseError || formError) && (
                  <StatusBanner variant="error">
                    <span>{voucherParseError ?? formError}</span>
                  </StatusBanner>
                )}

                {/* Bottom Action Bar */}
                <div className="pt-4 border-t border-outline-variant flex items-center justify-between gap-4">
                  <button
                    type="button"
                    onClick={() => {
                      setFormError(null);
                      setCurrentStep(1);
                    }}
                    className="px-4 py-2 rounded-lg border border-outline-interactive hover:border-outline bg-transparent hover:bg-surface-container text-xs sm:text-sm font-medium text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    {t('royalties.backButton')}
                  </button>
                  <button
                    type="button"
                    onClick={handleAdvanceToStep3}
                    className="px-5 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs sm:text-sm font-semibold transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                  >
                    {t('royalties.continueToReview')}
                  </button>
                </div>
              </div>
            )}

            {/* STEP 3: Revisar e Assinar */}
            {currentStep === 3 && (
              <div className="space-y-5" data-testid="settlement-step-3">
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  {t('royalties.step3Heading')}
                </h2>

                {/* Plain-language Confirmation Summary */}
                <dl className="rounded-xl bg-surface-container border border-outline-variant divide-y divide-outline-variant/60 text-xs sm:text-sm">
                  <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
                    <dt className="text-on-surface-variant">{t('royalties.reviewWorkLabel')}</dt>
                    <dd className="font-medium text-on-surface text-right">
                      {selectedWorkRecord?.title ??
                        `0x${recordHashInput.replace(/^0x/i, '').slice(0, 12)}...`}
                    </dd>
                  </div>
                  <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
                    <dt className="text-on-surface-variant">
                      {t('royalties.reviewRecipientLabel')}
                    </dt>
                    <dd className="font-code-sm text-on-surface break-all text-right">
                      {truncateAddress(recipientInput.trim(), 8, 8)}
                    </dd>
                  </div>
                  <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
                    <dt className="text-on-surface-variant">{t('royalties.reviewAmountLabel')}</dt>
                    <dd className="font-semibold text-secondary-fixed tabular-nums text-right">
                      {formattedSol} SOL
                    </dd>
                  </div>
                  <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
                    <dt className="text-on-surface-variant">{t('royalties.reviewVoucherLabel')}</dt>
                    <dd className="text-secondary-fixed font-medium text-right">
                      {isDemo
                        ? t('royalties.reviewVoucherDemo')
                        : voucherValidation.remainingSlots !== null
                          ? t('royalties.expiryValidWithSlots', {
                              slots: voucherValidation.remainingSlots.toLocaleString('pt-BR'),
                            })
                          : t('royalties.stepStatusValidated')}
                    </dd>
                  </div>
                </dl>

                {/* Optional Technical Details Disclosure */}
                <div className="rounded-lg border border-outline-variant/80 bg-surface-container/60">
                  <button
                    type="button"
                    aria-expanded={showTechnicalDetails}
                    aria-controls="step3-technical-details"
                    onClick={() => setShowTechnicalDetails((prev) => !prev)}
                    className="w-full px-4 py-3 flex items-center justify-between text-xs font-medium text-on-surface-variant hover:text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary rounded-lg"
                  >
                    <span>{t('royalties.technicalDetailsToggle')}</span>
                    {showTechnicalDetails ? (
                      <ChevronUp className="w-4 h-4" aria-hidden="true" />
                    ) : (
                      <ChevronDown className="w-4 h-4" aria-hidden="true" />
                    )}
                  </button>

                  {showTechnicalDetails && (
                    <dl
                      id="step3-technical-details"
                      data-testid="step3-technical-details"
                      className="px-4 pb-3.5 pt-1 border-t border-outline-variant/60 space-y-2 text-xs font-code-sm"
                    >
                      <div className="flex flex-wrap justify-between gap-2">
                        <dt className="text-on-surface-variant">
                          {t('royalties.technicalInstructionLabel')}
                        </dt>
                        <dd className="text-primary">settleRoyalty</dd>
                      </div>
                      <div className="flex flex-wrap justify-between gap-2">
                        <dt className="text-on-surface-variant">
                          {t('royalties.technicalProgramLabel')}
                        </dt>
                        <dd className="text-tertiary break-all">
                          arkhe_verify ({truncateAddress(programId, 6, 6)})
                        </dd>
                      </div>
                      <div className="flex flex-wrap justify-between gap-2">
                        <dt className="text-on-surface-variant">
                          {t('royalties.technicalLamportsLabel')}
                        </dt>
                        <dd className="text-secondary-fixed tabular-nums">
                          {lamportsPreview.toLocaleString('pt-BR')} lamports (u64)
                        </dd>
                      </div>
                      <div className="flex flex-col gap-0.5">
                        <dt className="text-on-surface-variant">
                          {t('royalties.technicalRecordHashLabel')}
                        </dt>
                        <dd className="text-on-surface break-all">
                          0x{recordHashInput.replace(/^0x/i, '').toLowerCase()}
                        </dd>
                      </div>
                      {!isDemo && (
                        <>
                          <div className="flex flex-wrap justify-between gap-2">
                            <dt className="text-on-surface-variant">
                              {t('royalties.technicalAuthorityLabel')}
                            </dt>
                            <dd className="text-on-surface break-all">
                              {truncateAddress(voucherAuthorityInput.trim(), 8, 8)}
                            </dd>
                          </div>
                          <div className="flex flex-wrap justify-between gap-2">
                            <dt className="text-on-surface-variant">
                              {t('royalties.technicalExpirySlotLabel')}
                            </dt>
                            <dd className="text-on-surface tabular-nums">
                              {expirySlotInput.trim()}
                            </dd>
                          </div>
                          <div className="flex flex-col gap-0.5">
                            <dt className="text-on-surface-variant">
                              {t('royalties.technicalSettlementIdLabel')}
                            </dt>
                            <dd className="text-on-surface break-all">
                              {settlementIdInput.trim()}
                            </dd>
                          </div>
                        </>
                      )}
                    </dl>
                  )}
                </div>

                {formError && (
                  <StatusBanner variant="error">
                    <span>{formError}</span>
                  </StatusBanner>
                )}

                {lastSig && (
                  <StatusBanner variant="success">
                    <span>
                      {isDemo ? t('royalties.successDemo') : t('royalties.successLive')}
                      <code className="font-code-sm break-all">{lastSig}</code>
                    </span>
                  </StatusBanner>
                )}

                {/* Bottom Action Bar */}
                <div className="pt-4 border-t border-outline-variant flex items-center justify-between gap-4">
                  <button
                    type="button"
                    onClick={() => {
                      setFormError(null);
                      setCurrentStep(2);
                    }}
                    className="px-4 py-2 rounded-lg border border-outline-interactive hover:border-outline bg-transparent hover:bg-surface-container text-xs sm:text-sm font-medium text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    {t('royalties.backButton')}
                  </button>
                  <button
                    type="submit"
                    disabled={(!isDemo && !connected) || isSubmitting}
                    className="px-5 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs sm:text-sm font-semibold transition-colors inline-flex items-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                  >
                    {isSubmitting ? (
                      <>
                        <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
                        <span>{t('royalties.submitting')}</span>
                      </>
                    ) : (
                      <>
                        <Send className="w-4 h-4" aria-hidden="true" />
                        <span>
                          {isDemo ? t('royalties.submitDemo') : t('royalties.submitLive')}
                        </span>
                      </>
                    )}
                  </button>
                </div>
              </div>
            )}
          </div>
        </form>
      </section>

      {/* Right Column (35%): Wallet Activity Panel */}
      <ActivityFeedPanel />
    </div>
  );
}
