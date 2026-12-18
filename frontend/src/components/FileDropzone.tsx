import { Upload } from 'lucide-react';
import {
  type ChangeEventHandler,
  type ClipboardEventHandler,
  type DragEventHandler,
  type ReactNode,
  useState,
} from 'react';

export interface FileDropzoneProps {
  id: string;
  onChange?: ChangeEventHandler<HTMLInputElement>;
  onFileSelect?: (file: File) => void;
  title: ReactNode;
  description?: ReactNode;
  accept?: string;
  disabled?: boolean;
  className?: string;
  onDragOver?: DragEventHandler<HTMLElement>;
  onDragLeave?: DragEventHandler<HTMLElement>;
  onDrop?: DragEventHandler<HTMLElement>;
  onPaste?: ClipboardEventHandler<HTMLElement>;
  isDragging?: boolean;
  dataTestId?: string;
  icon?: ReactNode;
  actions?: ReactNode;
  ariaLabel?: string;
}

export function FileDropzone({
  id,
  onChange,
  onFileSelect,
  title,
  description,
  accept,
  disabled = false,
  className = '',
  onDragOver,
  onDragLeave,
  onDrop,
  onPaste,
  isDragging = false,
  dataTestId,
  icon,
  actions,
  ariaLabel,
}: FileDropzoneProps) {
  const [isDraggingInternal, setIsDraggingInternal] = useState(false);
  const activeDragging = isDragging || isDraggingInternal;

  const handleInputChange: ChangeEventHandler<HTMLInputElement> = (event) => {
    onChange?.(event);
    if (!disabled) {
      const file = event.target.files?.[0];
      if (file && onFileSelect) {
        onFileSelect(file);
        event.target.value = '';
      }
    }
  };

  const handleDragOver: DragEventHandler<HTMLElement> = (event) => {
    event.preventDefault();
    if (!disabled) {
      setIsDraggingInternal(true);
    }
    onDragOver?.(event);
  };

  const handleDragLeave: DragEventHandler<HTMLElement> = (event) => {
    setIsDraggingInternal(false);
    onDragLeave?.(event);
  };

  const handleDrop: DragEventHandler<HTMLElement> = (event) => {
    event.preventDefault();
    setIsDraggingInternal(false);
    if (!disabled) {
      const file = event.dataTransfer?.files?.[0];
      if (file) {
        onFileSelect?.(file);
      }
    }
    onDrop?.(event);
  };

  const renderedIcon =
    icon !== undefined ? (
      icon
    ) : (
      <Upload className="w-6 h-6 text-tertiary mx-auto" aria-hidden="true" />
    );

  const labelClassName =
    `block border border-dashed ${activeDragging ? 'border-tertiary bg-tertiary/10' : 'border-outline-interactive hover:border-tertiary bg-surface-container/60'} focus-within:border-tertiary focus-within:ring-2 focus-within:ring-tertiary focus-within:ring-offset-2 focus-within:ring-offset-surface-container-low rounded-xl p-6 text-center cursor-pointer transition-colors ${disabled ? 'opacity-60 cursor-not-allowed' : ''} ${className}`.trim();

  const labelElement = (
    <label
      htmlFor={id}
      data-testid={actions ? undefined : dataTestId}
      onDragOver={actions ? undefined : handleDragOver}
      onDragLeave={actions ? undefined : handleDragLeave}
      onDrop={actions ? undefined : handleDrop}
      onPaste={actions ? undefined : onPaste}
      className={labelClassName}
    >
      <input
        id={id}
        type="file"
        accept={accept}
        disabled={disabled}
        onChange={handleInputChange}
        className="sr-only"
      />
      {renderedIcon}
      <p className="text-sm font-medium text-on-surface mt-2">{title}</p>
      {description && <p className="text-xs text-on-surface-variant mt-1">{description}</p>}
    </label>
  );

  if (!actions) {
    return labelElement;
  }

  return (
    <section
      aria-label={ariaLabel}
      data-testid={dataTestId}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      onPaste={onPaste}
      className="space-y-3"
    >
      {labelElement}
      <div className="flex flex-wrap items-center justify-center gap-2.5">{actions}</div>
    </section>
  );
}
