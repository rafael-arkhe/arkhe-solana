import { useEffect, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { ThemeToggle } from '@arkhe/ui/shell';
import { Box, Menu, X } from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { getNetworkOptions } from '../solana/config';
import { ErrorBoundary } from './ErrorBoundary';
import { NetworkListbox } from './NetworkListbox';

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
  const [mobileNavOpen, setMobileNavOpen] = useState(defaultMobileNavOpen);
  const mobileToggleRef = useRef<HTMLButtonElement>(null);

  const networkOptions = Object.values(getNetworkOptions());

  useEffect(() => {
    if (!mobileNavOpen) return;

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        setMobileNavOpen(false);
        mobileToggleRef.current?.focus();
      }
    };

    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [mobileNavOpen]);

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
      {/* Skip to Main Content Link */}
      <a
        href="#main-content"
        onClick={() => {
          document.getElementById('main-content')?.focus();
        }}
        className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-4 focus:z-[60] focus:px-4 focus:py-2 focus:rounded-lg focus:bg-primary-container focus:text-on-primary-container focus:text-sm focus:font-medium focus:shadow-lg focus:outline-none focus:ring-2 focus:ring-tertiary focus:ring-offset-2 focus:ring-offset-surface"
      >
        Pular para o conteúdo principal
      </a>

      {/* Shared Top Navigation Bar */}
      <header className="fixed top-0 left-0 right-0 z-50 h-16 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40 px-4 sm:px-6 flex items-center justify-between gap-3">
        {/* Left: Brand & Horizontal Route Links */}
        <div className="flex items-center gap-4 lg:gap-7 min-w-0">
          <NavLink to="/creator" className="flex items-center gap-2.5 shrink-0 group">
            <div className="w-8 h-8 rounded-lg bg-[#7c3aed] flex items-center justify-center text-white shadow-sm">
              <Box aria-hidden="true" className="w-4 h-4" />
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

        {/* Right: Network Dropdown, Balance Pill & WalletMultiButton */}
        <div className="flex items-center gap-2.5 shrink-0">
          {/* Network Selector with live Slot & Latency */}
          <NetworkListbox
            network={network}
            networkOption={networkOption}
            options={networkOptions}
            statusDotClass={statusDotClass}
            slotLabel={slotLabel}
            latencyMs={telemetry.latencyMs}
            onSelect={setNetwork}
          />

          {/* Connected SOL balance pill */}
          {connected && balanceSol !== null && (
            <div className="hidden md:flex items-center px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant font-code-sm text-xs tabular-nums text-secondary">
              {balanceSol.toFixed(3)} SOL
            </div>
          )}

          {/* Theme Toggle */}
          <ThemeToggle />

          {/* Real Solana Wallet Adapter Button */}
          <WalletMultiButton className="arkhe-wallet-btn" />

          {/* Mobile/Tablet Navigation Toggle */}
          <button
            ref={mobileToggleRef}
            type="button"
            onClick={() => setMobileNavOpen((prev) => !prev)}
            aria-expanded={mobileNavOpen}
            aria-controls="mobile-nav-drawer"
            aria-label={mobileNavOpen ? 'Fechar menu de navegação' : 'Abrir menu de navegação'}
            className="xl:hidden p-2 rounded-lg bg-surface-container-low border border-outline-variant text-on-surface-variant hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
          >
            {mobileNavOpen ? (
              <X aria-hidden="true" className="w-4 h-4" />
            ) : (
              <Menu aria-hidden="true" className="w-4 h-4" />
            )}
          </button>
        </div>
      </header>

      {/* Responsive Navigation Drawer */}
      {mobileNavOpen && (
        <nav
          id="mobile-nav-drawer"
          aria-label="Navegação Mobile"
          className="xl:hidden fixed top-16 left-0 right-0 z-40 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant px-4 py-3 flex flex-wrap gap-1.5"
        >
          {NAV_ROUTES.map((route) => (
            <NavLink
              key={route.to}
              to={route.to}
              onClick={() => setMobileNavOpen(false)}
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
          ))}
        </nav>
      )}

      {/* Main Content Workspace */}
      <main
        id="main-content"
        tabIndex={-1}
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
