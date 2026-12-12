import { useMemo, useState } from 'react';
import { Link, NavLink, Outlet } from 'react-router-dom';
import { createReactI18n } from '@arkhe/i18n-pt-br/react';
import solanaCatalog from '@arkhe/i18n-pt-br/catalogs/solana';
import SearchField from '../components/SearchField';
import {
  DEFAULT_OPERATOR_AVATAR_URL,
  type AppShellContextValue,
} from './appShellContext';

const { t } = createReactI18n(solanaCatalog);

const TOP_NAV_ITEMS = [
  { to: '/architecture', labelKey: 'nav.architecture' },
  { to: '/creator', labelKey: 'nav.telemetry' },
  { to: '/wormgraph', labelKey: 'nav.inspectors' },
  { to: '/royalties', labelKey: 'nav.terminal' },
  { to: '/registration', labelKey: 'nav.sdks' },
] as const;

export default function AppShellLayout() {
  const [operatorAvatarUrl, setOperatorAvatarUrl] = useState(
    DEFAULT_OPERATOR_AVATAR_URL,
  );

  const outletContext = useMemo<AppShellContextValue>(
    () => ({
      operatorAvatarUrl,
      setOperatorAvatarUrl,
    }),
    [operatorAvatarUrl],
  );

  return (
    <div className="bg-surface text-on-surface antialiased dot-matrix min-h-screen selection:bg-primary-container selection:text-on-primary-container font-body-md overflow-x-hidden">
      {/* TOP APP BAR (Shared Component: TopNavBar) */}
      <header className="bg-surface-container-lowest/80 backdrop-blur-md dark:bg-surface-container-lowest/80 text-primary dark:text-primary docked full-width top-0 z-50 sticky border-b border-outline-variant/30 shadow-[0_0_24px_-4px_rgba(153,69,255,0.15)]">
        <div className="w-full px-6 flex justify-between items-center h-14 border-b border-outline-variant/20">
          {/* Brand & Protocol Architecture Logo */}
          <div className="flex items-center gap-6">
            <Link
              className="text-headline-sm font-headline-sm font-bold tracking-tight text-on-surface dark:text-on-surface flex items-center gap-2 group"
              to="/creator"
            >
              <div className="w-7 h-7 rounded-sm bg-gradient-to-br from-primary-container via-surface-container-high to-tertiary flex items-center justify-center p-[1px] shadow-[0_0_12px_rgba(153,69,255,0.4)]">
                <div className="w-full h-full bg-surface-container-lowest flex items-center justify-center">
                  <span
                    className="material-symbols-outlined text-tertiary text-lg"
                    aria-hidden="true"
                    data-icon="deployed_code"
                  >
                    deployed_code
                  </span>
                </div>
              </div>
              <span>{t('brand.title')}</span>
            </Link>
            {/* Desktop Navigation Clusters */}
            <nav
              aria-label="Navegação principal"
              className="hidden md:flex items-center gap-5 ml-4 font-headline-sm text-headline-sm"
            >
              {TOP_NAV_ITEMS.map((item) => (
                <NavLink
                  key={item.to}
                  to={item.to}
                  className={({ isActive }) =>
                    isActive
                      ? 'text-tertiary border-b-2 border-tertiary font-semibold pb-1'
                      : 'text-on-surface-variant hover:text-tertiary transition-colors duration-150 pb-1 hover:border-tertiary/50'
                  }
                >
                  {t(item.labelKey)}
                </NavLink>
              ))}
            </nav>
          </div>
          {/* Trailing Action Clustered Tools */}
          <div className="flex items-center gap-3">
            {/* Search bar on right */}
            <SearchField placeholder={t('search.placeholder')} />
            {/* Latency Pill */}
            <div className="hidden sm:flex items-center gap-1.5 px-2.5 py-1 rounded bg-surface-container border border-outline-variant/30 text-code-sm font-code-sm text-secondary">
              <span
                className="w-1.5 h-1.5 rounded-full bg-secondary-fixed animate-ping"
                aria-hidden="true"
              ></span>
              <span>{t('status.devnetLatency', { ms: 284 })}</span>
            </div>
            {/* Trailing Action Icons */}
            <div className="flex items-center gap-1">
              <button
                type="button"
                aria-label={t('actions.terminal')}
                title={t('actions.terminal')}
                className="p-1.5 rounded hover:bg-surface-container-highest text-on-surface-variant hover:text-on-surface transition-colors"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="terminal"
                >
                  terminal
                </span>
              </button>
              <button
                type="button"
                aria-label={t('actions.yellowstone')}
                title={t('actions.yellowstone')}
                className="p-1.5 rounded hover:bg-surface-container-highest text-on-surface-variant hover:text-on-surface transition-colors"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="hub"
                >
                  hub
                </span>
              </button>
              <button
                type="button"
                aria-label={t('actions.settings')}
                title={t('actions.settings')}
                className="p-1.5 rounded hover:bg-surface-container-highest text-on-surface-variant hover:text-on-surface transition-colors"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="settings"
                >
                  settings
                </span>
              </button>
            </div>
            {/* Solana Wallet Adapter Indicator Button (Phantom / Solflare Connected) */}
            <div className="flex items-center gap-2 pl-2 border-l border-outline-variant/40">
              <div className="flex items-center gap-2 px-3 py-1 rounded bg-surface-container-high border border-primary/30 shadow-[0_0_16px_-4px_rgba(153,69,255,0.3)]">
                <div className="relative flex items-center justify-center" aria-hidden="true">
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
              {/* Operator Avatar (decorative next to labelled wallet badge - WCAG H67) */}
              <img
                className="w-7 h-7 rounded border border-outline-variant/50 object-cover"
                alt=""
                src={operatorAvatarUrl}
              />
            </div>
          </div>
        </div>
      </header>

      {/* APP WORKSPACE BODY */}
      <div className="flex">
        {/* COMPACT SIDE NAV BAR (Shared Component: SideNavBar) */}
        <aside className="hidden md:flex bg-surface-container-low/90 backdrop-blur-xl dark:bg-surface-container-low/90 text-primary dark:text-primary fixed top-14 left-0 h-[calc(100vh-3.5rem)] w-64 z-40 flex-col justify-between border-r border-outline-variant/30 shadow-[4px_0_24px_-4px_rgba(0,0,0,0.5)]">
          <div className="flex flex-col h-full p-3 gap-2">
            {/* Header Subsystem Section */}
            <div className="px-3 py-2 border-b border-outline-variant/20 mb-1">
              <div className="flex items-center justify-between">
                <span className="text-label-md font-label-md tracking-wider text-on-surface-variant uppercase">
                  {t('sidebar.subsystemTracer')}
                </span>
                <span
                  className="material-symbols-outlined text-sm text-tertiary"
                  aria-hidden="true"
                  data-icon="shield"
                >
                  shield
                </span>
              </div>
              <p className="text-code-sm font-code-sm text-on-surface-variant/80 mt-0.5">
                v0.9.4-rc3 // MAINNET-BETA
              </p>
            </div>
            {/* Navigation Tabs Hierarchy */}
            <nav aria-label="Subsistemas" className="flex flex-col gap-1">
              <a
                className="flex items-center gap-3 px-3 py-2 rounded bg-surface-container-highest text-secondary border-l-2 border-secondary font-medium shadow-[0_0_12px_-2px_rgba(0,236,145,0.2)]"
                href="#pipeline"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="account_tree"
                >
                  account_tree
                </span>
                <span className="text-label-md font-label-md">{t('sidebar.pipelineDag')}</span>
              </a>
              <a
                className="flex items-center gap-3 px-3 py-2 rounded text-on-surface-variant hover:text-on-surface hover:bg-surface-container transition-colors"
                href="#kernel"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="memory"
                >
                  memory
                </span>
                <span className="text-label-md font-label-md">{t('sidebar.kernelSolana')}</span>
              </a>
              <a
                className="flex items-center gap-3 px-3 py-2 rounded text-on-surface-variant hover:text-on-surface hover:bg-surface-container transition-colors"
                href="#geyser"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="dataset"
                >
                  dataset
                </span>
                <span className="text-label-md font-label-md">{t('sidebar.yellowstoneGeyser')}</span>
              </a>
              <a
                className="flex items-center gap-3 px-3 py-2 rounded text-on-surface-variant hover:text-on-surface hover:bg-surface-container transition-colors"
                href="#c2pa"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="verified"
                >
                  verified
                </span>
                <span className="text-label-md font-label-md">{t('sidebar.c2paWasm')}</span>
              </a>
              <a
                className="flex items-center gap-3 px-3 py-2 rounded text-on-surface-variant hover:text-on-surface hover:bg-surface-container transition-colors"
                href="#eas"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="link"
                >
                  link
                </span>
                <span className="text-label-md font-label-md">{t('sidebar.easAttestations')}</span>
              </a>
              <a
                className="flex items-center gap-3 px-3 py-2 rounded text-on-surface-variant hover:text-on-surface hover:bg-surface-container transition-colors"
                href="#pay-sh"
              >
                <span
                  className="material-symbols-outlined text-lg"
                  aria-hidden="true"
                  data-icon="payments"
                >
                  payments
                </span>
                <span className="text-label-md font-label-md">{t('sidebar.payShRails')}</span>
              </a>
            </nav>
            {/* CTA Action in SideNav */}
            <div className="mt-4 px-2">
              <button
                type="button"
                className="w-full py-2 px-3 rounded bg-primary-container text-on-primary-container text-label-md font-label-md uppercase tracking-wider flex items-center justify-center gap-2 shadow-[0_0_16px_rgba(153,69,255,0.35)] hover:border-tertiary/50 hover:text-tertiary transition-colors duration-150 active:scale-[0.99]"
              >
                <span
                  className="material-symbols-outlined text-sm"
                  aria-hidden="true"
                  data-icon="data_object"
                >
                  data_object
                </span>
                <span>{t('sidebar.inspectStateVector')}</span>
              </button>
            </div>
            {/* Spacer */}
            <div className="flex-1"></div>
            {/* Footer Secondary Spec Links in SideBar */}
            <div className="pt-3 border-t border-outline-variant/20 flex flex-col gap-1">
              <a
                className="flex items-center gap-2.5 px-3 py-1.5 rounded text-code-sm font-code-sm text-on-surface-variant hover:text-on-surface transition-colors"
                href="#docs"
              >
                <span
                  className="material-symbols-outlined text-base"
                  aria-hidden="true"
                  data-icon="menu_book"
                >
                  menu_book
                </span>
                <span>{t('sidebar.docsSpec')}</span>
              </a>
              <a
                className="flex items-center gap-2.5 px-3 py-1.5 rounded text-code-sm font-code-sm text-on-surface-variant hover:text-on-surface transition-colors"
                href="#geyser-stream"
              >
                <span
                  className="material-symbols-outlined text-base text-secondary"
                  aria-hidden="true"
                  data-icon="sensors"
                >
                  sensors
                </span>
                <span className="flex items-center gap-2">
                  {t('sidebar.liveGeyserStream')}
                  <span className="w-1.5 h-1.5 rounded-full bg-secondary" aria-hidden="true"></span>
                </span>
              </a>
            </div>
          </div>
        </aside>

        {/* MAIN ENGINE CANVAS */}
        <main className="md:ml-64 flex-1 pb-16 pt-5 px-6 lg:px-8 max-w-[1780px] min-w-0">
          <Outlet context={outletContext} />
        </main>
      </div>

      {/* FIXED TECHNICAL STATUS BAR (Shared Component: Footer) */}
      <footer className="bg-surface-container-lowest/95 backdrop-blur-md dark:bg-surface-container-lowest/95 text-tertiary dark:text-tertiary fixed bottom-0 left-0 w-full h-8 z-50 flex items-center border-t border-outline-variant/30 shadow-[0_-4px_16px_-2px_rgba(0,0,0,0.4)]">
        <div className="w-full px-4 flex justify-between items-center text-code-sm font-code-sm">
          {/* Left Copyright & Slot Identifier */}
          <div className="flex items-center gap-4 truncate">
            <span className="text-code-sm font-code-sm text-on-surface font-semibold truncate">
              FUNDAÇÃO ARKHE // KERNEL DE TELEMETRIA APACHE-2.0 // SLOT #294029103
            </span>
          </div>
          {/* Right Telemetry Status Pills & Documentation Links */}
          <div className="hidden lg:flex items-center gap-5">
            <span className="text-secondary font-medium underline cursor-pointer active:opacity-75">
              Yellowstone gRPC [OK]
            </span>
            <span className="text-on-surface-variant hover:text-secondary transition-colors duration-150 cursor-pointer active:opacity-75">
              WASM Runtime: 32MB
            </span>
            <span className="text-on-surface-variant hover:text-secondary transition-colors duration-150 cursor-pointer active:opacity-75">
              TPS: 3,420
            </span>
            <span className="text-on-surface-variant hover:text-secondary transition-colors duration-150 cursor-pointer active:opacity-75">
              Auditar Proveniência
            </span>
            <span className="text-on-surface-variant hover:text-secondary transition-colors duration-150 cursor-pointer active:opacity-75">
              Especificações GitHub
            </span>
          </div>
        </div>
      </footer>
    </div>
  );
}
