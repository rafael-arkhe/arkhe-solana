import { AlertCircle, CheckCircle2, Info } from 'lucide-react';
import type { ReactNode } from 'react';

export type StatusBannerVariant = 'error' | 'success' | 'status' | 'info';

export interface StatusBannerProps {
  variant: StatusBannerVariant;
  title?: string;
  children: ReactNode;
  action?: ReactNode;
  icon?: ReactNode | null;
  className?: string;
  atomic?: boolean;
  dataTestId?: string;
}

const VARIANT_STYLES: Record<StatusBannerVariant, string> = {
  error: 'bg-error/10 border-error/60 text-error',
  success: 'bg-secondary-container border-secondary-fixed text-on-secondary-container',
  status: 'bg-surface-container border-secondary-fixed text-on-surface',
  info: 'bg-surface-container border-primary/50 text-on-surface',
};

function renderDefaultIcon(variant: StatusBannerVariant): ReactNode {
  switch (variant) {
    case 'error':
      return <AlertCircle className="w-4 h-4 shrink-0 mt-0.5 text-error" aria-hidden="true" />;
    case 'success':
      return (
        <CheckCircle2
          className="w-4 h-4 shrink-0 mt-0.5 text-on-secondary-container"
          aria-hidden="true"
        />
      );
    case 'status':
    case 'info':
      return <Info className="w-4 h-4 shrink-0 mt-0.5 text-primary" aria-hidden="true" />;
  }
}

export function StatusBanner({
  variant,
  title,
  children,
  action,
  icon,
  className = '',
  atomic = true,
  dataTestId,
}: StatusBannerProps) {
  const isAlert = variant === 'error';
  const renderedIcon = icon === undefined ? renderDefaultIcon(variant) : icon;

  return (
    <div
      data-testid={dataTestId}
      role={isAlert ? 'alert' : 'status'}
      aria-live={isAlert ? undefined : 'polite'}
      aria-atomic={atomic ? 'true' : undefined}
      className={`flex flex-col sm:flex-row sm:items-start justify-between gap-3 p-3 rounded-lg border text-xs ${VARIANT_STYLES[variant]} ${className}`.trim()}
    >
      <div className="flex items-start gap-2.5 min-w-0 flex-1">
        {renderedIcon}
        <div className="min-w-0 flex-1">
          {title && <p className="text-sm font-medium">{title}</p>}
          <div className={title ? 'mt-0.5' : ''}>{children}</div>
        </div>
      </div>
      {action && <div className="shrink-0 self-start sm:self-center">{action}</div>}
    </div>
  );
}
