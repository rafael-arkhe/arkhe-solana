import { FormField } from '../../components/FormField';
import { getFormControlClassName } from '../../components/formStyles';
import { StatusBanner } from '../../components/StatusBanner';
import { useSolanaCopy } from '../../i18n/solanaCopy';
import type { WorkspaceWorkRecord } from '../../solana/SolanaWorkspaceContext';

export interface RoyaltyWorkStepProps {
  works: WorkspaceWorkRecord[];
  recordHashInput: string;
  recipientInput: string;
  amountSol: string;
  formError: string | null;
  onSelectWork: (work: WorkspaceWorkRecord) => void;
  onRecordHashChange: (value: string) => void;
  onRecipientChange: (value: string) => void;
  onAmountSolChange: (value: string) => void;
  onContinue: () => void;
}

export function RoyaltyWorkStep({
  works,
  recordHashInput,
  recipientInput,
  amountSol,
  formError,
  onSelectWork,
  onRecordHashChange,
  onRecipientChange,
  onAmountSolChange,
  onContinue,
}: RoyaltyWorkStepProps) {
  const { t } = useSolanaCopy();

  return (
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
                onClick={() => onSelectWork(w)}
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
          onChange={(e) => onRecordHashChange(e.target.value)}
          placeholder="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
          className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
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
            onChange={(e) => onRecipientChange(e.target.value)}
            placeholder={t('royalties.recipientPlaceholder')}
            className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
          />
        </FormField>

        <FormField id="royalty-amount" label={t('royalties.amountLabel')}>
          <input
            id="royalty-amount"
            type="number"
            min="0.000001"
            step="0.001"
            value={amountSol}
            onChange={(e) => onAmountSolChange(e.target.value)}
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
          onClick={onContinue}
          className="px-5 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs sm:text-sm font-semibold transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
        >
          {t('royalties.continueToVoucher')}
        </button>
      </div>
    </div>
  );
}
