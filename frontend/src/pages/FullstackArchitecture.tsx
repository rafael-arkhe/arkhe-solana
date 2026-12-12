


import { useState, useEffect } from 'react';
import FilterTriggerButton from '../ui/components/FilterTriggerButton';
import { useAppShell } from '../ui/layout/appShellContext';

const mockArchitectureData = {
  user: {
    avatarUrl: 'https://i.pravatar.cc/150?u=alice'
  },
  nodes: [
    {
      id: "node1",
      title: "Solana RPC Node",
      type: "Validation",
      status: "SYNCED",
      color: "border-primary",
      badgeColor: "bg-primary/20 text-primary",
      details: ["Geyser Plugin: Active", "Latency: 14ms"]
    },
    {
      id: "node2",
      title: "WormGraph Sequencer",
      type: "Data Availability",
      status: "ONLINE",
      color: "border-tertiary",
      badgeColor: "bg-tertiary/20 text-tertiary",
      details: ["Throughput: 4.2k TPS", "Storage: IPFS/Arweave"]
    },
    {
      id: "node3",
      title: "EVM Verifier Contract",
      type: "Settlement",
      status: "READY",
      color: "border-secondary",
      badgeColor: "bg-secondary/20 text-secondary",
      details: ["Network: Base L2", "EAS: v0.26"]
    }
  ],
  traces: [
    {
      id: "trace1",
      path: "/usr/local/bin/arkhe-node",
      timestamp: "2024-10-24 10:12:44",
      log: "INFO [main] Starting WormGraph listener on port 8080..."
    },
    {
      id: "trace2",
      path: "/var/log/solana-validator.log",
      timestamp: "2024-10-24 10:12:45",
      log: "DEBUG [rpc] Processed 124 transactions in slot 294029103"
    }
  ],
  pg_works: [
    { key: "UUID", type: "uuid", default: "PRIMARY KEY" },
    { key: "blake3_hash", type: "varchar(64)", default: "UNIQUE" },
    { key: "c2pa_manifest", type: "jsonb", default: "NOT NULL" }
  ],
  pg_events: [
    { key: "event_id", type: "bigserial", default: "PRIMARY KEY" },
    { key: "work_uuid", type: "uuid", default: "FKEY -> works.uuid" },
    { key: "agent_pubkey", type: "varchar(44)", default: "INDEXED" }
  ],
  pg_eas: [
    { key: "attestation_uid", type: "varchar(66)", default: "PRIMARY KEY" },
    { key: "schema_id", type: "varchar(66)", default: "NOT NULL" },
    { key: "recipient", type: "varchar(42)", default: "NULLABLE" }
  ],
  pg_nodes: [
    { key: "node_id", type: "varchar(44)", default: "PRIMARY KEY" },
    { key: "grpc_endpoint", type: "varchar(255)", default: "NOT NULL" },
    { key: "last_heartbeat", type: "timestamp", default: "DEFAULT NOW()" }
  ]
};

export default function FullstackArchitecture() {
  const { setOperatorAvatarUrl } = useAppShell();
  const [data, setData] = useState<typeof mockArchitectureData | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const fetchData = async () => {
      try {
        setLoading(true);
        await new Promise(resolve => setTimeout(resolve, 1000));
        setData(mockArchitectureData);
        setOperatorAvatarUrl(mockArchitectureData.user.avatarUrl);
      } catch (err) {
        setError('Falha ao carregar os dados do painel');
      } finally {
        setLoading(false);
      }
    };
    fetchData();
  }, [setOperatorAvatarUrl]);

  if (loading) {
    return (
      <div className="flex min-h-[60vh] items-center justify-center text-on-surface">
        <div className="animate-spin rounded-full h-32 w-32 border-t-2 border-b-2 border-primary"></div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex min-h-[60vh] items-center justify-center text-error">
        <p className="text-xl font-bold">{error}</p>
      </div>
    );
  }

  if (!data) return null;

  return (

    <>
{/* SUB-HEADER / ACTIONS MATRIX */}
<section className="mb-6 flex flex-col lg:flex-row lg:items-center lg:justify-between gap-4 pb-4 border-b border-outline-variant/20">
<div>
<div className="flex items-center gap-3">
<span className="px-2 py-0.5 rounded bg-primary-container/20 border border-primary/30 text-primary text-label-sm font-label-sm uppercase tracking-wider">
              MATRIZ DE AUTORIDADE // NEXT.JS 15 (AUTH)
            </span>
<span className="text-code-sm font-code-sm text-on-surface-variant">PDA: ark7..90Xw</span>
</div>
<h1 className="text-headline-lg font-headline-lg text-on-surface mt-1 tracking-tight flex items-center gap-3">
            Motor de Atestação e Royalties para Criadores
            <span className="px-2.5 py-0.5 rounded-full bg-secondary/10 border border-secondary/30 text-secondary text-label-sm font-label-sm tracking-wider uppercase flex items-center gap-1.5">
<span className="w-1.5 h-1.5 rounded-full bg-secondary"></span>
              Ingestão Geyser ao Vivo
            </span>
</h1>
</div>
{/* Quick Primary Action Triggers */}
<div className="flex flex-wrap items-center gap-2.5">
<button type="button" className="px-3.5 py-2 rounded bg-surface-container-high border border-outline-variant/40 hover:border-tertiary text-on-surface text-label-md font-label-md uppercase tracking-wider flex items-center gap-2 transition-all duration-150">
<span className="material-symbols-outlined text-tertiary text-base" aria-hidden="true" data-icon="electric_bolt">electric_bolt</span>
<span>Criar Blink de Royalty</span>
</button>
<button type="button" className="px-4 py-2 rounded bg-primary-container text-on-primary-container font-medium text-label-md font-label-md uppercase tracking-wider flex items-center gap-2 shadow-[0_0_20px_-2px_rgba(153,69,255,0.45)] hover:border-tertiary hover:brightness-110 active:scale-[0.98] transition-all duration-150">
<span className="material-symbols-outlined text-base" aria-hidden="true" data-icon="add_circle">add_circle</span>
<span>Registrar Nova Obra</span>
</button>
</div>
</section>
{/* TOP METRIC CARDS (Bento Grid 4 Columns) */}
<section className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4 mb-6">
{/* Metric 1: Obras Atestadas */}
<div className="bg-surface-container-low/85 backdrop-blur-xl border border-outline-variant/30 rounded p-4 relative overflow-hidden shadow-[0_0_20px_-4px_rgba(0,0,0,0.4)]">
<div className="flex justify-between items-start">
<span className="text-label-sm font-label-sm text-on-surface-variant tracking-wider uppercase">Obras Registradas &amp; Hash C2PA</span>
<span className="material-symbols-outlined text-primary text-xl" aria-hidden="true" data-icon="verified_user">verified_user</span>
</div>
<div className="mt-3 flex items-baseline gap-3">
<span className="text-display-lg font-display-lg text-on-surface tracking-tight">1,482</span>
<span className="text-label-sm font-label-sm text-secondary font-medium">+14 este ciclo</span>
</div>
<div className="mt-3 flex items-center justify-between text-code-sm font-code-sm text-on-surface-variant border-t border-outline-variant/20 pt-2">
<span>Manifestos WASM v2.1</span>
<span className="text-on-surface-variant font-medium">100% C2PA Válido</span>
</div>
<div className="absolute -right-6 -bottom-6 w-24 h-24 bg-primary-container/10 rounded-full blur-2xl pointer-events-none"></div>
</div>
{/* Metric 2: Volume de Royalties USDC via Token-2022 Transfer Hooks */}
<div className="bg-surface-container-low/85 backdrop-blur-xl border border-outline-variant/30 rounded p-4 relative overflow-hidden shadow-[0_0_20px_-4px_rgba(0,0,0,0.4)]">
<div className="flex justify-between items-start">
<span className="text-label-sm font-label-sm text-on-surface-variant tracking-wider uppercase">Royalties Token-2022 (USDC)</span>
<span className="material-symbols-outlined text-secondary text-xl" aria-hidden="true" data-icon="currency_exchange">currency_exchange</span>
</div>
<div className="mt-3 flex items-baseline gap-2">
<span className="text-display-lg font-display-lg text-secondary tracking-tight">$84,290.40</span>
<span className="text-code-sm font-code-sm text-on-surface-variant">USDC</span>
</div>
<div className="mt-3 flex items-center justify-between text-code-sm font-code-sm text-on-surface-variant border-t border-outline-variant/20 pt-2">
<span>Transfer Hook: <code className="text-primary">hook_91a0..</code></span>
<span className="text-secondary font-medium">Liquidação Instantânea por Época</span>
</div>
<div className="absolute -right-6 -bottom-6 w-24 h-24 bg-secondary/10 rounded-full blur-2xl pointer-events-none"></div>
</div>
{/* Metric 3: Yellowstone Geyser Streams */}
<div className="bg-surface-container-low/85 backdrop-blur-xl border border-outline-variant/30 rounded p-4 relative overflow-hidden shadow-[0_0_20px_-4px_rgba(0,0,0,0.4)]">
<div className="flex justify-between items-start">
<span className="text-label-sm font-label-sm text-on-surface-variant tracking-wider uppercase">Ingestão Yellowstone Geyser</span>
<div className="flex items-center gap-1">
<span className="w-2 h-2 rounded-full bg-secondary animate-pulse"></span>
<span className="text-[10px] font-code-sm text-secondary uppercase">gRPC OK</span>
</div>
</div>
<div className="mt-3 flex items-baseline gap-2">
<span className="text-display-lg font-display-lg text-tertiary tracking-tight">4.2k</span>
<span className="text-code-sm font-code-sm text-on-surface-variant">eventos/s</span>
</div>
<div className="mt-3 flex items-center justify-between text-code-sm font-code-sm text-on-surface-variant border-t border-outline-variant/20 pt-2">
<span>Latência Sub-slot</span>
<span className="text-tertiary font-code-sm">18,4ms média</span>
</div>
<div className="absolute -right-6 -bottom-6 w-24 h-24 bg-tertiary/10 rounded-full blur-2xl pointer-events-none"></div>
</div>
{/* Metric 4: EAS Ethereum Dual-Attestations */}
<div className="bg-surface-container-low/85 backdrop-blur-xl border border-outline-variant/30 rounded p-4 relative overflow-hidden shadow-[0_0_20px_-4px_rgba(0,0,0,0.4)]">
<div className="flex justify-between items-start">
<span className="text-label-sm font-label-sm text-on-surface-variant tracking-wider uppercase">Atestação Cross-Chain EAS</span>
<span className="material-symbols-outlined text-on-surface-variant text-xl" aria-hidden="true" data-icon="link_2">stethoscope_arrow</span>
</div>
<div className="mt-3 flex items-baseline gap-2">
<span className="text-display-lg font-display-lg text-on-surface tracking-tight">892</span>
<span className="text-code-sm font-code-sm text-on-surface-variant">schema UID</span>
</div>
<div className="mt-3 flex items-center justify-between text-code-sm font-code-sm text-on-surface-variant border-t border-outline-variant/20 pt-2">
<span>Ethereum Sepolia / Base</span>
<span className="text-secondary font-medium">Sincronia Dual-Merkle</span>
</div>
<div className="absolute -right-6 -bottom-6 w-24 h-24 bg-surface-container-highest/40 rounded-full blur-2xl pointer-events-none"></div>
</div>
</section>
{/* DUAL COLUMN WORKSPACE: RECENT WORKS & MMR GRAPH */}
<div className="grid grid-cols-1 xl:grid-cols-12 gap-6 mb-6">
{/* LEFT 8 COLS: Recent Works with C2PA Badges & BLAKE3 Hashes */}
<div className="xl:col-span-8 bg-surface-container-low/90 backdrop-blur-xl border border-outline-variant/30 rounded p-5 flex flex-col justify-between">
<div>
<div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pb-3 border-b border-outline-variant/20 mb-4">
<div>
<h2 className="text-headline-md font-headline-md text-on-surface flex items-center gap-2">
<span className="material-symbols-outlined text-tertiary text-lg" aria-hidden="true" data-icon="grid_view">grid_view</span>
                  Registro de Obras C2PA &amp; Licenças On-Chain
                </h2>
<p className="text-body-sm font-body-sm text-on-surface-variant">Manifestos criptográficos com BLAKE3 e ganchos de transferência Token-2022</p>
</div>
<div className="flex flex-wrap items-center gap-2">
<span className="text-code-sm font-code-sm text-on-surface-variant">Filtro:</span>
<span className="px-2 py-0.5 rounded bg-surface-container-high border border-outline-variant/30 text-code-sm font-code-sm text-on-surface">Todos (1,482)</span>
<FilterTriggerButton />
</div>
</div>
{/* Bento Mini Grid of Works */}
<div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
{/* Work Card 1 */}
<div className="p-3.5 rounded bg-surface-container/70 border border-outline-variant/25 hover:border-tertiary/40 transition-all group">
<div className="flex items-start justify-between gap-2 mb-2">
<div className="flex items-center gap-2">
<span className="w-2 h-2 rounded-full bg-secondary-fixed"></span>
<h3 className="text-headline-sm font-headline-sm text-on-surface group-hover:text-tertiary transition-colors">Neural Latent Topography #042</h3>
</div>
<span className="px-1.5 py-0.5 rounded bg-secondary/10 border border-secondary/30 text-secondary text-label-sm font-label-sm uppercase">C2PA VÁLIDO</span>
</div>
<p className="text-code-sm font-code-sm text-on-surface-variant truncate mb-2.5">
                  BLAKE3: <span className="text-on-surface-variant">e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855</span>
</p>
<div className="grid grid-cols-2 gap-2 text-code-sm font-code-sm bg-surface-container-lowest/80 p-2 rounded border border-outline-variant/20 mb-3">
<div>
<span className="text-on-surface-variant block text-[10px]">SPL TOKEN-2022 MINT</span>
<span className="text-primary font-medium">9g8P...21Wa</span>
</div>
<div>
<span className="text-on-surface-variant block text-[10px]">HOOK FEE LIQUIDADA</span>
<span className="text-secondary font-medium">4.20% ($124.80)</span>
</div>
</div>
<div className="flex items-center justify-between pt-2 border-t border-outline-variant/15 text-code-sm font-code-sm">
<span className="text-on-surface-variant">WormGraph MMR: #40,192</span>
<div className="flex items-center gap-2">
<a className="text-tertiary hover:underline flex items-center gap-0.5" href="#view">
<span>Inspecionar</span>
<span className="material-symbols-outlined text-xs" aria-hidden="true" data-icon="arrow_outward">arrow_outward</span>
</a>
</div>
</div>
</div>
{/* Work Card 2 */}
<div className="p-3.5 rounded bg-surface-container/70 border border-outline-variant/25 hover:border-tertiary/40 transition-all group">
<div className="flex items-start justify-between gap-2 mb-2">
<div className="flex items-center gap-2">
<span className="w-2 h-2 rounded-full bg-secondary-fixed"></span>
<h3 className="text-headline-sm font-headline-sm text-on-surface group-hover:text-tertiary transition-colors">Quantum Entropy Soundscapes</h3>
</div>
<span className="px-1.5 py-0.5 rounded bg-secondary/10 border border-secondary/30 text-secondary text-label-sm font-label-sm uppercase">C2PA VÁLIDO</span>
</div>
<p className="text-code-sm font-code-sm text-on-surface-variant truncate mb-2.5">
                  BLAKE3: <span className="text-on-surface-variant">5d41402abc4b2a76b9719d911017c592b04f7b4e99f018e69888ff5cb86b7bf4</span>
</p>
<div className="grid grid-cols-2 gap-2 text-code-sm font-code-sm bg-surface-container-lowest/80 p-2 rounded border border-outline-variant/20 mb-3">
<div>
<span className="text-on-surface-variant block text-[10px]">SPL TOKEN-2022 MINT</span>
<span className="text-primary font-medium">B3v1...78Kc</span>
</div>
<div>
<span className="text-on-surface-variant block text-[10px]">HOOK FEE LIQUIDADA</span>
<span className="text-secondary font-medium">5.00% ($310.50)</span>
</div>
</div>
<div className="flex items-center justify-between pt-2 border-t border-outline-variant/15 text-code-sm font-code-sm">
<span className="text-on-surface-variant">WormGraph MMR: #40,191</span>
<div className="flex items-center gap-2">
<a className="text-tertiary hover:underline flex items-center gap-0.5" href="#view">
<span>Inspecionar</span>
<span className="material-symbols-outlined text-xs" aria-hidden="true" data-icon="arrow_outward">arrow_outward</span>
</a>
</div>
</div>
</div>
{/* Work Card 3 */}
<div className="p-3.5 rounded bg-surface-container/70 border border-outline-variant/25 hover:border-tertiary/40 transition-all group">
<div className="flex items-start justify-between gap-2 mb-2">
<div className="flex items-center gap-2">
<span className="w-2 h-2 rounded-full bg-secondary-fixed"></span>
<h3 className="text-headline-sm font-headline-sm text-on-surface group-hover:text-tertiary transition-colors">Autonomous Agent Prompt Trace</h3>
</div>
<span className="px-1.5 py-0.5 rounded bg-secondary/10 border border-secondary/30 text-secondary text-label-sm font-label-sm uppercase">C2PA VÁLIDO</span>
</div>
<p className="text-code-sm font-code-sm text-on-surface-variant truncate mb-2.5">
                  BLAKE3: <span className="text-on-surface-variant">7f83b1657ff1fc53b92dc18148a1d65dfc2d4b1fa3d677284addd200126d9069</span>
</p>
<div className="grid grid-cols-2 gap-2 text-code-sm font-code-sm bg-surface-container-lowest/80 p-2 rounded border border-outline-variant/20 mb-3">
<div>
<span className="text-on-surface-variant block text-[10px]">SPL TOKEN-2022 MINT</span>
<span className="text-primary font-medium">4mKp...99Zp</span>
</div>
<div>
<span className="text-on-surface-variant block text-[10px]">HOOK FEE LIQUIDADA</span>
<span className="text-secondary font-medium">3.50% ($88.20)</span>
</div>
</div>
<div className="flex items-center justify-between pt-2 border-t border-outline-variant/15 text-code-sm font-code-sm">
<span className="text-on-surface-variant">WormGraph MMR: #40,188</span>
<div className="flex items-center gap-2">
<a className="text-tertiary hover:underline flex items-center gap-0.5" href="#view">
<span>Inspecionar</span>
<span className="material-symbols-outlined text-xs" aria-hidden="true" data-icon="arrow_outward">arrow_outward</span>
</a>
</div>
</div>
</div>
{/* Work Card 4 */}
<div className="p-3.5 rounded bg-surface-container/70 border border-outline-variant/25 hover:border-tertiary/40 transition-all group">
<div className="flex items-start justify-between gap-2 mb-2">
<div className="flex items-center gap-2">
<span className="w-2 h-2 rounded-full bg-secondary-fixed"></span>
<h3 className="text-headline-sm font-headline-sm text-on-surface group-hover:text-tertiary transition-colors">DeFi Protocol Whitepaper Infographic</h3>
</div>
<span className="px-1.5 py-0.5 rounded bg-secondary/10 border border-secondary/30 text-secondary text-label-sm font-label-sm uppercase">C2PA VÁLIDO</span>
</div>
<p className="text-code-sm font-code-sm text-on-surface-variant truncate mb-2.5">
                  BLAKE3: <span className="text-on-surface-variant">ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb</span>
</p>
<div className="grid grid-cols-2 gap-2 text-code-sm font-code-sm bg-surface-container-lowest/80 p-2 rounded border border-outline-variant/20 mb-3">
<div>
<span className="text-on-surface-variant block text-[10px]">SPL TOKEN-2022 MINT</span>
<span className="text-primary font-medium">89aT...12Bx</span>
</div>
<div>
<span className="text-on-surface-variant block text-[10px]">HOOK FEE LIQUIDADA</span>
<span className="text-secondary font-medium">5.00% ($42.00)</span>
</div>
</div>
<div className="flex items-center justify-between pt-2 border-t border-outline-variant/15 text-code-sm font-code-sm">
<span className="text-on-surface-variant">WormGraph MMR: #40,185</span>
<div className="flex items-center gap-2">
<a className="text-tertiary hover:underline flex items-center gap-0.5" href="#view">
<span>Inspecionar</span>
<span className="material-symbols-outlined text-xs" aria-hidden="true" data-icon="arrow_outward">arrow_outward</span>
</a>
</div>
</div>
</div>
</div>
</div>
{/* Bottom Micro-Bar for Works */}
<div className="mt-4 pt-3 border-t border-outline-variant/20 flex flex-col sm:flex-row sm:items-center justify-between text-code-sm font-code-sm text-on-surface-variant gap-2">
<span>Mostrando 4 de 1,482 manifestos indexados via WASM Kernel</span>
<div className="flex items-center gap-3">
<button type="button" className="text-primary hover:underline flex items-center gap-1">
<span>Baixar Relatório de Proveniência (JSON-LD)</span>
<span className="material-symbols-outlined text-xs" aria-hidden="true" data-icon="download">download</span>
</button>
</div>
</div>
</div>
{/* RIGHT 4 COLS: WormGraph MMR (Merkle Mountain Range) Root Visualizer */}
<div className="xl:col-span-4 bg-surface-container-low/90 backdrop-blur-xl border border-outline-variant/30 rounded p-5 flex flex-col justify-between">
<div>
<div className="flex items-center justify-between pb-3 border-b border-outline-variant/20 mb-4">
<div>
<h2 className="text-headline-md font-headline-md text-on-surface flex items-center gap-2">
<span className="material-symbols-outlined text-secondary text-lg" aria-hidden="true" data-icon="device_hub">device_hub</span>
                  Raízes MMR WormGraph
                </h2>
<p className="text-body-sm font-body-sm text-on-surface-variant">Atestação cumulativa Solana &lt;&gt; Ethereum</p>
</div>
<span className="px-2 py-0.5 rounded bg-surface-container-high text-tertiary text-code-sm font-code-sm">PEAK #3</span>
</div>
{/* Visual Graph Tree Simulation */}
<div className="bg-surface-container-lowest p-3.5 rounded border border-outline-variant/30 mb-4 font-code-sm text-code-sm">
<div className="flex items-center justify-between mb-2">
<span className="text-on-surface-variant uppercase text-[10px]">RAIZ CANÔNICA MMR ATUAL</span>
<span className="text-secondary font-medium">SLOT 294,029,103</span>
</div>
<div className="bg-surface-container-high p-2 rounded border border-tertiary/30 text-tertiary break-all select-all font-mono text-xs shadow-[0_0_12px_rgba(0,219,233,0.15)]">
                0x7391a82f3c09b0bda7e8d7cf32918bb81734af8903c7320b9e83ca910901e8a9
              </div>
{/* Interactive Node DAG Visual Representation */}
<div className="mt-4 pt-3 border-t border-outline-variant/20 space-y-2.5">
<div className="flex items-center justify-between text-on-surface">
<div className="flex items-center gap-2">
<span className="w-2.5 h-2.5 rounded-full bg-primary-container"></span>
<span className="font-medium">Folha #40192 (Atestação PDA)</span>
</div>
<span className="text-on-surface-variant text-[11px]">Finalizada</span>
</div>
<div className="ml-3 pl-3 border-l border-primary/40 space-y-2 text-on-surface-variant">
<div className="flex items-center justify-between">
<span>↳ Folha #40191 (Divisão Hook de Royalties)</span>
<span className="text-secondary">OK</span>
</div>
<div className="flex items-center justify-between">
<span>↳ Folha #40190 (Espelho EAS Sepolia)</span>
<span className="text-secondary">OK</span>
</div>
</div>
</div>
</div>
{/* EAS Cross-Chain Schema Proof Box */}
<div className="p-3 rounded bg-surface-container-high/60 border border-outline-variant/30 text-code-sm font-code-sm">
<div className="flex justify-between items-center text-on-surface-variant mb-1">
<span>UID DE ATESTAÇÃO EAS ETHEREUM</span>
<span className="text-tertiary">Schema: 0x8a1...</span>
</div>
<p className="text-on-surface truncate">0xb8391740927eacdf9281726a8c7921bbcf1092a18274a98127391bfa982a</p>
<div className="mt-2 flex items-center justify-between pt-2 border-t border-outline-variant/20 text-on-surface-variant">
<span>Sincronia Stream Geyser Solana:</span>
<span className="text-secondary font-medium">Zero-Drift Verificado</span>
</div>
</div>
</div>
<div className="mt-4">
<button type="button" className="w-full py-2 px-3 rounded bg-surface-container-high border border-outline-variant/40 hover:border-tertiary text-on-surface text-label-md font-label-md uppercase tracking-wider flex items-center justify-center gap-2 transition-all">
<span className="material-symbols-outlined text-sm text-secondary" aria-hidden="true" data-icon="commit">commit</span>
<span>Forçar Snapshot Merkle na Epoch</span>
</button>
</div>
</div>
</div>
{/* BOTTOM ROW: HISTÓRICO DE MICROPAGAMENTOS X402 (AGENTES IA) & TELEMETRIA TOKEN-2022 */}
<section className="bg-surface-container-low/90 backdrop-blur-xl border border-outline-variant/30 rounded p-5 mb-6">
<div className="flex flex-col sm:flex-row sm:items-center justify-between pb-3 border-b border-outline-variant/20 mb-4 gap-2">
<div>
<div className="flex items-center gap-2">
<h2 className="text-headline-md font-headline-md text-on-surface flex items-center gap-2">
<span className="material-symbols-outlined text-secondary text-lg" aria-hidden="true" data-icon="payments">payments</span>
                Histórico de Micropagamentos HTTP x402 de Agentes de IA (Pay.sh Rails)
              </h2>
<span className="px-2 py-0.5 rounded bg-primary-container/20 text-primary text-label-sm font-label-sm uppercase">TOKEN-2022 HOOK</span>
</div>
<p className="text-body-sm font-body-sm text-on-surface-variant">Cobrança e liquidação em milissegundos via streaming para inferência de modelos e uso de obras</p>
</div>
<div className="flex items-center gap-2">
<button type="button" className="px-3 py-1 rounded bg-surface-container border border-outline-variant/30 text-code-sm font-code-sm text-on-surface hover:border-tertiary transition-colors flex items-center gap-1.5">
<span className="material-symbols-outlined text-xs" aria-hidden="true" data-icon="sync">sync</span>
<span>Ingestão ao Vivo</span>
</button>
</div>
</div>
{/* Spec Data Table */}
<div className="overflow-x-auto">
<table className="w-full text-left font-code-sm text-code-sm">
<thead>
<tr className="border-b border-outline-variant/30 text-on-surface-variant uppercase font-label-md text-label-md">
<th className="py-2.5 px-3">Agente / Client ID</th>
<th className="py-2.5 px-3">Obra Solicitada (BLAKE3 Digest)</th>
<th className="py-2.5 px-3">Cabeçalho de Protocolo</th>
<th className="py-2.5 px-3">Valor Liquidado</th>
<th className="py-2.5 px-3">Assinatura Solana</th>
<th className="py-2.5 px-3 text-right">Status</th>
</tr>
</thead>
<tbody className="divide-y divide-outline-variant/15 text-on-surface">
{/* Row 1 */}
<tr className="hover:bg-surface-container transition-colors group">
<td className="py-2.5 px-3 flex items-center gap-2">
<span className="w-1.5 h-1.5 rounded-full bg-secondary"></span>
<span className="font-medium text-tertiary">Agent-Anthropic-Claude-3.5-v2</span>
</td>
<td className="py-2.5 px-3 text-on-surface-variant">e3b0c442... [Neural Latent #042]</td>
<td className="py-2.5 px-3">
<span className="px-1.5 py-0.5 rounded bg-surface-container-highest text-[10px] text-on-surface-variant">HTTP 402 → Token-2022</span>
</td>
<td className="py-2.5 px-3 font-semibold text-secondary">0.024 USDC</td>
<td className="py-2.5 px-3 text-primary truncate max-w-[140px]">5k1L...98Qw0p1x</td>
<td className="py-2.5 px-3 text-right">
<span className="px-2 py-0.5 rounded bg-secondary/15 text-secondary text-label-sm font-label-sm">CONFIRMADO</span>
</td>
</tr>
{/* Row 2 */}
<tr className="hover:bg-surface-container transition-colors group">
<td className="py-2.5 px-3 flex items-center gap-2">
<span className="w-1.5 h-1.5 rounded-full bg-secondary"></span>
<span className="font-medium text-tertiary">Agent-OpenAI-GPT4o-Autonomous</span>
</td>
<td className="py-2.5 px-3 text-on-surface-variant">5d41402a... [Quantum Soundscapes]</td>
<td className="py-2.5 px-3">
<span className="px-1.5 py-0.5 rounded bg-surface-container-highest text-[10px] text-on-surface-variant">HTTP 402 → Pay.sh Hook</span>
</td>
<td className="py-2.5 px-3 font-semibold text-secondary">0.150 USDC</td>
<td className="py-2.5 px-3 text-primary truncate max-w-[140px]">3vNp...44Rt77Za</td>
<td className="py-2.5 px-3 text-right">
<span className="px-2 py-0.5 rounded bg-secondary/15 text-secondary text-label-sm font-label-sm">CONFIRMADO</span>
</td>
</tr>
{/* Row 3 */}
<tr className="hover:bg-surface-container transition-colors group">
<td className="py-2.5 px-3 flex items-center gap-2">
<span className="w-1.5 h-1.5 rounded-full bg-secondary"></span>
<span className="font-medium text-tertiary">Agent-Mistral-Large-Crawler</span>
</td>
<td className="py-2.5 px-3 text-on-surface-variant">7f83b165... [Prompt Trace Engine]</td>
<td className="py-2.5 px-3">
<span className="px-1.5 py-0.5 rounded bg-surface-container-highest text-[10px] text-on-surface-variant">HTTP 402 → Token-2022</span>
</td>
<td className="py-2.5 px-3 font-semibold text-secondary">0.008 USDC</td>
<td className="py-2.5 px-3 text-primary truncate max-w-[140px]">8xPq...11Wz99Vb</td>
<td className="py-2.5 px-3 text-right">
<span className="px-2 py-0.5 rounded bg-secondary/15 text-secondary text-label-sm font-label-sm">CONFIRMADO</span>
</td>
</tr>
{/* Row 4 */}
<tr className="hover:bg-surface-container transition-colors group">
<td className="py-2.5 px-3 flex items-center gap-2">
<span className="w-1.5 h-1.5 rounded-full bg-secondary"></span>
<span className="font-medium text-tertiary">Autonomous-Synthesizer-Bot-09</span>
</td>
<td className="py-2.5 px-3 text-on-surface-variant">ca978112... [DeFi Infographic]</td>
<td className="py-2.5 px-3">
<span className="px-1.5 py-0.5 rounded bg-surface-container-highest text-[10px] text-on-surface-variant">HTTP 402 → Pay.sh Hook</span>
</td>
<td className="py-2.5 px-3 font-semibold text-secondary">0.050 USDC</td>
<td className="py-2.5 px-3 text-primary truncate max-w-[140px]">99Lk...00Kj11Mm</td>
<td className="py-2.5 px-3 text-right">
<span className="px-2 py-0.5 rounded bg-secondary/15 text-secondary text-label-sm font-label-sm">CONFIRMADO</span>
</td>
</tr>
</tbody>
</table>
</div>
</section>
    </>
  )
}
