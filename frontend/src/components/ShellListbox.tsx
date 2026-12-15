import { Listbox, ListboxButton, ListboxOption, ListboxOptions } from '@headlessui/react';
import type { ReactNode } from 'react';

export interface ShellListboxOption<T extends string> {
  value: T;
  label: string;
  description?: string;
  disabled?: boolean;
}

export interface ShellListboxProps<T extends string> {
  value: T;
  onChange: (value: T) => void;
  options: ReadonlyArray<ShellListboxOption<T>>;
  disabled?: boolean;
  ariaLabel: string;
  buttonAriaLabel?: string;
  buttonClassName?: string;
  optionsClassName?: string;
  disabled?: boolean;
  renderButton: (state: { open: boolean }) => ReactNode;
  renderOption: (
    option: ShellListboxOption<T>,
    state: { selected: boolean; focus: boolean },
  ) => ReactNode;
}

/**
 * Thin Arkhe-styled wrapper around @headlessui/react Listbox.
 * Manages aria-haspopup, aria-expanded, aria-controls, aria-selected,
 * arrow/Home/End/typeahead keyboard navigation, outside-click dismissal,
 * and automatic focus restoration to the trigger on close.
 */
export function ShellListbox<T extends string>({
  value,
  onChange,
  options,
  disabled = false,
  ariaLabel,
  buttonAriaLabel,
  buttonClassName,
  optionsClassName,
  disabled = false,
  renderButton,
  renderOption,
}: ShellListboxProps<T>) {
  return (
    <Listbox value={value} onChange={onChange} disabled={disabled} as="div" className="relative">
      {({ open }) => (
        <>
          <ListboxButton
            disabled={disabled}
            aria-label={buttonAriaLabel}
            onKeyDown={(event) => {
              if (disabled) return;
              if (!open && event.key === 'Enter') {
                event.preventDefault();
                event.currentTarget.click();
              }
            }}
            className={[
              'focus:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-1 focus-visible:ring-offset-surface-container',
              buttonClassName ?? '',
            ]
              .join(' ')
              .trim()}
          >
            {renderButton({ open })}
          </ListboxButton>

          <ListboxOptions
            modal={false}
            aria-label={ariaLabel}
            className={[
              'absolute right-0 mt-2 w-72 rounded-xl bg-surface-container-low border border-outline-variant shadow-xl p-1.5 z-[60] focus:outline-none',
              optionsClassName ?? '',
            ]
              .join(' ')
              .trim()}
          >
            {options.map((option) => (
              <ListboxOption
                key={option.value}
                value={option.value}
                disabled={option.disabled}
                aria-label={option.label}
                className="w-full text-left px-3 py-2.5 rounded-lg flex items-start justify-between gap-2 transition-colors cursor-pointer select-none text-on-surface-variant data-[selected]:bg-surface-container-high data-[selected]:text-on-surface data-[focus]:bg-surface-container data-[focus]:text-on-surface data-[focus]:outline-none data-[focus]:ring-1 data-[focus]:ring-tertiary/60"
              >
                {({ selected, focus }) => <>{renderOption(option, { selected, focus })}</>}
              </ListboxOption>
            ))}
          </ListboxOptions>
        </>
      )}
    </Listbox>
  );
}
