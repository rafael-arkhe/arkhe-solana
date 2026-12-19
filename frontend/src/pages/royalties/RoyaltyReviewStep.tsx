import { LAMPORTS_PER_SOL } from '@solana/web3.js';
import {
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  ExternalLink,
  Loader2,
  RotateCcw,
  Send,
} from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { StatusBanner } from '../../components/StatusBanner';
import { useSolanaCopy } from '../../i18n/solanaCopy';
import { truncateAddress } from '../../solana/config';
import type { VoucherValidationResult } from '../../solana/settlementVoucher';

export interface RoyaltyTxPreviewState {
  isLoading: boolean;
  feeLamports: number | null;
  rentLamports: number | null;
  simulationError: string | null;
}

export interface RoyaltyReviewStepProps {
  isDemo: boolean;
  connected: boolean;
  isSubmitting: boolean;
  selectedWorkTitle: string | null;
  recordHashInput: string;
  recipientInput: string;
  formattedSol: string;
  lamportsPreview: bigint;
  programId: string;
  settlementInstruction?: 'settleRoyalty' | 'settleRoyaltyWithMmrProof';
  voucherAuthorityInput: string;
  expirySlotInput: string;
  settlementIdInput: string;
  voucherValidation: VoucherValidationResult;
  balanceSol?: number | null;
  txPreview?: RoyaltyTxPreviewState | null;
  explorerUrl?: string | null;
  formError: string | null;
  lastSig: string | null;
  onRetryPreview?: () => void;
  onBack: () => void;
}

function formatSolAmount(sol: number): string {
  return sol.toLocaleString('pt-BR', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 6,
  });
}

export function RoyaltyReviewStep({
  isDemo,
  connected,
  isSubmitting,
  selectedWorkTitle,
  recordHashInput,
  recipientInput,
  formattedSol,
  lamportsPreview,
  programId,
  settlementInstruction = 'settleRoyalty',
  voucherAuthorityInput,
  expirySlotInput,
  settlementIdInput,
  voucherValidation,
  balanceSol,
  txPreview,
  explorerUrl,
  formError,
  lastSig,
  onRetryPreview,
  onBack,
}: RoyaltyReviewStepProps) {
  const { t } = useSolanaCopy();
  const [showTechnicalDetails, setShowTechnicalDetails] = useState(false);
  const [copiedSigValue, setCopiedSigValue] = useState<string | null>(null);
  const [copyFeedbackState, setCopyFeedbackState] = useState<{
    sig: string;
    message: string;
  } | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const copiedSig = lastSig !== null && copiedSigValue === lastSig;
  const copyFeedback =
    lastSig !== null && copyFeedbackState?.sig === lastSig ? copyFeedbackState.message : null;

  const showLivePreview =
    !isDemo && connected && (txPreview != null || typeof balanceSol === 'number');
  const feeLamports = txPreview?.feeLamports ?? null;
  const rentLamports = txPreview?.rentLamports ?? null;
  const hasSimulationError = Boolean(txPreview?.simulationError);
  const isFeeEstimateUnavailable =
    feeLamports == null || rentLamports == null || hasSimulationError;
  const estimatedTotalLamports = isFeeEstimateUnavailable
    ? null
    : lamportsPreview + BigInt(feeLamports) + BigInt(rentLamports);
  const estimatedTotalSol =
    estimatedTotalLamports !== null ? Number(estimatedTotalLamports) / LAMPORTS_PER_SOL : null;
  const hasBalance = typeof balanceSol === 'number' && Number.isFinite(balanceSol);
  const balanceLamports = hasBalance ? BigInt(Math.floor(balanceSol * LAMPORTS_PER_SOL)) : null;
  const hasInsufficientBalance =
    !isDemo &&
    balanceLamports !== null &&
    estimatedTotalLamports !== null &&
    estimatedTotalLamports > balanceLamports;
  const isSubmitBlocked =
    (!isDemo && !connected) ||
    isSubmitting ||
    hasInsufficientBalance ||
    hasSimulationError ||
    Boolean(txPreview?.isLoading);

  const handleCopySignature = async () => {
    if (!lastSig) return;
    try {
      await navigator.clipboard.writeText(lastSig);
      setCopiedSigValue(lastSig);
      setCopyFeedbackState({
        sig: lastSig,
        message: t('royalties.signatureCopiedAnnouncement'),
      });
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedSigValue(null);
      }, 2500);
    } catch {
      setCopiedSigValue(null);
      setCopyFeedbackState({
        sig: lastSig,
        message: t('royalties.copySignatureError'),
      });
    }
  };

  return (
    <div className="space-y-5" data-testid="settlement-step-3">
      <h2 className="font-headline-sm text-base font-semibold text-on-surface">
        {t('royalties.step3Heading')}
      </h2>

      {/* Plain-language Confirmation Summary */}
      <dl className="rounded-xl bg-surface-container border border-outline-variant divide-y divide-outline-variant/60 text-xs sm:text-sm">
        <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
          <dt className="text-on-surface-variant">{t('royalties.reviewWorkLabel')}</dt>
          <dd className="font-medium text-on-surface text-right">
            {selectedWorkTitle ?? `0x${recordHashInput.replace(/^0x/i, '').slice(0, 12)}...`}
          </dd>
        </div>
        <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
          <dt className="text-on-surface-variant">{t('royalties.reviewRecipientLabel')}</dt>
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
        {showLivePreview && (
          <>
            <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
              <dt className="text-on-surface-variant">{t('royalties.reviewFeeLabel')}</dt>
              <dd
                data-testid="review-estimated-fee"
                className="font-code-sm text-on-surface tabular-nums text-right"
              >
                {txPreview?.isLoading ? (
                  <span className="inline-flex items-center gap-1.5 text-on-surface-variant">
                    <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                    {t('royalties.reviewPreviewLoading')}
                  </span>
                ) : isFeeEstimateUnavailable ? (
                  '—'
                ) : (
                  `${formatSolAmount(feeLamports / LAMPORTS_PER_SOL)} SOL`
                )}
              </dd>
            </div>
            <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
              <dt className="text-on-surface-variant">{t('royalties.reviewRentLabel')}</dt>
              <dd
                data-testid="review-estimated-rent"
                className="font-code-sm text-on-surface tabular-nums text-right"
              >
                {txPreview?.isLoading || isFeeEstimateUnavailable
                  ? '—'
                  : `${formatSolAmount(rentLamports / LAMPORTS_PER_SOL)} SOL`}
              </dd>
            </div>
            <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2 bg-surface-container-low/50">
              <dt className="font-medium text-on-surface">{t('royalties.reviewTotalLabel')}</dt>
              <dd
                data-testid="review-estimated-total"
                className="font-semibold text-on-surface tabular-nums text-right"
              >
                {txPreview?.isLoading || estimatedTotalSol === null
                  ? '—'
                  : `${formatSolAmount(estimatedTotalSol)} SOL`}
              </dd>
            </div>
            {hasBalance && (
              <div className="px-4 py-3 flex flex-wrap items-center justify-between gap-2">
                <dt className="text-on-surface-variant">{t('royalties.reviewBalanceLabel')}</dt>
                <dd
                  className={`font-code-sm tabular-nums text-right ${
                    hasInsufficientBalance ? 'text-error font-semibold' : 'text-on-surface'
                  }`}
                >
                  {formatSolAmount(balanceSol)} SOL
                </dd>
              </div>
            )}
          </>
        )}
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

      {hasInsufficientBalance && hasBalance && estimatedTotalSol !== null && (
        <StatusBanner variant="error" dataTestId="review-insufficient-balance-alert">
          <span>
            {t('royalties.reviewInsufficientBalance', {
              balance: formatSolAmount(balanceSol),
              total: formatSolAmount(estimatedTotalSol),
            })}
          </span>
        </StatusBanner>
      )}

      {txPreview?.simulationError && (
        <StatusBanner
          variant="error"
          dataTestId="review-simulation-error-alert"
          action={
            onRetryPreview ? (
              <button
                type="button"
                onClick={onRetryPreview}
                disabled={txPreview.isLoading}
                className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-md border border-error/40 hover:bg-error/15 disabled:opacity-50 disabled:cursor-not-allowed text-xs font-medium text-error transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                <RotateCcw className="w-3.5 h-3.5" aria-hidden="true" />
                <span>{t('royalties.reviewRetrySimulation')}</span>
              </button>
            ) : undefined
          }
        >
          <span>
            {t('royalties.reviewSimulationFailed', {
              reason: txPreview.simulationError,
            })}
          </span>
        </StatusBanner>
      )}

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
              <dd className="text-primary">{settlementInstruction}</dd>
            </div>
            <div className="flex flex-wrap justify-between gap-2">
              <dt className="text-on-surface-variant">{t('royalties.technicalProgramLabel')}</dt>
              <dd className="text-tertiary break-all">
                arkhe_verify ({truncateAddress(programId, 6, 6)})
              </dd>
            </div>
            <div className="flex flex-wrap justify-between gap-2">
              <dt className="text-on-surface-variant">{t('royalties.technicalLamportsLabel')}</dt>
              <dd className="text-secondary-fixed tabular-nums">
                {lamportsPreview.toLocaleString('pt-BR')} lamports (u64)
              </dd>
            </div>
            <div className="flex flex-col gap-0.5">
              <dt className="text-on-surface-variant">{t('royalties.technicalRecordHashLabel')}</dt>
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
                  <dd className="text-on-surface tabular-nums">{expirySlotInput.trim()}</dd>
                </div>
                <div className="flex flex-col gap-0.5">
                  <dt className="text-on-surface-variant">
                    {t('royalties.technicalSettlementIdLabel')}
                  </dt>
                  <dd className="text-on-surface break-all">{settlementIdInput.trim()}</dd>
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
        <StatusBanner
          variant="success"
          action={
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => void handleCopySignature()}
                className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-md border border-on-secondary-container/30 hover:bg-on-secondary-container/10 text-xs font-medium text-on-secondary-container transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                {copiedSig ? (
                  <>
                    <Check className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>{t('royalties.signatureCopied')}</span>
                  </>
                ) : (
                  <>
                    <Copy className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>{t('royalties.copySignatureButton')}</span>
                  </>
                )}
              </button>
              {explorerUrl && (
                <a
                  href={explorerUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-md border border-on-secondary-container/30 hover:bg-on-secondary-container/10 text-xs font-medium text-on-secondary-container hover:underline shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  <span>{t('royalties.viewOnExplorer')}</span>
                  <ExternalLink className="w-3.5 h-3.5" aria-hidden="true" />
                </a>
              )}
            </div>
          }
        >
          <div className="space-y-1">
            <span>
              {isDemo ? t('royalties.successDemo') : t('royalties.successLive')}
              <code className="font-code-sm break-all">{lastSig}</code>
            </span>
            <p
              role="status"
              aria-live="polite"
              aria-atomic="true"
              data-testid="copy-signature-status"
              className="sr-only"
            >
              {copyFeedback ?? ''}
            </p>
          </div>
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
          type="submit"
          disabled={isSubmitBlocked}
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
              <span>{isDemo ? t('royalties.submitDemo') : t('royalties.submitLive')}</span>
            </>
          )}
        </button>
      </div>
    </div>
  );
}
