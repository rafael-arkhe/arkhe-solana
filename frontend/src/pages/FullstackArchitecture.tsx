import PrototypeBanner from '../ui/components/PrototypeBanner';

const ARCHITECTURE_DATA = {
  nodes: [
    {
      id: 'node1',
      title: 'Nó RPC Solana',
      type: 'Validação',
      status: 'SINCRONIZADO',
      accentClass: 'border-primary/40 text-primary bg-primary-container/15',
      details: ['Plugin Geyser: Ativo', 'Latência média: 14 ms'],
    },
    {
      id: 'node2',
      title: 'Sequenciador WormGraph',
      type: 'Disponibilidade de Dados',
      status: 'ONLINE',
      accentClass: 'border-tertiary/40 text-tertiary bg-tertiary/15',
      details: ['Vazão nominal: 4,2k TPS', 'Armazenamento: IPFS / Arweave'],
    },
    {
      id: 'node3',
      title: 'Contrato Verificador EVM',
      type: 'Liquidação',
      status: 'PRONTO',
      accentClass: 'border-secondary/40 text-secondary bg-secondary/15',
      details: ['Rede alvo: Base L2', 'EAS Schema: v0.26'],
    },
  ],
  traces: [
    {
      id: 'trace1',
      path: '/usr/local/bin/arkhe-node',
      timestamp: '2024-10-24 10:12:44',
      log: 'INFO [main] Iniciando listener WormGraph na porta 8080...',
    },
    {
      id: 'trace2',
      path: '/var/log/solana-validator.log',
      timestamp: '2024-10-24 10:12:45',
      log: 'DEBUG [rpc] Processadas 124 transações no slot 294029103',
    },
  ],
  schemas: [
    {
      table: 'works',
      columns: [
        { key: 'uuid', type: 'uuid', constraint: 'PRIMARY KEY' },
        { key: 'blake3_hash', type: 'varchar(64)', constraint: 'UNIQUE' },
        { key: 'c2pa_manifest', type: 'jsonb', constraint: 'NOT NULL' },
      ],
    },
    {
      table: 'events',
      columns: [
        { key: 'event_id', type: 'bigserial', constraint: 'PRIMARY KEY' },
        { key: 'work_uuid', type: 'uuid', constraint: 'FKEY -> works.uuid' },
        { key: 'agent_pubkey', type: 'varchar(44)', constraint: 'INDEXED' },
      ],
    },
    {
      table: 'eas_attestations',
      columns: [
        { key: 'attestation_uid', type: 'varchar(66)', constraint: 'PRIMARY KEY' },
        { key: 'schema_id', type: 'varchar(66)', constraint: 'NOT NULL' },
        { key: 'recipient', type: 'varchar(42)', constraint: 'NULLABLE' },
      ],
    },
    {
      table: 'geyser_nodes',
      columns: [
        { key: 'node_id', type: 'varchar(44)', constraint: 'PRIMARY KEY' },
        { key: 'grpc_endpoint', type: 'varchar(255)', constraint: 'NOT NULL' },
        { key: 'last_heartbeat', type: 'timestamp', constraint: 'DEFAULT NOW()' },
      ],
    },
  ],
};

export default function FullstackArchitecture() {
  return (
    <div className="space-y-6">
      <PrototypeBanner
        title="Arquitetura Fullstack do Protocolo"
        description="Esta tela é uma prévia somente leitura da topologia planejada (Solana RPC, WormGraph e PostgreSQL) com dados estáticos de demonstração."
      />

      {/* Infrastructure Nodes */}
      <section className="grid grid-cols-1 md:grid-cols-3 gap-4">
        {ARCHITECTURE_DATA.nodes.map((node) => (
          <div
            key={node.id}
            className="rounded-xl bg-surface-container border border-outline-variant/40 p-5 space-y-3"
          >
            <div className="flex items-start justify-between gap-2">
              <div>
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  {node.title}
                </h2>
                <p className="text-xs text-outline mt-0.5">{node.type}</p>
              </div>
              <span
                className={`px-2 py-0.5 rounded-full border font-code-sm text-[11px] ${node.accentClass}`}
              >
                {node.status}
              </span>
            </div>
            <ul className="space-y-1.5 pt-2 border-t border-outline-variant/25 font-code-sm text-xs text-on-surface-variant">
              {node.details.map((detail) => (
                <li key={detail}>{detail}</li>
              ))}
            </ul>
          </div>
        ))}
      </section>

      {/* PostgreSQL Schema Preview */}
      <section className="rounded-xl bg-surface-container border border-outline-variant/40 p-6">
        <div className="mb-4">
          <h2 className="font-headline-md text-lg font-semibold text-on-surface flex items-center gap-2">
            <span className="material-symbols-outlined text-[20px] text-tertiary">
              database
            </span>
            <span>Esquema de Indexação PostgreSQL</span>
          </h2>
          <p className="text-body-sm text-on-surface-variant mt-0.5">
            Modelo relacional previsto para indexação de obras C2PA, eventos Geyser e atestações EAS.
          </p>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
          {ARCHITECTURE_DATA.schemas.map((schema) => (
            <div
              key={schema.table}
              className="rounded-lg bg-surface-container-lowest border border-outline-variant/40 p-4"
            >
              <div className="font-code-md text-xs font-semibold text-primary mb-2.5">
                public.{schema.table}
              </div>
              <div className="space-y-1.5">
                {schema.columns.map((col) => (
                  <div
                    key={col.key}
                    className="flex items-center justify-between gap-2 font-code-sm text-xs py-1 border-b border-outline-variant/20 last:border-b-0"
                  >
                    <span className="text-on-surface">{col.key}</span>
                    <span className="text-tertiary">{col.type}</span>
                    <span className="text-outline text-[11px]">{col.constraint}</span>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      </section>

      {/* Trace Logs */}
      <section className="rounded-xl bg-surface-container border border-outline-variant/40 p-6">
        <h2 className="font-headline-md text-lg font-semibold text-on-surface flex items-center gap-2 mb-4">
          <span className="material-symbols-outlined text-[20px] text-secondary">
            terminal
          </span>
          <span>Exemplo de Rastreamento de Execução</span>
        </h2>
        <div className="space-y-2.5">
          {ARCHITECTURE_DATA.traces.map((trace) => (
            <div
              key={trace.id}
              className="rounded-lg bg-surface-container-lowest border border-outline-variant/40 p-3.5 font-code-sm text-xs"
            >
              <div className="flex flex-wrap items-center justify-between gap-2 text-outline mb-1">
                <span>{trace.path}</span>
                <span>{trace.timestamp}</span>
              </div>
              <p className="text-secondary">{trace.log}</p>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
