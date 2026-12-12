export interface RegisteredWork {
  id: string;
  title: string;
  category: string;
  blake3Hash: string;
  status: 'C2PA Válido' | 'Local C2PA';
  royaltiesUsdc: string;
  model?: string;
  license?: string;
  createdAt?: string;
}

const STORAGE_KEY = 'arkhe.solana.localWorks.v1';

export const SEED_WORKS: RegisteredWork[] = [
  {
    id: 'work-042',
    title: 'Neural Latent Topography #042',
    category: 'Imagem Generativa • PNG',
    blake3Hash: '7f9c2a41b8d09e6c13f7a4e921b5c08a3d6e12f490b7c2d8a1e5f304b284e1b0',
    status: 'C2PA Válido',
    royaltiesUsdc: '1.420,50',
  },
  {
    id: 'work-qs',
    title: 'Quantum Entropy Soundscapes',
    category: 'Áudio Espacial • WAV',
    blake3Hash: '3d81e409c2b57a1f84e3d6b092c1f7a5e8d4b306c9f2a1e7d5b8c043a619c4a7',
    status: 'C2PA Válido',
    royaltiesUsdc: '890,00',
  },
  {
    id: 'work-trace',
    title: 'Autonomous Agent Prompt Trace',
    category: 'Log Verificável • JSON',
    blake3Hash: 'a409f172d8c3e5b160a9f4c287e1d3b5a608c4f9e2d1b7a3c5f809e41262d3e8',
    status: 'C2PA Válido',
    royaltiesUsdc: '315,75',
  },
  {
    id: 'work-defi',
    title: 'DeFi Protocol Whitepaper Infographic',
    category: 'Diagrama Vetorial • SVG',
    blake3Hash: '91b6c048e7a2d5f319c8b4e062a7d1f5c3e9b804a6d2f7c1e5b308a94755f2d9',
    status: 'C2PA Válido',
    royaltiesUsdc: '2.104,20',
  },
];

export function formatShortHash(hash: string): string {
  if (hash.length <= 16) {
    return hash;
  }
  return `${hash.slice(0, 6)}...${hash.slice(-6)}`;
}

export function loadLocalWorks(): RegisteredWork[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return SEED_WORKS;
    }
    const parsed = JSON.parse(raw) as RegisteredWork[];
    if (!Array.isArray(parsed) || parsed.length === 0) {
      return SEED_WORKS;
    }
    return parsed;
  } catch {
    return SEED_WORKS;
  }
}

export function saveLocalWork(work: RegisteredWork): RegisteredWork[] {
  const existing = loadLocalWorks();
  const next = [work, ...existing.filter((item) => item.id !== work.id)];
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage quota errors in private browsing modes
  }
  return next;
}
