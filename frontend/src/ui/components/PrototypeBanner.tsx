import { Link } from 'react-router-dom';

interface PrototypeBannerProps {
  title: string;
  description: string;
}

export default function PrototypeBanner({
  title,
  description,
}: PrototypeBannerProps) {
  return (
    <div
      role="status"
      className="mb-6 rounded-xl bg-surface-container border border-primary/35 p-4 sm:p-5 flex flex-col sm:flex-row sm:items-center justify-between gap-4"
    >
      <div className="flex items-start gap-3">
        <div className="w-9 h-9 rounded-lg bg-primary-container/20 border border-primary/40 flex items-center justify-center text-primary shrink-0 mt-0.5">
          <span className="material-symbols-outlined text-[20px]">
            visibility
          </span>
        </div>
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <span className="inline-flex items-center px-2 py-0.5 rounded-full bg-primary-container/20 border border-primary/40 font-code-sm text-[11px] uppercase tracking-wider text-primary">
              Prévia Somente Leitura
            </span>
            <h1 className="font-headline-md text-lg font-semibold text-on-surface">
              {title}
            </h1>
          </div>
          <p className="text-body-sm text-on-surface-variant mt-1">
            {description}
          </p>
        </div>
      </div>

      <Link
        to="/creator"
        className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-surface-container-high border border-outline-variant/50 hover:border-tertiary text-xs font-medium text-on-surface hover:text-tertiary transition-colors shrink-0 self-start sm:self-center"
      >
        <span className="material-symbols-outlined text-[16px]">
          arrow_back
        </span>
        <span>Voltar ao Painel</span>
      </Link>
    </div>
  );
}
