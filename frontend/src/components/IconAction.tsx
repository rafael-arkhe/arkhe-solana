import type { AnchorHTMLAttributes, ButtonHTMLAttributes, ReactNode } from 'react';

const BASE_ICON_ACTION_CLASSES =
  'inline-flex items-center justify-center min-w-6 min-h-6 p-1.5 rounded-md transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary';

export interface IconActionButtonProps
  extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'aria-label'> {
  'aria-label': string;
  children: ReactNode;
}

export function IconActionButton({
  'aria-label': ariaLabel,
  title,
  type = 'button',
  className = '',
  children,
  ...rest
}: IconActionButtonProps) {
  return (
    <button
      type={type}
      aria-label={ariaLabel}
      title={title ?? ariaLabel}
      className={`${BASE_ICON_ACTION_CLASSES} ${className}`.trim()}
      {...rest}
    >
      {children}
    </button>
  );
}

export interface IconActionLinkProps
  extends Omit<AnchorHTMLAttributes<HTMLAnchorElement>, 'aria-label'> {
  href: string;
  'aria-label': string;
  children: ReactNode;
}

export function IconActionLink({
  href,
  'aria-label': ariaLabel,
  title,
  className = '',
  children,
  ...rest
}: IconActionLinkProps) {
  return (
    <a
      href={href}
      aria-label={ariaLabel}
      title={title ?? ariaLabel}
      className={`${BASE_ICON_ACTION_CLASSES} ${className}`.trim()}
      {...rest}
    >
      {children}
    </a>
  );
}
