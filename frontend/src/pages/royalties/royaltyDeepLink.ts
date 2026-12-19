import { PublicKey } from '@solana/web3.js';
import type { SolanaNetworkId } from '../../solana/config';

export type RoyaltyDeepLinkCluster = SolanaNetworkId;

export const DEFAULT_ROYALTY_AMOUNT_SOL = '0.05';
export const MAX_ROYALTY_AMOUNT_SOL = 1_000_000_000;
export const MAX_ROYALTY_MEMO_LENGTH = 160;
export const SOLANA_ACTION_SCHEME = 'solana-action:';

const VALID_CLUSTERS: ReadonlySet<RoyaltyDeepLinkCluster> = new Set([
  'devnet',
  'localnet',
  'custom',
]);
const BASE58_PUBKEY_RE = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const POSITIVE_SOL_DECIMAL_RE = /^\d+(?:\.\d{1,9})?$/;
const RECORD_HASH_HEX_RE = /^[0-9a-f]{64}$/;
const LAMPORTS_SCALE = 1_000_000_000;

export interface RoyaltyDeepLinkParams {
  recipient: string;
  amount: string;
  memo?: string | null;
  cluster?: RoyaltyDeepLinkCluster | null;
  recordHash?: string | null;
}

export interface ValidatedRoyaltyDeepLink {
  recipient: string;
  amount: string;
  memo: string | null;
  cluster: RoyaltyDeepLinkCluster;
  recordHash: string | null;
}

export type RoyaltyDeepLinkParseResult =
  | { status: 'absent' }
  | { status: 'valid'; data: ValidatedRoyaltyDeepLink }
  | { status: 'invalid'; error: string };

export interface BuildRoyaltyDeepLinkOptions {
  origin?: string;
  pathname?: string;
  relative?: boolean;
}

type ValidationResult<T> = { ok: true; value: T } | { ok: false; error: string };

export function sanitizeRoyaltyMemo(raw?: string | null): string | null {
  if (typeof raw !== 'string') {
    return null;
  }
  let cleaned = '';
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      cleaned += ' ';
      continue;
    }
    const ch = raw[i];
    if (ch === '<' || ch === '>') {
      continue;
    }
    cleaned += ch;
  }
  const normalized = cleaned.replace(/\s+/g, ' ').trim();
  if (!normalized) {
    return null;
  }
  return normalized.slice(0, MAX_ROYALTY_MEMO_LENGTH);
}

function validateRecipient(raw: string | null | undefined): ValidationResult<string> {
  const trimmed = (raw ?? '').trim();
  if (!trimmed || !BASE58_PUBKEY_RE.test(trimmed)) {
    return {
      ok: false,
      error: 'Endereço Solana do destinatário inválido no link de liquidação.',
    };
  }
  try {
    const pubkey = new PublicKey(trimmed);
    return { ok: true, value: pubkey.toBase58() };
  } catch {
    return {
      ok: false,
      error: 'Endereço Solana do destinatário inválido no link de liquidação.',
    };
  }
}

function validateAmount(raw: string | null | undefined): ValidationResult<string> {
  const trimmed = (raw ?? '').trim();
  if (!trimmed || !POSITIVE_SOL_DECIMAL_RE.test(trimmed)) {
    return {
      ok: false,
      error: 'Valor em SOL inválido no link de liquidação. Informe um montante positivo finito.',
    };
  }
  const numeric = Number(trimmed);
  if (!Number.isFinite(numeric) || numeric <= 0 || numeric > MAX_ROYALTY_AMOUNT_SOL) {
    return {
      ok: false,
      error: 'Valor em SOL inválido no link de liquidação. Informe um montante positivo finito.',
    };
  }
  const lamports = Math.round(numeric * LAMPORTS_SCALE);
  if (!Number.isFinite(lamports) || lamports <= 0) {
    return {
      ok: false,
      error: 'Valor em SOL abaixo de 1 lamport no link de liquidação.',
    };
  }
  const [rawInt, rawFrac] = trimmed.split('.');
  const normalizedInt = rawInt.replace(/^0+(?=\d)/, '');
  const normalized = rawFrac !== undefined ? `${normalizedInt}.${rawFrac}` : normalizedInt;
  return { ok: true, value: normalized };
}

function validateCluster(raw: string | null | undefined): ValidationResult<RoyaltyDeepLinkCluster> {
  if (raw === undefined || raw === null || raw.trim() === '') {
    return { ok: true, value: 'devnet' };
  }
  const normalized = raw.trim().toLowerCase() as RoyaltyDeepLinkCluster;
  if (!VALID_CLUSTERS.has(normalized)) {
    return {
      ok: false,
      error:
        'Cluster Solana não suportado no link de liquidação. Utilize devnet, localnet ou custom.',
    };
  }
  return { ok: true, value: normalized };
}

function validateRecordHash(raw: string | null | undefined): ValidationResult<string | null> {
  if (raw === undefined || raw === null || raw.trim() === '') {
    return { ok: true, value: null };
  }
  const normalized = raw.trim().replace(/^0x/i, '').toLowerCase();
  if (!RECORD_HASH_HEX_RE.test(normalized)) {
    return {
      ok: false,
      error:
        'Identificador BLAKE3 da obra inválido no link de liquidação (esperado 64 caracteres hexadecimais).',
    };
  }
  return { ok: true, value: normalized };
}

export function validateRoyaltyDeepLinkParams(
  params: RoyaltyDeepLinkParams,
): ValidationResult<ValidatedRoyaltyDeepLink> {
  const recipientRes = validateRecipient(params.recipient);
  if (!recipientRes.ok) {
    return recipientRes;
  }

  const amountRes = validateAmount(params.amount);
  if (!amountRes.ok) {
    return amountRes;
  }

  const clusterRes = validateCluster(params.cluster);
  if (!clusterRes.ok) {
    return clusterRes;
  }

  const recordHashRes = validateRecordHash(params.recordHash);
  if (!recordHashRes.ok) {
    return recordHashRes;
  }

  return {
    ok: true,
    value: {
      recipient: recipientRes.value,
      amount: amountRes.value,
      memo: sanitizeRoyaltyMemo(params.memo),
      cluster: clusterRes.value,
      recordHash: recordHashRes.value,
    },
  };
}

function resolveDefaultOrigin(): string {
  if (typeof window !== 'undefined' && window.location?.origin) {
    return window.location.origin;
  }
  return 'https://arkhe.app';
}

export function buildRoyaltyDeepLink(
  params: RoyaltyDeepLinkParams,
  options: BuildRoyaltyDeepLinkOptions = {},
): string {
  const validated = validateRoyaltyDeepLinkParams(params);
  if (!validated.ok) {
    throw new Error(validated.error);
  }

  const searchParams = new URLSearchParams();
  searchParams.set('recipient', validated.value.recipient);
  searchParams.set('amount', validated.value.amount);
  searchParams.set('cluster', validated.value.cluster);
  if (validated.value.memo) {
    searchParams.set('memo', validated.value.memo);
  }
  if (validated.value.recordHash) {
    searchParams.set('recordHash', validated.value.recordHash);
  }

  const pathname = options.pathname ?? '/royalties';
  const relativeUrl = `${pathname}?${searchParams.toString()}`;
  if (options.relative) {
    return relativeUrl;
  }

  const origin = (options.origin ?? resolveDefaultOrigin()).replace(/\/+$/, '');
  return `${origin}${relativeUrl}`;
}

export function buildSolanaBlinkUrl(
  params: RoyaltyDeepLinkParams,
  options: Omit<BuildRoyaltyDeepLinkOptions, 'relative'> = {},
): string {
  const deepLinkUrl = buildRoyaltyDeepLink(params, { ...options, relative: false });
  return `${SOLANA_ACTION_SCHEME}${deepLinkUrl}`;
}

function extractSearchParams(input: string): URLSearchParams | null {
  const trimmed = input.trim();
  if (!trimmed) {
    return new URLSearchParams();
  }

  if (trimmed.toLowerCase().startsWith(SOLANA_ACTION_SCHEME)) {
    const inner = trimmed.slice(SOLANA_ACTION_SCHEME.length).trim();
    try {
      return new URL(inner).searchParams;
    } catch {
      return null;
    }
  }

  if (/^https?:\/\//i.test(trimmed)) {
    try {
      const parsed = new URL(trimmed);
      const actionParam = parsed.searchParams.get('action');
      if (actionParam?.toLowerCase().startsWith(SOLANA_ACTION_SCHEME)) {
        return extractSearchParams(actionParam);
      }
      return parsed.searchParams;
    } catch {
      return null;
    }
  }

  const params = new URLSearchParams(trimmed.startsWith('?') ? trimmed.slice(1) : trimmed);
  const actionParam = params.get('action');
  if (actionParam?.toLowerCase().startsWith(SOLANA_ACTION_SCHEME)) {
    return extractSearchParams(actionParam);
  }
  return params;
}

const ROYALTY_QUERY_KEYS = ['recipient', 'amount', 'memo', 'cluster', 'recordHash'] as const;

export function parseRoyaltyDeepLink(search: string): RoyaltyDeepLinkParseResult {
  const params = extractSearchParams(search);
  if (params === null) {
    return {
      status: 'invalid',
      error: 'URL de liquidação Solana Actions/Blink malformada.',
    };
  }

  const hasAnyRoyaltyParam = ROYALTY_QUERY_KEYS.some((key) => params.has(key));
  if (!hasAnyRoyaltyParam) {
    return { status: 'absent' };
  }

  const validated = validateRoyaltyDeepLinkParams({
    recipient: params.get('recipient') ?? '',
    amount: params.get('amount') ?? '',
    memo: params.get('memo'),
    cluster: (params.get('cluster') as RoyaltyDeepLinkCluster | null) ?? undefined,
    recordHash: params.get('recordHash'),
  });

  if (!validated.ok) {
    return { status: 'invalid', error: validated.error };
  }

  return { status: 'valid', data: validated.value };
}
