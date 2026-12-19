import { useWalletModal } from '@solana/wallet-adapter-react-ui';
import { AlertCircle, Coins, RefreshCw, RotateCcw, Server, Wallet, WifiOff } from 'lucide-react';
import { useState } from 'react';
import { classifySolanaError, type SolanaErrorCategory } from '../anchor/client';
import { type DevnetOnboardingStep, useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import {
  formatRpcFailoverSwitched,
  formatWalletPromptDescription,
  getRpcErrorBannerTitle,
  SOLANA_STATUS_MESSAGES,
} from '../solana/statusMessages';
import { StatusBanner } from './StatusBanner';

interface ConnectWalletBannerProps {
  actionLabel: string;
}

export function ConnectWalletBanner({ actionLabel }: ConnectWalletBannerProps) {
  const { setVisible } = useWalletModal();
  const { setMode } = useSolanaWorkspace();

  return (
    <StatusBanner
      variant="info"
      title={SOLANA_STATUS_MESSAGES.walletPrompt.disconnectedTitle}
      className="rounded-xl p-4 sm:items-center"
      icon={
        <div
          className="w-9 h-9 rounded-lg bg-[#7c3aed]/20 border border-primary/50 flex items-center justify-center text-primary shrink-0"
          aria-hidden="true"
        >
          <Wallet className="w-4 h-4" />
        </div>
      }
      action={
        <div className="flex flex-wrap items-center gap-2.5">
          <button
            type="button"
            onClick={() => setVisible(true)}
            className="px-3.5 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            {SOLANA_STATUS_MESSAGES.walletPrompt.connectCta}
          </button>
          <button
            type="button"
            onClick={() => setMode('demo')}
            className="px-3.5 py-2 rounded-lg border border-solana-warning-border bg-solana-warning-soft hover:bg-solana-warning/15 text-solana-warning text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            {SOLANA_STATUS_MESSAGES.walletPrompt.exploreDemoCta}
          </button>
        </div>
      }
    >
      <p className="text-xs text-on-surface-variant">
        {formatWalletPromptDescription(actionLabel)}
      </p>
    </StatusBanner>
  );
}

export interface RpcErrorBannerProps {
  message: string;
  onRetry: () => void;
  category?: SolanaErrorCategory;
  onFailover?: () => Promise<string | null>;
  onOpenOnboarding?: (step?: DevnetOnboardingStep) => void;
  onUseCustomRpc?: () => void;
  onExploreDemo?: () => void;
}

export function RpcErrorBanner({
  message,
  onRetry,
  category,
  onFailover,
  onOpenOnboarding,
  onUseCustomRpc,
  onExploreDemo,
}: RpcErrorBannerProps) {
  const workspace = useSolanaWorkspace();
  const [isFailingOver, setIsFailingOver] = useState(false);
  const [failoverFeedback, setFailoverFeedback] = useState<string | null>(null);

  const classified = classifySolanaError(message);
  const effectiveCategory = category ?? classified.category;
  const isInsufficientFunds = effectiveCategory === 'insufficient_funds';
  const onboardingStep: DevnetOnboardingStep = isInsufficientFunds ? 3 : 1;

  const handleFailover = async () => {
    setIsFailingOver(true);
    setFailoverFeedback(null);
    try {
      const result = onFailover
        ? await onFailover()
        : await workspace?.failoverToNextHealthyRpc?.(
            SOLANA_STATUS_MESSAGES.rpcError.failoverReason,
          );
      if (typeof result === 'string' && result.length > 0) {
        setFailoverFeedback(formatRpcFailoverSwitched(result));
        onRetry();
      } else {
        setFailoverFeedback(SOLANA_STATUS_MESSAGES.rpcError.failoverNoHealthyFallback);
      }
    } finally {
      setIsFailingOver(false);
    }
  };

  const handleOpenWizard = (trigger: HTMLElement) => {
    if (onOpenOnboarding) {
      onOpenOnboarding(onboardingStep);
      return;
    }
    workspace?.openDevnetOnboarding?.(onboardingStep, trigger);
  };

  const handleUseCustomRpc = () => {
    if (onUseCustomRpc) {
      onUseCustomRpc();
      return;
    }
    if (workspace?.openCustomRpcEditor) {
      workspace.openCustomRpcEditor();
      return;
    }
    workspace?.setNetwork?.('custom');
  };

  const handleExploreDemo = () => {
    if (onExploreDemo) {
      onExploreDemo();
      return;
    }
    workspace?.setMode?.('demo');
  };

  const title = getRpcErrorBannerTitle(effectiveCategory);

  return (
    <StatusBanner
      variant="error"
      title={title}
      className="rounded-xl p-4 sm:items-center"
      icon={<AlertCircle className="w-5 h-5 text-error shrink-0 mt-0.5" aria-hidden="true" />}
      action={
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={onRetry}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container border border-error hover:border-on-error-container text-error text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            <RotateCcw className="w-3.5 h-3.5" aria-hidden="true" />
            <span>{SOLANA_STATUS_MESSAGES.rpcError.actions.retry}</span>
          </button>
          {!isInsufficientFunds && (
            <button
              type="button"
              data-testid="rpc-error-failover-btn"
              disabled={isFailingOver}
              onClick={() => void handleFailover()}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors whitespace-nowrap disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
            >
              <RefreshCw
                className={`w-3.5 h-3.5 text-tertiary ${isFailingOver ? 'animate-spin' : ''}`}
                aria-hidden="true"
              />
              <span>
                {isFailingOver
                  ? SOLANA_STATUS_MESSAGES.rpcError.actions.switchingRpc
                  : SOLANA_STATUS_MESSAGES.rpcError.actions.switchHealthyRpc}
              </span>
            </button>
          )}

          <button
            type="button"
            onClick={handleUseCustomRpc}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            <span>{SOLANA_STATUS_MESSAGES.rpcError.actions.useCustomRpc}</span>
          </button>

          <button
            type="button"
            data-testid="rpc-error-onboarding-btn"
            onClick={(event) => handleOpenWizard(event.currentTarget)}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            {isInsufficientFunds ? (
              <>
                <Coins className="w-3.5 h-3.5" aria-hidden="true" />
                <span>{SOLANA_STATUS_MESSAGES.rpcError.actions.getDevnetSol}</span>
              </>
            ) : (
              <>
                <Server className="w-3.5 h-3.5" aria-hidden="true" />
                <span>{SOLANA_STATUS_MESSAGES.rpcError.actions.configureRpc}</span>
              </>
            )}
          </button>

          <button
            type="button"
            data-testid="rpc-error-demo-btn"
            onClick={handleExploreDemo}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border border-solana-warning-border bg-solana-warning-soft hover:bg-solana-warning/15 text-solana-warning text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            <WifiOff className="w-3.5 h-3.5" aria-hidden="true" />
            <span>{SOLANA_STATUS_MESSAGES.rpcError.actions.exploreDemo}</span>
          </button>
        </div>
      }
    >
      <p className="text-xs text-on-surface-variant">{message}</p>
      {failoverFeedback && (
        <p className="text-xs text-on-surface mt-1 font-medium">{failoverFeedback}</p>
      )}
    </StatusBanner>
  );
}
