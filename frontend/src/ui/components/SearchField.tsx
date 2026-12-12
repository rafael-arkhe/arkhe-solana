import { useId } from 'react';

interface SearchFieldProps {
  value?: string;
  onChange?: (value: string) => void;
  placeholder?: string;
  label?: string;
  className?: string;
}

export default function SearchField({
  value,
  onChange,
  placeholder = 'Buscar BLAKE3 / Mint / PDA...',
  label = 'Buscar BLAKE3, Mint ou PDA',
  className = 'relative hidden lg:block w-64',
}: SearchFieldProps) {
  const inputId = useId();

  return (
    <div className={className}>
      <label htmlFor={inputId} className="sr-only">
        {label}
      </label>
      <div
        className="absolute inset-y-0 left-0 pl-2.5 flex items-center pointer-events-none text-on-surface-variant"
        aria-hidden="true"
      >
        <span className="material-symbols-outlined text-sm" data-icon="search">
          search
        </span>
      </div>
      <input
        id={inputId}
        type="search"
        value={value}
        onChange={onChange ? (e) => onChange(e.target.value) : undefined}
        className="w-full bg-surface-container-lowest border border-outline-variant/40 rounded-lg pl-8 pr-10 py-1 text-code-sm font-code-sm text-on-surface placeholder:text-on-surface-variant/80 focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary transition-all"
        placeholder={placeholder}
      />
      <span
        aria-hidden="true"
        className="absolute right-2 top-1.5 px-1 py-0.5 rounded border border-outline-variant/50 text-[10px] font-code-sm text-on-surface-variant pointer-events-none"
      >
        ⌘K
      </span>
    </div>
  );
}
