import { Check } from 'lucide-react';
import { useSolanaCopy } from '../../i18n/solanaCopy';

export type SettlementStep = 1 | 2 | 3;

export interface RoyaltyStepperHeaderProps {
  currentStep: SettlementStep;
  formattedSol: string;
  isDemo: boolean;
  onStepClick: (step: SettlementStep) => void;
}

export function RoyaltyStepperHeader({
  currentStep,
  formattedSol,
  isDemo,
  onStepClick,
}: RoyaltyStepperHeaderProps) {
  const { t } = useSolanaCopy();

  const stepsMeta: Array<{ step: SettlementStep; title: string; subtitle: string }> = [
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
                onClick={() => onStepClick(step)}
                aria-current={isActive ? 'step' : undefined}
                className={`w-full flex items-center gap-3 text-left rounded-lg p-1 -m-1 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container ${
                  !isActive && !isCompleted ? 'opacity-70 hover:opacity-100' : ''
                }`}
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
  );
}
