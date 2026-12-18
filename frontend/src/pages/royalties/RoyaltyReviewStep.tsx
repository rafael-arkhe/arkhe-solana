import { ChevronDown, ChevronUp, Loader2, Send } from 'lucide-react';
import { useState } from 'react';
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
  voucherAuthorityInput: string;
  expirySlotInput: string;
  settlementIdInput: string;
  voucherValidation: VoucherValidationResult;
  balanceSol?: number | null;
  txPreview?: RoyaltyTxPreviewState | null;
  explorerUrl?: string | null;
  formError: string | null;
  lastSig: string | null;
  onBack: () => void;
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
  voucherAuthorityInput,
  expirySlotInput,
  settlementIdInput,
  voucherValidation,
  formError,
  lastSig,
  onBack,
}: RoyaltyReviewStepProps) {
  const { t } = useSolanaCopy();
  const [showTechnicalDetails, setShowTechnicalDetails] = useState(false);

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
          onClick={onBack}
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
              <span>{isDemo ? t('royalties.submitDemo') : t('royalties.submitLive')}</span>
            </>
          )}
        </button>
      </div>
    </div>
  );
}
