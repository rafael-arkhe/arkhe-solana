import { useEffect, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import { Box, Check, ChevronDown, Menu, Radio, X } from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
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
  const { network, networkOption, setNetwork, telemetry, balanceSol } = useSolanaWorkspace();
  const { connected } = useWallet();
  const location = useLocation();
  const [networkMenuOpen, setNetworkMenuOpen] = useState(false);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const dropdownRef = useRef<HTMLDivElement>(null);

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

  const handleSelectNetwork = (next: SolanaNetworkId) => {
    setNetwork(next);
    setNetworkMenuOpen(false);
  };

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
      {/* Shared Top Navigation Bar */}
      <header className="fixed top-0 left-0 right-0 z-50 h-16 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/40 px-4 sm:px-6 flex items-center justify-between gap-3">
        {/* Left: Brand & Horizontal Route Links */}
        <div className="flex items-center gap-4 lg:gap-7 min-w-0">
          <NavLink to="/creator" className="flex items-center gap-2.5 shrink-0 group">
            <div className="w-8 h-8 rounded-lg bg-[#7c3aed] flex items-center justify-center text-white shadow-sm">
              <Box className="w-4 h-4" />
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
          <div className="relative" ref={dropdownRef}>
            <button
              type="button"
              onClick={() => setNetworkMenuOpen((prev) => !prev)}
              aria-expanded={networkMenuOpen}
              aria-haspopup="listbox"
              className="flex items-center gap-2 px-3 py-1.5 h-9 rounded-lg bg-surface-container-low border border-outline-interactive hover:border-outline text-on-surface-variant hover:text-on-surface transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
            >
              <span className={`w-2 h-2 rounded-full shrink-0 ${statusDotClass}`} />
              <span className="font-code-sm text-xs tabular-nums text-on-surface hidden sm:inline whitespace-nowrap">
                {networkOption.label} · {slotLabel}
                {telemetry.latencyMs !== null ? ` · ${telemetry.latencyMs}ms` : ''}
              </span>
              <span className="font-code-sm text-xs text-on-surface sm:hidden">
                {networkOption.shortLabel}
              </span>
              <ChevronDown className="w-3.5 h-3.5 text-on-surface-variant shrink-0" />
            </button>

            {networkMenuOpen && (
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

          {/* Connected SOL balance pill */}
          {connected && balanceSol !== null && (
            <div className="hidden md:flex items-center px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant font-code-sm text-xs tabular-nums text-secondary">
              {balanceSol.toFixed(3)} SOL
            </div>
          )}

          {/* Real Solana Wallet Adapter Button */}
          <WalletMultiButton className="arkhe-wallet-btn" />

          {/* Mobile/Tablet Navigation Toggle */}
          <button
            type="button"
            onClick={() => setMobileNavOpen((prev) => !prev)}
            aria-label={mobileNavOpen ? 'Fechar menu de navegação' : 'Abrir menu de navegação'}
            className="xl:hidden p-2 rounded-lg bg-surface-container-low border border-outline-interactive hover:border-outline text-on-surface-variant hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            {mobileNavOpen ? <X className="w-4 h-4" /> : <Menu className="w-4 h-4" />}
          </button>
        </div>
      </header>

      {/* Responsive Navigation Drawer */}
      {mobileNavOpen && (
        <nav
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
      <main className="pt-24 pb-10 px-4 sm:px-6 max-w-[1440px] mx-auto">
        <ErrorBoundary key={location.pathname}>
          <Outlet />
        </ErrorBoundary>
      </main>
    </div>
  );
}

export default AppShell;
