import { ShieldCheck } from 'lucide-react';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { StatusBanner } from '../components/StatusBanner';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';
import { useSolanaCopy } from '../i18n/solanaCopy';
import { RoyaltyReviewStep } from './royalties/RoyaltyReviewStep';
import { RoyaltyStepperHeader, type SettlementStep } from './royalties/RoyaltyStepperHeader';
import { RoyaltyVoucherStep } from './royalties/RoyaltyVoucherStep';
import { RoyaltyWorkStep } from './royalties/RoyaltyWorkStep';
import { useRoyaltySettlementFlow } from './royalties/useRoyaltySettlementFlow';

export interface RoyaltiesSolanaBlinksProps {
  initialStep?: SettlementStep;
  initialShowManualFields?: boolean;
}

export default function RoyaltiesSolanaBlinks({
  initialStep = 1,
  initialShowManualFields = false,
}: RoyaltiesSolanaBlinksProps = {}) {
  const { t } = useSolanaCopy();
  const flow = useRoyaltySettlementFlow(initialStep);

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            {t('royalties.title')}
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1.5 leading-relaxed">
            {t('royalties.subtitle')}
          </p>
        </div>

        <div className="bg-surface-container border border-tertiary/30 rounded-xl p-4 flex items-start gap-3">
          <ShieldCheck className="w-4 h-4 text-tertiary shrink-0 mt-0.5" aria-hidden="true" />
          <p className="text-xs text-on-surface-variant leading-relaxed">
            {t('royalties.devnetNoticePrefix')}{' '}
            <strong className="text-on-surface">{t('royalties.devnetNoticeHighlight')}</strong>
            {t('royalties.devnetNoticeSuffix')}
          </p>
        </div>

        {flow.deepLinkState.status === 'valid' && (
          <StatusBanner
            variant="info"
            title={t('royalties.deepLinkHydratedTitle')}
            dataTestId="royalty-deeplink-banner"
          >
            <p className="leading-relaxed">{t('royalties.deepLinkHydratedDescription')}</p>
            <div className="mt-1.5 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-on-surface-variant">
              <span>
                {t('royalties.deepLinkClusterLabel')}{' '}
                <code className="font-code-sm text-on-surface">
                  {flow.deepLinkState.data.cluster}
                </code>
              </span>
              {flow.deepLinkState.data.memo && (
                <span>
                  {t('royalties.deepLinkMemoLabel')}{' '}
                  <strong className="text-on-surface font-medium">
                    {flow.deepLinkState.data.memo}
                  </strong>
                </span>
              )}
            </div>
          </StatusBanner>
        )}

        {flow.deepLinkState.status === 'invalid' && (
          <StatusBanner
            variant="error"
            title={t('royalties.deepLinkInvalidTitle')}
            dataTestId="royalty-deeplink-error"
          >
            <span>{flow.deepLinkState.error}</span>
          </StatusBanner>
        )}

        {!flow.isDemo && !flow.connected && (
          <ConnectWalletBanner actionLabel={t('royalties.walletActionLabel')} />
        )}

        <form
          onSubmit={flow.handleSubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl overflow-hidden"
        >
          <RoyaltyStepperHeader
            currentStep={flow.currentStep}
            formattedSol={flow.formattedSol}
            isDemo={flow.isDemo}
            onStepClick={flow.handleStepHeaderClick}
          />

          <div className="p-5 sm:p-6 space-y-5">
            {flow.currentStep === 1 && (
              <RoyaltyWorkStep
                works={flow.works}
                recordHashInput={flow.recordHashInput}
                recipientInput={flow.recipientInput}
                amountSol={flow.amountSol}
                formError={flow.formError}
                onSelectWork={flow.handleSelectWork}
                onRecordHashChange={flow.setRecordHashInput}
                onRecipientChange={flow.setRecipientInput}
                onAmountSolChange={flow.setAmountSol}
                onContinue={flow.handleAdvanceToStep2}
              />
            )}

            {flow.currentStep === 2 && (
              <RoyaltyVoucherStep
                isDemo={flow.isDemo}
                currentSlot={flow.currentSlot}
                initialShowManualFields={initialShowManualFields}
                voucherAuthorityInput={flow.voucherAuthorityInput}
                settlementIdInput={flow.settlementIdInput}
                expirySlotInput={flow.expirySlotInput}
                voucherSignatureInput={flow.voucherSignatureInput}
                proofHexInput={flow.proofHexInput}
                voucherFileName={flow.voucherFileName}
                voucherParseError={flow.voucherParseError}
                formError={flow.formError}
                voucherValidation={flow.voucherValidation}
                onApplyVoucherJson={flow.applyVoucherJson}
                onAuthorityChange={flow.handleAuthorityChange}
                onSettlementIdChange={flow.handleSettlementIdChange}
                onExpirySlotChange={flow.handleExpirySlotChange}
                onSignatureChange={flow.handleSignatureChange}
                onProofHexChange={flow.setProofHexInput}
                onClearFormError={() => flow.setFormError(null)}
                onBack={() => {
                  flow.setFormError(null);
                  flow.setCurrentStep(1);
                }}
                onContinue={flow.handleAdvanceToStep3}
              />
            )}

            {flow.currentStep === 3 && (
              <RoyaltyReviewStep
                isDemo={flow.isDemo}
                connected={flow.connected}
                isSubmitting={flow.isSubmitting}
                selectedWorkTitle={flow.selectedWorkTitle}
                recordHashInput={flow.recordHashInput}
                recipientInput={flow.recipientInput}
                formattedSol={flow.formattedSol}
                lamportsPreview={flow.lamportsPreview}
                programId={flow.programId}
                settlementInstruction={flow.settlementInstruction}
                voucherAuthorityInput={flow.voucherAuthorityInput}
                expirySlotInput={flow.expirySlotInput}
                settlementIdInput={flow.settlementIdInput}
                voucherValidation={flow.voucherValidation}
                balanceSol={flow.balanceSol}
                txPreview={flow.txPreview}
                explorerUrl={flow.explorerUrl}
                formError={flow.formError}
                lastSig={flow.lastSig}
                onRetryPreview={flow.retryPreview}
                onBack={() => {
                  flow.setFormError(null);
                  flow.setLastSig(null);
                  flow.setCurrentStep(2);
                }}
              />
            )}
          </div>
        </form>
      </section>

      <ActivityFeedPanel />
    </div>
  );
}
