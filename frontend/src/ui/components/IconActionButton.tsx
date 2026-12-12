import type { MouseEventHandler } from 'react';

export interface IconActionButtonProps {
  icon: string;
  ariaLabel: string;
  className?: string;
  iconClassName?: string;
  onClick?: MouseEventHandler<HTMLButtonElement>;
  disabled?: boolean;
}

export default function IconActionButton({
  icon,
  ariaLabel,
  className = 'p-1.5 rounded hover:bg-surface-container-highest text-on-surface-variant hover:text-on-surface transition-colors',
  iconClassName = 'text-lg',
  onClick,
  disabled,
}: IconActionButtonProps) {
  return (
    <button
      type="button"
      aria-label={ariaLabel}
      className={className}
      onClick={onClick}
      disabled={disabled}
    >
      <span
        className={`material-symbols-outlined ${iconClassName}`.trim()}
        data-icon={icon}
        aria-hidden="true"
      >
        {icon}
      </span>
    </button>
  );
}
