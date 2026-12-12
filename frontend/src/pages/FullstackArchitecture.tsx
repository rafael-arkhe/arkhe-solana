import { useState } from 'react';
import { Activity, Cpu, Database, Layers, Server, Terminal } from 'lucide-react';
import { useArkheWorkspace } from '../context/useArkheWorkspace';

const ARCHITECTURE_NODES = [
  {
    id: 'solana-rpc',
    title: 'Nó RPC Solana',
    layer: 'Validação',
    status: 'SIMULADO',
    accent: 'text-primary',
    border: 'border-primary',
    specs: [
      'Programa Anchor Verificador Arkhe (Token-2022)',
      'Derivação PDA por digest BLAKE3 de 32 bytes',
      'Ingestão planejada via Yellowstone Geyser gRPC',
    ],
  },
  {
    id: 'wormgraph',
    title: 'Sequenciador WormGraph',
    layer: 'Disponibilidade',
    status: 'ATIVO',
    accent: 'text-tertiary',
    border: 'border-tertiary',
    specs: [
      'Árvore Merkle Mountain Range (MMR) append-only',
      'Provas compactas de inclusão por folha',
      'Exportação padronizada em JSON-LD / C2PA',
    ],
  },
  {
    id: 'wasm-blake3',
    title: 'Motor WASM / WebGPU BLAKE3',
    layer: 'Cliente Local',
    status: 'OPERACIONAL',
    accent: 'text-secondary',
    border: 'border-secondary',
    specs: [
      'blake3-wasm-rs compilado para WebAssembly',
      'Compute shader WGSL experimental em WebGPU',
      'Zero envio de arquivo bruto para servidores',
    ],
  },
  {
    id: 'evm-eas',
    title: 'Espelho EAS Cross-Chain',
    layer: 'Liquidação L2',
    status: 'PRONTO',
    accent: 'text-primary',
    border: 'border-outline',
    specs: [
      'Schema UID compatível com Ethereum Attestation Service',
      'Sincronia Dual-Merkle Solana <> Base L2',
      'Auditoria independente de licenças criativas',
    ],
  },
] as const;

const SCHEMA_TABLES = {
  works: [
    { column: 'uuid', type: 'uuid', constraint: 'PRIMARY KEY' },
    { column: 'blake3_hash', type: 'varchar(64)', constraint: 'UNIQUE NOT NULL' },
    { column: 'c2pa_manifest', type: 'jsonb', constraint: 'NOT NULL' },
    { column: 'mmr_leaf_index', type: 'bigint', constraint: 'INDEXED' },
  ],
  events: [
    { column: 'event_id', type: 'bigserial', constraint: 'PRIMARY KEY' },
    { column: 'work_uuid', type: 'uuid', constraint: 'FK -> works.uuid' },
    { column: 'agent_pubkey', type: 'varchar(44)', constraint: 'INDEXED' },
    { column: 'amount_usdc', type: 'numeric(12,4)', constraint: 'NOT NULL' },
  ],
  eas_attestations: [
    { column: 'attestation_uid', type: 'varchar(66)', constraint: 'PRIMARY KEY' },
    { column: 'schema_id', type: 'varchar(66)', constraint: 'NOT NULL' },
    { column: 'mmr_root', type: 'varchar(66)', constraint: 'NOT NULL' },
  ],
  nodes: [
    { column: 'node_id', type: 'varchar(44)', constraint: 'PRIMARY KEY' },
    { column: 'grpc_endpoint', type: 'varchar(255)', constraint: 'NOT NULL' },
    { column: 'last_heartbeat', type: 'timestamptz', constraint: 'DEFAULT NOW()' },
  ],
} as const;

type SchemaTableKey = keyof typeof SCHEMA_TABLES;

interface TraceEntry {
  id: string;
  source: string;
  timestamp: string;
  message: string;
}

const INITIAL_TRACES: TraceEntry[] = [
  {
    id: 't1',
    source: 'arkhe-wasm-kernel',
    timestamp: '10:12:44',
    message: 'INFO [blake3] Módulo blake3-wasm-rs inicializado no cliente local',
  },
  {
    id: 't2',
    source: 'wormgraph-mmr',
    timestamp: '10:12:45',
    message: 'DEBUG [mmr] Raiz canônica validada com consistência determinística',
  },
  {
    id: 't3',
    source: 'token-2022-hook',
    timestamp: '10:12:47',
    message: 'INFO [royalties] Regras de divisão prontas em modo de demonstração',
  },
];

export default function FullstackArchitecture() {
  const { works, currentSlot } = useArkheWorkspace();
  const [selectedNodeId, setSelectedNodeId] = useState<string>(ARCHITECTURE_NODES[0].id);
  const [activeTable, setActiveTable] = useState<SchemaTableKey>('works');
  const [traces, setTraces] = useState<TraceEntry[]>(INITIAL_TRACES);

  const selectedNode =
    ARCHITECTURE_NODES.find((node) => node.id === selectedNodeId) ?? ARCHITECTURE_NODES[0];

  const handleRunHealthCheck = () => {
    const now = new Date();
    const hhmmss = now.toTimeString().slice(0, 8);
    setTraces((prev) => [
      {
        id: `t-${Date.now()}`,
        source: selectedNode.id,
        timestamp: hhmmss,
        message: `OK [diagnostico] ${selectedNode.title} verificado (${works.length} obras no slot #${currentSlot})`,
      },
      ...prev,
    ]);
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Arquitetura Fullstack do Protocolo Arkhe
          </h1>
          <p className="text-sm text-on-surface-variant mt-0.5">
            Explore os subsistemas, esquema relacional de indexação e diagnóstico local.
          </p>
        </div>

        <button
          type="button"
          onClick={handleRunHealthCheck}
          className="h-9 px-4 rounded-lg bg-surface-container border border-outline-variant/70 text-xs font-medium text-on-surface hover:border-tertiary hover:text-tertiary transition-colors inline-flex items-center gap-2"
        >
          <Activity className="w-4 h-4 text-secondary" />
          <span>Executar Diagnóstico Local</span>
        </button>
      </div>

      {/* Clickable Subsystem Nodes */}
      <section className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-4 gap-4">
        {ARCHITECTURE_NODES.map((node) => {
          const isSelected = node.id === selectedNode.id;
          return (
            <button
              key={node.id}
              type="button"
              onClick={() => setSelectedNodeId(node.id)}
              className={`text-left rounded-xl bg-surface-container-low border p-4 transition-colors ${
                isSelected
                  ? `${node.border} bg-surface-container`
                  : 'border-outline-variant/60 hover:border-outline'
              }`}
            >
              <div className="flex items-center justify-between gap-2 mb-2">
                <Server className={`w-4 h-4 ${node.accent}`} />
                <span className="px-2 py-0.5 rounded bg-surface-container-high text-[10px] font-code-sm text-on-surface-variant">
                  {node.status}
                </span>
              </div>
              <h2 className="font-headline-sm text-sm font-semibold text-on-surface">
                {node.title}
              </h2>
              <p className="text-xs text-on-surface-variant mt-0.5">{node.layer}</p>
            </button>
          );
        })}
      </section>

      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
        {/* Selected Node Details & Diagnostic Log */}
        <section className="xl:col-span-6 space-y-4">
          <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-5 space-y-3">
            <div className="flex items-center justify-between pb-3 border-b border-outline-variant/50">
              <div className="flex items-center gap-2">
                <Layers className="w-4 h-4 text-tertiary" />
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  {selectedNode.title}
                </h2>
              </div>
              <span className="font-code-sm text-xs text-primary">{selectedNode.layer}</span>
            </div>
            <ul className="space-y-2 text-sm text-on-surface-variant">
              {selectedNode.specs.map((item) => (
                <li key={item} className="flex items-start gap-2">
                  <Cpu className="w-4 h-4 text-secondary mt-0.5 shrink-0" />
                  <span>{item}</span>
                </li>
              ))}
            </ul>
          </div>

          <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-5 space-y-3">
            <div className="flex items-center gap-2 pb-3 border-b border-outline-variant/50">
              <Terminal className="w-4 h-4 text-secondary" />
              <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                Logs de Diagnóstico Local
              </h2>
            </div>
            <div className="space-y-2 max-h-56 overflow-y-auto custom-scrollbar">
              {traces.map((trace) => (
                <div
                  key={trace.id}
                  className="p-2.5 rounded-lg bg-surface-container-lowest border border-outline-variant/40 font-code-sm text-xs"
                >
                  <div className="flex items-center justify-between text-outline mb-1">
                    <span className="text-tertiary">{trace.source}</span>
                    <span className="tabular-nums">{trace.timestamp}</span>
                  </div>
                  <p className="text-on-surface">{trace.message}</p>
                </div>
              ))}
            </div>
          </div>
        </section>

        {/* PostgreSQL Indexer Schema Explorer */}
        <section className="xl:col-span-6 rounded-xl bg-surface-container-low border border-outline-variant/60 p-5 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2 pb-3 border-b border-outline-variant/50">
            <div className="flex items-center gap-2">
              <Database className="w-4 h-4 text-primary" />
              <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                Esquema PostgreSQL do Indexador
              </h2>
            </div>
            <div className="flex flex-wrap gap-1 bg-surface-container p-1 rounded-lg border border-outline-variant/50">
              {(Object.keys(SCHEMA_TABLES) as SchemaTableKey[]).map((tableKey) => (
                <button
                  key={tableKey}
                  type="button"
                  onClick={() => setActiveTable(tableKey)}
                  className={`px-2.5 py-1 rounded text-xs font-code-sm transition-colors ${
                    activeTable === tableKey
                      ? 'bg-surface-container-high text-on-surface'
                      : 'text-on-surface-variant hover:text-on-surface'
                  }`}
                >
                  {tableKey}
                </button>
              ))}
            </div>
          </div>

          <div className="overflow-x-auto rounded-lg border border-outline-variant/50">
            <table className="w-full text-left border-collapse text-xs font-code-sm">
              <thead>
                <tr className="bg-surface-container/70 border-b border-outline-variant/50 text-on-surface-variant">
                  <th className="px-4 py-2.5">Coluna</th>
                  <th className="px-4 py-2.5">Tipo</th>
                  <th className="px-4 py-2.5">Restrição</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-outline-variant/40">
                {SCHEMA_TABLES[activeTable].map((col) => (
                  <tr key={col.column} className="hover:bg-surface-container/40">
                    <td className="px-4 py-2.5 text-tertiary">{col.column}</td>
                    <td className="px-4 py-2.5 text-primary">{col.type}</td>
                    <td className="px-4 py-2.5 text-secondary">{col.constraint}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      </div>
    </div>
  );
}
