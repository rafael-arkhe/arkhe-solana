import type { AnchorHTMLAttributes, ButtonHTMLAttributes, ReactNode } from 'react';

const ICON_ACTION_BASE_CLASS =
  'inline-flex items-center justify-center min-w-6 min-h-6 p-1.5 rounded-md text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high/60 transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-1 focus-visible:ring-offset-surface-container-low shrink-0';

export interface IconActionButtonProps
  extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'aria-label'> {
  'aria-label': string;
  children: ReactNode;
}

/**
 * Accessible icon-only button enforcing a 24x24 CSS pixel minimum target size
 * (WCAG 2.2 SC 2.5.8 / Technique C42) and explicit accessible name (ARIA14).
 */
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
      className={`${ICON_ACTION_BASE_CLASS} ${className}`.trim()}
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
  external?: boolean;
  children: ReactNode;
}

/**
 * Accessible icon-only link enforcing a 24x24 CSS pixel minimum target size
 * (WCAG 2.2 SC 2.5.8 / Technique C42) and explicit accessible name (ARIA14).
 */
export function IconActionLink({
  href,
  'aria-label': ariaLabel,
  title,
  external = false,
  target,
  rel,
  className = '',
  children,
  ...rest
}: IconActionLinkProps) {
  const resolvedTarget = target ?? (external ? '_blank' : undefined);
  const resolvedRel =
    rel ?? (resolvedTarget === '_blank' ? 'noopener noreferrer' : undefined);

  return (
    <a
      href={href}
      aria-label={ariaLabel}
      title={title ?? ariaLabel}
      target={resolvedTarget}
      rel={resolvedRel}
      className={`${ICON_ACTION_BASE_CLASS} ${className}`.trim()}
      {...rest}
    >
      {children}
    </a>
  );
}
