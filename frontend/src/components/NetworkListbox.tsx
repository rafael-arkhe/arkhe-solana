import { Check, ChevronDown, Radio } from 'lucide-react';
import { type KeyboardEvent, useEffect, useId, useRef, useState } from 'react';
import type { NetworkOption, RpcEndpointHealth, SolanaNetworkId } from '../solana/config';
import { resolveListboxKeyAction, resolveTriggerKeyAction } from './networkListboxKeyboard';

export interface NetworkListboxProps {
  network: SolanaNetworkId;
  networkOption: NetworkOption;
  options: NetworkOption[];
  statusDotClass: string;
  slotLabel: string;
  latencyMs: number | null;
  onSelect: (next: SolanaNetworkId) => void;
  healthByNetwork?: Partial<Record<SolanaNetworkId, RpcEndpointHealth>>;
  defaultOpen?: boolean;
  disabled?: boolean;
}

export function NetworkListbox({
  network,
  networkOption,
  options,
  statusDotClass,
  slotLabel,
  latencyMs,
  onSelect,
  healthByNetwork,
  defaultOpen = false,
  disabled = false,
}: NetworkListboxProps) {
  const [open, setOpen] = useState(defaultOpen);
  const [prevDisabled, setPrevDisabled] = useState(disabled);
  if (disabled !== prevDisabled) {
    setPrevDisabled(disabled);
    if (disabled && open) {
      setOpen(false);
    }
  }
  const selectedIndex = Math.max(
    0,
    options.findIndex((opt) => opt.id === network),
  );
  const [activeIndex, setActiveIndex] = useState(selectedIndex);

  const listboxId = useId();
  const dropdownRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const isOpen = !disabled && open;

  useEffect(() => {
    if (!isOpen) return;

    const handleOutsideClick = (event: MouseEvent) => {
      if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };

    document.addEventListener('mousedown', handleOutsideClick);
    return () => {
      document.removeEventListener('mousedown', handleOutsideClick);
    };
  }, [isOpen]);

  useEffect(() => {
    if (!isOpen) return;
    optionRefs.current[activeIndex]?.focus();
  }, [isOpen, activeIndex]);

  const openWithIndex = (index: number) => {
    if (disabled) return;
    setActiveIndex(index);
    setOpen(true);
  };

  const closeAndRestoreFocus = () => {
    setOpen(false);
    triggerRef.current?.focus();
  };

  const handleSelectOption = (id: SolanaNetworkId) => {
    onSelect(id);
    closeAndRestoreFocus();
  };

  const handleTriggerClick = () => {
    if (disabled) return;
    if (isOpen) {
      closeAndRestoreFocus();
    } else {
      openWithIndex(selectedIndex);
    }
  };

  const handleTriggerKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (isOpen && event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closeAndRestoreFocus();
      return;
    }

    const action = resolveTriggerKeyAction(event.key, selectedIndex, options.length);
    if (action.type === 'open') {
      event.preventDefault();
      openWithIndex(action.focusIndex);
    }
  };

  const handleOptionKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const action = resolveListboxKeyAction(event.key, index, options.length);

    if (action.type === 'move') {
      event.preventDefault();
      setActiveIndex(action.nextIndex);
      return;
    }

    if (action.type === 'select') {
      event.preventDefault();
      const chosen = options[action.index];
      if (chosen) {
        handleSelectOption(chosen.id);
      }
      return;
    }

    if (action.type === 'close') {
      if (action.restoreFocus) {
        event.preventDefault();
        event.stopPropagation();
        closeAndRestoreFocus();
      } else {
        setOpen(false);
      }
    }
  };

  return (
    <div className="relative" ref={dropdownRef}>
      <button
        ref={triggerRef}
        type="button"
        disabled={disabled}
        data-testid="network-selector-btn"
        onClick={handleTriggerClick}
        onKeyDown={handleTriggerKeyDown}
        aria-expanded={isOpen}
        aria-haspopup="listbox"
        aria-controls={listboxId}
        aria-label="Selecionar rede Solana"
        className={`flex items-center gap-1.5 px-2.5 py-1.5 h-9 rounded-full border transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
          disabled
            ? 'bg-surface-container border-outline-variant/60 text-outline opacity-75 cursor-not-allowed'
            : 'bg-surface-container-low border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface'
        }`}
      >
        {!disabled && (
          <span aria-hidden="true" className={`w-2 h-2 rounded-full shrink-0 ${statusDotClass}`} />
        )}
        {disabled ? (
          <span className="font-code-sm text-xs text-outline whitespace-nowrap">
            {networkOption.shortLabel}
          </span>
        ) : (
          <>
            <span className="font-code-sm text-[11px] tabular-nums text-on-surface whitespace-nowrap">
              {networkOption.shortLabel}
              <span className="hidden 2xl:inline"> · {slotLabel}</span>
              {latencyMs !== null && (
                <span className="hidden md:inline text-secondary-fixed"> · {latencyMs}ms</span>
              )}
            </span>
            <ChevronDown
              aria-hidden="true"
              className="w-3.5 h-3.5 text-on-surface-variant shrink-0"
            />
          </>
        )}
      </button>

      {isOpen && (
        <div
          id={listboxId}
          role="listbox"
          aria-label="Selecionar rede Solana"
          className="absolute right-0 mt-2 w-72 rounded-xl bg-surface-container-low border border-outline-variant shadow-xl p-1.5 z-50"
        >
          {options.map((opt, index) => {
            const selected = opt.id === network;
            const health = healthByNetwork?.[opt.id];
            return (
              <button
                key={opt.id}
                ref={(el) => {
                  optionRefs.current[index] = el;
                }}
                type="button"
                role="option"
                aria-selected={selected}
                tabIndex={index === activeIndex ? 0 : -1}
                onClick={() => handleSelectOption(opt.id)}
                onKeyDown={(event) => handleOptionKeyDown(event, index)}
                className={`w-full text-left px-3 py-2.5 rounded-lg flex items-start justify-between gap-2 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                  selected
                    ? 'bg-surface-container-high text-on-surface'
                    : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface'
                }`}
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5 text-sm font-medium text-on-surface">
                    <Radio aria-hidden="true" className="w-3.5 h-3.5 text-tertiary shrink-0" />
                    <span>{opt.label}</span>
                    {health && (
                      <span className="px-1.5 py-0.5 rounded-full bg-surface-container text-[10px] text-on-surface-variant">
                        {health.status === 'healthy'
                          ? 'Saudável'
                          : health.status === 'degraded'
                            ? 'Degradado'
                            : 'RPC'}
                      </span>
                    )}
                  </div>
                  <p className="font-code-sm text-[11px] text-on-surface-variant truncate mt-0.5">
                    {opt.isCustom && !opt.endpoint
                      ? 'Configurar endpoint HTTPS ou localhost'
                      : (health?.url ?? opt.endpoint)}
                  </p>
                </div>
                {selected && (
                  <Check
                    aria-hidden="true"
                    className="w-4 h-4 text-secondary-fixed shrink-0 mt-0.5"
                  />
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
