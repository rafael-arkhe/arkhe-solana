import { PublicKey } from '@solana/web3.js';
import type { RefObject } from 'react';

export type SolanaNetworkId = 'devnet' | 'localnet' | 'custom';

export type RpcEndpointStatus = 'unknown' | 'probing' | 'healthy' | 'degraded' | 'unreachable';

export interface RpcEndpointHealth {
  url: string;
  label: string;
  network: SolanaNetworkId;
  source: 'env_primary' | 'env_fallback' | 'default' | 'custom';
  status: RpcEndpointStatus;
  slot: number | null;
  latencyMs: number | null;
  lastCheckedAt: number | null;
  cooldownUntil: number | null;
  lastError: string | null;
}

export interface RpcPoolState {
  network: SolanaNetworkId;
  activeEndpoint: string;
  customEndpoint: string | null;
  endpoints: RpcEndpointHealth[];
  isFailoverBlocked: boolean;
  lastFailoverAt: number | null;
  lastFailoverReason: string | null;
}

export type DevnetOnboardingStep = 1 | 2 | 3;

export interface DevnetOnboardingModalProps {
  isOpen: boolean;
  onClose: () => void;
  initialStep?: DevnetOnboardingStep;
  triggerRef?: RefObject<HTMLElement | null>;
}

export interface NetworkOption {
  id: SolanaNetworkId;
  label: string;
  shortLabel: string;
  endpoint: string;
  explorerClusterParam: string;
  isCustom?: boolean;
}

export interface CustomRpcValidationResult {
  valid: boolean;
  normalizedUrl?: string;
  error?: string;
}

export const SOLANA_FAUCET_URL = 'https://faucet.solana.com/';
export const SOLANA_NETWORK_STORAGE_KEY = 'arkhe.solana.network';
export const SOLANA_CUSTOM_RPC_STORAGE_KEY = 'arkhe.solana.customRpcUrl';

export const DEFAULT_DEVNET_RPC = 'https://api.devnet.solana.com';
export const DEFAULT_LOCALNET_RPC = 'http://127.0.0.1:8899';

/**
 * Valid base58 default program ID matching `programs/arkhe-verify/src/lib.rs` (`declare_id!`)
 * and `Anchor.toml`. Override via `VITE_ARKHE_PROGRAM_ID` in deployment environments.
 */
export const DEFAULT_ARKHE_PROGRAM_ID = '85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY';

/**
 * Canonical Solana SPL Memo v2 Program ID used for rent-free provenance anchoring.
 */
export const SPL_MEMO_PROGRAM_ID = new PublicKey('MemoSq4gqABAXKb96qnH8TysKcWfC85B2q2SjRX9Sp1');

export function getConfiguredDevnetRpc(): string {
  const fromEnv = import.meta.env.VITE_SOLANA_RPC_URL?.trim();
  return fromEnv && fromEnv.length > 0 ? fromEnv : DEFAULT_DEVNET_RPC;
}

/**
 * Returns the configured HTTP issuer URL for `ARKHE-ANCHOR-V1` Ed25519
 * pre-authorizations (`VITE_ARKHE_ANCHOR_ISSUER_URL`), or `null` when absent.
 */
export function getAnchorIssuerUrl(): string | null {
  const fromEnv = import.meta.env.VITE_ARKHE_ANCHOR_ISSUER_URL?.trim();
  return fromEnv && fromEnv.length > 0 ? fromEnv : null;
}

/**
 * Explicit capability flag indicating whether live `anchor_record`
 * pre-authorization issuance is configured in the current environment.
 */
export function isLiveAnchorIssuerConfigured(): boolean {
  return getAnchorIssuerUrl() !== null;
}

export function validateCustomRpcUrl(rawUrl: string): CustomRpcValidationResult {
  const trimmed = rawUrl.trim();
  if (!trimmed) {
    return {
      valid: false,
      error: 'Informe uma URL de RPC válida (https://..., http://127.0.0.1 ou http://localhost).',
    };
  }

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return {
      valid: false,
      error: 'URL de RPC inválida. Utilize https:// ou http://127.0.0.1 / http://localhost.',
    };
  }

  if (parsed.protocol === 'https:') {
    if (!parsed.hostname) {
      return {
        valid: false,
        error: 'URL HTTPS inválida. Informe um domínio ou endereço de servidor RPC válido.',
      };
    }
    return { valid: true, normalizedUrl: trimmed };
  }

  if (parsed.protocol === 'http:') {
    if (parsed.hostname === '127.0.0.1' || parsed.hostname === 'localhost') {
      return { valid: true, normalizedUrl: trimmed };
    }
    return {
      valid: false,
      error:
        'URLs HTTP remotas não são permitidas por segurança. Use https:// ou http://127.0.0.1 / http://localhost.',
    };
  }

  return {
    valid: false,
    error:
      'Esquema de URL não suportado. Informe uma URL https:// ou http://127.0.0.1 / http://localhost.',
  };
}

export function getNetworkOptions(customRpcUrl?: string): Record<SolanaNetworkId, NetworkOption> {
  const validation = customRpcUrl ? validateCustomRpcUrl(customRpcUrl) : { valid: false };
  const resolvedCustom =
    validation.valid && validation.normalizedUrl
      ? validation.normalizedUrl
      : getConfiguredDevnetRpc();
  return {
    devnet: {
      id: 'devnet',
      label: 'Solana Devnet',
      shortLabel: 'Devnet',
      endpoint: getConfiguredDevnetRpc(),
      explorerClusterParam: '?cluster=devnet',
    },
    localnet: {
      id: 'localnet',
      label: 'Solana Localnet',
      shortLabel: 'Localnet',
      endpoint: DEFAULT_LOCALNET_RPC,
      explorerClusterParam: '?cluster=custom&customUrl=http%3A%2F%2F127.0.0.1%3A8899',
    },
    custom: {
      id: 'custom',
      label: 'RPC Personalizado',
      shortLabel: 'RPC Custom',
      endpoint: resolvedCustom,
      explorerClusterParam: `?cluster=custom&customUrl=${encodeURIComponent(resolvedCustom)}`,
      isCustom: true,
    },
  };
}

export function getArkheProgramId(): PublicKey {
  const raw = import.meta.env.VITE_ARKHE_PROGRAM_ID?.trim() || DEFAULT_ARKHE_PROGRAM_ID;
  try {
    return new PublicKey(raw);
  } catch {
    return new PublicKey(DEFAULT_ARKHE_PROGRAM_ID);
  }
}

export function getSolanaExplorerUrl(
  kind: 'tx' | 'address',
  value: string,
  network: SolanaNetworkId,
  activeEndpoint?: string,
): string {
  const options = getNetworkOptions(activeEndpoint);
  const resolvedEndpoint = (activeEndpoint?.trim() || options[network].endpoint).replace(
    /\/+$/,
    '',
  );
  const suffix =
    network === 'devnet' && resolvedEndpoint === DEFAULT_DEVNET_RPC
      ? '?cluster=devnet'
      : `?cluster=custom&customUrl=${encodeURIComponent(resolvedEndpoint)}`;
  return `https://explorer.solana.com/${kind}/${value}${suffix}`;
}

export function truncateAddress(value: string, start = 4, end = 4): string {
  if (value.length <= start + end + 3) return value;
  return `${value.slice(0, start)}...${value.slice(-end)}`;
}

export function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

export function hexToBytes(hex: string): Uint8Array {
  const cleaned = hex.trim().replace(/^0x/i, '');
  if (cleaned.length === 0 || cleaned.length % 2 !== 0 || !/^[0-9a-fA-F]+$/.test(cleaned)) {
    throw new Error(
      'Hash hexadecimal inválido. Informe um valor par em formato hexadecimal (ex.: 64 caracteres para BLAKE3).',
    );
  }
  const out = new Uint8Array(cleaned.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = parseInt(cleaned.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}
