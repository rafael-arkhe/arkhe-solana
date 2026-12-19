import { ThemeToggle } from '@arkhe/ui/shell';
import { useWallet } from '@solana/wallet-adapter-react';
import { WalletMultiButton } from '@solana/wallet-adapter-react-ui';
import {
  Box,
  Check,
  ChevronDown,
  Coins,
  Droplets,
  ExternalLink,
  Loader2,
  Menu,
  Radio,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  WifiOff,
  X,
} from 'lucide-react';
import { type FormEvent, useEffect, useMemo, useRef, useState } from 'react';
import { NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import {
  type ChainRecoveryUiState,
  deriveChainRecoveryUiState,
  formatRecoveryTimestampPtBr,
  isOnChainMutationBlocked,
} from '../solana/chainRecoveryState';
import {
  type DevnetOnboardingStep,
  getNetworkOptions,
  SOLANA_FAUCET_URL,
  type SolanaNetworkId,
  validateCustomRpcUrl,
} from '../solana/config';
import {
  buildUrlWithWorkspaceMode,
  parseExplicitWorkspaceModeFromSearch,
} from '../solana/demoWorkspace';
import {
  type AirdropStatus,
  useSolanaWorkspace,
  type WorkspaceMode,
} from '../solana/SolanaWorkspaceContext';
import { DevnetOnboardingModal } from './DevnetOnboardingModal';
import { ErrorBoundary } from './ErrorBoundary';
import { ShellListbox, type ShellListboxOption } from './ShellListbox';

const IDLE_AIRDROP_STATUS: AirdropStatus = {
  state: 'idle',
  message: null,
  signature: null,
};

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
  recoveryStateOverride?: ChainRecoveryUiState;
}

export function AppShell({
  defaultMobileNavOpen = false,
  recoveryStateOverride,
}: AppShellProps = {}) {
  const {
    mode,
    setMode,
    resetDemoWorkspace,
    network,
    networkOption,
    setNetwork,
    customRpcUrl = '',
    setCustomRpcUrl,
    isCustomRpcEditorOpen: contextCustomRpcOpen,
    openCustomRpcEditor: contextOpenCustomRpcEditor,
    closeCustomRpcEditor: contextCloseCustomRpcEditor,
    rpcPool,
    chainRecovery: contextChainRecovery,
    triggerChainRecovery,
    failoverToNextHealthyRpc,
    onboardingOpen: contextOnboardingOpen,
    onboardingStep: contextOnboardingStep,
    openDevnetOnboarding: contextOpenDevnetOnboarding,
    closeDevnetOnboarding: contextCloseDevnetOnboarding,
    telemetry,
    refreshTelemetry,
    balanceSol,
    airdropStatus = IDLE_AIRDROP_STATUS,
    requestDevnetAirdrop,
  } = useSolanaWorkspace();
  const { connected } = useWallet();
  const location = useLocation();
  const navigate = useNavigate();
  const [mobileNavOpen, setMobileNavOpen] = useState(defaultMobileNavOpen);
  const [localOnboardingOpen, setLocalOnboardingOpen] = useState(false);
  const [localOnboardingStep, setLocalOnboardingStep] = useState<DevnetOnboardingStep>(1);
  const [prevPathname, setPrevPathname] = useState(location.pathname);
  const [localCustomRpcOpen, setLocalCustomRpcOpen] = useState(false);
  const [draftCustomRpcUrl, setDraftCustomRpcUrl] = useState(customRpcUrl);
  const [customRpcError, setCustomRpcError] = useState<string | null>(null);
  const [isRecoveringLocally, setIsRecoveringLocally] = useState(false);
  const headerRef = useRef<HTMLElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const mobileToggleRef = useRef<HTMLButtonElement>(null);
  const onboardingTriggerRef = useRef<HTMLElement | null>(null);
  const customRpcInputRef = useRef<HTMLInputElement>(null);

  const isOnboardingOpen = contextOnboardingOpen ?? localOnboardingOpen;
  const activeOnboardingStep = contextOnboardingStep ?? localOnboardingStep;

  const handleOpenOnboarding = (step: DevnetOnboardingStep, trigger?: HTMLElement | null) => {
    onboardingTriggerRef.current =
      trigger ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
    if (contextOpenDevnetOnboarding) {
      contextOpenDevnetOnboarding(step, onboardingTriggerRef.current);
    } else {
      setLocalOnboardingStep(step);
      setLocalOnboardingOpen(true);
    }
  };

  const handleCloseOnboarding = () => {
    if (contextCloseDevnetOnboarding) {
      contextCloseDevnetOnboarding();
    } else {
      setLocalOnboardingOpen(false);
    }
  };

  const isCustomRpcEditorOpen =
    contextOpenCustomRpcEditor !== undefined ? Boolean(contextCustomRpcOpen) : localCustomRpcOpen;

  const openCustomRpcForm = () => {
    setDraftCustomRpcUrl(customRpcUrl);
    setCustomRpcError(null);
    if (contextOpenCustomRpcEditor) {
      contextOpenCustomRpcEditor();
    } else {
      setLocalCustomRpcOpen(true);
    }
  };

  const closeCustomRpcForm = () => {
    setCustomRpcError(null);
    if (contextCloseCustomRpcEditor) {
      contextCloseCustomRpcEditor();
    } else {
      setLocalCustomRpcOpen(false);
    }
  };

  if (location.pathname !== prevPathname) {
    setPrevPathname(location.pathname);
    if (mobileNavOpen) {
      setMobileNavOpen(false);
    }
  }

  const networkListboxOptions = useMemo<ShellListboxOption<SolanaNetworkId>[]>(() => {
    const options = getNetworkOptions(customRpcUrl);
    return (Object.keys(options) as SolanaNetworkId[]).map((id) => ({
      value: id,
      label: options[id].label,
      description:
        id === 'custom' && !customRpcUrl
          ? 'Configurar endpoint HTTPS ou localhost'
          : id === network
            ? networkOption.endpoint
            : options[id].endpoint,
    }));
  }, [customRpcUrl, network, networkOption.endpoint]);
  const isDemo = mode === 'demo';
  const activeRpcHealth = rpcPool?.endpoints.find((ep) => ep.url === rpcPool.activeEndpoint);
  const chainRecovery = useMemo<ChainRecoveryUiState>(() => {
    if (recoveryStateOverride) return recoveryStateOverride;
    if (contextChainRecovery && !isRecoveringLocally) return contextChainRecovery;
    return deriveChainRecoveryUiState({
      telemetry,
      rpcPool,
      isRecovering: isRecoveringLocally,
    });
  }, [recoveryStateOverride, contextChainRecovery, isRecoveringLocally, telemetry, rpcPool]);
  const isSafeHold = !isDemo && isOnChainMutationBlocked(chainRecovery);
  const isZeroBalance = !isDemo && connected && balanceSol !== null && balanceSol <= 0;
  const showZeroBalanceAirdrop = isZeroBalance;

  const handleStartRecovery = async () => {
    if (isDemo) return;
    setIsRecoveringLocally(true);
    try {
      if (triggerChainRecovery) {
        await triggerChainRecovery();
      } else {
        if (failoverToNextHealthyRpc) {
          await failoverToNextHealthyRpc('Recuperação autônoma acionada a partir do banner HOLD.');
        }
        await refreshTelemetry?.();
      }
    } finally {
      setIsRecoveringLocally(false);
    }
  };

  useEffect(() => {
    setDraftCustomRpcUrl(customRpcUrl);
  }, [customRpcUrl]);

  useEffect(() => {
    if (!isDemo && isCustomRpcEditorOpen) {
      customRpcInputRef.current?.focus();
    }
  }, [isDemo, isCustomRpcEditorOpen]);

  const handleSelectNetwork = (next: SolanaNetworkId) => {
    if (next === 'custom') {
      openCustomRpcForm();
      if (customRpcUrl && validateCustomRpcUrl(customRpcUrl).valid) {
        setNetwork('custom');
      }
      return;
    }
    setNetwork(next);
    closeCustomRpcForm();
  };

  const handleCustomRpcSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const validation = setCustomRpcUrl
      ? setCustomRpcUrl(draftCustomRpcUrl)
      : validateCustomRpcUrl(draftCustomRpcUrl);
    if (!validation.valid) {
      setCustomRpcError(
        validation.error ??
          'URL de RPC inválida. Utilize https:// ou http://127.0.0.1 / http://localhost.',
      );
      return;
    }
    setCustomRpcError(null);
    setNetwork('custom');
    closeCustomRpcForm();
  };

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
    chainRecovery.mode === 'safe-hold'
      ? 'bg-error'
      : chainRecovery.mode === 'recovering'
        ? 'bg-solana-warning animate-pulse'
        : telemetry.status === 'online'
          ? 'bg-secondary-fixed'
          : 'bg-tertiary animate-pulse';

  const slotLabel =
    chainRecovery.mode === 'safe-hold' || chainRecovery.mode === 'recovering'
      ? chainRecovery.badgeLabel
      : telemetry.slot !== null
        ? `#${telemetry.slot.toLocaleString('pt-BR')}`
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
          <div className="flex items-center gap-2 xl:gap-3 min-w-0 order-1 sm:order-none">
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

            <nav aria-label="Navegação Principal" className="hidden xl:flex items-center gap-0.5">
              {NAV_ROUTES.map((route) => (
                <NavLink
                  key={route.to}
                  to={routeTarget(route.to)}
                  className={({ isActive }) =>
                    [
                      'px-1.5 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap transition-colors',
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
            className="inline-flex flex-wrap items-center gap-1 p-1 max-w-full rounded-full bg-surface-container-low border border-outline-variant order-3 sm:order-none"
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
          <div className="flex flex-wrap sm:flex-nowrap items-center gap-2 min-w-0 max-w-full sm:shrink-0 order-2 sm:order-none">
            {/* Network Selector with live Slot & Latency (disabled in Demo mode) */}
            <ShellListbox
              value={network}
              onChange={handleSelectNetwork}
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
                    {!isDemo && <span className="hidden 2xl:inline">{` · ${slotLabel}`}</span>}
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
                      {selected && activeRpcHealth && !isDemo && (
                        <span
                          className={`px-1.5 py-0.5 rounded-full text-[10px] font-medium ${
                            activeRpcHealth.status === 'healthy'
                              ? 'bg-secondary-fixed/15 text-secondary-fixed'
                              : activeRpcHealth.status === 'degraded'
                                ? 'bg-solana-warning-soft text-solana-warning'
                                : 'bg-surface-container text-on-surface-variant'
                          }`}
                        >
                          {activeRpcHealth.status === 'healthy'
                            ? 'Saudável'
                            : activeRpcHealth.status === 'degraded'
                              ? 'Degradado'
                              : 'RPC'}
                        </span>
                      )}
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

            {/* RPC & Devnet Onboarding Trigger (Live mode only) */}
            {!isDemo && (
              <button
                type="button"
                data-testid="devnet-onboarding-trigger"
                onClick={(event) => handleOpenOnboarding(1, event.currentTarget)}
                aria-label="Configurar RPC e assistente Devnet"
                title="Configurar RPC e assistente Devnet"
                className="p-2 h-9 rounded-lg bg-surface-container-low border border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                <SlidersHorizontal className="w-4 h-4" aria-hidden="true" />
              </button>
            )}

            {/* Quick edit trigger when Custom RPC is active in live mode */}
            {!isDemo && network === 'custom' && (
              <button
                type="button"
                data-testid="edit-custom-rpc-btn"
                onClick={() => (isCustomRpcEditorOpen ? closeCustomRpcForm() : openCustomRpcForm())}
                aria-label="Editar URL do RPC Personalizado"
                title="Editar URL do RPC Personalizado"
                className="inline-flex items-center gap-1 px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                <SlidersHorizontal className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                <span className="hidden lg:inline">Editar RPC</span>
              </button>
            )}

            {/* Connected SOL balance pill & zero-balance Devnet airdrop recovery (Live mode only) */}
            {!isDemo && connected && balanceSol !== null && (
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  data-testid="sol-balance-pill"
                  onClick={(event) =>
                    handleOpenOnboarding(isZeroBalance ? 3 : 2, event.currentTarget)
                  }
                  aria-label={
                    isZeroBalance
                      ? 'Saldo zerado: abrir assistente Devnet para obter SOL'
                      : `Saldo conectado: ${balanceSol.toFixed(3)} SOL. Abrir assistente Devnet.`
                  }
                  className={`inline-flex items-center gap-1.5 px-2.5 h-9 rounded-lg border font-code-sm text-xs tabular-nums transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                    isZeroBalance
                      ? 'bg-solana-warning-soft border-solana-warning-border text-solana-warning hover:bg-solana-warning/15'
                      : 'bg-surface-container-low border-outline-variant hover:border-outline text-secondary'
                  }`}
                >
                  {isZeroBalance && <Coins className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />}
                  <span>
                    {balanceSol.toFixed(3)} SOL{isZeroBalance ? ' · Obter SOL' : ''}
                  </span>
                </button>
                {showZeroBalanceAirdrop && (
                  <>
                    <button
                      type="button"
                      data-testid={
                        isOnboardingOpen ? 'header-request-airdrop-btn' : 'request-airdrop-btn'
                      }
                      disabled={airdropStatus.state === 'requesting' || isSafeHold}
                      title={
                        isSafeHold
                          ? 'Ação on-chain bloqueada em HOLD SEGURO (OOD) até retomada nominal.'
                          : undefined
                      }
                      onClick={() => void requestDevnetAirdrop?.()}
                      className="inline-flex items-center gap-1.5 px-2.5 h-9 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-60 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      {airdropStatus.state === 'requesting' ? (
                        <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                      ) : (
                        <Droplets className="w-3.5 h-3.5" aria-hidden="true" />
                      )}
                      <span>
                        {airdropStatus.state === 'requesting'
                          ? 'Solicitando...'
                          : 'Solicitar 1 SOL'}
                      </span>
                    </button>
                    <a
                      href={SOLANA_FAUCET_URL}
                      target="_blank"
                      rel="noopener noreferrer"
                      data-testid="solana-faucet-link"
                      aria-label="Abrir Solana Faucet em nova aba"
                      className="inline-flex items-center gap-1 px-2.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant hover:border-outline text-tertiary text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      <span>Faucet</span>
                      <ExternalLink className="w-3 h-3" aria-hidden="true" />
                    </a>
                  </>
                )}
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

      {/* Inline Custom RPC URL Configuration Bar (Live mode only) */}
      {!isDemo && isCustomRpcEditorOpen && (
        <div
          data-testid="custom-rpc-panel"
          className="bg-surface-container border-b border-outline-variant text-on-surface"
        >
          <form
            data-testid="custom-rpc-form"
            onSubmit={handleCustomRpcSubmit}
            onKeyDown={(event) => {
              if (event.key === 'Escape') {
                event.preventDefault();
                closeCustomRpcForm();
              }
            }}
            className="max-w-[1440px] mx-auto px-4 sm:px-6 py-3 flex flex-col gap-2"
            noValidate
          >
            <div className="flex flex-wrap items-center gap-2.5">
              <label
                htmlFor="custom-rpc-url-input"
                className="text-xs font-medium text-on-surface whitespace-nowrap"
              >
                URL do RPC Personalizado
              </label>
              <input
                ref={customRpcInputRef}
                id="custom-rpc-url-input"
                data-testid="custom-rpc-url-input"
                type="text"
                inputMode="url"
                value={draftCustomRpcUrl}
                onChange={(event) => {
                  setDraftCustomRpcUrl(event.target.value);
                  if (customRpcError) {
                    setCustomRpcError(null);
                  }
                }}
                placeholder="https://seu-rpc-devnet.exemplo.com ou http://127.0.0.1:8899"
                aria-invalid={customRpcError ? 'true' : 'false'}
                aria-describedby={customRpcError ? 'custom-rpc-error' : undefined}
                className="flex-1 min-w-[220px] px-3 py-1.5 h-9 rounded-lg bg-surface-container-low border border-outline-interactive text-xs font-code-sm text-on-surface placeholder:text-on-surface-variant/70 focus:outline-none focus:ring-2 focus:ring-tertiary"
              />
              <div className="flex items-center gap-2">
                <button
                  type="submit"
                  data-testid="save-custom-rpc-btn"
                  className="px-3.5 py-1.5 h-9 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  Salvar RPC
                </button>
                <button
                  type="button"
                  onClick={closeCustomRpcForm}
                  className="px-3 py-1.5 h-9 rounded-lg bg-surface-container-low border border-outline-variant hover:border-outline text-on-surface-variant hover:text-on-surface text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  Cancelar
                </button>
              </div>
            </div>
            {customRpcError && (
              <p
                id="custom-rpc-error"
                role="alert"
                data-testid="custom-rpc-error"
                className="text-xs text-error"
              >
                {customRpcError}
              </p>
            )}
          </form>
        </div>
      )}

      {/* Airdrop Status / Faucet Fallback Bar (Live mode only) */}
      {!isDemo && connected && airdropStatus.state !== 'idle' && airdropStatus.message && (
        <div
          role="status"
          aria-live="polite"
          data-testid="airdrop-status-banner"
          className={`border-b text-xs ${
            airdropStatus.state === 'error'
              ? 'bg-error-container/25 border-error/40 text-error'
              : airdropStatus.state === 'success'
                ? 'bg-secondary-container/40 border-secondary-fixed/40 text-on-secondary-container'
                : 'bg-surface-container border-outline-variant text-on-surface-variant'
          }`}
        >
          <div className="max-w-[1440px] mx-auto px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-2">
            <span>{airdropStatus.message}</span>
            {airdropStatus.state === 'error' && (
              <a
                href={SOLANA_FAUCET_URL}
                target="_blank"
                rel="noopener noreferrer"
                className="inline-flex items-center gap-1 font-medium underline hover:opacity-80 whitespace-nowrap"
              >
                <span>Abrir Faucet Solana</span>
                <ExternalLink className="w-3 h-3" aria-hidden="true" />
              </a>
            )}
          </div>
        </div>
      )}

      {/* Structured OOD Safe-Hold & Autonomous Recovery Status Banner (Live mode only) */}
      {!isDemo && (
        <div
          role="status"
          aria-live="polite"
          aria-atomic="true"
          data-testid="chain-recovery-banner"
          data-recovery-mode={chainRecovery.mode}
          className={`border-b text-xs transition-colors ${
            chainRecovery.mode === 'safe-hold'
              ? 'bg-error-container/25 border-error/50 text-on-surface'
              : chainRecovery.mode === 'recovering'
                ? 'bg-solana-warning-soft border-solana-warning-border text-on-surface'
                : 'bg-surface-container-low/80 border-outline-variant/50 text-on-surface-variant'
          }`}
        >
          <div className="max-w-[1440px] mx-auto px-4 sm:px-6 py-2 flex flex-wrap items-center justify-between gap-2.5">
            <div className="flex flex-wrap items-center gap-2 min-w-0 flex-1">
              <span
                data-testid="chain-recovery-badge"
                className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full border font-code-sm text-[11px] font-semibold tracking-wide shrink-0 ${
                  chainRecovery.mode === 'safe-hold'
                    ? 'bg-error/15 border-error/60 text-error'
                    : chainRecovery.mode === 'recovering'
                      ? 'bg-solana-warning/15 border-solana-warning-border text-solana-warning'
                      : 'bg-secondary-container/70 border-secondary-fixed/50 text-on-secondary-container'
                }`}
              >
                {chainRecovery.mode === 'safe-hold' ? (
                  <ShieldAlert className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                ) : chainRecovery.mode === 'recovering' ? (
                  <RefreshCw className="w-3.5 h-3.5 shrink-0 animate-spin" aria-hidden="true" />
                ) : (
                  <ShieldCheck className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                )}
                <span>{chainRecovery.badgeLabel}</span>
              </span>

              {chainRecovery.mode === 'nominal' ? (
                <span className="text-xs text-on-surface-variant">
                  {chainRecovery.recommendedAction}
                </span>
              ) : (
                <div className="flex flex-col gap-0.5 min-w-0">
                  <p className="text-xs font-medium text-on-surface">
                    {chainRecovery.mode === 'safe-hold'
                      ? 'Ações mutáveis on-chain bloqueadas.'
                      : 'Recuperação autônoma da rede em andamento.'}{' '}
                    {chainRecovery.oodReason && (
                      <span>
                        <strong>Causa:</strong> {chainRecovery.oodReason}
                      </span>
                    )}
                  </p>
                  <p className="text-[11px] text-on-surface-variant">
                    {chainRecovery.resumeCriterion && (
                      <span>
                        <strong>Critério de retomada:</strong> {chainRecovery.resumeCriterion}{' '}
                      </span>
                    )}
                    <span>
                      <strong>Ação recomendada:</strong> {chainRecovery.recommendedAction}
                    </span>
                    <span className="ml-2 font-code-sm tabular-nums opacity-80">
                      ({formatRecoveryTimestampPtBr(chainRecovery.timestamp)})
                    </span>
                  </p>
                </div>
              )}
            </div>

            {chainRecovery.mode === 'safe-hold' && (
              <div className="flex flex-wrap items-center gap-2 shrink-0">
                <button
                  type="button"
                  data-testid="chain-recovery-retry-btn"
                  disabled={isRecoveringLocally}
                  onClick={() => void handleStartRecovery()}
                  className="inline-flex items-center gap-1.5 px-3 py-1.5 min-h-7 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-60 text-white text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  <RefreshCw
                    className={`w-3.5 h-3.5 ${isRecoveringLocally ? 'animate-spin' : ''}`}
                    aria-hidden="true"
                  />
                  <span>{isRecoveringLocally ? 'Recuperando...' : 'Iniciar recuperação'}</span>
                </button>
                <button
                  type="button"
                  data-testid="chain-recovery-rpc-btn"
                  onClick={(event) => handleOpenOnboarding(1, event.currentTarget)}
                  className="inline-flex items-center gap-1.5 px-2.5 py-1.5 min-h-7 rounded-lg bg-surface-container border border-outline-variant hover:border-outline text-on-surface text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  <span>Configurar RPC</span>
                </button>
                <button
                  type="button"
                  data-testid="chain-recovery-demo-btn"
                  onClick={() => handleSelectMode('demo')}
                  className="inline-flex items-center gap-1.5 px-2.5 py-1.5 min-h-7 rounded-lg border border-solana-warning-border bg-solana-warning-soft hover:bg-solana-warning/15 text-solana-warning text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  <WifiOff className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Demo Offline</span>
                </button>
              </div>
            )}
          </div>
        </div>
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

      {isOnboardingOpen && (
        <DevnetOnboardingModal
          isOpen={isOnboardingOpen}
          onClose={handleCloseOnboarding}
          initialStep={activeOnboardingStep}
          triggerRef={onboardingTriggerRef}
        />
      )}
    </div>
  );
}

export default AppShell;
