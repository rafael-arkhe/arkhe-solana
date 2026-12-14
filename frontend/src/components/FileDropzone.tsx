import type { ChangeEventHandler } from 'react';
import { Upload } from 'lucide-react';

export interface FileDropzoneProps {
  id: string;
  onChange: ChangeEventHandler<HTMLInputElement>;
  title: string;
  description: string;
  accept?: string;
  disabled?: boolean;
  className?: string;
}

export function FileDropzone({
  id,
  onChange,
  title,
  description,
  accept,
  disabled = false,
  className = '',
}: FileDropzoneProps) {
  return (
    <label
      htmlFor={id}
      className={`block border border-dashed border-outline-interactive hover:border-tertiary focus-within:border-tertiary focus-within:ring-2 focus-within:ring-tertiary focus-within:ring-offset-2 focus-within:ring-offset-surface-container-low rounded-xl p-6 text-center cursor-pointer bg-surface-container/60 transition-colors ${disabled ? 'opacity-60 cursor-not-allowed' : ''} ${className}`.trim()}
    >
      <input
        id={id}
        type="file"
        accept={accept}
        disabled={disabled}
        onChange={onChange}
        className="sr-only"
      />
      <Upload className="w-6 h-6 text-tertiary mx-auto" aria-hidden="true" />
      <p className="text-sm font-medium text-on-surface mt-2">{title}</p>
      <p className="text-xs text-on-surface-variant mt-1">{description}</p>
    </label>
  );
}
