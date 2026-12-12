import PrototypeBanner from '../ui/components/PrototypeBanner';

const WORMGRAPH_DATA = {
  graphBlocks: [
    {
      id: 'block1',
      title: 'Origem do Conteúdo',
      subtitle: 'Dispositivo do Criador',
      icon: 'smartphone',
      accentClass: 'border-outline-variant/50 text-on-surface',
      lines: ['C2PA SDK v1.2', 'Chave Hardware: SEC_EL', 'Assinante: Operador Local'],
    },
    {
      id: 'block2',
      title: 'Ponte WASM',
      subtitle: 'Nó WormGraph',
      icon: 'memory',
      accentClass: 'border-primary/40 text-primary',
      lines: ['Parser JUMBF: OK', 'BLAKE3: e3b0c442...', 'Payload: 4,2 MB'],
    },
    {
      id: 'block3',
      title: 'Liquidação Solana',
      subtitle: 'Programa Verificador Arkhe',
      icon: 'verified',
      accentClass: 'border-secondary/40 text-secondary',
      lines: ['PDA: 9g8P...21Wa', 'Slot: 294029103', 'Taxa: 0.000005 SOL'],
    },
    {
      id: 'block4',
      title: 'Atestação EAS',
      subtitle: 'Sincronia Cross-Chain',
      icon: 'link',
      accentClass: 'border-tertiary/40 text-tertiary',
      lines: ['Rede: Base L2', 'UID: 0x4f...8c', 'Status: Indexado'],
    },
  ],
  inspector: [
    { label: 'Resolução de Entidade', value: 'C2PA Claim #108_9A', highlight: false },
    { label: 'Algoritmo de Resumo', value: 'BLAKE3 (32 bytes)', highlight: false },
    {
      label: 'Hash BLAKE3',
      value: 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
      highlight: true,
    },
    { label: 'Índice MMR WormGraph', value: '849.201', highlight: false },
    { label: 'Programa Solana', value: 'ArkH...vVerify', highlight: false },
    { label: 'Timestamp', value: '2024-10-24T18:42:09Z', highlight: false },
  ],
  transactions: [
    {
      id: '0x00000010',
      source: 'Motor WASM C2PA',
      action: 'Validar raiz JUMBF: urn:c2pa:claim_108',
      time: '1,24 ms',
      status: 'VÁLIDO',
    },
    {
      id: '0x00000011',
      source: 'Solana Devnet RPC',
      action: 'Assinar Tx: 8xPq11...Wz99Vb',
      time: '248 ms',
      status: 'CONFIRMADO',
    },
    {
      id: '0x00000012',
      source: 'EVM Schema Registry',
      action: 'Atestar UID: 0x902a...f4a7c',
      time: '12,4 s',
      status: 'PENDENTE (L1)',
    },
    {
      id: '0x00000013',
      source: 'Relayer Wormhole',
      action: 'Emitir VAA: Hash 4a8b...1c2f',
      time: '2,1 s',
      status: 'VERIFICADO',
    },
  ],
};

export default function ProvenanceWormgraph() {
  return (
    <div className="space-y-6">
      <PrototypeBanner
        title="WormGraph de Proveniência (MMR)"
        description="Prévia somente leitura do grafo cumulativo de proveniência C2PA <> Solana <> EAS. A edição interativa do DAG será habilitada em uma etapa futura."
      />

      {/* Pipeline Stages */}
      <section className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
        {WORMGRAPH_DATA.graphBlocks.map((block) => (
          <div
            key={block.id}
            className="rounded-xl bg-surface-container border border-outline-variant/40 p-5 space-y-3"
          >
            <div className="flex items-center gap-3">
              <div
                className={`w-9 h-9 rounded-lg bg-surface-container-lowest border flex items-center justify-center shrink-0 ${block.accentClass}`}
              >
                <span className="material-symbols-outlined text-[20px]">
                  {block.icon}
                </span>
              </div>
              <div>
                <h2 className="font-headline-sm text-sm font-semibold text-on-surface">
                  {block.title}
                </h2>
                <p className="text-xs text-outline">{block.subtitle}</p>
              </div>
            </div>
            <ul className="space-y-1 pt-2 border-t border-outline-variant/25 font-code-sm text-xs text-on-surface-variant">
              {block.lines.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </div>
        ))}
      </section>

      {/* Inspector + Transactions */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
        <section className="lg:col-span-5 rounded-xl bg-surface-container border border-outline-variant/40 p-6">
          <h2 className="font-headline-md text-lg font-semibold text-on-surface flex items-center gap-2 mb-4">
            <span className="material-symbols-outlined text-[20px] text-primary">
              data_object
            </span>
            <span>Inspetor de Manifesto</span>
          </h2>
          <dl className="space-y-3">
            {WORMGRAPH_DATA.inspector.map((item) => (
              <div
                key={item.label}
                className="rounded-lg bg-surface-container-lowest border border-outline-variant/35 p-3"
              >
                <dt className="text-xs text-outline">{item.label}</dt>
                <dd
                  className={`font-code-sm text-xs mt-1 break-all ${
                    item.highlight ? 'text-tertiary' : 'text-on-surface'
                  }`}
                >
                  {item.value}
                </dd>
              </div>
            ))}
          </dl>
        </section>

        <section className="lg:col-span-7 rounded-xl bg-surface-container border border-outline-variant/40 p-6">
          <h2 className="font-headline-md text-lg font-semibold text-on-surface flex items-center gap-2 mb-4">
            <span className="material-symbols-outlined text-[20px] text-secondary">
              account_tree
            </span>
            <span>Trilha de Verificação (Demonstração)</span>
          </h2>
          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse">
              <thead>
                <tr className="border-b border-outline-variant/40 font-code-sm text-xs text-on-surface-variant">
                  <th className="py-2.5 pr-3">ID</th>
                  <th className="py-2.5 px-3">Origem</th>
                  <th className="py-2.5 px-3">Ação</th>
                  <th className="py-2.5 px-3">Tempo</th>
                  <th className="py-2.5 pl-3 text-right">Status</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-outline-variant/25 font-code-sm text-xs">
                {WORMGRAPH_DATA.transactions.map((tx) => (
                  <tr
                    key={tx.id}
                    className="hover:bg-surface-container-high/40 transition-colors"
                  >
                    <td className="py-3 pr-3 text-outline">{tx.id}</td>
                    <td className="py-3 px-3 text-tertiary whitespace-nowrap">
                      {tx.source}
                    </td>
                    <td className="py-3 px-3 text-on-surface">{tx.action}</td>
                    <td className="py-3 px-3 text-on-surface-variant whitespace-nowrap tabular-nums">
                      {tx.time}
                    </td>
                    <td className="py-3 pl-3 text-right whitespace-nowrap">
                      <span
                        className={`px-2 py-0.5 rounded-full text-[11px] font-medium ${
                          tx.status.includes('PENDENTE')
                            ? 'bg-surface-container-highest text-outline border border-outline-variant/40'
                            : 'bg-secondary/10 text-secondary border border-secondary/30'
                        }`}
                      >
                        {tx.status}
                      </span>
                    </td>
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
