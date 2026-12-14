import { useMemo, useRef } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { Box, Check, ChevronDown, Menu, Radio, X } from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { getNetworkOptions, type SolanaNetworkId } from '../solana/config';
import { ErrorBoundary } from './ErrorBoundary';
import {
  ShellDisclosure,
  ShellDisclosureButton,
  ShellDisclosurePanel,
} from './ShellDisclosure';
import { ShellListbox, type ShellListboxOption } from './ShellListbox';

interface NavRoute {
  to: string;
  label: string;
}

const NAV_ROUTES: NavRoute[] = [
  { to: '/creator', label: 'Painel' },
  { to: '/registration', label: 'Registrar Obra' },
  { to: '/wormgraph', label: 'WormGraph' },
  { to: '/royalties', label: 'Royalties' },
  { to: '/architecture', label: 'Arquitetura' },
  { to: '/benchmark', label: 'Benchmark' },
];

export interface AppShellProps {
  defaultMobileNavOpen?: boolean;
}

export function AppShell({ defaultMobileNavOpen = false }: AppShellProps = {}) {
  const { network, networkOption, setNetwork, telemetry, balanceSol } = useSolanaWorkspace();
  const { connected } = useWallet();
  const location = useLocation();
  const mainRef = useRef<HTMLElement>(null);

  const networkListboxOptions = useMemo<ShellListboxOption<SolanaNetworkId>[]>(() => {
    const options = getNetworkOptions();
    return (Object.keys(options) as SolanaNetworkId[]).map((id) => ({
      value: id,
      label: options[id].label,
      description: options[id].endpoint,
    }));
  }, []);

  const statusDotClass =
    telemetry.status === 'online'
      ? 'bg-secondary-fixed'
      : telemetry.status === 'error'
        ? 'bg-error'
        : 'bg-tertiary animate-pulse';

  const slotLabel =
    telemetry.slot !== null
      ? `Slot ${telemetry.slot.toLocaleString('en-US')}`
      : telemetry.status === 'error'
        ? 'RPC Indisponível'
        : 'Conectando...';

  return (
    <div className="dot-matrix text-on-surface min-h-screen antialiased selection:bg-primary-container selection:text-on-primary-container">
      {/* Skip to Main Content Link (WCAG 2.2 SC 2.4.1) */}
      <a
        href="#main-content"
        onClick={() => {
          mainRef.current?.focus();
        }}
        className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-4 focus:z-[60] focus:px-4 focus:py-2 focus:rounded-lg focus:bg-primary-container focus:text-on-primary-container focus:text-sm focus:font-medium focus:shadow-lg focus:outline-none focus:ring-2 focus:ring-tertiary focus:ring-offset-2 focus:ring-offset-surface"
      >
        Pular para o conteúdo principal
      </a>

      <ShellDisclosure
        defaultOpen={defaultMobileNavOpen}
        panelId="mobile-nav-drawer"
        resetKey={location.pathname}
      >
        {/* Shared Top Navigation Bar */}
        <header className="fixed top-0 left-0 right-0 z-50 h-16 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40 px-4 sm:px-6 flex items-center justify-between gap-3">
          {/* Left: Brand & Horizontal Route Links */}
          <div className="flex items-center gap-4 lg:gap-7 min-w-0">
            <NavLink to="/creator" className="flex items-center gap-2.5 shrink-0 group">
              <div className="w-8 h-8 rounded-lg bg-[#7c3aed] flex items-center justify-center text-white shadow-sm">
                <Box className="w-4 h-4" aria-hidden="true" />
              </div>
              <span className="font-headline-sm text-lg font-bold tracking-tight text-on-surface">
                Arkhe
              </span>
            </NavLink>

            <nav aria-label="Navegação Principal" className="hidden xl:flex items-center gap-1">
              {NAV_ROUTES.map((route) => (
                <NavLink
                  key={route.to}
                  to={route.to}
                  className={({ isActive }) =>
                    [
                      'px-3 py-2 text-sm font-medium transition-colors duration-150 whitespace-nowrap',
                      isActive
                        ? 'text-tertiary bg-surface-container-low/80 border-b-2 border-tertiary rounded-t-lg'
                        : 'text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high/40 rounded-lg',
                    ].join(' ')
                  }
                >
                  {route.label}
                </NavLink>
              ))}
            </nav>
          </div>

          {/* Right: Network Dropdown, Balance Pill, WalletMultiButton & Mobile Toggle */}
          <div className="flex items-center gap-2.5 shrink-0">
            {/* Network Selector with live Slot & Latency */}
            <ShellListbox
              value={network}
              onChange={setNetwork}
              options={networkListboxOptions}
              ariaLabel="Selecionar rede Solana"
              buttonClassName="flex items-center gap-2 px-3 py-1.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface transition-colors duration-150"
              renderButton={() => (
                <>
                  <span
                    className={`w-2 h-2 rounded-full shrink-0 ${statusDotClass}`}
                    aria-hidden="true"
                  />
                  <span className="font-code-sm text-xs tabular-nums text-on-surface hidden sm:inline whitespace-nowrap">
                    {networkOption.label} · {slotLabel}
                    {telemetry.latencyMs !== null ? ` · ${telemetry.latencyMs}ms` : ''}
                  </span>
                  <span className="font-code-sm text-xs text-on-surface sm:hidden">
                    {networkOption.shortLabel}
                  </span>
                  <ChevronDown
                    className="w-3.5 h-3.5 text-on-surface-variant shrink-0"
                    aria-hidden="true"
                  />
                </>
              )}
              renderOption={(opt, { selected }) => (
                <>
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5 text-sm font-medium text-on-surface">
                      <Radio className="w-3.5 h-3.5 text-tertiary shrink-0" aria-hidden="true" />
                      <span>{opt.label}</span>
                    </div>
                    {opt.description && (
                      <p className="font-code-sm text-[11px] text-on-surface-variant truncate mt-0.5">
                        {opt.description}
                      </p>
                    )}
                  </div>
                  {selected && (
                    <Check
                      className="w-4 h-4 text-secondary-fixed shrink-0 mt-0.5"
                      aria-hidden="true"
                    />
                  )}
                </>
              )}
            />

            {/* Connected SOL balance pill */}
            {connected && balanceSol !== null && (
              <div className="hidden md:flex items-center px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant font-code-sm text-xs tabular-nums text-secondary">
                {balanceSol.toFixed(3)} SOL
              </div>
            )}

            {/* Real Solana Wallet Adapter Button */}
            <WalletMultiButton className="arkhe-wallet-btn" />

            {/* Mobile/Tablet Navigation Toggle */}
            <ShellDisclosureButton
              openLabel="Abrir menu de navegação"
              closeLabel="Fechar menu de navegação"
              className="xl:hidden p-2 rounded-lg bg-surface-container-low border border-outline-variant text-on-surface-variant hover:text-on-surface"
            >
              {(open) =>
                open ? (
                  <X className="w-4 h-4" aria-hidden="true" />
                ) : (
                  <Menu className="w-4 h-4" aria-hidden="true" />
                )
              }
            </ShellDisclosureButton>
          </div>
        </header>

        {/* Responsive Navigation Drawer */}
        <ShellDisclosurePanel
          ariaLabel="Navegação Mobile"
          className="xl:hidden fixed top-16 left-0 right-0 z-40 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant px-4 py-3 flex flex-wrap gap-1.5"
        >
          {(close) =>
            NAV_ROUTES.map((route) => (
              <NavLink
                key={route.to}
                to={route.to}
                onClick={() => close()}
                className={({ isActive }) =>
                  [
                    'px-3 py-2 rounded-lg text-sm font-medium transition-colors',
                    isActive
                      ? 'text-tertiary bg-surface-container-high'
                      : 'text-on-surface-variant hover:text-on-surface hover:bg-surface-container-low',
                  ].join(' ')
                }
              >
                {route.label}
              </NavLink>
            ))
          }
        </ShellDisclosurePanel>
      </ShellDisclosure>

      {/* Main Content Workspace */}
      <main
        id="main-content"
        tabIndex={-1}
        ref={mainRef}
        className="pt-24 pb-10 px-4 sm:px-6 max-w-[1440px] mx-auto focus:outline-none"
      >
        <ErrorBoundary key={location.pathname}>
          <Outlet />
        </ErrorBoundary>
      </main>
    </div>
  );
}

export default AppShell;
