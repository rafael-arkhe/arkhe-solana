import { useWalletModal } from '@solana/wallet-adapter-react-ui';
import { Wallet, AlertCircle, RotateCcw, CloudOff } from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';

interface ConnectWalletBannerProps {
  actionLabel: string;
}

export function ConnectWalletBanner({ actionLabel }: ConnectWalletBannerProps) {
  const { setVisible } = useWalletModal();
  const { setMode } = useSolanaWorkspace();

  return (
    <div className="bg-surface-container border border-primary/40 rounded-xl p-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
      <div className="flex items-start gap-3">
        <div className="w-9 h-9 rounded-lg bg-[#7c3aed]/20 border border-primary/30 flex items-center justify-center text-primary shrink-0">
          <Wallet className="w-4 h-4" />
        </div>
        <div>
          <p className="text-sm font-medium text-on-surface">
            Carteira Solana desconectada
          </p>
          <p className="text-xs text-on-surface-variant mt-0.5">
            Conecte Phantom, Solflare ou outra carteira compatível para {actionLabel}. A navegação
            em modo somente leitura continua disponível.
          </p>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2 shrink-0 self-start sm:self-center">
        <button
          type="button"
          data-testid="banner-demo-btn"
          onClick={() => setMode('demo')}
          className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-amber-500/10 hover:bg-amber-500/20 border border-amber-400/40 text-amber-300 text-xs font-medium transition-colors"
        >
          <CloudOff className="w-3.5 h-3.5" />
          <span>Usar Demo Offline</span>
        </button>
        <button
          type="button"
          onClick={() => setVisible(true)}
          className="px-3.5 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors"
        >
          Conectar Carteira
        </button>
      </div>
    </div>
  );
}

interface RpcErrorBannerProps {
  message: string;
  onRetry: () => void;
}

export function RpcErrorBanner({ message, onRetry }: RpcErrorBannerProps) {
  return (
    <div className="bg-error-container/25 border border-error/40 rounded-xl p-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
      <div className="flex items-start gap-3">
        <AlertCircle className="w-5 h-5 text-error shrink-0 mt-0.5" />
        <div>
          <p className="text-sm font-medium text-error">Erro de conexão com o RPC Solana</p>
          <p className="text-xs text-on-surface-variant mt-0.5">{message}</p>
        </div>
      </div>
      <button
        type="button"
        onClick={onRetry}
        className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-surface-container border border-error/40 hover:border-error text-error text-xs font-medium transition-colors shrink-0 self-start sm:self-center"
      >
        <RotateCcw className="w-3.5 h-3.5" />
        <span>Tentar novamente</span>
      </button>
    </div>
  );
}
