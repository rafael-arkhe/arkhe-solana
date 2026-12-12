import { useId } from 'react';
import { createReactI18n } from '@arkhe/i18n-pt-br/react';
import solanaCatalog from '@arkhe/i18n-pt-br/catalogs/solana';
import IconActionButton from './IconActionButton';

const { t } = createReactI18n(solanaCatalog);

export interface TopNavBarProps {
  avatarSrc: string;
  avatarAlt: string;
}

export default function TopNavBar({ avatarSrc, avatarAlt }: TopNavBarProps) {
  const searchInputId = useId();

  return (
    <header className="bg-surface-container-lowest/80 backdrop-blur-md dark:bg-surface-container-lowest/80 text-primary dark:text-primary docked full-width top-0 z-50 sticky border-b border-outline-variant/30 shadow-[0_0_24px_-4px_rgba(153,69,255,0.15)]">
      <div className="w-full px-6 flex justify-between items-center h-14 border-b border-outline-variant/20">
        {/* Brand & Protocol Architecture Logo */}
        <div className="flex items-center gap-6">
          <a
            className="text-headline-sm font-headline-sm font-bold tracking-tight text-on-surface dark:text-on-surface flex items-center gap-2 group"
            href="#dashboard"
          >
            <div className="w-7 h-7 rounded-sm bg-gradient-to-br from-primary-container via-surface-container-high to-tertiary flex items-center justify-center p-[1px] shadow-[0_0_12px_rgba(153,69,255,0.4)]">
              <div className="w-full h-full bg-surface-container-lowest flex items-center justify-center">
                <span
                  className="material-symbols-outlined text-tertiary text-lg"
                  data-icon="deployed_code"
                  aria-hidden="true"
                >
                  deployed_code
                </span>
              </div>
            </div>
            <span>{t('brand.title')}</span>
          </a>
          {/* Desktop Navigation Clusters */}
          <nav className="hidden md:flex items-center gap-5 ml-4 font-headline-sm text-headline-sm">
            <a
              className="text-on-surface-variant hover:text-on-surface transition-colors pb-1 hover:border-tertiary/50 hover:text-tertiary transition-colors duration-150"
              href="#architecture"
            >
              {t('nav.architecture')}
            </a>
            <a
              className="text-tertiary border-b-2 border-tertiary font-semibold pb-1"
              href="#telemetry"
            >
              {t('nav.telemetry')}
            </a>
            <a
              className="text-on-surface-variant hover:text-on-surface transition-colors pb-1 hover:border-tertiary/50 hover:text-tertiary transition-colors duration-150"
              href="#inspectors"
            >
              {t('nav.inspectors')}
            </a>
            <a
              className="text-on-surface-variant hover:text-on-surface transition-colors pb-1 hover:border-tertiary/50 hover:text-tertiary transition-colors duration-150"
              href="#terminal"
            >
              {t('nav.terminal')}
            </a>
            <a
              className="text-on-surface-variant hover:text-on-surface transition-colors pb-1 hover:border-tertiary/50 hover:text-tertiary transition-colors duration-150"
              href="#sdks"
            >
              {t('nav.sdks')}
            </a>
          </nav>
        </div>
        {/* Trailing Action Clustered Tools */}
        <div className="flex items-center gap-3">
          {/* Search bar on right */}
          <div className="relative hidden lg:block w-64">
            <label htmlFor={searchInputId} className="sr-only">
              Buscar BLAKE3 / Mint / PDA
            </label>
            <div className="absolute inset-y-0 left-0 pl-2.5 flex items-center pointer-events-none text-outline">
              <span
                className="material-symbols-outlined text-sm"
                data-icon="search"
                aria-hidden="true"
              >
                search
              </span>
            </div>
            <input
              id={searchInputId}
              className="w-full bg-surface-container-lowest border border-outline-variant/40 rounded-lg pl-8 pr-10 py-1 text-code-sm font-code-sm text-on-surface placeholder:text-outline/70 focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary transition-all"
              placeholder={t('search.placeholder')}
              type="text"
            />
            <span
              className="absolute right-2 top-1.5 px-1 py-0.5 rounded border border-outline-variant/50 text-[10px] font-code-sm text-outline"
              aria-hidden="true"
            >
              ⌘K
            </span>
          </div>
          {/* Latency Pill */}
          <div className="hidden sm:flex items-center gap-1.5 px-2.5 py-1 rounded bg-surface-container border border-outline-variant/30 text-code-sm font-code-sm text-secondary">
            <span className="w-1.5 h-1.5 rounded-full bg-secondary-fixed animate-ping"></span>
            <span>{t('status.devnetLatency', { ms: 284 })}</span>
          </div>
          {/* Trailing Action Icons */}
          <div className="flex items-center gap-1">
            <IconActionButton icon="terminal" ariaLabel={t('actions.terminal')} />
            <IconActionButton icon="hub" ariaLabel={t('actions.yellowstone')} />
            <IconActionButton icon="settings" ariaLabel={t('actions.settings')} />
          </div>
          {/* Solana Wallet Adapter Indicator Button (Phantom / Solflare Connected) */}
          <div className="flex items-center gap-2 pl-2 border-l border-outline-variant/40">
            <div className="flex items-center gap-2 px-3 py-1 rounded bg-surface-container-high border border-primary/30 shadow-[0_0_16px_-4px_rgba(153,69,255,0.3)]">
              <div className="relative flex items-center justify-center">
                <span className="w-2 h-2 rounded-full bg-secondary-fixed"></span>
                <span className="absolute w-2 h-2 rounded-full bg-secondary-fixed animate-ping opacity-75"></span>
              </div>
              <span className="text-code-sm font-code-sm text-on-surface font-medium tracking-tight">
                4xNm...89Kz
              </span>
              <span className="px-1 py-0.5 rounded bg-primary-container/20 text-primary text-[10px] font-label-sm uppercase">
                SOL
              </span>
            </div>
            {/* Operator Avatar */}
            <img
              className="w-7 h-7 rounded border border-outline-variant/50 object-cover"
              alt={avatarAlt}
              src={avatarSrc}
            />
          </div>
        </div>
      </div>
    </header>
  );
}
