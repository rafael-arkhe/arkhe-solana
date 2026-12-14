import { useEffect, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { Box, CloudOff, Menu, RotateCcw, X } from 'lucide-react';
import { useSolanaWorkspace, type WorkspaceMode } from '../solana/SolanaWorkspaceContext';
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
  const {
    mode,
    setMode,
    resetDemoWorkspace,
    network,
    networkOption,
    setNetwork,
    telemetry,
    balanceSol,
  } = useSolanaWorkspace();
  const { connected } = useWallet();
  const location = useLocation();
  const [mobileNavOpen, setMobileNavOpen] = useState(defaultMobileNavOpen);
  const [demoResetFeedback, setDemoResetFeedback] = useState(false);
  const mobileToggleRef = useRef<HTMLButtonElement>(null);
  const resetTimerRef = useRef<number | null>(null);

  const isDemo = mode === 'demo';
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

  useEffect(() => {
    return () => {
      if (resetTimerRef.current !== null) {
        window.clearTimeout(resetTimerRef.current);
      }
    };
  }, []);

  const handleSelectMode = (nextMode: WorkspaceMode) => {
    setMode(nextMode);
  };

  const handleResetDemo = () => {
    resetDemoWorkspace();
    setDemoResetFeedback(true);
    if (resetTimerRef.current !== null) {
      window.clearTimeout(resetTimerRef.current);
    }
    resetTimerRef.current = window.setTimeout(() => {
      setDemoResetFeedback(false);
      resetTimerRef.current = null;
    }, 1600);
  };

  const statusDotClass = isDemo
    ? 'bg-outline'
    : telemetry.status === 'online'
      ? 'bg-secondary-fixed'
      : telemetry.status === 'error'
        ? 'bg-error'
        : 'bg-tertiary animate-pulse';

  const slotLabel =
    telemetry.slot !== null
      ? `#${telemetry.slot.toLocaleString('en-US')}`
      : telemetry.status === 'error'
        ? 'RPC Indisponível'
        : 'Conectando...';

  return (
    <div className="dot-matrix text-on-surface min-h-screen antialiased flex flex-col overflow-x-hidden selection:bg-primary-container selection:text-on-primary-container">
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
      <header className="sticky top-0 z-50 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40">
        <div className="max-w-[1440px] mx-auto px-4 sm:px-5 py-2 sm:py-0 sm:h-16 flex flex-wrap sm:flex-nowrap items-center justify-between gap-2 sm:gap-2.5">
          {/* Left: Brand & Horizontal Route Links */}
          <div className="flex items-center gap-3 xl:gap-4 min-w-0 order-1 sm:order-none">
            <NavLink to="/creator" className="flex items-center gap-2 shrink-0 group">
              <div className="w-8 h-8 rounded-lg bg-[#7c3aed] flex items-center justify-center text-white shadow-sm">
                <Box aria-hidden="true" className="w-4 h-4" />
              </div>
              <span className="font-headline-sm text-lg font-bold tracking-tight text-on-surface">
                Arkhe
              </span>
            </NavLink>

            <nav aria-label="Navegação Principal" className="hidden xl:flex items-center gap-0.5">
              {NAV_ROUTES.map((route) => (
                <NavLink
                  key={route.to}
                  to={route.to}
                  className={({ isActive }) =>
                    [
                      'px-2 py-2 text-[13px] font-medium transition-colors duration-150 whitespace-nowrap',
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

          {/* Mode Toggle Switch (Full-width row on mobile, inline on sm+) */}
          <div
            role="group"
            aria-label="Modo de operação do workspace"
            data-testid="workspace-mode-switch"
            className="order-3 w-full sm:order-none sm:w-auto sm:ml-auto grid grid-cols-2 sm:flex items-center bg-surface-container-lowest border border-outline-variant/60 rounded-full p-0.5 shrink-0"
          >
            <button
              type="button"
              aria-pressed={!isDemo}
              data-testid="mode-live-btn"
              onClick={() => handleSelectMode('live')}
              className={`px-2.5 py-1 rounded-full text-xs font-medium transition-colors duration-150 inline-flex items-center justify-center gap-1.5 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                !isDemo
                  ? 'bg-secondary-fixed/15 text-secondary-fixed border border-secondary-fixed/40'
                  : 'text-on-surface-variant hover:text-on-surface border border-transparent'
              }`}
            >
              {!isDemo && (
                <span aria-hidden="true" className="w-1.5 h-1.5 rounded-full bg-secondary-fixed shrink-0" />
              )}
              <span>Solana Ao Vivo</span>
            </button>
            <button
              type="button"
              aria-pressed={isDemo}
              data-testid="mode-demo-btn"
              onClick={() => handleSelectMode('demo')}
              className={`px-2.5 py-1 rounded-full text-xs font-medium transition-colors duration-150 inline-flex items-center justify-center gap-1.5 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                isDemo
                  ? 'bg-amber-500/15 text-amber-300 border border-amber-400/40'
                  : 'text-on-surface-variant hover:text-on-surface border border-transparent'
              }`}
            >
              {isDemo && (
                <span aria-hidden="true" className="w-1.5 h-1.5 rounded-full bg-amber-400 shrink-0" />
              )}
              <span>Demo Offline</span>
            </button>
          </div>

          {/* Right: Network Dropdown, Balance Pill, Single WalletMultiButton & Mobile Toggle */}
          <div className="flex items-center gap-2 shrink-0 order-2 sm:order-none">
            {/* Network Selector with live Slot & Latency (disabled in Demo mode) */}
            <NetworkListbox
              network={network}
              networkOption={networkOption}
              options={networkOptions}
              statusDotClass={statusDotClass}
              slotLabel={slotLabel}
              latencyMs={telemetry.latencyMs}
              onSelect={setNetwork}
              disabled={isDemo}
            />

            {/* Connected SOL balance pill (Live mode only) */}
            {!isDemo && connected && balanceSol !== null && (
              <div
                data-testid="sol-balance-pill"
                className="hidden md:flex items-center px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant font-code-sm text-xs tabular-nums text-secondary"
              >
                {balanceSol.toFixed(3)} SOL
              </div>
            )}

            {/* Single Global Solana Wallet Adapter Button */}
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
        </div>
      </header>

      {/* Responsive Navigation Drawer */}
      {mobileNavOpen && (
        <nav
          id="mobile-nav-drawer"
          aria-label="Navegação Mobile"
          className="xl:hidden bg-surface-container/95 backdrop-blur-md border-b border-outline-variant px-4 py-3 flex flex-wrap gap-1.5"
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

      {/* Slim Contextual Offline Demo Banner (Demo mode only) */}
      {isDemo && (
        <div
          role="status"
          aria-live="polite"
          data-testid="offline-demo-banner"
          className="w-full bg-amber-500/10 border-b border-amber-500/25 text-amber-300"
        >
          <div className="max-w-[1440px] mx-auto px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5 min-w-0">
              <CloudOff aria-hidden="true" className="w-4 h-4 text-amber-400 shrink-0" />
              <p className="text-xs sm:text-[13px] font-medium leading-snug">
                Modo Demo Offline ativo — exibindo obras locais de exemplo sem chamadas RPC.
              </p>
            </div>
            <button
              type="button"
              onClick={handleResetDemo}
              data-testid="restore-demo-btn"
              className="px-3 py-1 rounded-lg border border-amber-400/45 bg-amber-500/10 hover:bg-amber-500/20 text-amber-300 font-code-sm text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
            >
              <RotateCcw aria-hidden="true" className="w-3.5 h-3.5" />
              <span>{demoResetFeedback ? 'Demo Restaurada' : 'Restaurar Demo'}</span>
            </button>
          </div>
        </div>
      )}

      {/* Main Content Workspace */}
      <main
        id="main-content"
        tabIndex={-1}
        className="flex-1 w-full max-w-[1440px] mx-auto px-4 sm:px-6 py-6 sm:py-8 focus:outline-none"
      >
        <ErrorBoundary key={location.pathname}>
          <Outlet />
        </ErrorBoundary>
      </main>
    </div>
  );
}

export default AppShell;
