import { useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import {
  ArrowRight,
  Coins,
  Download,
  FileCheck2,
  GitBranch,
  PlusCircle,
  Zap,
} from 'lucide-react';
import { createReactI18n } from '@arkhe/i18n-pt-br/react';
import solanaCatalog from '@arkhe/i18n-pt-br/catalogs/solana';
import { useArkheWorkspace } from '../context/useArkheWorkspace';
import {
  buildWorkJsonLd,
  downloadJsonLdFile,
  formatShortHash,
  formatUsdc,
  type C2paFilter,
} from '../context/workspaceTypes';

const { t } = createReactI18n(solanaCatalog);

const DEMO_AGENTS = [
  'agent-gpt4o-indexer',
  'claude-research-bot',
  'perplexity-rag-node',
  'audio-synth-crawler',
  'mistral-audit-agent',
];

export default function CreatorDashboard() {
  const {
    works,
    micropayments,
    wormgraphEvents,
    mmrRoot,
    searchQuery,
    setSearchQuery,
    c2paFilter,
    setC2paFilter,
    selectedWorkId,
    inspectorOpen,
    inspectWork,
    recordMicropayment,
  } = useArkheWorkspace();
  const [simNotice, setSimNotice] = useState<string | null>(null);

  const validCount = useMemo(
    () => works.filter((w) => w.c2paStatus === 'valid').length,
    [works],
  );

  const totalRoyalties = useMemo(
    () => works.reduce((acc, w) => acc + w.royaltiesUsdc, 0),
    [works],
  );

  const filteredWorks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return works.filter((work) => {
      const matchesFilter =
        c2paFilter === 'all' ||
        (c2paFilter === 'valid' && work.c2paStatus === 'valid') ||
        (c2paFilter === 'pending' && work.c2paStatus === 'pending');

      if (!matchesFilter) return false;
      if (!q) return true;
      return (
        work.title.toLowerCase().includes(q) ||
        work.blake3.toLowerCase().includes(q) ||
        work.mintAddress.toLowerCase().includes(q) ||
        work.aiModel.toLowerCase().includes(q)
      );
    });
  }, [works, searchQuery, c2paFilter]);

  const handleExportAll = () => {
    const bundle = {
      '@context': 'https://schema.org',
      '@type': 'ItemList',
      name: 'Relatório de Proveniência Arkhe Solana (Demonstração)',
      generatedAt: new Date().toISOString(),
      numberOfItems: works.length,
      itemListElement: works.map((work) => buildWorkJsonLd(work, mmrRoot)),
    };
    downloadJsonLdFile('arkhe-provenance-report.jsonld', bundle);
  };

  const handleSimulatePayment = () => {
    const target = filteredWorks[0] ?? works[0];
    if (!target) return;
    const agent = DEMO_AGENTS[micropayments.length % DEMO_AGENTS.length];
    const amount = Number((0.25 + ((micropayments.length % 5) * 0.15)).toFixed(2));
    const created = recordMicropayment(target.id, agent, amount);
    if (created) {
      setSimNotice(`Micropagamento simulado: +${created.amountUsdc.toFixed(2)} USDC para ${target.title}`);
      window.setTimeout(() => setSimNotice(null), 3000);
    }
  };

  const filterButtons: { id: C2paFilter; label: string }[] = [
    { id: 'all', label: `Todos (${works.length})` },
    { id: 'valid', label: `C2PA Válido (${validCount})` },
  ];

  return (
    <div className="space-y-6">
      {/* Header & Filter Bar */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Motor de Atestação e Royalties
          </h1>
          <p className="text-sm text-on-surface-variant mt-0.5">
            Manifestos C2PA com digest BLAKE3, folhas MMR WormGraph e liquidação Token-2022.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div
            className="flex items-center gap-1 bg-surface-container-low p-1 rounded-lg border border-outline-variant/60"
            role="tablist"
            aria-label="Filtrar obras por status C2PA"
          >
            {filterButtons.map((btn) => {
              const active = c2paFilter === btn.id;
              return (
                <button
                  key={btn.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => setC2paFilter(btn.id)}
                  className={`px-3 py-1.5 rounded-md text-xs font-medium transition-colors ${
                    active
                      ? 'bg-surface-container-high text-on-surface'
                      : 'text-on-surface-variant hover:text-on-surface'
                  }`}
                >
                  {btn.label}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            onClick={handleExportAll}
            className="h-9 px-3 rounded-lg bg-surface-container-low border border-outline-variant/60 text-xs font-medium text-on-surface hover:border-tertiary hover:text-tertiary transition-colors inline-flex items-center gap-1.5"
          >
            <Download className="w-3.5 h-3.5" />
            <span>Exportar JSON-LD</span>
          </button>
        </div>
      </div>

      {/* KPI Summary Strip bound to client state */}
      <section aria-label="Indicadores do Painel" className="grid grid-cols-1 sm:grid-cols-3 gap-4">
        <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-4 flex items-center justify-between">
          <div>
            <span className="block text-xs font-medium text-on-surface-variant">Obras Registradas</span>
            <span className="font-headline-md text-2xl font-semibold text-on-surface tabular-nums">
              {works.length}
            </span>
          </div>
          <div className="w-9 h-9 rounded-lg bg-primary-container/15 border border-primary/30 flex items-center justify-center text-primary">
            <FileCheck2 className="w-4 h-4" />
          </div>
        </div>

        <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-4 flex items-center justify-between">
          <div>
            <span className="block text-xs font-medium text-on-surface-variant">
              Royalties Token-2022
            </span>
            <span className="font-code-lg text-2xl font-semibold text-secondary tabular-nums">
              ${totalRoyalties.toFixed(2)} <span className="text-xs text-on-surface-variant">USDC</span>
            </span>
          </div>
          <div className="w-9 h-9 rounded-lg bg-secondary/10 border border-secondary/30 flex items-center justify-center text-secondary">
            <Coins className="w-4 h-4" />
          </div>
        </div>

        <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-4 flex items-center justify-between">
          <div>
            <span className="block text-xs font-medium text-on-surface-variant">
              Eventos WormGraph MMR
            </span>
            <span className="font-headline-md text-2xl font-semibold text-tertiary tabular-nums">
              {wormgraphEvents.length}
            </span>
          </div>
          <div className="w-9 h-9 rounded-lg bg-tertiary/10 border border-tertiary/30 flex items-center justify-center text-tertiary">
            <GitBranch className="w-4 h-4" />
          </div>
        </div>
      </section>

      {/* 2-Column Grid of Registered Work Cards */}
      <section aria-label="Obras Registradas">
        {filteredWorks.length === 0 ? (
          <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-8 text-center space-y-3">
            <p className="text-sm text-on-surface-variant">
              Nenhuma obra encontrada para o filtro atual{searchQuery ? ` ("${searchQuery}")` : ''}.
            </p>
            <div className="flex items-center justify-center gap-3">
              {searchQuery && (
                <button
                  type="button"
                  onClick={() => setSearchQuery('')}
                  className="px-3.5 py-2 rounded-lg bg-surface-container-high border border-outline-variant text-xs font-medium text-on-surface hover:border-tertiary"
                >
                  Limpar Busca
                </button>
              )}
              <Link
                to="/registration"
                className="px-3.5 py-2 rounded-lg bg-primary-container text-on-primary-container text-xs font-medium hover:bg-inverse-primary inline-flex items-center gap-1.5"
              >
                <PlusCircle className="w-3.5 h-3.5" />
                <span>{t('header.registerWork')}</span>
              </Link>
            </div>
          </div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2 gap-5">
            {filteredWorks.map((work) => {
              const isSelected = inspectorOpen && selectedWorkId === work.id;
              return (
                <article
                  key={work.id}
                  onClick={() => inspectWork(work.id)}
                  data-testid={`work-card-${work.id}`}
                  className={`cursor-pointer rounded-xl bg-surface-container-low border p-5 transition-colors flex flex-col justify-between gap-4 ${
                    isSelected
                      ? 'border-tertiary shadow-[0_0_20px_-6px_rgba(0,219,233,0.35)]'
                      : 'border-outline-variant/60 hover:border-outline'
                  }`}
                >
                  <div className="flex items-start justify-between gap-3">
                    <div className="min-w-0">
                      <h2 className="font-headline-sm text-base font-semibold text-on-surface mb-1 leading-snug">
                        {work.title}
                      </h2>
                      <p className="font-code-sm text-xs text-on-surface-variant tabular-nums">
                        blake3:{formatShortHash(work.blake3)}
                      </p>
                    </div>
                    <span className="px-2.5 py-0.5 rounded-full bg-secondary/10 border border-secondary/30 text-secondary text-xs font-medium shrink-0">
                      {work.c2paStatus === 'valid' ? 'C2PA Válido' : t('registry.statusPending')}
                    </span>
                  </div>

                  <div className="pt-3 border-t border-outline-variant/50 flex items-center justify-between gap-3">
                    <div>
                      <span className="block text-xs text-on-surface-variant">
                        Royalties Token-2022
                      </span>
                      <span className="font-code-md text-sm font-medium text-secondary tabular-nums">
                        {formatUsdc(work.royaltiesUsdc)}
                      </span>
                    </div>
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        inspectWork(work.id);
                      }}
                      className="text-tertiary hover:text-tertiary-fixed text-sm font-medium inline-flex items-center gap-1 transition-colors"
                    >
                      <span>Inspecionar</span>
                      <ArrowRight className="w-4 h-4" />
                    </button>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </section>

      {/* Micropagamentos HTTP x402 Table */}
      <section className="rounded-xl bg-surface-container-low border border-outline-variant/60 overflow-hidden">
        <div className="px-5 py-4 border-b border-outline-variant/60 flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="font-headline-sm text-lg font-semibold text-on-surface">
              Micropagamentos HTTP x402
            </h2>
            <p className="font-code-sm text-xs text-on-surface-variant">
              Liquidação Solana Instantânea (Simulação Local)
            </p>
          </div>
          <button
            type="button"
            onClick={handleSimulatePayment}
            className="h-8 px-3 rounded-lg bg-surface-container border border-outline-variant/70 text-xs font-medium text-on-surface hover:border-secondary hover:text-secondary transition-colors inline-flex items-center gap-1.5"
          >
            <Zap className="w-3.5 h-3.5 text-secondary" />
            <span>Simular Cobrança x402</span>
          </button>
        </div>

        {simNotice && (
          <div className="px-5 py-2 bg-secondary/10 border-b border-secondary/30 text-xs text-secondary font-code-sm">
            {simNotice}
          </div>
        )}

        <div className="overflow-x-auto">
          <table className="w-full text-left border-collapse">
            <thead>
              <tr className="border-b border-outline-variant/60 bg-surface-container/60">
                <th className="px-5 py-3 text-xs font-medium text-on-surface-variant">Agente</th>
                <th className="px-5 py-3 text-xs font-medium text-on-surface-variant">Obra</th>
                <th className="px-5 py-3 text-xs font-medium text-on-surface-variant">Valor</th>
                <th className="px-5 py-3 text-xs font-medium text-on-surface-variant text-right">
                  Status
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-outline-variant/40">
              {micropayments.map((payment) => (
                <tr
                  key={payment.id}
                  className="hover:bg-surface-container/40 transition-colors"
                >
                  <td className="px-5 py-3 font-code-sm text-xs text-on-surface">
                    {payment.agentName}
                  </td>
                  <td className="px-5 py-3 text-sm text-on-surface-variant">
                    {payment.workTitle}
                  </td>
                  <td className="px-5 py-3 font-code-sm text-xs text-secondary tabular-nums">
                    +{payment.amountUsdc.toFixed(2)} USDC
                  </td>
                  <td className="px-5 py-3 text-right">
                    <span className="inline-flex items-center px-2.5 py-0.5 rounded-full bg-secondary/10 border border-secondary/30 text-secondary text-xs font-medium">
                      {payment.status}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}
