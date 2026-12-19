import { useConnection, useWallet } from '@solana/wallet-adapter-react';
import { useWalletModal } from '@solana/wallet-adapter-react-ui';
import { LAMPORTS_PER_SOL } from '@solana/web3.js';
import {
  AlertTriangle,
  CheckCircle2,
  Coins,
  ExternalLink,
  RefreshCw,
  Server,
  ShieldCheck,
  Wallet,
  WifiOff,
  X,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useRef, useState } from 'react';
import { formatSolanaError } from '../anchor/client';
import {
  type DevnetOnboardingModalProps,
  type DevnetOnboardingStep,
  type RpcEndpointStatus,
  truncateAddress,
} from '../solana/config';
import { validateCustomRpcUrl } from '../solana/rpcPool';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';

const FOCUSABLE_SELECTOR = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])',
].join(', ');

const STEP_ITEMS: ReadonlyArray<{ step: DevnetOnboardingStep; label: string }> = [
  { step: 1, label: '1. Conexão RPC' },
  { step: 2, label: '2. Carteira' },
  { step: 3, label: '3. Devnet SOL' },
];

function getHealthBadgeLabel(status: RpcEndpointStatus): string {
  switch (status) {
    case 'healthy':
      return 'Saudável';
    case 'degraded':
      return 'Degradado (429)';
    case 'unreachable':
      return 'Indisponível';
    case 'probing':
      return 'Verificando...';
    default:
      return 'Aguardando';
  }
}

function getHealthBadgeClasses(status: RpcEndpointStatus): string {
  switch (status) {
    case 'healthy':
      return 'bg-secondary-fixed/15 text-secondary-fixed border-secondary-fixed/40';
    case 'degraded':
      return 'bg-solana-warning-soft text-solana-warning border-solana-warning-border';
    case 'unreachable':
      return 'bg-error/15 text-error border-error/40';
    default:
      return 'bg-surface-container text-on-surface-variant border-outline-variant';
  }
}

export function DevnetOnboardingModal(props: DevnetOnboardingModalProps) {
  if (!props.isOpen) return null;
  return <DevnetOnboardingModalContent {...props} />;
}

function DevnetOnboardingModalContent({
  isOpen,
  onClose,
  initialStep = 1,
  triggerRef,
}: DevnetOnboardingModalProps) {
  const { connection } = useConnection();
  const { connected, publicKey } = useWallet();
  const { setVisible: setWalletModalVisible } = useWalletModal();
  const {
    mode,
    setMode,
    networkOption,
    rpcPool,
    balanceSol,
    refreshBalance,
    probeRpcEndpoint,
    failoverToNextHealthyRpc,
    setCustomRpcUrl,
    selectRpcEndpoint,
  } = useSolanaWorkspace();

  const [step, setStep] = useState<DevnetOnboardingStep>(initialStep);
  const [customUrlInput, setCustomUrlInput] = useState(rpcPool?.customEndpoint ?? '');
  const [customUrlError, setCustomUrlError] = useState<string | null>(null);
  const [rpcFeedback, setRpcFeedback] = useState<string | null>(null);
  const [isProbingRpc, setIsProbingRpc] = useState(false);

  const [isRequestingAirdrop, setIsRequestingAirdrop] = useState(false);
  const [airdropMessage, setAirdropMessage] = useState<string | null>(null);
  const [airdropError, setAirdropError] = useState<string | null>(null);

  const dialogRef = useRef<HTMLDivElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (isOpen) {
      setStep(initialStep);
      setCustomUrlInput(rpcPool?.customEndpoint ?? '');
      setCustomUrlError(null);
      setRpcFeedback(null);
      setAirdropMessage(null);
      setAirdropError(null);
    }
  }, [isOpen, initialStep, rpcPool?.customEndpoint]);

  const restoreFocus = useCallback(() => {
    const target = triggerRef?.current ?? previousFocusRef.current;
    if (target && typeof target.focus === 'function' && target.isConnected) {
      target.focus();
    }
  }, [triggerRef]);

  const handleClose = useCallback(() => {
    onClose();
    restoreFocus();
  }, [onClose, restoreFocus]);

  // Capture trigger focus on open, move focus into modal, and enforce WCAG 2.2 focus trap + Escape dismissal.
  useEffect(() => {
    if (!isOpen) return;

    previousFocusRef.current =
      triggerRef?.current ??
      (document.activeElement instanceof HTMLElement ? document.activeElement : null);

    const dialogEl = dialogRef.current;
    if (dialogEl) {
      const focusables = Array.from(dialogEl.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
      if (focusables.length > 0) {
        focusables[0].focus();
      } else {
        dialogEl.focus();
      }
    }

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        handleClose();
        return;
      }

      if (event.key !== 'Tab' || !dialogRef.current) return;

      const focusables = Array.from(
        dialogRef.current.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR),
      );
      if (focusables.length === 0) {
        event.preventDefault();
        dialogRef.current.focus();
        return;
      }

      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;

      if (event.shiftKey) {
        if (active === first || !dialogRef.current.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || !dialogRef.current.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    };

    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [isOpen, handleClose, triggerRef]);

  if (!isOpen) return null;

  const endpoints = rpcPool?.endpoints ?? [
    {
      url: networkOption.endpoint,
      label: networkOption.label,
      network: networkOption.id,
      source: 'default' as const,
      status: 'unknown' as const,
      slot: null,
      latencyMs: null,
      lastCheckedAt: null,
      cooldownUntil: null,
      lastError: null,
    },
  ];
  const activeEndpoint = rpcPool?.activeEndpoint ?? networkOption.endpoint;

  const handleSaveCustomRpc = (event: FormEvent) => {
    event.preventDefault();
    const validation = validateCustomRpcUrl(customUrlInput);
    if (!validation.valid) {
      setCustomUrlError(validation.error);
      return;
    }

    setCustomUrlError(null);
    const result = setCustomRpcUrl?.(validation.normalizedUrl);
    if (result && !result.ok) {
      setCustomUrlError(result.error ?? 'Não foi possível salvar a URL RPC personalizada.');
      return;
    }
    setRpcFeedback(`RPC personalizado salvo e ativado: ${validation.normalizedUrl}`);
  };

  const handleClearCustomRpc = () => {
    setCustomRpcUrl?.(null);
    setCustomUrlInput('');
    setCustomUrlError(null);
    setRpcFeedback('RPC personalizado removido. Usando preset padrão da Devnet.');
  };

  const handleProbeOrFailover = async () => {
    if (mode === 'demo') {
      setRpcFeedback('Sondagens RPC ficam pausadas no modo Demo Offline.');
      return;
    }
    setIsProbingRpc(true);
    setRpcFeedback(null);
    try {
      const probed = await probeRpcEndpoint?.(activeEndpoint);
      if (probed && probed.status === 'healthy') {
        setRpcFeedback(
          `Endpoint ativo saudável (slot #${probed.slot ?? '—'} · ${probed.latencyMs ?? 0}ms).`,
        );
        return;
      }
      const nextUrl = await failoverToNextHealthyRpc?.('Failover manual solicitado no assistente');
      if (nextUrl) {
        setRpcFeedback(`Alternado automaticamente para endpoint saudável: ${nextUrl}`);
      } else {
        setRpcFeedback(
          'Nenhum endpoint de fallback respondeu. Informe um RPC HTTPS personalizado ou use Demo Offline.',
        );
      }
    } finally {
      setIsProbingRpc(false);
    }
  };

  const handleRequestAirdrop = async () => {
    if (!publicKey) {
      setAirdropError('Conecte uma carteira Solana no Passo 2 antes de solicitar o airdrop.');
      return;
    }
    setIsRequestingAirdrop(true);
    setAirdropError(null);
    setAirdropMessage(null);
    try {
      const signature = await connection.requestAirdrop(publicKey, LAMPORTS_PER_SOL);
      setAirdropMessage(
        `Airdrop de 1 SOL solicitado na Devnet (assinatura ${truncateAddress(signature, 6, 6)}). Atualizando saldo...`,
      );
      await refreshBalance?.();
    } catch (err) {
      setAirdropError(formatSolanaError(err));
    } finally {
      setIsRequestingAirdrop(false);
    }
  };

  const handleSwitchDemoOffline = () => {
    setMode('demo');
    handleClose();
  };

  return (
    <div className="fixed inset-0 z-[80] flex items-center justify-center p-4">
      <button
        type="button"
        tabIndex={-1}
        aria-label="Fechar assistente de configuração Devnet"
        onClick={handleClose}
        className="fixed inset-0 bg-black/70 backdrop-blur-sm cursor-default"
      />
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="devnet-onboarding-title"
        aria-describedby="devnet-onboarding-desc"
        tabIndex={-1}
        data-testid="devnet-onboarding-modal"
        className="relative z-10 w-full max-w-2xl max-h-[calc(100vh-2rem)] flex flex-col rounded-2xl bg-surface-container-low border border-outline-variant shadow-2xl overflow-hidden focus:outline-none"
      >
        {/* Modal Header */}
        <div className="px-6 py-4 border-b border-outline-variant flex items-start justify-between gap-4">
          <div>
            <h2
              id="devnet-onboarding-title"
              className="font-headline-sm text-lg font-semibold text-on-surface"
            >
              Assistente de Configuração Solana Devnet
            </h2>
            <p id="devnet-onboarding-desc" className="text-xs text-on-surface-variant mt-0.5">
              Verifique a saúde do RPC, conecte sua carteira e obtenha SOL gratuito na Devnet.
            </p>
          </div>
          <button
            type="button"
            onClick={handleClose}
            aria-label="Fechar assistente de configuração Devnet"
            className="p-2 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
          >
            <X className="w-4 h-4" aria-hidden="true" />
          </button>
        </div>

        {/* Stepper Navigation */}
        <nav
          aria-label="Etapas do assistente Devnet"
          className="px-6 py-3 bg-surface-container border-b border-outline-variant flex flex-wrap gap-2"
        >
          {STEP_ITEMS.map((item) => {
            const active = step === item.step;
            return (
              <button
                key={item.step}
                type="button"
                aria-current={active ? 'step' : undefined}
                onClick={() => setStep(item.step)}
                className={`px-3 py-1.5 rounded-lg text-xs font-medium border transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary ${
                  active
                    ? 'bg-primary-container text-on-primary-container border-primary'
                    : 'bg-surface-container-low text-on-surface-variant border-outline-variant hover:text-on-surface'
                }`}
              >
                {item.label}
              </button>
            );
          })}
        </nav>

        {/* Step Content */}
        <div className="p-4 sm:p-6 space-y-5 flex-1 min-h-0 overflow-y-auto">
          {step === 1 && (
            <section aria-label="Passo 1: Conexão RPC" className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-sm font-medium text-on-surface">
                  <Server className="w-4 h-4 text-primary" aria-hidden="true" />
                  <span>Endpoints RPC configurados ({networkOption.shortLabel})</span>
                </div>
                <button
                  type="button"
                  onClick={() => void handleProbeOrFailover()}
                  disabled={isProbingRpc || mode === 'demo'}
                  className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-xs font-medium text-on-surface disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  <RefreshCw
                    className={`w-3.5 h-3.5 text-tertiary ${isProbingRpc ? 'animate-spin' : ''}`}
                    aria-hidden="true"
                  />
                  <span>{isProbingRpc ? 'Verificando...' : 'Testar / Alternar RPC saudável'}</span>
                </button>
              </div>

              <div className="space-y-2">
                {endpoints.map((ep) => {
                  const isActive = ep.url === activeEndpoint;
                  return (
                    <div
                      key={ep.url}
                      className={`p-3 rounded-xl border flex flex-wrap items-center justify-between gap-3 ${
                        isActive
                          ? 'bg-surface-container-high border-primary/60'
                          : 'bg-surface-container border-outline-variant'
                      }`}
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-xs font-semibold text-on-surface">{ep.label}</span>
                          <span
                            className={`px-2 py-0.5 rounded-full border text-[11px] font-medium ${getHealthBadgeClasses(ep.status)}`}
                          >
                            {getHealthBadgeLabel(ep.status)}
                          </span>
                          {ep.latencyMs !== null && (
                            <span className="font-code-sm text-[11px] text-on-surface-variant tabular-nums">
                              {ep.latencyMs}ms
                            </span>
                          )}
                        </div>
                        <p className="font-code-sm text-[11px] text-on-surface-variant truncate mt-1">
                          {ep.url}
                        </p>
                      </div>
                      <button
                        type="button"
                        disabled={isActive || rpcPool?.isFailoverBlocked}
                        onClick={() => selectRpcEndpoint?.(ep.url)}
                        className="px-3 py-1.5 rounded-lg text-xs font-medium border border-outline-interactive bg-surface-container-low text-on-surface hover:border-outline disabled:opacity-60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                      >
                        {isActive ? 'Ativo' : 'Usar este RPC'}
                      </button>
                    </div>
                  );
                })}
              </div>

              {rpcFeedback && (
                <p
                  role="status"
                  aria-live="polite"
                  className="text-xs text-secondary-fixed bg-secondary-fixed/10 border border-secondary-fixed/30 rounded-lg px-3 py-2"
                >
                  {rpcFeedback}
                </p>
              )}

              <form
                onSubmit={handleSaveCustomRpc}
                className="space-y-2 pt-2 border-t border-outline-variant"
              >
                <label
                  htmlFor="custom-rpc-url-input"
                  className="block text-xs font-medium text-on-surface"
                >
                  Endpoint RPC personalizado (HTTPS)
                </label>
                <div className="flex flex-col sm:flex-row gap-2">
                  <input
                    id="custom-rpc-url-input"
                    type="url"
                    value={customUrlInput}
                    onChange={(event) => {
                      setCustomUrlInput(event.target.value);
                      if (customUrlError) setCustomUrlError(null);
                    }}
                    placeholder="https://devnet.helius-rpc.com/?api-key=..."
                    className="flex-1 px-3 py-2 rounded-lg bg-surface-container border border-outline-interactive text-xs text-on-surface font-code-sm focus:outline-none focus:ring-2 focus:ring-tertiary"
                  />
                  <button
                    type="submit"
                    className="px-3.5 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    Salvar RPC
                  </button>
                  {rpcPool?.customEndpoint && (
                    <button
                      type="button"
                      onClick={handleClearCustomRpc}
                      className="px-3 py-2 rounded-lg border border-outline-variant text-xs text-on-surface-variant hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      Limpar
                    </button>
                  )}
                </div>
                {customUrlError && (
                  <p role="alert" className="text-xs text-error">
                    {customUrlError}
                  </p>
                )}
              </form>
            </section>
          )}

          {step === 2 && (
            <section aria-label="Passo 2: Status da carteira" className="space-y-4">
              <div className="p-4 rounded-xl bg-surface-container border border-outline-variant space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2.5">
                    <Wallet className="w-5 h-5 text-primary" aria-hidden="true" />
                    <div>
                      <p className="text-sm font-semibold text-on-surface">
                        {connected ? 'Carteira conectada' : 'Nenhuma carteira conectada'}
                      </p>
                      <p className="font-code-sm text-xs text-on-surface-variant">
                        {publicKey
                          ? truncateAddress(publicKey.toBase58(), 8, 8)
                          : 'Conecte Phantom, Solflare ou Backpack para assinar transações.'}
                      </p>
                    </div>
                  </div>
                  {connected ? (
                    <span className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-secondary-fixed/15 border border-secondary-fixed/40 text-secondary-fixed text-xs font-medium">
                      <ShieldCheck className="w-3.5 h-3.5" aria-hidden="true" />
                      <span>Ativa</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      onClick={() => setWalletModalVisible(true)}
                      className="px-3.5 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                    >
                      Conectar Carteira
                    </button>
                  )}
                </div>

                <div className="pt-3 border-t border-outline-variant flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <p className="text-xs text-on-surface-variant">Saldo atual na Devnet</p>
                    <p className="font-code-sm text-base font-semibold text-on-surface tabular-nums">
                      {balanceSol !== null ? `${balanceSol.toFixed(3)} SOL` : 'Não consultado'}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void refreshBalance?.()}
                    disabled={!connected || mode === 'demo'}
                    className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container-low border border-outline-interactive text-xs font-medium text-on-surface disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    <RefreshCw className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                    <span>Atualizar saldo</span>
                  </button>
                </div>

                {connected && balanceSol !== null && balanceSol <= 0 && (
                  <div
                    role="status"
                    className="flex items-start gap-2 p-3 rounded-lg bg-solana-warning-soft border border-solana-warning-border text-solana-warning text-xs"
                  >
                    <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
                    <span>
                      Sua carteira está com 0.000 SOL. Avance para o Passo 3 para solicitar 1 SOL
                      gratuito via airdrop da Devnet.
                    </span>
                  </div>
                )}
              </div>
            </section>
          )}

          {step === 3 && (
            <section aria-label="Passo 3: Obter Devnet SOL" className="space-y-4">
              <div className="p-4 rounded-xl bg-surface-container border border-outline-variant space-y-3">
                <div className="flex items-start gap-3">
                  <Coins
                    className="w-5 h-5 text-secondary-fixed shrink-0 mt-0.5"
                    aria-hidden="true"
                  />
                  <div className="space-y-1">
                    <h3 className="text-sm font-semibold text-on-surface">
                      Financiar carteira com 1 SOL de teste (Devnet)
                    </h3>
                    <p className="text-xs text-on-surface-variant">
                      SOL da Devnet não possui valor real e serve apenas para cobrir taxas mínimas
                      de ancoragem SPL Memo e liquidação de royalties em ambiente de testes.
                    </p>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2.5 pt-1">
                  <button
                    type="button"
                    data-testid="request-airdrop-btn"
                    onClick={() => void handleRequestAirdrop()}
                    disabled={isRequestingAirdrop || !connected || mode === 'demo'}
                    className="inline-flex items-center gap-1.5 px-4 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    <Coins className="w-4 h-4" aria-hidden="true" />
                    <span>
                      {isRequestingAirdrop
                        ? 'Solicitando airdrop...'
                        : 'Solicitar 1 SOL (Airdrop Devnet)'}
                    </span>
                  </button>

                  <a
                    href="https://faucet.solana.com/"
                    target="_blank"
                    rel="noopener noreferrer"
                    className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-surface-container-low border border-outline-interactive hover:border-outline text-xs font-medium text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    <span>Abrir Faucet Oficial (faucet.solana.com)</span>
                    <ExternalLink className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                  </a>
                </div>

                {airdropMessage && (
                  <p
                    role="status"
                    aria-live="polite"
                    className="flex items-start gap-2 text-xs text-secondary-fixed bg-secondary-fixed/10 border border-secondary-fixed/30 rounded-lg px-3 py-2"
                  >
                    <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
                    <span>{airdropMessage}</span>
                  </p>
                )}

                {airdropError && (
                  <div
                    role="alert"
                    className="space-y-2 text-xs text-error bg-error/10 border border-error/40 rounded-lg px-3 py-2.5"
                  >
                    <p>{airdropError}</p>
                    <p className="text-on-surface-variant">
                      Se o airdrop automático estiver limitado, utilize o{' '}
                      <a
                        href="https://faucet.solana.com/"
                        target="_blank"
                        rel="noopener noreferrer"
                        className="underline text-tertiary font-medium"
                      >
                        Faucet Oficial da Solana
                      </a>{' '}
                      ou continue imediatamente no modo Demo Offline.
                    </p>
                  </div>
                )}
              </div>

              <div className="p-3.5 rounded-xl bg-solana-warning-soft border border-solana-warning-border flex flex-wrap items-center justify-between gap-3">
                <div className="flex items-center gap-2 text-xs text-solana-warning">
                  <WifiOff className="w-4 h-4 shrink-0" aria-hidden="true" />
                  <span>Sem acesso à Devnet agora? Teste o fluxo completo localmente.</span>
                </div>
                <button
                  type="button"
                  onClick={handleSwitchDemoOffline}
                  className="px-3 py-1.5 rounded-lg border border-solana-warning-border bg-surface-container text-solana-warning text-xs font-medium hover:bg-solana-warning/15 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                >
                  Usar Demo Offline
                </button>
              </div>
            </section>
          )}
        </div>

        {/* Footer Controls */}
        <div className="px-4 sm:px-6 py-4 bg-surface-container border-t border-outline-variant flex flex-wrap items-center justify-between gap-3">
          <div>
            {step > 1 && (
              <button
                type="button"
                onClick={() => setStep((prev) => (prev === 3 ? 2 : 1))}
                className="px-3.5 py-2 rounded-lg border border-outline-variant text-xs font-medium text-on-surface-variant hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                Voltar
              </button>
            )}
          </div>
          <div className="flex items-center gap-2">
            {step < 3 ? (
              <button
                type="button"
                onClick={() => setStep((prev) => (prev === 1 ? 2 : 3))}
                className="px-4 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                {step === 1 ? 'Continuar para Carteira' : 'Continuar para Devnet SOL'}
              </button>
            ) : (
              <button
                type="button"
                onClick={handleClose}
                className="px-4 py-2 rounded-lg bg-secondary-container text-on-secondary-container border border-secondary-fixed text-xs font-medium focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
              >
                Concluir
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
