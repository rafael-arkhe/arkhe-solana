import { useEffect, useMemo, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { Box, Check, ChevronDown, Menu, Radio, RotateCcw, WifiOff, X } from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { getNetworkOptions, type SolanaNetworkId } from '../solana/config';
import { ErrorBoundary } from './ErrorBoundary';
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
  const [envMenuOpen, setEnvMenuOpen] = useState(false);
  const [mobileNavOpen, setMobileNavOpen] = useState(defaultMobileNavOpen);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const envTriggerRef = useRef<HTMLButtonElement>(null);
  const mobileToggleRef = useRef<HTMLButtonElement>(null);
  const mainRef = useRef<HTMLElement>(null);

  const networkOptions = getNetworkOptions();
  const networkListboxOptions = useMemo<ShellListboxOption<SolanaNetworkId>[]>(() => {
    const options = getNetworkOptions();
    return (Object.keys(options) as SolanaNetworkId[]).map((id) => ({
      value: id,
      label: options[id].label,
      description: options[id].endpoint,
    }));
  }, []);
  const isDemo = mode === 'demo';

  useEffect(() => {
    if (!envMenuOpen) return;

    const handleOutsideClick = (event: MouseEvent) => {
      if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
        setEnvMenuOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        setEnvMenuOpen(false);
        envTriggerRef.current?.focus();
      }
    };

    document.addEventListener('mousedown', handleOutsideClick);
    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('mousedown', handleOutsideClick);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [envMenuOpen]);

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
    setMobileNavOpen(false);
  }, [location.pathname]);

  const handleSelectMode = (next: 'live' | 'demo') => {
    setMode(next);
    setEnvMenuOpen(false);
  };

  const handleSelectNetwork = (next: SolanaNetworkId) => {
    setNetwork(next);
    if (mode !== 'live') {
      setMode('live');
    }
    setEnvMenuOpen(false);
  };

  const handleSelectDemo = () => {
    setMode('demo');
    setEnvMenuOpen(false);
  };

  const handleResetDemo = () => {
    resetDemoWorkspace();
    setEnvMenuOpen(false);
  };

  const statusDotClass =
    telemetry.status === 'online'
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

  const routeTarget = (to: string) => (isDemo ? `${to}?mode=demo` : to);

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

      {/* Shared Top Navigation Bar */}
      <header className="fixed top-0 left-0 right-0 z-50 h-16 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40 px-4 sm:px-6 flex items-center justify-between gap-3">
        {/* Left: Brand & Horizontal Route Links */}
        <div className="flex items-center gap-4 lg:gap-7 min-w-0">
          <NavLink to={routeTarget('/creator')} className="flex items-center gap-2.5 shrink-0 group">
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
                to={routeTarget(route.to)}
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
        </div>

        {/* Right: Unified Environment Switcher, Optional Balance Pill & Single WalletMultiButton */}
        <div className="flex items-center gap-2.5 shrink-0">
          <div className="relative" ref={dropdownRef}>
            <button
              ref={envTriggerRef}
              type="button"
              onClick={() => setEnvMenuOpen((prev) => !prev)}
              aria-expanded={envMenuOpen}
              aria-haspopup="menu"
              aria-label="Selecionar ambiente"
              className={`flex items-center gap-2 px-3 py-1.5 h-9 rounded-lg border transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                isDemo
                  ? 'bg-amber-500/10 border-amber-500/45 hover:border-amber-400/75 text-amber-300'
                  : 'bg-surface-container-low border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface'
              }`}
            >
              {isDemo ? (
                <>
                  <WifiOff aria-hidden="true" className="w-3.5 h-3.5 text-amber-400 shrink-0" />
                  <span className="font-code-sm text-xs font-medium text-amber-300 whitespace-nowrap">
                    Demo Offline
                  </span>
                </>
              ) : (
                <>
                  <span
                    aria-hidden="true"
                    className={`w-2 h-2 rounded-full shrink-0 ${statusDotClass}`}
                  />
                  <span className="font-code-sm text-xs tabular-nums text-on-surface hidden sm:inline whitespace-nowrap">
                    {networkOption.shortLabel} · {slotLabel}
                    {telemetry.latencyMs !== null ? ` · ${telemetry.latencyMs}ms` : ''}
                  </span>
                  <span className="font-code-sm text-xs text-on-surface sm:hidden whitespace-nowrap">
                    {networkOption.shortLabel}
                  </span>
                </>
              )}
              <ChevronDown
                aria-hidden="true"
                className={`w-3.5 h-3.5 shrink-0 ${isDemo ? 'text-amber-300' : 'text-on-surface-variant'}`}
              />
            </button>

            {envMenuOpen && (
              <div
                role="menu"
                aria-label="Selecionar ambiente"
                className="absolute right-0 mt-2 w-72 rounded-xl bg-surface-container-low border border-outline-variant shadow-xl p-1.5 z-50"
              >
                {(Object.keys(networkOptions) as SolanaNetworkId[]).map((id) => {
                  const opt = networkOptions[id];
                  const selected = !isDemo && id === network;
                  return (
                    <button
                      key={id}
                      type="button"
                      role="menuitemradio"
                      aria-checked={selected}
                      onClick={() => handleSelectNetwork(id)}
                      className={`w-full text-left px-3 py-2.5 rounded-lg flex items-start justify-between gap-2 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                        selected
                          ? 'bg-surface-container-high text-on-surface'
                          : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface'
                      }`}
                    >
                      <div className="flex items-start gap-2.5 min-w-0">
                        <span
                          aria-hidden="true"
                          className={`w-2 h-2 rounded-full mt-1.5 shrink-0 ${
                            selected ? 'bg-secondary-fixed' : 'bg-outline'
                          }`}
                        />
                        <div className="min-w-0">
                          <div className="text-sm font-medium text-on-surface">{opt.label}</div>
                          <p className="font-code-sm text-[11px] text-on-surface-variant truncate mt-0.5">
                            {opt.endpoint}
                          </p>
                        </div>
                      </div>
                      {selected && (
                        <Check
                          aria-hidden="true"
                          className="w-4 h-4 text-secondary-fixed shrink-0 mt-0.5"
                        />
                      )}
                    </button>
                  );
                })}

                <div className="my-1.5 border-t border-outline-variant/70" />

                <button
                  type="button"
                  role="menuitemradio"
                  aria-checked={isDemo}
                  onClick={handleSelectDemo}
                  className={`w-full text-left px-3 py-2.5 rounded-lg flex items-start justify-between gap-2 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                    isDemo
                      ? 'bg-amber-500/10 text-amber-300'
                      : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface'
                  }`}
                >
                  <div className="flex items-start gap-2.5 min-w-0">
                    <WifiOff aria-hidden="true" className="w-4 h-4 text-amber-400 mt-0.5 shrink-0" />
                    <div className="min-w-0">
                      <div className="text-sm font-medium text-amber-400">Demo Offline (Local)</div>
                      <p className="text-xs text-on-surface-variant mt-0.5">
                        Obras locais de exemplo sem RPC
                      </p>
                    </div>
                  </div>
                  {isDemo && (
                    <Check
                      aria-hidden="true"
                      className="w-4 h-4 text-amber-400 shrink-0 mt-0.5"
                    />
                  )}
                </button>

                {isDemo && (
                  <>
                    <div className="my-1.5 border-t border-outline-variant/70" />
                    <button
                      type="button"
                      role="menuitem"
                      onClick={handleResetDemo}
                      className="w-full text-left px-3 py-2 rounded-lg flex items-center gap-2 text-xs font-medium text-amber-300 hover:bg-amber-500/15 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      <RotateCcw aria-hidden="true" className="w-3.5 h-3.5 shrink-0" />
                      <span>Restaurar Demo</span>
                    </button>
                  </>
                )}
              </div>
            )}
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
              to={routeTarget(route.to)}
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

      {/* Offset below fixed header */}
      <div className="pt-16">
        {/* Slim Contextual Demo Bar */}
        {isDemo && (
          <div
            role="status"
            aria-live="polite"
            className="bg-amber-500/10 border-b border-amber-500/30 text-amber-200"
          >
            <div className="max-w-[1440px] mx-auto px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-2 text-xs">
              <div className="flex items-center gap-2 min-w-0">
                <WifiOff aria-hidden="true" className="w-3.5 h-3.5 text-amber-400 shrink-0" />
                <span>
                  <strong className="font-semibold text-amber-300">Demo Offline (Local)</strong> —
                  exibindo obras C2PA locais de exemplo sem chamadas RPC.
                </span>
              </div>
              <button
                type="button"
                onClick={resetDemoWorkspace}
                className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border border-amber-500/45 bg-amber-500/10 hover:bg-amber-500/20 text-amber-300 font-medium transition-colors shrink-0 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                <RotateCcw aria-hidden="true" className="w-3 h-3" />
                <span>Restaurar Demo</span>
              </button>
            </div>
          </div>
        )}

        {/* Main Content Workspace */}
        <main
          id="main-content"
          ref={mainRef}
          tabIndex={-1}
          className="pt-8 pb-10 px-4 sm:px-6 max-w-[1440px] mx-auto focus:outline-none"
        >
          <ErrorBoundary key={location.pathname}>
            <Outlet />
          </ErrorBoundary>
        </main>
      </div>
    </div>
  );
}

export default AppShell;
