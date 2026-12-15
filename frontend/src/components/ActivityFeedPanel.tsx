import {
  CheckCircle2,
  ExternalLink,
  Loader2,
  PauseCircle,
  RefreshCw,
  RotateCcw,
  XCircle,
  Zap,
} from 'lucide-react';
import type { AnchorInstructionName } from '../anchor/client';
import { getSolanaExplorerUrl, truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';

const INSTRUCTION_LABELS: Record<AnchorInstructionName, string> = {
  anchorMemo: 'Registro de Obra',
  anchorRecord: 'Registro de Obra',
  initializeCheckpoint: 'Inicialização de Checkpoint',
  proposeAuthority: 'Proposta de Autoridade',
  acceptAuthority: 'Aceite de Autoridade',
  postMmrRoot: 'Atualização de Checkpoint MMR',
  settleRoyalty: 'Liquidação de Royalty',
};

function formatRelativeTime(timestamp: number): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (diffSec < 5) return 'agora';
  if (diffSec < 60) return `há ${diffSec}s`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `há ${diffMin}m`;
  return `há ${Math.floor(diffMin / 60)}h`;
}

export function ActivityFeedPanel() {
  const {
    mode,
    activities,
    network,
    networkOption,
    telemetry,
    refreshWorks,
    refreshTelemetry,
    isLoadingWorks,
  } = useSolanaWorkspace();

  const isDemo = mode === 'demo';

  const handleRefreshAll = () => {
    if (isDemo) return;
    void refreshTelemetry();
    void refreshWorks();
  };

  const healthDotClass = isDemo
    ? 'bg-amber-400'
    : telemetry.status === 'online'
      ? 'bg-secondary-fixed'
      : telemetry.status === 'error'
        ? 'bg-error'
        : 'bg-tertiary animate-pulse';

  const healthText = isDemo
    ? 'Modo Demo Offline · RPC pausado'
    : telemetry.status === 'online' && telemetry.latencyMs !== null
      ? `${networkOption.shortLabel} RPC · ${telemetry.latencyMs}ms`
      : telemetry.status === 'error'
        ? `${networkOption.shortLabel} RPC · Erro`
        : `${networkOption.shortLabel} RPC · Conectando...`;

  return (
    <aside className="w-full lg:w-[35%] bg-surface-container-low border border-outline-variant rounded-xl flex flex-col overflow-hidden shrink-0">
      {/* Panel Header */}
      <div className="px-5 py-4 border-b border-outline-variant flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <Zap className={`w-4 h-4 shrink-0 ${isDemo ? 'text-amber-300' : 'text-primary'}`} />
          <h2 className="font-headline-sm text-base font-semibold text-on-surface truncate">
            Atividade da Carteira
          </h2>
        </div>
        {isDemo && (
          <span className="w-2 h-2 rounded-full bg-amber-400 shrink-0" title="Modo Demo Offline" />
        )}
      </div>

      {/* Live / Demo Transaction Feed */}
      <div
        role="log"
        aria-live="polite"
        aria-label="Registro de atividades da carteira"
        className="divide-y divide-outline-variant/60 max-h-[520px] overflow-y-auto custom-scrollbar"
      >
        {activities.length === 0 ? (
          <div className="p-6 text-center">
            <p className="text-sm text-on-surface-variant">
              {isDemo
                ? 'Nenhum evento local registrado no modo demonstração.'
                : 'Nenhuma transferência registrada nesta sessão.'}
            </p>
            <p className="text-xs text-outline mt-1">
              {isDemo
                ? 'Registre uma obra ou simule um pagamento de royalty para acompanhar os eventos locais aqui.'
                : 'Registre uma obra ou liquide um royalty para acompanhar o status aqui.'}
            </p>
          </div>
        ) : (
          activities.map((item) => {
            const statusLabel = item.isDemo
              ? 'Simulado'
              : item.status === 'confirmed'
                ? 'Confirmado'
                : item.status === 'pending'
                  ? 'Pendente'
                  : 'Falhou';

            return (
              <div
                key={item.id}
                className="p-5 hover:bg-surface-container/60 transition-colors duration-150"
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    {item.status === 'confirmed' && (
                      <CheckCircle2
                        className={`w-4 h-4 shrink-0 ${
                          item.isDemo ? 'text-amber-300' : 'text-secondary-fixed'
                        }`}
                      />
                    )}
                    {item.status === 'pending' && (
                      <Loader2 className="w-4 h-4 text-tertiary animate-spin shrink-0" />
                    )}
                    {item.status === 'error' && <XCircle className="w-4 h-4 text-error shrink-0" />}
                    <span
                      title={item.instruction}
                      className={`text-sm font-medium truncate ${
                        item.status === 'error'
                          ? 'text-error'
                          : item.instruction === 'settleRoyalty' && item.status === 'confirmed'
                            ? 'text-secondary-fixed'
                            : item.isDemo
                              ? 'text-tertiary'
                              : 'text-on-surface'
                      }`}
                    >
                      {INSTRUCTION_LABELS[item.instruction] ?? 'Operação'} · {statusLabel}
                    </span>
                  </div>
                  <span className="font-code-sm text-xs tabular-nums text-on-surface-variant shrink-0">
                    {item.isDemo
                      ? `${formatRelativeTime(item.timestamp)} · local`
                      : formatRelativeTime(item.timestamp)}
                  </span>
                </div>

                <p className="mt-1.5 pl-6 text-xs text-on-surface-variant break-words">
                  {item.summary}
                </p>

                {item.status === 'confirmed' && item.signature && (
                  <div className="mt-2.5 pl-6 flex flex-wrap items-center justify-between gap-2">
                    <code className="font-code-sm text-xs tabular-nums text-on-surface-variant">
                      {item.isDemo
                        ? `Ref: ${truncateAddress(item.signature, 6, 4)} · Simulado`
                        : truncateAddress(item.signature, 6, 6)}
                    </code>
                    {!item.isDemo && (
                      <div className="flex items-center gap-3">
                        {item.slot !== undefined && (
                          <span className="font-code-sm text-xs tabular-nums text-on-surface-variant">
                            Slot {item.slot.toLocaleString('pt-BR')}
                          </span>
                        )}
                        <a
                          href={getSolanaExplorerUrl('tx', item.signature, network)}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="inline-flex items-center gap-1 text-xs font-medium text-tertiary hover:underline"
                        >
                          <span>Solana Explorer</span>
                          <ExternalLink className="w-3.5 h-3.5" />
                        </a>
                      </div>
                    )}
                  </div>
                )}

                {item.status === 'error' && (
                  <div className="mt-2.5 pl-6 space-y-2">
                    {item.errorMessage && (
                      <p className="text-xs text-error/90 leading-relaxed">{item.errorMessage}</p>
                    )}
                    {item.retry && (
                      <button
                        type="button"
                        onClick={() => void item.retry?.()}
                        className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-surface-container border border-error hover:border-on-error-container text-xs font-medium text-error transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                      >
                        <RotateCcw className="w-3.5 h-3.5" aria-hidden="true" />
                        <span>Tentar novamente</span>
                      </button>
                    )}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>

      {/* Compact RPC Health Footer */}
      <div
        data-testid="activity-rpc-footer"
        className="px-5 py-3.5 bg-surface-container border-t border-outline-variant flex items-center justify-between gap-3 mt-auto"
      >
        <div role="status" aria-live="polite" className="flex items-center gap-2 min-w-0">
          <span className={`w-2 h-2 rounded-full shrink-0 ${healthDotClass}`} aria-hidden="true" />
          <span className="font-code-sm text-xs tabular-nums text-on-surface-variant truncate">
            {healthText}
          </span>
        </div>
        {isDemo ? (
          <PauseCircle
            className="w-4 h-4 text-on-surface-variant shrink-0"
            aria-label="RPC pausado"
          />
        ) : (
          <button
            type="button"
            onClick={handleRefreshAll}
            disabled={isLoadingWorks}
            className="px-3 py-1.5 rounded-lg bg-surface-container-low border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors duration-150 flex items-center gap-1.5 shrink-0 disabled:opacity-60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
          >
            <RefreshCw
              className={`w-3.5 h-3.5 ${isLoadingWorks ? 'animate-spin' : ''}`}
              aria-hidden="true"
            />
            <span>Atualizar Contas</span>
          </button>
        )}
      </div>
    </aside>
  );
}
