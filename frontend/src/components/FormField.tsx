import type { ReactNode } from 'react';

export interface FormFieldProps {
  id: string;
  label: string;
  children: ReactNode;
  labelAction?: ReactNode;
  srOnlyLabel?: boolean;
  className?: string;
}

export function FormField({
  id,
  label,
  children,
  labelAction,
  srOnlyLabel = false,
  className = '',
}: FormFieldProps) {
  const labelElement = (
    <label
      htmlFor={id}
      className={
        srOnlyLabel
          ? 'sr-only'
          : 'block text-xs font-medium text-on-surface-variant'
      }
    >
      {label}
    </label>
  );

  return (
    <div className={`space-y-1.5 ${className}`.trim()}>
      {labelAction ? (
        <div className="flex items-center justify-between gap-2">
          {labelElement}
          {labelAction}
        </div>
      ) : (
        labelElement
      )}
      {children}
    </div>
  );
}
