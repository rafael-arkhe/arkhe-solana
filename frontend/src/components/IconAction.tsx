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
  const resolvedRel = rel ?? (resolvedTarget === '_blank' ? 'noopener noreferrer' : undefined);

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

/** WCAG 2.2 SC 1.4.10 Reflow minimum viewport width in CSS pixels (1280px at 400% zoom). */
export const WCAG_REFLOW_VIEWPORT_WIDTH_PX = 320;

/** WCAG 2.2 SC 2.5.8 Target Size (Minimum) dimension in CSS pixels. */
export const WCAG_MIN_TARGET_SIZE_PX = 24;

const DEFAULT_TWO_DIMENSIONAL_EXCEPTION_SELECTOR =
  '[data-wcag-2d-exception], table, pre, .overflow-x-auto';

const INTERACTIVE_TARGET_SELECTOR = [
  'a[href]',
  'button',
  'input:not([type="hidden"])',
  'select',
  'textarea',
  '[role="button"]',
  '[role="link"]',
  '[role="switch"]',
  '[role="checkbox"]',
  '[role="radio"]',
  '[role="tab"]',
].join(', ');

const REFLOW_CONTAINER_SELECTOR = 'header, main, nav, section, aside, [role="dialog"], form';

export interface ReflowAndTargetSizeOptions {
  /** Viewport width in CSS pixels (defaults to 320 per WCAG 2.2 SC 1.4.10). */
  viewportWidth?: number;
  /** Minimum pointer target width/height in CSS pixels (defaults to 24 per WCAG 2.2 SC 2.5.8). */
  minTargetSize?: number;
  /** Selector for containers exempt from 1D reflow under WCAG 2.2 SC 1.4.10 (2D content). */
  allowTwoDimensionalSelector?: string;
}

export interface ReflowAndTargetSizeViolation {
  criterion: 'WCAG 2.2 SC 1.4.10' | 'WCAG 2.2 SC 2.5.8';
  element: string;
  message: string;
}

export interface ReflowAndTargetSizeResult {
  viewportWidth: number;
  minTargetSize: number;
  checkedContainers: number;
  checkedTargets: number;
  violations: ReflowAndTargetSizeViolation[];
}

function describeElement(el: Element): string {
  const tag = el.tagName.toLowerCase();
  const id = el.id ? `#${el.id}` : '';
  const testId = el.getAttribute('data-testid');
  const ariaLabel = el.getAttribute('aria-label');
  const suffix = testId
    ? `[data-testid="${testId}"]`
    : ariaLabel
      ? `[aria-label="${ariaLabel}"]`
      : '';
  return `<${tag}${id}${suffix}>`;
}

function getBaseClassTokens(el: Element): string[] {
  const raw = typeof el.className === 'string' ? el.className : '';
  return raw
    .split(/\s+/)
    .map((token) => token.trim())
    .filter((token) => token.length > 0 && !token.includes(':'));
}

function parseTailwindSpacingPx(token: string, prefixes: readonly string[]): number | null {
  for (const prefix of prefixes) {
    if (!token.startsWith(prefix)) continue;
    const value = token.slice(prefix.length);
    const arbitraryPx = value.match(/^\[(\d+(?:\.\d+)?)px\]$/);
    if (arbitraryPx) {
      return Number.parseFloat(arbitraryPx[1]);
    }
    const arbitraryRem = value.match(/^\[(\d+(?:\.\d+)?)rem\]$/);
    if (arbitraryRem) {
      return Number.parseFloat(arbitraryRem[1]) * 16;
    }
    if (/^\d+(?:\.\d+)?$/.test(value)) {
      return Number.parseFloat(value) * 4;
    }
  }
  return null;
}

function parseInlinePx(value: string | undefined): number | null {
  if (!value) return null;
  const trimmed = value.trim();
  const pxMatch = trimmed.match(/^(\d+(?:\.\d+)?)px$/);
  if (pxMatch) return Number.parseFloat(pxMatch[1]);
  const remMatch = trimmed.match(/^(\d+(?:\.\d+)?)rem$/);
  if (remMatch) return Number.parseFloat(remMatch[1]) * 16;
  return null;
}

function isVisuallyHiddenControl(el: HTMLElement): boolean {
  if (el.hidden || el.getAttribute('aria-hidden') === 'true') return true;
  const tokens = getBaseClassTokens(el);
  if (tokens.includes('sr-only') || tokens.includes('hidden')) return true;
  const style = el.style;
  if (style.display === 'none' || style.visibility === 'hidden') return true;
  return false;
}

function isInlineTextLink(el: HTMLElement): boolean {
  if (el.tagName.toLowerCase() !== 'a') return false;
  const tokens = getBaseClassTokens(el);
  const hasBlockOrButtonLayout = tokens.some(
    (t) =>
      t === 'flex' ||
      t === 'inline-flex' ||
      t === 'block' ||
      t === 'inline-block' ||
      t === 'grid' ||
      t.startsWith('p-') ||
      t.startsWith('px-') ||
      t.startsWith('py-') ||
      t.startsWith('min-w-') ||
      t.startsWith('min-h-'),
  );
  if (hasBlockOrButtonLayout) return false;
  return el.closest('p, li, dd, figcaption') !== null;
}

function isWithinTwoDimensionalException(el: Element, exceptionSelector: string): boolean {
  if (!exceptionSelector.trim()) return false;
  return el.matches(exceptionSelector) || el.closest(exceptionSelector) !== null;
}

function checkStaticContainerReflow(
  el: HTMLElement,
  viewportWidth: number,
  violations: ReflowAndTargetSizeViolation[],
): void {
  const tokens = getBaseClassTokens(el);
  const hasMaxWidthClamp = tokens.some(
    (t) => t === 'max-w-full' || t === 'max-w-screen' || t === 'w-full',
  );

  // Check explicit inline pixel width / min-width exceeding viewportWidth
  const inlineWidth = parseInlinePx(el.style.width);
  const inlineMinWidth = parseInlinePx(el.style.minWidth);
  if (inlineWidth !== null && inlineWidth > viewportWidth && !hasMaxWidthClamp) {
    violations.push({
      criterion: 'WCAG 2.2 SC 1.4.10',
      element: describeElement(el),
      message: `Inline width (${inlineWidth}px) exceeds ${viewportWidth}px reflow viewport.`,
    });
  }
  if (inlineMinWidth !== null && inlineMinWidth > viewportWidth) {
    violations.push({
      criterion: 'WCAG 2.2 SC 1.4.10',
      element: describeElement(el),
      message: `Inline min-width (${inlineMinWidth}px) exceeds ${viewportWidth}px reflow viewport.`,
    });
  }

  // Check Tailwind base-breakpoint fixed widths / min-widths > viewportWidth
  for (const token of tokens) {
    const fixedWidth = parseTailwindSpacingPx(token, ['w-']);
    if (fixedWidth !== null && fixedWidth > viewportWidth && !hasMaxWidthClamp) {
      violations.push({
        criterion: 'WCAG 2.2 SC 1.4.10',
        element: describeElement(el),
        message: `Fixed width utility "${token}" (${fixedWidth}px) exceeds ${viewportWidth}px reflow viewport without max-w-full.`,
      });
    }
    const minWidth = parseTailwindSpacingPx(token, ['min-w-']);
    if (minWidth !== null && minWidth > viewportWidth) {
      violations.push({
        criterion: 'WCAG 2.2 SC 1.4.10',
        element: describeElement(el),
        message: `Min-width utility "${token}" (${minWidth}px) exceeds ${viewportWidth}px reflow viewport.`,
      });
    }
  }

  // Check non-wrapping shrink-0 horizontal toolbars containing multiple interactive controls
  const isHorizontalFlex =
    (tokens.includes('flex') || tokens.includes('inline-flex')) && !tokens.includes('flex-col');
  const allowsWrap = tokens.includes('flex-wrap') || tokens.includes('flex-wrap-reverse');
  if (isHorizontalFlex && !allowsWrap && tokens.includes('shrink-0')) {
    const visibleControls = Array.from(
      el.querySelectorAll<HTMLElement>(INTERACTIVE_TARGET_SELECTOR),
    ).filter((ctrl) => !isVisuallyHiddenControl(ctrl));
    if (visibleControls.length >= 3) {
      violations.push({
        criterion: 'WCAG 2.2 SC 1.4.10',
        element: describeElement(el),
        message: `Non-wrapping shrink-0 horizontal flex container holds ${visibleControls.length} interactive controls and can overflow a ${viewportWidth}px viewport; add flex-wrap or responsive sm:shrink-0.`,
      });
    }
  }
}

function checkStaticTargetSize(
  el: HTMLElement,
  minTargetSize: number,
  violations: ReflowAndTargetSizeViolation[],
): void {
  const tokens = getBaseClassTokens(el);

  const inlineW = parseInlinePx(el.style.width);
  const inlineH = parseInlinePx(el.style.height);
  if (inlineW !== null && inlineW < minTargetSize) {
    violations.push({
      criterion: 'WCAG 2.2 SC 2.5.8',
      element: describeElement(el),
      message: `Inline width (${inlineW}px) is below the ${minTargetSize}x${minTargetSize}px minimum target size.`,
    });
  }
  if (inlineH !== null && inlineH < minTargetSize) {
    violations.push({
      criterion: 'WCAG 2.2 SC 2.5.8',
      element: describeElement(el),
      message: `Inline height (${inlineH}px) is below the ${minTargetSize}x${minTargetSize}px minimum target size.`,
    });
  }

  let explicitW: number | null = null;
  let explicitH: number | null = null;
  let minW: number | null = null;
  let minH: number | null = null;

  for (const token of tokens) {
    const w = parseTailwindSpacingPx(token, ['w-', 'size-']);
    if (w !== null) explicitW = w;
    const h = parseTailwindSpacingPx(token, ['h-', 'size-']);
    if (h !== null) explicitH = h;
    const mw = parseTailwindSpacingPx(token, ['min-w-']);
    if (mw !== null) minW = mw;
    const mh = parseTailwindSpacingPx(token, ['min-h-']);
    if (mh !== null) minH = mh;
  }

  const effectiveW = explicitW !== null ? Math.max(explicitW, minW ?? 0) : null;
  const effectiveH = explicitH !== null ? Math.max(explicitH, minH ?? 0) : null;

  if (effectiveW !== null && effectiveW < minTargetSize) {
    violations.push({
      criterion: 'WCAG 2.2 SC 2.5.8',
      element: describeElement(el),
      message: `Explicit width (${effectiveW}px) is below the ${minTargetSize}x${minTargetSize}px minimum target size.`,
    });
  }
  if (effectiveH !== null && effectiveH < minTargetSize) {
    violations.push({
      criterion: 'WCAG 2.2 SC 2.5.8',
      element: describeElement(el),
      message: `Explicit height (${effectiveH}px) is below the ${minTargetSize}x${minTargetSize}px minimum target size.`,
    });
  }
}

/**
 * Audits a rendered DOM subtree against WCAG 2.2 SC 1.4.10 (320px Reflow) and
 * WCAG 2.2 SC 2.5.8 (24x24px Minimum Target Size), combining runtime DOM geometry
 * checks (`scrollWidth > clientWidth`, `getBoundingClientRect()`) with static
 * layout/utility checks so regressions are caught in both browsers and jsdom.
 */
export function checkReflowAndTargetSize(
  root: HTMLElement,
  options: ReflowAndTargetSizeOptions = {},
): ReflowAndTargetSizeResult {
  const viewportWidth = options.viewportWidth ?? WCAG_REFLOW_VIEWPORT_WIDTH_PX;
  const minTargetSize = options.minTargetSize ?? WCAG_MIN_TARGET_SIZE_PX;
  const exceptionSelector =
    options.allowTwoDimensionalSelector ?? DEFAULT_TWO_DIMENSIONAL_EXCEPTION_SELECTOR;

  const violations: ReflowAndTargetSizeViolation[] = [];

  // 1. WCAG 2.2 SC 1.4.10 — Reflow at viewportWidth (default 320px)
  const containerSet = new Set<HTMLElement>([root]);
  for (const el of root.querySelectorAll<HTMLElement>(REFLOW_CONTAINER_SELECTOR)) {
    containerSet.add(el);
  }
  for (const el of root.querySelectorAll<HTMLElement>('*')) {
    if (
      el.scrollWidth > 0 ||
      el.style.width ||
      el.style.minWidth ||
      (typeof el.className === 'string' &&
        (el.className.includes('shrink-0') ||
          el.className.includes('min-w-[') ||
          el.className.includes('w-[')))
    ) {
      containerSet.add(el);
    }
  }

  let checkedContainers = 0;
  for (const container of containerSet) {
    if (isVisuallyHiddenControl(container)) continue;
    if (isWithinTwoDimensionalException(container, exceptionSelector)) continue;
    checkedContainers += 1;

    if (container.clientWidth > 0 && container.scrollWidth > container.clientWidth) {
      violations.push({
        criterion: 'WCAG 2.2 SC 1.4.10',
        element: describeElement(container),
        message: `Horizontal overflow detected: scrollWidth (${container.scrollWidth}px) > clientWidth (${container.clientWidth}px) at ${viewportWidth}px viewport.`,
      });
    } else if (container.scrollWidth > viewportWidth) {
      violations.push({
        criterion: 'WCAG 2.2 SC 1.4.10',
        element: describeElement(container),
        message: `Container scrollWidth (${container.scrollWidth}px) exceeds ${viewportWidth}px reflow viewport.`,
      });
    }

    const rect = container.getBoundingClientRect();
    if (rect.width > viewportWidth) {
      violations.push({
        criterion: 'WCAG 2.2 SC 1.4.10',
        element: describeElement(container),
        message: `Container rendered width (${rect.width}px) exceeds ${viewportWidth}px reflow viewport.`,
      });
    }

    checkStaticContainerReflow(container, viewportWidth, violations);
  }

  // 2. WCAG 2.2 SC 2.5.8 — Minimum Target Size (default 24x24px)
  const targets = Array.from(root.querySelectorAll<HTMLElement>(INTERACTIVE_TARGET_SELECTOR));
  let checkedTargets = 0;
  for (const target of targets) {
    if (isVisuallyHiddenControl(target)) continue;
    if (isInlineTextLink(target)) continue;
    // Skip modal backdrop dismissal overlays (fixed inset-0 with tabIndex=-1)
    if (
      target.getAttribute('tabindex') === '-1' &&
      getBaseClassTokens(target).includes('fixed') &&
      getBaseClassTokens(target).includes('inset-0')
    ) {
      continue;
    }

    checkedTargets += 1;

    const rect = target.getBoundingClientRect();
    if (rect.width > 0 || rect.height > 0) {
      if (rect.width < minTargetSize || rect.height < minTargetSize) {
        violations.push({
          criterion: 'WCAG 2.2 SC 2.5.8',
          element: describeElement(target),
          message: `Interactive target size ${Math.round(rect.width)}x${Math.round(rect.height)}px is below ${minTargetSize}x${minTargetSize}px minimum.`,
        });
      }
    }

    checkStaticTargetSize(target, minTargetSize, violations);
  }

  return {
    viewportWidth,
    minTargetSize,
    checkedContainers,
    checkedTargets,
    violations,
  };
}

/**
 * Asserts that a rendered DOM subtree complies with WCAG 2.2 SC 1.4.10 (320px Reflow)
 * and SC 2.5.8 (24x24px Minimum Target Size). Throws an Error listing all violations.
 */
export function assertReflowAndTargetSize(
  root: HTMLElement,
  options: ReflowAndTargetSizeOptions = {},
): ReflowAndTargetSizeResult {
  const result = checkReflowAndTargetSize(root, options);
  if (result.violations.length > 0) {
    const details = result.violations
      .map((v) => `- [${v.criterion}] ${v.element}: ${v.message}`)
      .join('\n');
    throw new Error(
      `WCAG 2.2 reflow/target-size check failed with ${result.violations.length} violation(s):\n${details}`,
    );
  }
  return result;
}
