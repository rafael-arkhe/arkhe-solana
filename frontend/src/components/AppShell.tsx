import { ThemeToggle } from '@arkhe/ui/shell';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { Box, Check, ChevronDown, Menu, Radio, RotateCcw, WifiOff, X } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import { getNetworkOptions, type SolanaNetworkId } from '../solana/config';
import {
  buildUrlWithWorkspaceMode,
  parseExplicitWorkspaceModeFromSearch,
} from '../solana/demoWorkspace';
import { useSolanaWorkspace, type WorkspaceMode } from '../solana/SolanaWorkspaceContext';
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
  const navigate = useNavigate();
  const [mobileNavOpen, setMobileNavOpen] = useState(defaultMobileNavOpen);
  const [prevPathname, setPrevPathname] = useState(location.pathname);
  const headerRef = useRef<HTMLElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const mobileToggleRef = useRef<HTMLButtonElement>(null);

  if (location.pathname !== prevPathname) {
    setPrevPathname(location.pathname);
    if (mobileNavOpen) {
      setMobileNavOpen(false);
    }
  }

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
    const header = headerRef.current;
    if (!header) return;

    const updateHeaderHeight = (measuredHeight?: number) => {
      const height = measuredHeight ?? header.getBoundingClientRect().height;
      if (height > 0) {
        document.documentElement.style.setProperty(
          '--arkhe-header-height',
          `${Math.ceil(height)}px`,
        );
      }
    };

    updateHeaderHeight();

    if (typeof ResizeObserver === 'undefined') {
      return () => {
        document.documentElement.style.removeProperty('--arkhe-header-height');
      };
    }

    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      const height =
        entry?.borderBoxSize?.[0]?.blockSize ??
        entry?.contentRect?.height ??
        header.getBoundingClientRect().height;
      updateHeaderHeight(height);
    });
    observer.observe(header);

    return () => {
      observer.disconnect();
      document.documentElement.style.removeProperty('--arkhe-header-height');
    };
  }, []);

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
    const currentUrl = `${location.pathname}${location.search}${location.hash}`;
    const explicitMode = parseExplicitWorkspaceModeFromSearch(location.search);
    if (mode === 'demo' && explicitMode === null) {
      const nextUrl = buildUrlWithWorkspaceMode(currentUrl, 'demo');
      if (nextUrl !== currentUrl) {
        void navigate(nextUrl, { replace: true });
      }
    }
  }, [mode, location.pathname, location.search, location.hash, navigate]);

  const handleSelectMode = (nextMode: WorkspaceMode) => {
    setMode(nextMode);
    const currentUrl = `${location.pathname}${location.search}${location.hash}`;
    const nextUrl = buildUrlWithWorkspaceMode(currentUrl, nextMode);
    if (nextUrl !== currentUrl) {
      void navigate(nextUrl, { replace: true });
    }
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

  const routeTarget = (to: string) => buildUrlWithWorkspaceMode(to, isDemo ? 'demo' : 'live');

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
      <header
        ref={headerRef}
        className="sticky top-0 z-50 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40"
      >
        <div className="max-w-[1440px] mx-auto px-4 sm:px-5 py-2 sm:py-0 sm:h-16 flex flex-wrap sm:flex-nowrap items-center justify-between gap-2 sm:gap-2.5">
          {/* Left: Brand & Horizontal Route Links */}
          <div className="flex items-center gap-3 xl:gap-4 min-w-0 order-1 sm:order-none">
            <NavLink
              to={routeTarget('/creator')}
              className="flex items-center gap-2 shrink-0 group"
            >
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

          {/* Center: Mode Switcher */}
          <fieldset
            aria-label="Modo de operação"
            className="inline-flex items-center gap-1 p-1 rounded-full bg-surface-container-low border border-outline-variant order-3 sm:order-none"
          >
            <button
              type="button"
              aria-pressed={!isDemo}
              data-testid="mode-live-btn"
              onClick={() => handleSelectMode('live')}
              className={`px-2.5 py-1 rounded-full text-xs font-medium transition-colors duration-150 inline-flex items-center justify-center gap-1.5 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                !isDemo
                  ? 'bg-secondary-container border border-secondary-fixed text-on-secondary-container'
                  : 'text-on-surface-variant hover:text-on-surface border border-transparent'
              }`}
            >
              {!isDemo && (
                <span
                  aria-hidden="true"
                  className="w-1.5 h-1.5 rounded-full bg-secondary-fixed shrink-0"
                />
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
                  ? 'bg-solana-warning-soft text-solana-warning border border-solana-warning-border'
                  : 'text-on-surface-variant hover:text-on-surface border border-transparent'
              }`}
            >
              {isDemo && (
                <span
                  aria-hidden="true"
                  className="w-1.5 h-1.5 rounded-full bg-solana-warning shrink-0"
                />
              )}
              <span>Demo Offline</span>
            </button>
          </fieldset>

          {/* Right: Network Dropdown, Balance Pill, Single WalletMultiButton & Mobile Toggle */}
          <div className="flex items-center gap-2 shrink-0 order-2 sm:order-none">
            {/* Network Selector with live Slot & Latency (disabled in Demo mode) */}
            <ShellListbox
              value={network}
              onChange={setNetwork}
              options={networkListboxOptions}
              ariaLabel="Selecionar rede Solana"
              disabled={isDemo}
              buttonClassName={`flex items-center gap-2 px-3 py-1.5 h-9 rounded-lg border transition-colors duration-150 ${
                isDemo
                  ? 'bg-surface-container border-outline-variant/60 text-outline opacity-60 cursor-not-allowed'
                  : 'bg-surface-container-low border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface'
              }`}
              renderButton={() => (
                <>
                  {!isDemo && (
                    <span
                      className={`w-2 h-2 rounded-full shrink-0 ${statusDotClass}`}
                      aria-hidden="true"
                    />
                  )}
                  <span className="font-code-sm text-xs tabular-nums text-on-surface hidden sm:inline whitespace-nowrap">
                    {networkOption.label}
                    {!isDemo && ` · ${slotLabel}`}
                    {!isDemo && telemetry.latencyMs !== null ? ` · ${telemetry.latencyMs}ms` : ''}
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

            {/* Theme Toggle */}
            <ThemeToggle />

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

      {/* Slim Contextual Demo Bar */}
      {isDemo && (
        <div
          role="status"
          aria-live="polite"
          className="bg-solana-warning-soft border-b border-solana-warning-border text-solana-warning"
        >
          <div className="max-w-[1440px] mx-auto px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2 min-w-0">
              <WifiOff aria-hidden="true" className="w-3.5 h-3.5 text-solana-warning shrink-0" />
              <span>
                <strong className="font-semibold text-solana-warning">Demo Offline (Local)</strong>{' '}
                — exibindo obras C2PA locais de exemplo sem chamadas RPC.
              </span>
            </div>
            <button
              type="button"
              onClick={resetDemoWorkspace}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border border-solana-warning-border bg-solana-warning-soft hover:bg-solana-warning/15 text-solana-warning font-medium transition-colors shrink-0 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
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
  );
}

export default AppShell;
