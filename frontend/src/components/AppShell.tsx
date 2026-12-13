import { useEffect, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { Box, Check, ChevronDown, CloudOff, Menu, Radio, RotateCcw, X } from 'lucide-react';
import { useSolanaWorkspace, type WorkspaceMode } from '../solana/SolanaWorkspaceContext';
import { getNetworkOptions, type SolanaNetworkId } from '../solana/config';
import { ErrorBoundary } from './ErrorBoundary';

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

export function AppShell() {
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
  const [networkMenuOpen, setNetworkMenuOpen] = useState(false);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const [demoResetFeedback, setDemoResetFeedback] = useState(false);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const resetTimerRef = useRef<number | null>(null);

  const isDemo = mode === 'demo';
  const networkOptions = getNetworkOptions();

  useEffect(() => {
    const handleOutsideClick = (event: MouseEvent) => {
      if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
        setNetworkMenuOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setNetworkMenuOpen(false);
        setMobileNavOpen(false);
      }
    };
    document.addEventListener('mousedown', handleOutsideClick);
    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('mousedown', handleOutsideClick);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, []);

  useEffect(() => {
    return () => {
      if (resetTimerRef.current !== null) {
        window.clearTimeout(resetTimerRef.current);
      }
    };
  }, []);

  const handleSelectMode = (nextMode: WorkspaceMode) => {
    if (nextMode === 'demo') {
      setNetworkMenuOpen(false);
    }
    setMode(nextMode);
  };

  const handleSelectNetwork = (next: SolanaNetworkId) => {
    setNetwork(next);
    setNetworkMenuOpen(false);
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
      {/* Shared Top Navigation Bar */}
      <header className="sticky top-0 z-50 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40">
        <div className="max-w-[1440px] mx-auto px-4 sm:px-5 py-2 sm:py-0 sm:h-16 flex flex-wrap sm:flex-nowrap items-center justify-between gap-2 sm:gap-2.5">
          {/* Left: Brand & Horizontal Route Links */}
          <div className="flex items-center gap-3 xl:gap-4 min-w-0 order-1 sm:order-none">
            <NavLink to="/creator" className="flex items-center gap-2 shrink-0 group">
              <div className="w-8 h-8 rounded-lg bg-[#7c3aed] flex items-center justify-center text-white shadow-sm">
                <Box className="w-4 h-4" />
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
              className={`px-2.5 py-1 rounded-full text-xs font-medium transition-colors duration-150 inline-flex items-center justify-center gap-1.5 whitespace-nowrap ${
                !isDemo
                  ? 'bg-secondary-fixed/15 text-secondary-fixed border border-secondary-fixed/40'
                  : 'text-on-surface-variant hover:text-on-surface border border-transparent'
              }`}
            >
              {!isDemo && <span className="w-1.5 h-1.5 rounded-full bg-secondary-fixed shrink-0" />}
              <span>Solana Ao Vivo</span>
            </button>
            <button
              type="button"
              aria-pressed={isDemo}
              data-testid="mode-demo-btn"
              onClick={() => handleSelectMode('demo')}
              className={`px-2.5 py-1 rounded-full text-xs font-medium transition-colors duration-150 inline-flex items-center justify-center gap-1.5 whitespace-nowrap ${
                isDemo
                  ? 'bg-amber-500/15 text-amber-300 border border-amber-400/40'
                  : 'text-on-surface-variant hover:text-on-surface border border-transparent'
              }`}
            >
              {isDemo && <span className="w-1.5 h-1.5 rounded-full bg-amber-400 shrink-0" />}
              <span>Demo Offline</span>
            </button>
          </div>

          {/* Right: Network Dropdown, Balance Pill, Single WalletMultiButton & Mobile Toggle */}
          <div className="flex items-center gap-2 shrink-0 order-2 sm:order-none">
            {/* Network Selector with live Slot & Latency (disabled in Demo mode) */}
            <div className="relative" ref={dropdownRef}>
              <button
                type="button"
                disabled={isDemo}
                data-testid="network-selector-btn"
                onClick={() => {
                  if (!isDemo) {
                    setNetworkMenuOpen((prev) => !prev);
                  }
                }}
                aria-expanded={!isDemo && networkMenuOpen}
                aria-haspopup="listbox"
                aria-label="Selecionar rede Solana"
                className={`flex items-center gap-1.5 px-2.5 py-1.5 h-9 rounded-full border transition-colors duration-150 ${
                  isDemo
                    ? 'bg-surface-container border-outline-variant/60 text-outline opacity-75 cursor-not-allowed'
                    : 'bg-surface-container-low border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface'
                }`}
              >
                {!isDemo && (
                  <span className={`w-2 h-2 rounded-full shrink-0 ${statusDotClass}`} />
                )}
                {isDemo ? (
                  <span className="font-code-sm text-xs text-outline whitespace-nowrap">
                    {networkOption.shortLabel}
                  </span>
                ) : (
                  <>
                    <span className="font-code-sm text-[11px] tabular-nums text-on-surface whitespace-nowrap">
                      {networkOption.shortLabel}
                      <span className="hidden 2xl:inline"> · {slotLabel}</span>
                      {telemetry.latencyMs !== null && (
                        <span className="hidden md:inline text-secondary-fixed">
                          {' '}
                          · {telemetry.latencyMs}ms
                        </span>
                      )}
                    </span>
                    <ChevronDown className="w-3.5 h-3.5 text-on-surface-variant shrink-0" />
                  </>
                )}
              </button>

              {!isDemo && networkMenuOpen && (
                <div
                  role="listbox"
                  aria-label="Selecionar rede Solana"
                  className="absolute right-0 mt-2 w-72 rounded-xl bg-surface-container-low border border-outline-variant shadow-xl p-1.5 z-50"
                >
                  {(Object.keys(networkOptions) as SolanaNetworkId[]).map((id) => {
                    const opt = networkOptions[id];
                    const selected = id === network;
                    return (
                      <button
                        key={id}
                        type="button"
                        role="option"
                        aria-selected={selected}
                        onClick={() => handleSelectNetwork(id)}
                        className={`w-full text-left px-3 py-2.5 rounded-lg flex items-start justify-between gap-2 transition-colors ${
                          selected
                            ? 'bg-surface-container-high text-on-surface'
                            : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface'
                        }`}
                      >
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 text-sm font-medium text-on-surface">
                            <Radio className="w-3.5 h-3.5 text-tertiary shrink-0" />
                            <span>{opt.label}</span>
                          </div>
                          <p className="font-code-sm text-[11px] text-on-surface-variant truncate mt-0.5">
                            {opt.endpoint}
                          </p>
                        </div>
                        {selected && <Check className="w-4 h-4 text-secondary-fixed shrink-0 mt-0.5" />}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>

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
              type="button"
              onClick={() => setMobileNavOpen((prev) => !prev)}
              aria-label={mobileNavOpen ? 'Fechar menu de navegação' : 'Abrir menu de navegação'}
              className="xl:hidden p-2 rounded-lg bg-surface-container-low border border-outline-variant text-on-surface-variant hover:text-on-surface"
            >
              {mobileNavOpen ? <X className="w-4 h-4" /> : <Menu className="w-4 h-4" />}
            </button>
          </div>
        </div>
      </header>

      {/* Responsive Navigation Drawer */}
      {mobileNavOpen && (
        <nav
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
          data-testid="offline-demo-banner"
          className="w-full bg-amber-500/10 border-b border-amber-500/25 text-amber-300"
        >
          <div className="max-w-[1440px] mx-auto px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5 min-w-0">
              <CloudOff className="w-4 h-4 text-amber-400 shrink-0" />
              <p className="text-xs sm:text-[13px] font-medium leading-snug">
                Modo Demo Offline ativo — exibindo obras locais de exemplo sem chamadas RPC.
              </p>
            </div>
            <button
              type="button"
              onClick={handleResetDemo}
              data-testid="restore-demo-btn"
              className="px-3 py-1 rounded-lg border border-amber-400/45 bg-amber-500/10 hover:bg-amber-500/20 text-amber-300 font-code-sm text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 shrink-0"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              <span>{demoResetFeedback ? 'Demo Restaurada' : 'Restaurar Demo'}</span>
            </button>
          </div>
        </div>
      )}

      {/* Main Content Workspace */}
      <main className="flex-1 w-full max-w-[1440px] mx-auto px-4 sm:px-6 py-6 sm:py-8">
        <ErrorBoundary key={location.pathname}>
          <Outlet />
        </ErrorBoundary>
      </main>
    </div>
  );
}

export default AppShell;
