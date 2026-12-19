import { useWalletModal } from '@solana/wallet-adapter-react-ui';
import { AlertCircle, RotateCcw, Wallet } from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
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
      title="Carteira Solana desconectada"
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
            Conectar Carteira
          </button>
          <button
            type="button"
            onClick={() => setMode('demo')}
            className="px-3.5 py-2 rounded-lg border border-solana-warning-border bg-solana-warning-soft hover:bg-solana-warning/15 text-solana-warning text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            Explorar Demo Offline
          </button>
        </div>
      }
    >
      <p className="text-xs text-on-surface-variant">
        Conecte Phantom, Solflare ou outra carteira compatível para {actionLabel}, ou explore o
        ambiente local sem RPC.
      </p>
    </StatusBanner>
  );
}

export interface RpcErrorBannerProps {
  message: string;
  onRetry: () => void;
  onUseCustomRpc?: () => void;
  onExploreDemo?: () => void;
}

export function RpcErrorBanner({
  message,
  onRetry,
  onUseCustomRpc,
  onExploreDemo,
}: RpcErrorBannerProps) {
  const { setMode, openCustomRpcEditor, setNetwork } = useSolanaWorkspace();

  const handleUseCustomRpc = () => {
    if (onUseCustomRpc) {
      onUseCustomRpc();
      return;
    }
    if (openCustomRpcEditor) {
      openCustomRpcEditor();
      return;
    }
    setNetwork?.('custom');
  };

  const handleExploreDemo = () => {
    if (onExploreDemo) {
      onExploreDemo();
      return;
    }
    setMode?.('demo');
  };

  return (
    <StatusBanner
      variant="error"
      title="Erro de conexão com o RPC Solana"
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
            <span>Tentar novamente</span>
          </button>
          <button
            type="button"
            onClick={handleUseCustomRpc}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            <span>Usar RPC Personalizado</span>
          </button>
          <button
            type="button"
            onClick={handleExploreDemo}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg border border-solana-warning-border bg-solana-warning-soft hover:bg-solana-warning/15 text-solana-warning text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            <span>Explorar Demo Offline</span>
          </button>
        </div>
      }
    >
      <p className="text-xs text-on-surface-variant">{message}</p>
    </StatusBanner>
  );
}
