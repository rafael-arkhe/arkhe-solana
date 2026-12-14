import {
  createContext,
  forwardRef,
  useContext,
  useEffect,
  useId,
  useRef,
  type ButtonHTMLAttributes,
  type HTMLAttributes,
  type ReactNode,
} from 'react';
import {
  Disclosure,
  DisclosureButton,
  DisclosurePanel,
} from '@headlessui/react';

interface ShellDisclosureContextValue {
  open: boolean;
  close: () => void;
  buttonId: string;
  panelId?: string;
}

const ShellDisclosureContext = createContext<ShellDisclosureContextValue | null>(null);

function ShellDisclosureController({
  open,
  close,
  resetKey,
  buttonId,
  panelId,
  children,
}: {
  open: boolean;
  close: () => void;
  resetKey?: string;
  buttonId: string;
  panelId?: string;
  children: ReactNode;
}) {
  const prevResetKeyRef = useRef(resetKey);

  useEffect(() => {
    if (resetKey !== prevResetKeyRef.current) {
      prevResetKeyRef.current = resetKey;
      if (open) {
        close();
      }
    }
  }, [resetKey, open, close]);

  useEffect(() => {
    if (!open) return;

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        close();
        document.getElementById(buttonId)?.focus();
      }
    };

    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [open, close, buttonId]);

  return (
    <ShellDisclosureContext.Provider value={{ open, close, buttonId, panelId }}>
      {children}
    </ShellDisclosureContext.Provider>
  );
}

export interface ShellDisclosureProps {
  defaultOpen?: boolean;
  panelId?: string;
  resetKey?: string;
  children: ReactNode;
}

/**
 * Thin Arkhe-styled wrapper around @headlessui/react Disclosure.
 * Automatically wires aria-expanded and aria-controls between the toggle
 * button and the disclosure panel, closes cleanly on route change (resetKey),
 * and restores focus to the toggle button when dismissed with Escape.
 */
export function ShellDisclosure({
  defaultOpen = false,
  panelId,
  resetKey,
  children,
}: ShellDisclosureProps) {
  const buttonId = useId();

  return (
    <Disclosure defaultOpen={defaultOpen}>
      {({ open, close }) => (
        <ShellDisclosureController
          open={open}
          close={close}
          resetKey={resetKey}
          buttonId={buttonId}
          panelId={panelId}
        >
          {children}
        </ShellDisclosureController>
      )}
    </Disclosure>
  );
}

const DisclosureTriggerButton = forwardRef<
  HTMLButtonElement,
  ButtonHTMLAttributes<HTMLButtonElement>
>(function DisclosureTriggerButton({ 'aria-controls': ariaControls, ...props }, ref) {
  const ctx = useContext(ShellDisclosureContext);
  return <button ref={ref} {...props} aria-controls={ariaControls ?? ctx?.panelId} />;
});

export interface ShellDisclosureButtonProps {
  openLabel: string;
  closeLabel: string;
  className?: string;
  children: (open: boolean) => ReactNode;
}

export function ShellDisclosureButton({
  openLabel,
  closeLabel,
  className,
  children,
}: ShellDisclosureButtonProps) {
  const ctx = useContext(ShellDisclosureContext);
  if (!ctx) {
    throw new Error('ShellDisclosureButton deve ser usado dentro de ShellDisclosure.');
  }

  return (
    <DisclosureButton
      as={DisclosureTriggerButton}
      id={ctx.buttonId}
      type="button"
      aria-label={ctx.open ? closeLabel : openLabel}
      className={[
        'focus:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-1 focus-visible:ring-offset-surface-container',
        className ?? '',
      ]
        .join(' ')
        .trim()}
    >
      {children(ctx.open)}
    </DisclosureButton>
  );
}

const DisclosureNavPanel = forwardRef<HTMLElement, HTMLAttributes<HTMLElement>>(
  function DisclosureNavPanel({ id, 'aria-label': ariaLabel, ...props }, ref) {
    return <nav ref={ref} id={id} aria-label={ariaLabel} {...props} />;
  }
);

export interface ShellDisclosurePanelProps {
  ariaLabel: string;
  className?: string;
  children: (close: () => void) => ReactNode;
}

export function ShellDisclosurePanel({
  ariaLabel,
  className,
  children,
}: ShellDisclosurePanelProps) {
  const ctx = useContext(ShellDisclosureContext);
  if (!ctx) {
    throw new Error('ShellDisclosurePanel deve ser usado dentro de ShellDisclosure.');
  }

  return (
    <DisclosurePanel
      as={DisclosureNavPanel}
      id={ctx.panelId}
      aria-label={ariaLabel}
      className={className}
    >
      {children(ctx.close)}
    </DisclosurePanel>
  );
}
