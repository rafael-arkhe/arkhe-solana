import { useState } from 'react';
import { Link, NavLink, Outlet, useLocation } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import {
  CloudOff,
  Coins,
  Cpu,
  GitBranch,
  Hexagon,
  Layers,
  LayoutDashboard,
  Menu,
  PlusCircle,
  RotateCcw,
  X,
} from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { getNetworkOptions, type SolanaNetworkId } from '../solana/config';
import { ErrorBoundary } from './ErrorBoundary';

const NAV_ITEMS = [
  { to: '/creator', label: 'Painel', icon: LayoutDashboard },
  { to: '/registration', label: 'Registrar Obra', icon: PlusCircle },
  { to: '/wormgraph', label: 'WormGraph', icon: GitBranch },
  { to: '/royalties', label: 'Royalties', icon: Coins },
  { to: '/architecture', label: 'Arquitetura', icon: Layers },
  { to: '/benchmark', label: 'Benchmark', icon: Cpu },
] as const;

export function AppShell() {
  const { connected } = useWallet();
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
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const [demoResetFeedback, setDemoResetFeedback] = useState(false);
  const location = useLocation();

  const networkOptions = getNetworkOptions();

  const handleResetDemo = () => {
    resetDemoWorkspace();
    setDemoResetFeedback(true);
    window.setTimeout(() => {
      setDemoResetFeedback(false);
    }, 1600);
  };

  const telemetryDotClass =
    mode === 'demo'
      ? 'bg-outline'
      : telemetry.status === 'online'
        ? 'bg-secondary-fixed'
        : telemetry.status === 'error'
          ? 'bg-error'
          : 'bg-tertiary animate-pulse';

  return (
    <div className="min-h-screen bg-surface text-on-surface dot-matrix antialiased flex flex-col overflow-x-hidden">
      {/* Top Navigation Bar */}
      <header className="sticky top-0 z-40 bg-surface-container/95 backdrop-blur-md border-b border-outline-variant/60">
        <div className="max-w-[1380px] mx-auto px-4 sm:px-6 h-16 flex items-center justify-between gap-3">
          {/* Left: Brand + Horizontal Navigation Links */}
          <div className="flex items-center gap-4 xl:gap-6 min-w-0">
            <button
              type="button"
              onClick={() => setMobileNavOpen((prev) => !prev)}
              aria-label="Alternar menu de navegação"
              className="lg:hidden p-1.5 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors shrink-0"
            >
              {mobileNavOpen ? <X className="w-5 h-5" /> : <Menu className="w-5 h-5" />}
            </button>

            <Link to="/creator" className="flex items-center gap-2 shrink-0 group">
              <span className="w-7 h-7 rounded-lg bg-[#7c3aed] flex items-center justify-center text-white shadow-sm">
                <Hexagon className="w-4 h-4" />
              </span>
              <span className="font-headline-md text-xl font-bold text-on-surface tracking-tight">
                Arkhe
              </span>
            </Link>

            <nav aria-label="Navegação Principal" className="hidden lg:flex items-center gap-3.5 xl:gap-5 h-16">
              {NAV_ITEMS.map(({ to, label }) => (
                <NavLink
                  key={to}
                  to={to}
                  className={({ isActive }) =>
                    isActive
                      ? 'h-full inline-flex items-center border-b-2 border-tertiary text-tertiary text-[13px] font-medium whitespace-nowrap transition-colors'
                      : 'h-full inline-flex items-center border-b-2 border-transparent text-on-surface-variant hover:text-on-surface text-[13px] font-medium whitespace-nowrap transition-colors'
                  }
                >
                  {label}
                </NavLink>
              ))}
            </nav>
          </div>

          {/* Right: Dual-Mode Switch + Network & Telemetry + SOL Balance + Wallet */}
          <div className="flex items-center gap-2 shrink-0">
            {/* Explicit Two-Option Mode Switch */}
            <div
              role="group"
              aria-label="Modo de operação do workspace"
              data-testid="workspace-mode-switch"
              className="flex items-center bg-surface-container-lowest p-1 rounded-lg border border-outline-variant/60"
            >
              <button
                type="button"
                aria-pressed={mode === 'live'}
                data-testid="mode-live-btn"
                onClick={() => setMode('live')}
                className={`px-2.5 py-1 rounded text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 whitespace-nowrap ${
                  mode === 'live'
                    ? 'bg-secondary-fixed/15 text-secondary-fixed border border-secondary-fixed/40'
                    : 'text-on-surface-variant hover:text-on-surface border border-transparent'
                }`}
              >
                {mode === 'live' && (
                  <span className="w-1.5 h-1.5 rounded-full bg-secondary-fixed shrink-0" />
                )}
                <span>Solana Ao Vivo</span>
              </button>
              <button
                type="button"
                aria-pressed={mode === 'demo'}
                data-testid="mode-demo-btn"
                onClick={() => setMode('demo')}
                className={`px-2.5 py-1 rounded text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 whitespace-nowrap ${
                  mode === 'demo'
                    ? 'bg-amber-500/15 text-amber-300 border border-amber-400/40'
                    : 'text-on-surface-variant hover:text-on-surface border border-transparent'
                }`}
              >
                {mode === 'demo' && (
                  <span className="w-1.5 h-1.5 rounded-full bg-amber-400 shrink-0" />
                )}
                <span>Demo Offline</span>
              </button>
            </div>

            {/* Network Selector (Devnet / Localnet) + Slot & Latency Telemetry */}
            <div className="hidden md:flex items-center gap-2 px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant/50 text-xs font-code-sm">
              <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${telemetryDotClass}`} />
              <label htmlFor="solana-network-select" className="sr-only">
                Rede Solana
              </label>
              <select
                id="solana-network-select"
                aria-label="Selecionar rede Solana"
                value={network}
                onChange={(e) => setNetwork(e.target.value as SolanaNetworkId)}
                disabled={mode === 'demo'}
                className="bg-transparent border-0 p-0 pr-5 text-xs font-code-sm text-on-surface focus:ring-0 disabled:text-on-surface-variant disabled:opacity-75 cursor-pointer disabled:cursor-default"
              >
                {(Object.keys(networkOptions) as SolanaNetworkId[]).map((id) => (
                  <option key={id} value={id} className="bg-surface-container text-on-surface">
                    {networkOptions[id].shortLabel}
                  </option>
                ))}
              </select>
              {mode === 'live' && telemetry.slot !== null && (
                <span
                  data-testid="rpc-telemetry-pill"
                  className="hidden xl:inline-flex items-center gap-1.5 pl-2 border-l border-outline-variant/50 text-[11px] text-on-surface-variant tabular-nums"
                >
                  <span>#{telemetry.slot.toLocaleString('en-US')}</span>
                  {telemetry.latencyMs !== null && (
                    <span className="text-secondary-fixed">{telemetry.latencyMs}ms</span>
                  )}
                </span>
              )}
              {mode === 'live' && telemetry.slot === null && telemetry.status === 'connecting' && (
                <span className="hidden xl:inline pl-2 border-l border-outline-variant/50 text-[11px] text-outline">
                  RPC...
                </span>
              )}
            </div>

            {/* SOL Balance Pill (Live Mode + Connected Wallet) */}
            {mode === 'live' && connected && balanceSol !== null && (
              <div
                data-testid="sol-balance-pill"
                className="hidden sm:inline-flex items-center gap-1.5 px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant/60 font-code-sm text-xs tabular-nums text-secondary-fixed shrink-0"
                title={`Saldo em ${networkOption.label}`}
              >
                <span>{balanceSol.toFixed(4)} SOL</span>
              </div>
            )}

            {/* Global Solana Wallet Connect Button */}
            <WalletMultiButton className="arkhe-wallet-btn" />
          </div>
        </div>

        {/* Mobile Navigation Drawer */}
        {mobileNavOpen && (
          <div className="lg:hidden border-t border-outline-variant/60 bg-surface-container px-4 py-3 space-y-3">
            <nav aria-label="Navegação Mobile" className="grid grid-cols-2 sm:grid-cols-3 gap-1.5">
              {NAV_ITEMS.map(({ to, label, icon: Icon }) => (
                <NavLink
                  key={to}
                  to={to}
                  onClick={() => setMobileNavOpen(false)}
                  className={({ isActive }) =>
                    isActive
                      ? 'flex items-center gap-2 px-3 py-2 rounded-lg bg-surface-container-high border border-tertiary/40 text-tertiary text-xs font-medium'
                      : 'flex items-center gap-2 px-3 py-2 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high/60 text-xs font-medium'
                  }
                >
                  <Icon className="w-4 h-4 shrink-0" />
                  <span className="truncate">{label}</span>
                </NavLink>
              ))}
            </nav>

            <div className="flex items-center justify-between gap-2 pt-2 border-t border-outline-variant/40 md:hidden">
              <div className="flex items-center gap-2 text-xs font-code-sm text-on-surface-variant">
                <span className={`w-1.5 h-1.5 rounded-full ${telemetryDotClass}`} />
                <span>Rede:</span>
                <select
                  aria-label="Selecionar rede Solana mobile"
                  value={network}
                  onChange={(e) => setNetwork(e.target.value as SolanaNetworkId)}
                  disabled={mode === 'demo'}
                  className="bg-surface-container-low border border-outline-variant/60 rounded px-2 py-1 text-xs font-code-sm text-on-surface"
                >
                  {(Object.keys(networkOptions) as SolanaNetworkId[]).map((id) => (
                    <option key={id} value={id} className="bg-surface-container text-on-surface">
                      {networkOptions[id].shortLabel}
                    </option>
                  ))}
                </select>
              </div>
              {mode === 'live' && telemetry.slot !== null && (
                <span className="font-code-sm text-[11px] text-on-surface-variant tabular-nums">
                  #{telemetry.slot.toLocaleString('en-US')}
                  {telemetry.latencyMs !== null ? ` · ${telemetry.latencyMs}ms` : ''}
                </span>
              )}
            </div>
          </div>
        )}
      </header>

      {/* Slim Contextual Offline Demo Banner (ONLY when mode === 'demo') */}
      {mode === 'demo' && (
        <div
          role="status"
          data-testid="offline-demo-banner"
          className="w-full bg-amber-500/10 border-b border-amber-500/25 text-amber-200"
        >
          <div className="max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-2 flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5 min-w-0">
              <CloudOff className="w-4 h-4 text-amber-300 shrink-0" />
              <p className="text-xs sm:text-[13px] leading-snug">
                Modo Demo Offline ativo — exibindo obras locais de exemplo sem chamadas RPC.
              </p>
            </div>
            <button
              type="button"
              onClick={handleResetDemo}
              data-testid="restore-demo-btn"
              className="px-3 py-1 rounded border border-amber-400/40 text-amber-200 hover:bg-amber-500/15 text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 shrink-0"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              <span>{demoResetFeedback ? 'Demo Restaurada' : 'Restaurar Demo'}</span>
            </button>
          </div>
        </div>
      )}

      {/* Main Route Content Wrapped in Route-Keyed ErrorBoundary */}
      <main className="flex-1 w-full max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-6 lg:py-8">
        <ErrorBoundary key={location.pathname}>
          <Outlet />
        </ErrorBoundary>
      </main>
    </div>
  );
}

export default AppShell;
