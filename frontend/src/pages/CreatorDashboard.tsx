import { useWallet } from '@solana/wallet-adapter-react';
import {
  BadgeCheck,
  Banknote,
  Check,
  Copy,
  Download,
  ExternalLink,
  FileCheck2,
  FolderOpen,
  Layers,
  Link2,
  PlusCircle,
  RotateCcw,
  Search,
} from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useLocation } from 'react-router-dom';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { IconActionButton, IconActionLink } from '../components/IconAction';
import { StatusBanner } from '../components/StatusBanner';
import { ConnectWalletBanner, RpcErrorBanner } from '../components/WalletPromptBanner';
import { WorkspaceLink } from '../components/WorkspaceLink';
import { useSolanaCopy } from '../i18n/solanaCopy';
import {
  filterAndSortWorks,
  serializeWorksToCsv,
  serializeWorksToJson,
  triggerBlobDownload,
  type WorkSortOrder,
} from '../solana/catalogExport';
import { truncateAddress } from '../solana/config';
import { useSolanaWorkspace, type WorkspaceWorkRecord } from '../solana/SolanaWorkspaceContext';
import {
  buildRoyaltyDeepLink,
  buildSolanaBlinkUrl,
  DEFAULT_ROYALTY_AMOUNT_SOL,
  parseRoyaltyDeepLink,
  validateRoyaltyDeepLinkParams,
} from './royalties/royaltyDeepLink';

function WorkRowSkeleton() {
  return (
    <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 animate-pulse">
      <div className="flex items-start justify-between gap-4">
        <div className="flex items-start gap-3.5 flex-1">
          <div className="w-10 h-10 rounded-lg bg-surface-container-high shrink-0" />
          <div className="space-y-2.5 flex-1 max-w-md">
            <div className="h-4 bg-surface-container-high rounded w-2/3" />
            <div className="h-3 bg-surface-container-high rounded w-full" />
          </div>
        </div>
        <div className="h-8 w-32 bg-surface-container-high rounded-lg shrink-0" />
      </div>
    </div>
  );
}

export default function CreatorDashboard() {
  const location = useLocation();
  const { connected, publicKey } = useWallet();
  const {
    mode,
    network,
    works,
    isLoadingWorks,
    worksError,
    refreshWorks,
    programId,
    getRecordExplorerUrl,
  } = useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const [copiedValue, setCopiedValue] = useState<string | null>(null);
  const [statusAnnouncement, setStatusAnnouncement] = useState('');
  const [deepLinkActionError, setDeepLinkActionError] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState('');
  const [sortOrder, setSortOrder] = useState<WorkSortOrder>('slot-desc');
  const announcementTimerRef = useRef<number | null>(null);
  const isDemo = mode === 'demo';

  const urlDeepLinkResult = useMemo(() => parseRoyaltyDeepLink(location.search), [location.search]);
  const activeDeepLinkError =
    deepLinkActionError ??
    (urlDeepLinkResult.status === 'invalid' ? urlDeepLinkResult.error : null);

  const filteredWorks = useMemo(
    () => filterAndSortWorks(works, { query: searchQuery, sortOrder }),
    [works, searchQuery, sortOrder],
  );

  useEffect(() => {
    return () => {
      if (announcementTimerRef.current !== null) {
        window.clearTimeout(announcementTimerRef.current);
      }
    };
  }, []);

  const announceStatus = (announcement: string, copiedKey: string | null = null) => {
    if (announcementTimerRef.current !== null) {
      window.clearTimeout(announcementTimerRef.current);
    }
    setCopiedValue(copiedKey);
    setStatusAnnouncement(announcement);
    announcementTimerRef.current = window.setTimeout(() => {
      if (copiedKey !== null) {
        setCopiedValue((prev) => (prev === copiedKey ? null : prev));
      }
      setStatusAnnouncement('');
      announcementTimerRef.current = null;
    }, 1800);
  };

  const handleCopy = async (value: string, announcement: string) => {
    try {
      await navigator.clipboard.writeText(value);
      announceStatus(announcement, value);
    } catch {
      // Ignore clipboard failures in restricted contexts
    }
  };

  const handleCopyRoyaltyBlink = async (work: WorkspaceWorkRecord, displayTitle: string) => {
    setDeepLinkActionError(null);
    let blinkUrl: string;
    try {
      blinkUrl = buildSolanaBlinkUrl({
        recipient: work.authority,
        amount: DEFAULT_ROYALTY_AMOUNT_SOL,
        memo: displayTitle,
        cluster: network,
        recordHash: work.recordHashHex,
      });
    } catch (err) {
      setDeepLinkActionError(
        err instanceof Error
          ? err.message
          : 'Parâmetros inválidos ao gerar o link de liquidação / Blink.',
      );
      return;
    }

    try {
      await navigator.clipboard.writeText(blinkUrl);
      announceStatus(
        t('dashboard.copyBlinkAnnouncement', { title: displayTitle }),
        `blink:${work.signature}`,
      );
    } catch {
      setDeepLinkActionError(t('dashboard.copyBlinkClipboardError'));
    }
  };

  const handleExportCsv = () => {
    if (filteredWorks.length === 0) return;
    triggerBlobDownload(
      serializeWorksToCsv(filteredWorks),
      'arkhe-obras-solana.csv',
      'text/csv;charset=utf-8',
    );
    announceStatus(t('dashboard.exportCsvSuccess', { count: filteredWorks.length }));
  };

  const handleExportJson = () => {
    if (filteredWorks.length === 0) return;
    triggerBlobDownload(
      serializeWorksToJson(filteredWorks),
      'arkhe-obras-solana.json',
      'application/json;charset=utf-8',
    );
    announceStatus(t('dashboard.exportJsonSuccess', { count: filteredWorks.length }));
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      <div role="status" aria-live="polite" aria-atomic="true" className="sr-only">
        {statusAnnouncement}
      </div>
      {/* Left Column (65% width): Obras Ancoradas na Solana */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        {/* Section Header & Actions */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
          <div className="min-w-0">
            <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
              Obras Ancoradas na Solana
            </h1>
            <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
              Ancoragem de proveniência C2PA sem aluguel via SPL Memo, verificação local AKG-MMR-v2
              em WASM e liquidação mínima de royalties em SOL.
            </p>
            <p className="font-code-sm text-[11px] text-on-surface-variant mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
              <span>
                Programa <code className="text-primary">{truncateAddress(programId, 8, 8)}</code>
              </span>
              {!isDemo && connected && publicKey && (
                <span>
                  · Autoridade{' '}
                  <code className="text-secondary">
                    {truncateAddress(publicKey.toBase58(), 6, 6)}
                  </code>
                </span>
              )}
              {isDemo && (
                <span className="text-solana-warning">· Workspace Local (Demo Offline)</span>
              )}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2.5 shrink-0">
            <WorkspaceLink
              to="/royalties"
              className="px-3.5 py-2 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
            >
              <Banknote className="w-4 h-4 text-secondary-fixed" />
              <span>Liquidar Royalty</span>
            </WorkspaceLink>
            <WorkspaceLink
              to="/registration"
              className="px-3.5 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5"
            >
              <PlusCircle className="w-4 h-4" />
              <span>Ancorar Nova Obra</span>
            </WorkspaceLink>
          </div>
        </div>

        {/* Inline Connect Wallet Prompt when disconnected in live mode */}
        {!isDemo && !connected && (
          <ConnectWalletBanner actionLabel="listar suas ancoragens SPL Memo, registrar novas obras e liquidar royalties" />
        )}

        {/* Inline RPC Error Banner with Retry in live mode */}
        {!isDemo && worksError && (
          <RpcErrorBanner message={worksError} onRetry={() => void refreshWorks()} />
        )}

        {/* Explicit fail-closed alert for invalid royalty deep-link query or Blink generation */}
        {activeDeepLinkError && (
          <StatusBanner
            variant="error"
            title={t('dashboard.invalidDeepLinkTitle')}
            dataTestId="dashboard-deeplink-error"
          >
            <span>{activeDeepLinkError}</span>
          </StatusBanner>
        )}

        {/* On-Chain SPL Memo Rows or Seeded Demo Work Cards */}
        {isLoadingWorks ? (
          <output
            className="flex flex-col gap-3"
            aria-label="Carregando registros SPL Memo on-chain"
          >
            <WorkRowSkeleton />
            <WorkRowSkeleton />
            <WorkRowSkeleton />
          </output>
        ) : works.length === 0 ? (
          <div className="bg-surface-container-low border border-outline-variant rounded-xl p-8 text-center">
            <div className="w-12 h-12 rounded-xl bg-surface-container border border-outline-variant flex items-center justify-center mx-auto text-tertiary">
              <FolderOpen className="w-6 h-6" />
            </div>
            <h2 className="font-headline-sm text-base font-semibold text-on-surface mt-4">
              {connected
                ? 'Nenhuma obra ancorada via SPL Memo encontrada para esta carteira'
                : 'Conecte uma carteira para consultar o histórico SPL Memo'}
            </h2>
            <p className="text-sm text-on-surface-variant mt-1.5 max-w-lg mx-auto">
              Calcule o resumo criptográfico BLAKE3 de um arquivo no navegador e ancore o registro
              de proveniência on-chain via{' '}
              <code className="font-code-sm text-primary">SPL Memo</code> sem custo de aluguel PDA.
            </p>
            <div className="mt-5 flex flex-wrap items-center justify-center gap-3">
              <WorkspaceLink
                to="/registration"
                className="px-4 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors inline-flex items-center gap-1.5"
              >
                <PlusCircle className="w-4 h-4" />
                <span>Ancorar Primeira Obra</span>
              </WorkspaceLink>
              <WorkspaceLink
                to="/wormgraph"
                className="px-4 py-2 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors inline-flex items-center gap-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
              >
                <FileCheck2 className="w-4 h-4 text-tertiary" />
                <span>Explorar WormGraph</span>
              </WorkspaceLink>
            </div>
          </div>
        ) : (
          <div className="flex flex-col gap-3">
            {/* Search, Sort & Export Toolbar */}
            <div className="bg-surface-container-low border border-outline-variant rounded-xl p-3.5 flex flex-col sm:flex-row sm:items-center gap-2.5">
              <div className="relative flex-1 min-w-0">
                <Search
                  className="w-4 h-4 text-on-surface-variant absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
                  aria-hidden="true"
                />
                <input
                  type="search"
                  value={searchQuery}
                  onChange={(event) => setSearchQuery(event.target.value)}
                  aria-label={t('dashboard.searchLabel')}
                  placeholder={t('dashboard.searchPlaceholder')}
                  className="w-full min-h-8 pl-9 pr-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-xs text-on-surface placeholder:text-on-surface-variant focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                />
              </div>
              <div className="flex flex-wrap items-center gap-2 shrink-0">
                <select
                  value={sortOrder}
                  onChange={(event) => setSortOrder(event.target.value as WorkSortOrder)}
                  aria-label={t('dashboard.sortLabel')}
                  className="min-h-8 px-2.5 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-xs text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                >
                  <option value="slot-desc">{t('dashboard.sortSlotDesc')}</option>
                  <option value="slot-asc">{t('dashboard.sortSlotAsc')}</option>
                  <option value="blockTime-desc">{t('dashboard.sortBlockTimeDesc')}</option>
                  <option value="blockTime-asc">{t('dashboard.sortBlockTimeAsc')}</option>
                </select>
                <button
                  type="button"
                  onClick={handleExportCsv}
                  disabled={filteredWorks.length === 0}
                  className="min-w-6 min-h-6 px-2.5 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 disabled:opacity-50 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                >
                  <Download className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                  <span>{t('dashboard.exportCsv')}</span>
                </button>
                <button
                  type="button"
                  onClick={handleExportJson}
                  disabled={filteredWorks.length === 0}
                  className="min-w-6 min-h-6 px-2.5 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 disabled:opacity-50 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                >
                  <Download className="w-3.5 h-3.5 text-secondary-fixed" aria-hidden="true" />
                  <span>{t('dashboard.exportJson')}</span>
                </button>
              </div>
            </div>

            {filteredWorks.length === 0 ? (
              <div className="bg-surface-container-low border border-outline-variant rounded-xl p-8 text-center">
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  {t('dashboard.filteredEmptyTitle')}
                </h2>
                <p className="text-xs sm:text-sm text-on-surface-variant mt-1.5 max-w-md mx-auto">
                  {t('dashboard.filteredEmptyDescription')}
                </p>
                <button
                  type="button"
                  onClick={() => setSearchQuery('')}
                  className="mt-4 min-w-6 min-h-6 px-3.5 py-2 rounded-lg bg-surface-container border border-outline-interactive hover:border-outline text-on-surface text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                >
                  <RotateCcw className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>{t('dashboard.resetFilters')}</span>
                </button>
              </div>
            ) : (
              filteredWorks.map((work) => {
                const shortHash =
                  work.recordHashHex.length > 20
                    ? `0x${work.recordHashHex.slice(0, 12)}...${work.recordHashHex.slice(-8)}`
                    : `0x${work.recordHashHex}`;
                const displayTitle =
                  work.title ||
                  work.metadataUri ||
                  `SPL Memo ${truncateAddress(work.signature, 6, 6)}`;

                return (
                  <article
                    key={work.signature}
                    className="bg-surface-container-low border border-outline-variant hover:border-outline rounded-xl p-5 transition-colors duration-150"
                  >
                    <div className="flex flex-col sm:flex-row sm:items-start justify-between gap-4">
                      <div className="flex items-start gap-3.5 min-w-0 flex-1">
                        <div className="w-10 h-10 rounded-lg bg-surface-container border border-outline-variant flex items-center justify-center shrink-0 text-tertiary">
                          <Layers className="w-5 h-5" />
                        </div>
                        <div className="space-y-2 min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <h2 className="font-headline-sm text-base font-semibold text-on-surface truncate max-w-full">
                              {displayTitle}
                            </h2>
                            {work.isDemo && (
                              <span className="px-2 py-0.5 rounded bg-solana-warning-soft border border-solana-warning-border text-solana-warning font-code-sm text-[11px] shrink-0">
                                Demo Local
                              </span>
                            )}
                            <span className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full bg-secondary-fixed/10 border border-secondary-fixed/30 text-secondary-fixed text-xs font-medium shrink-0">
                              <BadgeCheck className="w-3.5 h-3.5" />
                              <span>
                                {work.isDemo ? 'C2PA Verificado' : `SPL Memo · ${work.version}`}
                              </span>
                            </span>
                          </div>
                          <div className="flex flex-wrap items-center gap-y-1.5 gap-x-4 text-xs">
                            <div className="flex items-center gap-1.5 min-w-0">
                              <span className="text-on-surface-variant font-medium">BLAKE3:</span>
                              <code className="font-code-sm tabular-nums text-tertiary">
                                {shortHash}
                              </code>
                              <IconActionButton
                                onClick={() =>
                                  void handleCopy(
                                    work.recordHashHex,
                                    `Hash BLAKE3 de ${displayTitle} copiado para a área de transferência.`,
                                  )
                                }
                                aria-label="Copiar hash BLAKE3"
                                title="Copiar hash BLAKE3"
                              >
                                {copiedValue === work.recordHashHex ? (
                                  <Check
                                    className="w-3.5 h-3.5 text-secondary-fixed"
                                    aria-hidden="true"
                                  />
                                ) : (
                                  <Copy className="w-3.5 h-3.5" aria-hidden="true" />
                                )}
                              </IconActionButton>
                            </div>
                            {work.isDemo && work.royaltyPercent !== undefined ? (
                              <div className="font-code-sm text-xs text-on-surface-variant">
                                Royalty:{' '}
                                <span className="text-on-surface">
                                  {work.royaltyPercent.toFixed(1)}%
                                </span>
                              </div>
                            ) : (
                              <div className="flex items-center gap-1.5 min-w-0">
                                <span className="text-on-surface-variant font-medium">Tx:</span>
                                <code className="font-code-sm tabular-nums text-on-surface">
                                  {truncateAddress(work.signature, 10, 8)}
                                </code>
                                <IconActionButton
                                  onClick={() =>
                                    void handleCopy(
                                      work.signature,
                                      `Assinatura da transação de ${displayTitle} copiada para a área de transferência.`,
                                    )
                                  }
                                  aria-label="Copiar assinatura da transação"
                                  title="Copiar assinatura da transação"
                                >
                                  {copiedValue === work.signature ? (
                                    <Check
                                      className="w-3.5 h-3.5 text-secondary-fixed"
                                      aria-hidden="true"
                                    />
                                  ) : (
                                    <Copy className="w-3.5 h-3.5" aria-hidden="true" />
                                  )}
                                </IconActionButton>
                                {(() => {
                                  const explorerUrl = getRecordExplorerUrl(work);
                                  return explorerUrl ? (
                                    <IconActionLink
                                      href={explorerUrl}
                                      external
                                      className="hover:text-tertiary"
                                      aria-label="Abrir transação no Solana Explorer"
                                      title="Abrir transação no Solana Explorer"
                                    >
                                      <ExternalLink className="w-3.5 h-3.5" aria-hidden="true" />
                                    </IconActionLink>
                                  ) : null;
                                })()}
                              </div>
                            )}
                          </div>
                        </div>
                      </div>

                      <div className="shrink-0 flex flex-wrap sm:flex-col items-start sm:items-end gap-2 self-start">
                        <div className="flex flex-wrap items-center gap-2">
                          <button
                            type="button"
                            onClick={() => void handleCopyRoyaltyBlink(work, displayTitle)}
                            className="min-w-6 min-h-6 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-primary text-on-surface hover:text-primary text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                          >
                            {copiedValue === `blink:${work.signature}` ? (
                              <Check
                                className="w-3.5 h-3.5 text-secondary-fixed"
                                aria-hidden="true"
                              />
                            ) : (
                              <Link2 className="w-3.5 h-3.5 text-primary" aria-hidden="true" />
                            )}
                            <span>
                              {copiedValue === `blink:${work.signature}`
                                ? t('dashboard.blinkCopiedButton')
                                : t('dashboard.copyBlinkButton')}
                            </span>
                          </button>

                          {(() => {
                            const deepLinkParams = {
                              recipient: work.authority,
                              amount: DEFAULT_ROYALTY_AMOUNT_SOL,
                              memo: displayTitle,
                              cluster: network,
                              recordHash: work.recordHashHex,
                            };
                            const validation = validateRoyaltyDeepLinkParams(deepLinkParams);
                            if (!validation.ok) {
                              return null;
                            }
                            const settleHref = buildRoyaltyDeepLink(deepLinkParams, {
                              relative: true,
                            });
                            return (
                              <WorkspaceLink
                                to={settleHref}
                                className="min-w-6 min-h-6 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-secondary-fixed text-on-surface hover:text-secondary-fixed text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                              >
                                <Banknote
                                  className="w-3.5 h-3.5 text-secondary-fixed"
                                  aria-hidden="true"
                                />
                                <span>{t('dashboard.settleRoyaltyAction')}</span>
                              </WorkspaceLink>
                            );
                          })()}
                        </div>

                        <WorkspaceLink
                          to={`/wormgraph?sig=${encodeURIComponent(work.signature)}`}
                          className="min-w-6 min-h-6 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-tertiary text-on-surface hover:text-tertiary text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                        >
                          <FileCheck2 className="w-4 h-4" />
                          <span>Verificar Inclusão</span>
                        </WorkspaceLink>
                      </div>
                    </div>
                  </article>
                );
              })
            )}
          </div>
        )}
      </section>

      {/* Right Column (35% width): Atividade Anchor & RPC */}
      <ActivityFeedPanel />
    </div>
  );
}
