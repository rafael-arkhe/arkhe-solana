import type { ButtonHTMLAttributes } from 'react';

interface FilterTriggerButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'type'> {
  label?: string;
}

export default function FilterTriggerButton({
  label = 'Filtrar',
  className = '',
  ...props
}: FilterTriggerButtonProps) {
  return (
    <button
      type="button"
      className={`inline-flex items-center gap-1.5 whitespace-nowrap px-2.5 py-1 rounded bg-surface-container hover:bg-surface-container-highest border border-outline-variant/30 text-code-sm font-code-sm text-on-surface-variant hover:text-on-surface transition-colors ${className}`.trim()}
      {...props}
    >
      <span
        className="material-symbols-outlined text-sm"
        aria-hidden="true"
        data-icon="filter_list"
      >
        filter_list
      </span>
      <span>{label}</span>
    </button>
  );
}
