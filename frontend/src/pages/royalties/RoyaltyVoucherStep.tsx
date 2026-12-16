import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  UploadCloud,
  XCircle,
} from 'lucide-react';
import { type ChangeEvent, type ClipboardEvent, type DragEvent, useRef, useState } from 'react';
import { FormField } from '../../components/FormField';
import { getFormControlClassName } from '../../components/formStyles';
import { StatusBanner } from '../../components/StatusBanner';
import { useSolanaCopy } from '../../i18n/solanaCopy';
import type { VoucherValidationResult } from '../../solana/settlementVoucher';

export interface RoyaltyVoucherStepProps {
  isDemo: boolean;
  currentSlot: number | null;
  voucherAuthorityInput: string;
  settlementIdInput: string;
  expirySlotInput: string;
  voucherSignatureInput: string;
  voucherFileName: string | null;
  voucherParseError: string | null;
  formError: string | null;
  voucherValidation: VoucherValidationResult;
  onApplyVoucherJson: (rawJson: string, sourceFileName?: string) => void;
  onAuthorityChange: (value: string) => void;
  onSettlementIdChange: (value: string) => void;
  onExpirySlotChange: (value: string) => void;
  onSignatureChange: (value: string) => void;
  onClearFormError: () => void;
  onBack: () => void;
  onContinue: () => void;
}

export function RoyaltyVoucherStep({
  isDemo,
  currentSlot,
  voucherAuthorityInput,
  settlementIdInput,
  expirySlotInput,
  voucherSignatureInput,
  voucherFileName,
  voucherParseError,
  formError,
  voucherValidation,
  onApplyVoucherJson,
  onAuthorityChange,
  onSettlementIdChange,
  onExpirySlotChange,
  onSignatureChange,
  onClearFormError,
  onBack,
  onContinue,
}: RoyaltyVoucherStepProps) {
  const { t } = useSolanaCopy();
  const [voucherJsonDraft, setVoucherJsonDraft] = useState('');
  const [showPasteArea, setShowPasteArea] = useState(false);
  const [showManualFields, setShowManualFields] = useState(false);
  const [isDraggingFile, setIsDraggingFile] = useState(false);

  const fileInputRef = useRef<HTMLInputElement>(null);
  const pasteTextareaRef = useRef<HTMLTextAreaElement>(null);

  const applyAndClosePaste = (rawJson: string, sourceFileName?: string) => {
    onApplyVoucherJson(rawJson, sourceFileName);
    setShowPasteArea(false);
  };

  const handleVoucherFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    const text = await file.text();
    setVoucherJsonDraft(text);
    applyAndClosePaste(text, file.name);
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
      applyAndClosePaste(text, file.name);
      return;
    }
    const text = event.dataTransfer.getData('text/plain');
    if (text) {
      setVoucherJsonDraft(text);
      applyAndClosePaste(text);
    }
  };

  const handleDropzonePaste = (event: ClipboardEvent<HTMLElement>) => {
    const text = event.clipboardData.getData('text/plain');
    if (text) {
      event.preventDefault();
      setVoucherJsonDraft(text);
      applyAndClosePaste(text);
    }
  };

  const handlePasteButtonClick = async () => {
    onClearFormError();
    if (typeof navigator !== 'undefined' && navigator.clipboard?.readText) {
      try {
        const text = await navigator.clipboard.readText();
        if (text.trim()) {
          setVoucherJsonDraft(text);
          applyAndClosePaste(text);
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
              currentSlot: currentSlot?.toLocaleString('pt-BR') ?? '0',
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

  return (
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
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2 font-code-sm')}
            />
          </FormField>
          <div className="flex justify-end">
            <button
              type="button"
              onClick={() => applyAndClosePaste(voucherJsonDraft)}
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
                  onChange={(e) => onAuthorityChange(e.target.value)}
                  placeholder={t('royalties.manualAuthorityPlaceholder')}
                  className={getFormControlClassName(
                    'primary',
                    'w-full px-3.5 py-2.5 font-code-sm',
                  )}
                />
              </FormField>

              <FormField id="voucher-expiry-slot" label={t('royalties.manualExpirySlotLabel')}>
                <input
                  id="voucher-expiry-slot"
                  type="text"
                  inputMode="numeric"
                  value={expirySlotInput}
                  onChange={(e) => onExpirySlotChange(e.target.value)}
                  placeholder="295000000"
                  className={getFormControlClassName(
                    'primary',
                    'w-full px-3.5 py-2.5 font-code-sm tabular-nums',
                  )}
                />
              </FormField>
            </div>

            <FormField id="voucher-settlement-id" label={t('royalties.manualSettlementIdLabel')}>
              <input
                id="voucher-settlement-id"
                type="text"
                value={settlementIdInput}
                onChange={(e) => onSettlementIdChange(e.target.value)}
                placeholder="0123456789abcdef..."
                className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
              />
            </FormField>

            <FormField id="voucher-signature" label={t('royalties.manualSignatureLabel')}>
              <input
                id="voucher-signature"
                type="text"
                value={voucherSignatureInput}
                onChange={(e) => onSignatureChange(e.target.value)}
                placeholder="Assinatura Ed25519 de 64 bytes em hexadecimal..."
                className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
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
          onClick={onBack}
          className="px-4 py-2 rounded-lg border border-outline-interactive hover:border-outline bg-transparent hover:bg-surface-container text-xs sm:text-sm font-medium text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
        >
          {t('royalties.backButton')}
        </button>
        <button
          type="button"
          onClick={onContinue}
          className="px-5 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs sm:text-sm font-semibold transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
        >
          {t('royalties.continueToReview')}
        </button>
      </div>
    </div>
  );
}
