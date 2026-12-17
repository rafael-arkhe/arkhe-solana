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
import { useState } from 'react';
import { getInstructionPlainLabel, useSolanaCopy } from '../i18n/solanaCopy';
import { truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';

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
    networkOption,
    telemetry,
    refreshWorks,
    refreshTelemetry,
    isLoadingWorks,
    getRecordExplorerUrl,
  } = useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const [showTechnicalDetails, setShowTechnicalDetails] = useState(false);

  const isDemo = mode === 'demo';

  const handleRefreshAll = () => {
    if (isDemo) return;
    void refreshTelemetry();
    void refreshWorks();
  };

  const healthDotClass = isDemo
    ? 'bg-solana-warning'
    : telemetry.status === 'online'
      ? 'bg-secondary-fixed'
      : telemetry.status === 'error'
        ? 'bg-error'
        : 'bg-tertiary animate-pulse';

  const healthText = isDemo
    ? t('activity.demoHealthText')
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
          <Zap
            className={`w-4 h-4 shrink-0 ${isDemo ? 'text-solana-warning' : 'text-primary'}`}
            aria-hidden="true"
          />
          <h2 className="font-headline-sm text-base font-semibold text-on-surface truncate">
            {t('activity.title')}
          </h2>
        </div>
        {isDemo ? (
          <span role="status" className="inline-flex items-center shrink-0">
            <span className="w-2 h-2 rounded-full bg-solana-warning" aria-hidden="true" />
            <span className="sr-only">Modo Demo Offline</span>
          </span>
        ) : (
          showTechnicalDetails && (
            <span className="font-code-sm text-xs text-on-surface-variant shrink-0">
              Anchor v0.30
            </span>
          )
        )}
      </div>

      {/* Live / Demo Transaction Feed */}
      <div
        role="log"
        aria-live="polite"
        aria-label={t('activity.ariaLabel')}
        className="divide-y divide-outline-variant/60 max-h-[520px] overflow-y-auto custom-scrollbar"
      >
        {activities.length === 0 ? (
          <div className="px-6 py-12 text-center flex flex-col items-center justify-center">
            <p className="text-xs sm:text-sm text-on-surface-variant leading-relaxed max-w-[280px]">
              {isDemo ? t('activity.emptyDemo') : t('activity.emptyLive')}
            </p>
          </div>
        ) : (
          activities.map((item) => {
            const statusLabel = item.isDemo
              ? t('activity.statusSimulated')
              : item.status === 'confirmed'
                ? t('activity.statusConfirmed')
                : item.status === 'pending'
                  ? t('activity.statusPending')
                  : t('activity.statusError');

            const plainTitle = getInstructionPlainLabel(item.instruction);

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
                          item.isDemo ? 'text-solana-warning' : 'text-secondary-fixed'
                        }`}
                        aria-hidden="true"
                      />
                    )}
                    {item.status === 'pending' && (
                      <Loader2
                        className="w-4 h-4 text-tertiary animate-spin shrink-0"
                        aria-hidden="true"
                      />
                    )}
                    {item.status === 'error' && (
                      <XCircle className="w-4 h-4 text-error shrink-0" aria-hidden="true" />
                    )}
                    <span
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
                      {plainTitle} · {statusLabel}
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

                {showTechnicalDetails && (
                  <div
                    data-testid="activity-technical-meta"
                    className="mt-2 ml-6 px-2.5 py-1.5 rounded-md bg-surface-container border border-outline-variant/60 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] font-code-sm text-on-surface-variant"
                  >
                    <span>
                      {t('activity.instructionLabel')}{' '}
                      <code className="text-primary">{item.instruction}</code>
                    </span>
                    {item.amountLamports && (
                      <span>
                        {t('activity.lamportsLabel')}{' '}
                        <code className="text-secondary-fixed tabular-nums">
                          {BigInt(item.amountLamports).toLocaleString('pt-BR')} lamports
                        </code>
                      </span>
                    )}
                  </div>
                )}

                {item.status === 'confirmed' && item.signature && (
                  <div className="mt-2.5 pl-6 flex flex-wrap items-center justify-between gap-2">
                    <code className="font-code-sm text-xs tabular-nums text-on-surface-variant">
                      {item.isDemo
                        ? `Ref: ${truncateAddress(item.signature, 6, 4)} · Simulado`
                        : truncateAddress(item.signature, 6, 6)}
                    </code>
                    {(() => {
                      const explorerUrl = getRecordExplorerUrl({
                        signature: item.signature,
                        isDemo: item.isDemo,
                      });
                      if (!explorerUrl) return null;
                      return (
                        <div className="flex items-center gap-3">
                          {item.slot !== undefined && (
                            <span className="font-code-sm text-xs tabular-nums text-on-surface-variant">
                              Slot {item.slot.toLocaleString('pt-BR')}
                            </span>
                          )}
                          <a
                            href={explorerUrl}
                            target="_blank"
                            rel="noopener noreferrer"
                            className="inline-flex items-center gap-1 text-xs font-medium text-tertiary hover:underline"
                          >
                            <span>Solana Explorer</span>
                            <ExternalLink className="w-3.5 h-3.5" aria-hidden="true" />
                          </a>
                        </div>
                      );
                    })()}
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
                        <span>{t('activity.retryButton')}</span>
                      </button>
                    )}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>

      {/* Compact RPC Health & Technical Details Footer */}
      <div
        data-testid="activity-rpc-footer"
        className="px-5 py-3.5 bg-surface-container border-t border-outline-variant flex flex-col gap-3 mt-auto"
      >
        <div className="flex items-center justify-between gap-3">
          <div role="status" aria-live="polite" className="flex items-center gap-2 min-w-0">
            <span
              className={`w-2 h-2 rounded-full shrink-0 ${healthDotClass}`}
              aria-hidden="true"
            />
            <span className="font-code-sm text-xs tabular-nums text-on-surface-variant truncate">
              {healthText}
            </span>
          </div>
          {isDemo ? (
            <PauseCircle
              role="img"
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
              <span>{t('activity.refreshAccounts')}</span>
            </button>
          )}
        </div>

        {/* Optional Technical Details Toggle */}
        <div className="flex items-center justify-between pt-2.5 border-t border-outline-variant/60">
          <label
            htmlFor="activity-technical-details-toggle"
            className="text-xs text-on-surface-variant cursor-pointer select-none"
          >
            {t('activity.technicalDetailsLabel')}
          </label>
          <button
            id="activity-technical-details-toggle"
            type="button"
            role="switch"
            aria-checked={showTechnicalDetails}
            onClick={() => setShowTechnicalDetails((prev) => !prev)}
            className={`relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border transition-colors duration-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container ${
              showTechnicalDetails
                ? 'bg-[#7c3aed] border-[#7c3aed]'
                : 'bg-surface-container-low border-outline-interactive'
            }`}
          >
            <span
              aria-hidden="true"
              className={`pointer-events-none inline-block h-3.5 w-3.5 rounded-full bg-on-surface shadow transition-transform duration-200 ${
                showTechnicalDetails ? 'translate-x-4 bg-white' : 'translate-x-0.5'
              }`}
            />
          </button>
        </div>
      </div>
    </aside>
  );
}
