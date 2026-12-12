import { createContext } from 'react';

export type C2paStatus = 'valid' | 'pending';
export type C2paFilter = 'all' | 'valid' | 'pending';

export interface ArkheWork {
  id: string;
  title: string;
  blake3: string;
  mmrLeaf: number;
  mintAddress: string;
  royaltiesUsdc: number;
  hookFeePercent: number;
  c2paStatus: C2paStatus;
  creator: string;
  aiModel: string;
  license: string;
  createdAt: string;
  promptOrSummary: string;
  hashBackend?: string;
  hashTimeMs?: number;
}

export interface RoyaltySplit {
  id: string;
  role: string;
  address: string;
  percentage: number;
  tier: 'primary' | 'secondary' | 'tertiary';
}

export interface MicropaymentRecord {
  id: string;
  agentName: string;
  workId: string;
  workTitle: string;
  protocol: string;
  amountUsdc: number;
  signature: string;
  status: 'Verificado' | 'Concluído' | 'Pendente';
  timestamp: string;
}

export interface WormgraphEvent {
  id: string;
  leafIndex: number;
  source: string;
  action: string;
  latencyLabel: string;
  status: 'Válido' | 'Confirmado' | 'Verificado' | 'Pendente';
  digest: string;
  timestamp: string;
}

export interface NewWorkInput {
  title: string;
  blake3: string;
  aiModel: string;
  license: string;
  hookFeePercent: number;
  promptOrSummary: string;
  hashBackend: string;
  hashTimeMs: number;
}

export interface ArkheWorkspaceState {
  studioName: string;
  works: ArkheWork[];
  royaltySplits: RoyaltySplit[];
  micropayments: MicropaymentRecord[];
  wormgraphEvents: WormgraphEvent[];
  mmrRoot: string;
  currentSlot: number;
}

export interface ArkheWorkspaceContextValue extends ArkheWorkspaceState {
  searchQuery: string;
  setSearchQuery: (query: string) => void;
  c2paFilter: C2paFilter;
  setC2paFilter: (filter: C2paFilter) => void;
  selectedWorkId: string | null;
  selectedWork: ArkheWork | null;
  inspectorOpen: boolean;
  inspectWork: (workId: string) => void;
  closeInspector: () => void;
  registerWork: (input: NewWorkInput) => ArkheWork;
  updateRoyaltySplits: (splits: RoyaltySplit[]) => void;
  recordMicropayment: (workId: string, agentName: string, amountUsdc: number, protocol?: string) => MicropaymentRecord | null;
  triggerMerkleSnapshot: () => WormgraphEvent;
  resetWorkspace: () => void;
}

export const WORKSPACE_STORAGE_KEY = 'arkhe-solana-workspace-v1';

export const INITIAL_WORKSPACE_STATE: ArkheWorkspaceState = {
  studioName: 'Arkhe Studio',
  mmrRoot: '0x7391a82f3c09b0bda7e8d7cf32918bb81734af8903c7320b9e83ca910901e8a9',
  currentSlot: 294029103,
  works: [
    {
      id: 'work-042',
      title: 'Neural Latent Topography #042',
      blake3: '8f4a7b2c91d0e3f5a6b8c4d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d492c1',
      mmrLeaf: 40192,
      mintAddress: 'Arkhe9xQ7mKpL4vR2nB8wZ5yT3cF6hJ1dS9uP42m',
      royaltiesUsdc: 142.8,
      hookFeePercent: 4.2,
      c2paStatus: 'valid',
      creator: 'Arkhe Studio (ed25519)',
      aiModel: 'Anthropic Claude 3.5 Sonnet',
      license: 'CC-BY-NC 4.0 / Arkhe Web3',
      createdAt: '2026-12-10T18:42:09Z',
      promptOrSummary: 'Mapa topográfico latente gerado com restrições geométricas e assinatura C2PA.',
    },
    {
      id: 'work-041',
      title: 'Quantum Entropy Soundscapes',
      blake3: '3c19d4e8b7a2f105c9e8d7b6a5f4e3d2c1b0a9f8e7d6c5b4a3f2e1d0c9b8e704',
      mmrLeaf: 40188,
      mintAddress: 'Arkhe4vN2pQwX9mK7tL5zR8yB3nF6jH1cD4sW99k',
      royaltiesUsdc: 89.4,
      hookFeePercent: 5.0,
      c2paStatus: 'valid',
      creator: 'Arkhe Studio (ed25519)',
      aiModel: 'Midjourney v6 + AudioLDM',
      license: 'CC-BY 4.0 / Token-2022',
      createdAt: '2026-12-09T14:18:30Z',
      promptOrSummary: 'Paisagens sonoras generativas com trilha de proveniência JUMBF e divisão automática.',
    },
    {
      id: 'work-040',
      title: 'Autonomous Agent Prompt Trace',
      blake3: 'a92d6f1c8e4b7a3d5f2e9c8b1a4d7f6e3c2b5a8d9f1e4c7b2a5d8f3e6c9a41b8',
      mmrLeaf: 40175,
      mintAddress: 'Arkhe7mP3kLxW5nQ9vR2tB8yZ4cF6jH1dS9uN12x',
      royaltiesUsdc: 214.15,
      hookFeePercent: 3.5,
      c2paStatus: 'valid',
      creator: 'Arkhe Studio (ed25519)',
      aiModel: 'OpenAI GPT-4o',
      license: 'CC-BY-NC 4.0 / Arkhe Web3',
      createdAt: '2026-12-08T09:55:11Z',
      promptOrSummary: 'Rastro verificável de cadeia de prompts de agente autônomo indexado no WormGraph.',
    },
    {
      id: 'work-039',
      title: 'DeFi Protocol Whitepaper Infographic',
      blake3: '7e05b3a9d1c4f8e2b6a0d4c8f2e6b0a4d8c2f6e0b4a8d2c6f0e4b8a2d6c018f3',
      mmrLeaf: 40164,
      mintAddress: 'Arkhe2tB8yZ4cF6jH1dS9uN12x7mP3kLxW5nQ9vR',
      royaltiesUsdc: 64.0,
      hookFeePercent: 5.0,
      c2paStatus: 'valid',
      creator: 'Arkhe Studio (ed25519)',
      aiModel: 'Anthropic Claude 3.5 Sonnet',
      license: 'MIT / Open Provenance',
      createdAt: '2026-12-07T21:10:44Z',
      promptOrSummary: 'Infográfico técnico de arquitetura de liquidez com manifesto C2PA assinado.',
    },
  ],
  royaltySplits: [
    {
      id: 'split-creator',
      role: 'Criador (Proprietário)',
      address: 'arkhe-studio.sol',
      percentage: 75,
      tier: 'primary',
    },
    {
      id: 'split-dataset',
      role: 'Provedor de Dataset',
      address: 'dataset-dao.sol',
      percentage: 15,
      tier: 'secondary',
    },
    {
      id: 'split-model',
      role: 'Ajuste Fino de Modelo',
      address: 'fine-tune-lab.sol',
      percentage: 8,
      tier: 'secondary',
    },
    {
      id: 'split-protocol',
      role: 'Taxa do Protocolo Arkhe',
      address: 'treasury.arkhe.sol',
      percentage: 2,
      tier: 'tertiary',
    },
  ],
  micropayments: [
    {
      id: 'pay-001',
      agentName: 'agent-gpt4o-indexer',
      workId: 'work-042',
      workTitle: 'Neural Latent Topography #042',
      protocol: 'HTTP x402 → Token-2022',
      amountUsdc: 0.45,
      signature: '5k1Lm9X2...98Qw0p1x',
      status: 'Verificado',
      timestamp: '2026-12-12T10:14:22Z',
    },
    {
      id: 'pay-002',
      agentName: 'claude-research-bot',
      workId: 'work-040',
      workTitle: 'Autonomous Agent Prompt Trace',
      protocol: 'HTTP x402 → Pay.sh Hook',
      amountUsdc: 1.2,
      signature: '3vNp7T4a...44Rt77Za',
      status: 'Verificado',
      timestamp: '2026-12-12T09:51:04Z',
    },
    {
      id: 'pay-003',
      agentName: 'perplexity-rag-node',
      workId: 'work-039',
      workTitle: 'DeFi Protocol Whitepaper Infographic',
      protocol: 'HTTP x402 → Token-2022',
      amountUsdc: 0.15,
      signature: '8xPq2K9c...11Wz99Vb',
      status: 'Concluído',
      timestamp: '2026-12-12T08:33:19Z',
    },
    {
      id: 'pay-004',
      agentName: 'audio-synth-crawler',
      workId: 'work-041',
      workTitle: 'Quantum Entropy Soundscapes',
      protocol: 'HTTP x402 → Pay.sh Hook',
      amountUsdc: 0.8,
      signature: '99Lk5R1d...00Kj11Mm',
      status: 'Verificado',
      timestamp: '2026-12-12T07:45:50Z',
    },
  ],
  wormgraphEvents: [
    {
      id: 'wg-0010',
      leafIndex: 40192,
      source: 'Motor WASM C2PA',
      action: 'Atestação JUMBF Root: Neural Latent Topography #042',
      latencyLabel: '1,24 ms',
      status: 'Válido',
      digest: '8f4a7b2c91d0e3f5a6b8c4d2e1f0a9b8',
      timestamp: '2026-12-12T10:12:04Z',
    },
    {
      id: 'wg-0011',
      leafIndex: 40191,
      source: 'Token-2022 Transfer Hook',
      action: 'Divisão de royalties liquidada para 4 destinatários',
      latencyLabel: '248 ms',
      status: 'Confirmado',
      digest: '3c19d4e8b7a2f105c9e8d7b6a5f4e3d2',
      timestamp: '2026-12-12T09:48:19Z',
    },
    {
      id: 'wg-0012',
      leafIndex: 40190,
      source: 'Espelho EAS Sepolia',
      action: 'Sincronia cross-chain UID 0x902a...f4a7c',
      latencyLabel: '2,10 s',
      status: 'Verificado',
      digest: 'a92d6f1c8e4b7a3d5f2e9c8b1a4d7f6e',
      timestamp: '2026-12-12T09:15:33Z',
    },
    {
      id: 'wg-0013',
      leafIndex: 40189,
      source: 'Relayer WormGraph',
      action: 'Emissão de prova MMR Peak #3',
      latencyLabel: '18,4 ms',
      status: 'Verificado',
      digest: '7e05b3a9d1c4f8e2b6a0d4c8f2e6b0a4',
      timestamp: '2026-12-12T08:40:11Z',
    },
  ],
};

export const ArkheWorkspaceContext = createContext<ArkheWorkspaceContextValue | null>(null);

export function formatShortHash(hex: string): string {
  if (hex.length <= 12) return hex;
  return `${hex.slice(0, 4)}...${hex.slice(-4)}`;
}

export function formatMmrLeaf(leaf: number): string {
  return `#${leaf.toLocaleString('en-US')}`;
}

export function formatUsdc(amount: number): string {
  return `+${amount.toFixed(2)} USDC`;
}

export function buildWorkJsonLd(work: ArkheWork, mmrRoot: string) {
  return {
    '@context': [
      'https://schema.org',
      {
        arkhe: 'https://arkhe.network/ns/provenance/v1#',
        c2pa: 'https://c2pa.org/specifications/v2#',
      },
    ],
    '@type': 'CreativeWork',
    identifier: work.id,
    name: work.title,
    creator: {
      '@type': 'Organization',
      name: work.creator,
    },
    dateCreated: work.createdAt,
    license: work.license,
    description: work.promptOrSummary,
    'arkhe:blake3Digest': work.blake3,
    'arkhe:wormgraphMmrLeaf': work.mmrLeaf,
    'arkhe:wormgraphMmrRoot': mmrRoot,
    'arkhe:solanaToken2022Mint': work.mintAddress,
    'arkhe:royaltyHookFeePercent': work.hookFeePercent,
    'arkhe:royaltiesSettledUsdc': Number(work.royaltiesUsdc.toFixed(2)),
    'c2pa:validationStatus': work.c2paStatus === 'valid' ? 'VALID' : 'PENDING',
    'c2pa:aiModel': work.aiModel,
    'arkhe:mode': 'demo-client-state',
  };
}

export function downloadJsonLdFile(filename: string, payload: unknown): void {
  const json = JSON.stringify(payload, null, 2);
  const blob = new Blob([json], { type: 'application/ld+json;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
  URL.revokeObjectURL(url);
}
