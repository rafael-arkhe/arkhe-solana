import { useState } from 'react';
import {
  Check,
  Copy,
  Cpu,
  GitBranch,
  GitCommitHorizontal,
  Link2,
  ShieldCheck,
  Smartphone,
} from 'lucide-react';
import { useArkheWorkspace } from '../context/useArkheWorkspace';
import { formatMmrLeaf, formatShortHash } from '../context/workspaceTypes';

const PIPELINE_STAGES = [
  {
    id: 'origin',
    title: 'Origem do Conteúdo',
    subtitle: 'Dispositivo do Criador',
    icon: Smartphone,
    accent: 'text-on-surface',
    border: 'border-outline',
    details: [
      'SDK C2PA v2.1 com envelope JUMBF',
      'Chave de hardware ed25519 local',
      'Metadados de modelo e licença anexados',
    ],
  },
  {
    id: 'wasm',
    title: 'Ponte WASM BLAKE3',
    subtitle: 'Nó WormGraph',
    icon: Cpu,
    accent: 'text-primary',
    border: 'border-primary',
    details: [
      'Digest criptográfico BLAKE3 (32 bytes)',
      'Validação determinística no navegador',
      'Inserção sequencial na árvore MMR',
    ],
  },
  {
    id: 'solana',
    title: 'Liquidação Solana',
    subtitle: 'Programa Verificador Arkhe',
    icon: ShieldCheck,
    accent: 'text-secondary',
    border: 'border-secondary',
    details: [
      'PDA de proveniência derivado por hash',
      'Transfer Hook SPL Token-2022 ativo',
      'Snapshot cumulativo por época',
    ],
  },
  {
    id: 'eas',
    title: 'Atestação Cross-Chain',
    subtitle: 'Espelho EAS',
    icon: Link2,
    accent: 'text-tertiary',
    border: 'border-tertiary',
    details: [
      'Sincronia Dual-Merkle Ethereum / Base',
      'Schema UID verificável externamente',
      'Exportação JSON-LD compatível com W3C',
    ],
  },
];

export default function ProvenanceWormgraph() {
  const {
    works,
    wormgraphEvents,
    mmrRoot,
    currentSlot,
    inspectWork,
    triggerMerkleSnapshot,
  } = useArkheWorkspace();

  const [activeStageId, setActiveStageId] = useState(PIPELINE_STAGES[1].id);
  const [statusFilter, setStatusFilter] = useState<'all' | 'Válido' | 'Confirmado' | 'Verificado'>('all');
  const [copiedRoot, setCopiedRoot] = useState(false);

  const activeStage =
    PIPELINE_STAGES.find((stage) => stage.id === activeStageId) ?? PIPELINE_STAGES[0];

  const filteredEvents =
    statusFilter === 'all'
      ? wormgraphEvents
      : wormgraphEvents.filter((event) => event.status === statusFilter);

  const handleCopyRoot = async () => {
    try {
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(mmrRoot);
      }
      setCopiedRoot(true);
      window.setTimeout(() => setCopiedRoot(false), 1500);
    } catch {
      setCopiedRoot(true);
      window.setTimeout(() => setCopiedRoot(false), 1500);
    }
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Proveniência WormGraph &amp; Raízes MMR
          </h1>
          <p className="text-sm text-on-surface-variant mt-0.5">
            Inspecione o pipeline criptográfico, a raiz canônica MMR e a trilha cumulativa de eventos.
          </p>
        </div>

        <button
          type="button"
          onClick={() => triggerMerkleSnapshot()}
          className="h-9 px-4 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary transition-colors inline-flex items-center gap-2"
        >
          <GitCommitHorizontal className="w-4 h-4" />
          <span>Forçar Snapshot Merkle na Época</span>
        </button>
      </div>

      {/* Interactive 4-Stage Pipeline */}
      <section className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-4 gap-4">
        {PIPELINE_STAGES.map((stage) => {
          const Icon = stage.icon;
          const isActive = stage.id === activeStage.id;
          return (
            <button
              key={stage.id}
              type="button"
              onClick={() => setActiveStageId(stage.id)}
              className={`text-left rounded-xl bg-surface-container-low border p-4 transition-colors ${
                isActive ? `${stage.border} bg-surface-container` : 'border-outline-variant/60 hover:border-outline'
              }`}
            >
              <div className="flex items-center justify-between mb-2">
                <Icon className={`w-5 h-5 ${stage.accent}`} />
                <span className="font-code-sm text-[11px] text-outline uppercase">Estágio</span>
              </div>
              <h2 className="font-headline-sm text-sm font-semibold text-on-surface">
                {stage.title}
              </h2>
              <p className="text-xs text-on-surface-variant mt-0.5">{stage.subtitle}</p>
            </button>
          );
        })}
      </section>

      {/* Active Stage Details + Canonical MMR Root */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
        <div className="xl:col-span-5 rounded-xl bg-surface-container-low border border-outline-variant/60 p-5 space-y-4">
          <div className="flex items-center justify-between pb-3 border-b border-outline-variant/50">
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Detalhes: {activeStage.title}
            </h2>
            <span className="font-code-sm text-xs text-tertiary">PIPELINE ATIVO</span>
          </div>
          <ul className="space-y-2.5 text-sm text-on-surface-variant">
            {activeStage.details.map((line) => (
              <li key={line} className="flex items-start gap-2">
                <span className="w-1.5 h-1.5 rounded-full bg-secondary mt-2 shrink-0" />
                <span>{line}</span>
              </li>
            ))}
          </ul>

          <div className="pt-3 border-t border-outline-variant/50">
            <span className="block text-xs font-medium text-on-surface-variant mb-2">
              Folhas MMR por Obra (clique para inspecionar)
            </span>
            <div className="flex flex-wrap gap-2">
              {works.map((work) => (
                <button
                  key={work.id}
                  type="button"
                  onClick={() => inspectWork(work.id)}
                  className="px-2.5 py-1 rounded-lg bg-surface-container border border-outline-variant/60 hover:border-tertiary text-xs font-code-sm text-on-surface transition-colors"
                >
                  {formatMmrLeaf(work.mmrLeaf)} • {work.title.slice(0, 22)}
                </button>
              ))}
            </div>
          </div>
        </div>

        <div className="xl:col-span-7 rounded-xl bg-surface-container-low border border-outline-variant/60 p-5 space-y-4">
          <div className="flex items-center justify-between pb-3 border-b border-outline-variant/50">
            <div className="flex items-center gap-2">
              <GitBranch className="w-5 h-5 text-secondary" />
              <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                Raiz Canônica MMR Atual
              </h2>
            </div>
            <span className="font-code-sm text-xs text-secondary tabular-nums">
              SLOT {currentSlot.toLocaleString('pt-BR')}
            </span>
          </div>

          <div className="flex items-center justify-between gap-2 p-3 rounded-lg bg-surface-container-lowest border border-tertiary/40">
            <code className="font-code-sm text-xs text-tertiary break-all tabular-nums">
              {mmrRoot}
            </code>
            <button
              type="button"
              onClick={handleCopyRoot}
              aria-label="Copiar raiz MMR"
              className="p-1.5 rounded-md text-on-surface-variant hover:text-tertiary hover:bg-surface-container shrink-0"
            >
              {copiedRoot ? (
                <Check className="w-4 h-4 text-secondary" />
              ) : (
                <Copy className="w-4 h-4" />
              )}
            </button>
          </div>

          {/* Filterable Events Table */}
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-medium text-on-surface-variant">
                Eventos Registrados ({filteredEvents.length})
              </span>
              <div className="flex items-center gap-1 bg-surface-container p-1 rounded-lg border border-outline-variant/50">
                {(['all', 'Válido', 'Confirmado', 'Verificado'] as const).map((status) => (
                  <button
                    key={status}
                    type="button"
                    onClick={() => setStatusFilter(status)}
                    className={`px-2.5 py-1 rounded text-xs font-medium transition-colors ${
                      statusFilter === status
                        ? 'bg-surface-container-high text-on-surface'
                        : 'text-on-surface-variant hover:text-on-surface'
                    }`}
                  >
                    {status === 'all' ? 'Todos' : status}
                  </button>
                ))}
              </div>
            </div>

            <div className="overflow-x-auto rounded-lg border border-outline-variant/50">
              <table className="w-full text-left border-collapse text-xs font-code-sm">
                <thead>
                  <tr className="bg-surface-container/70 border-b border-outline-variant/50 text-on-surface-variant">
                    <th className="px-3 py-2.5">Folha</th>
                    <th className="px-3 py-2.5">Origem</th>
                    <th className="px-3 py-2.5">Ação</th>
                    <th className="px-3 py-2.5">Digest</th>
                    <th className="px-3 py-2.5 text-right">Status</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-outline-variant/40">
                  {filteredEvents.map((ev) => (
                    <tr key={ev.id} className="hover:bg-surface-container/40">
                      <td className="px-3 py-2.5 text-primary tabular-nums">
                        {formatMmrLeaf(ev.leafIndex)}
                      </td>
                      <td className="px-3 py-2.5 text-on-surface">{ev.source}</td>
                      <td className="px-3 py-2.5 text-on-surface-variant">{ev.action}</td>
                      <td className="px-3 py-2.5 text-outline tabular-nums">
                        {formatShortHash(ev.digest)}
                      </td>
                      <td className="px-3 py-2.5 text-right">
                        <span className="px-2 py-0.5 rounded-full bg-secondary/10 border border-secondary/30 text-secondary">
                          {ev.status}
                        </span>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
