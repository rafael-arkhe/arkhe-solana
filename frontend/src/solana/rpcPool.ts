import { Connection } from '@solana/web3.js';
import { classifySolanaError } from '../anchor/client';
import {
  DEFAULT_DEVNET_RPC,
  DEFAULT_LOCALNET_RPC,
  type RpcEndpointHealth,
  type RpcPoolState,
  type SolanaNetworkId,
} from './config';

export const CUSTOM_RPC_STORAGE_KEY = 'arkhe.solana.customRpcUrl';
export const RPC_COOLDOWN_MS = 60_000;
export const RPC_PROBE_TIMEOUT_MS = 5_000;

export type CustomRpcValidationResult =
  | { valid: true; normalizedUrl: string }
  | { valid: false; error: string };

const LOCAL_HOSTS = new Set(['127.0.0.1', 'localhost', '[::1]']);

function normalizeRpcUrl(url: string): string {
  return url.trim().replace(/\/+$/, '');
}

/**
 * Validates a user-provided custom RPC URL.
 * Allows HTTPS endpoints for remote clusters and HTTP strictly for localhost/127.0.0.1.
 */
export function validateCustomRpcUrl(raw: string): CustomRpcValidationResult {
  const trimmed = raw.trim();
  if (!trimmed) {
    return {
      valid: false,
      error: 'Informe uma URL de endpoint RPC válida (ex.: https://seu-provedor-rpc.exemplo).',
    };
  }

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return {
      valid: false,
      error: 'URL inválida. Informe um endereço completo iniciado por https://.',
    };
  }

  const protocol = parsed.protocol.toLowerCase();
  const hostname = parsed.hostname.toLowerCase();

  if (protocol === 'https:') {
    return { valid: true, normalizedUrl: normalizeRpcUrl(parsed.toString()) };
  }

  if (protocol === 'http:' && LOCAL_HOSTS.has(hostname)) {
    return { valid: true, normalizedUrl: normalizeRpcUrl(parsed.toString()) };
  }

  return {
    valid: false,
    error: 'Use uma URL HTTPS segura (ou http://127.0.0.1 para Localnet).',
  };
}

export function loadCustomRpcUrl(): string | null {
  if (typeof window === 'undefined' || !window.localStorage) return null;
  try {
    const raw = window.localStorage.getItem(CUSTOM_RPC_STORAGE_KEY);
    if (!raw) return null;
    const validation = validateCustomRpcUrl(raw);
    return validation.valid ? validation.normalizedUrl : null;
  } catch {
    return null;
  }
}

export function saveCustomRpcUrl(url: string | null): {
  ok: boolean;
  normalizedUrl: string | null;
  error?: string;
} {
  if (url === null || url.trim() === '') {
    try {
      if (typeof window !== 'undefined' && window.localStorage) {
        window.localStorage.removeItem(CUSTOM_RPC_STORAGE_KEY);
      }
    } catch {
      // Ignore storage errors in restricted browsing modes
    }
    return { ok: true, normalizedUrl: null };
  }

  const validation = validateCustomRpcUrl(url);
  if (!validation.valid) {
    return { ok: false, normalizedUrl: null, error: validation.error };
  }

  try {
    if (typeof window !== 'undefined' && window.localStorage) {
      window.localStorage.setItem(CUSTOM_RPC_STORAGE_KEY, validation.normalizedUrl);
    }
  } catch {
    // Keep runtime state even if localStorage is unavailable
  }

  return { ok: true, normalizedUrl: validation.normalizedUrl };
}

export function getConfiguredFallbackDevnetRpcs(rawFallbacks?: string): string[] {
  const source = rawFallbacks ?? import.meta.env.VITE_SOLANA_FALLBACK_RPC_URLS ?? '';
  if (!source.trim()) return [];
  const entries = source
    .split(/[\s,]+/)
    .map((entry: string) => entry.trim())
    .filter(Boolean);

  const seen = new Set<string>();
  const validUrls: string[] = [];
  for (const entry of entries) {
    const validated = validateCustomRpcUrl(entry);
    if (validated.valid && !seen.has(validated.normalizedUrl)) {
      seen.add(validated.normalizedUrl);
      validUrls.push(validated.normalizedUrl);
    }
  }
  return validUrls;
}

export interface BuildRpcPresetsOptions {
  customRpcUrl?: string | null;
  envPrimary?: string;
  envFallbacks?: string;
}

export function buildRpcPresets(
  network: SolanaNetworkId,
  options: BuildRpcPresetsOptions = {},
): RpcEndpointHealth[] {
  if (network === 'localnet') {
    return [
      {
        url: DEFAULT_LOCALNET_RPC,
        label: 'Localnet (127.0.0.1:8899)',
        network: 'localnet',
        source: 'default',
        status: 'unknown',
        slot: null,
        latencyMs: null,
        lastCheckedAt: null,
        cooldownUntil: null,
        lastError: null,
      },
    ];
  }

  const presets: RpcEndpointHealth[] = [];
  const seen = new Set<string>();

  const pushPreset = (
    rawUrl: string | null | undefined,
    label: string,
    source: RpcEndpointHealth['source'],
  ) => {
    if (!rawUrl?.trim()) return;
    const validated = validateCustomRpcUrl(rawUrl);
    if (!validated.valid || seen.has(validated.normalizedUrl)) return;
    seen.add(validated.normalizedUrl);
    presets.push({
      url: validated.normalizedUrl,
      label,
      network: 'devnet',
      source,
      status: 'unknown',
      slot: null,
      latencyMs: null,
      lastCheckedAt: null,
      cooldownUntil: null,
      lastError: null,
    });
  };

  const envPrimary = options.envPrimary ?? import.meta.env.VITE_SOLANA_RPC_URL;
  if (envPrimary?.trim() && normalizeRpcUrl(envPrimary) !== DEFAULT_DEVNET_RPC) {
    pushPreset(envPrimary, 'Devnet Principal (ENV)', 'env_primary');
  }

  const fallbacks = getConfiguredFallbackDevnetRpcs(options.envFallbacks);
  fallbacks.forEach((fallbackUrl, idx) => {
    pushPreset(fallbackUrl, `Devnet Fallback #${idx + 1}`, 'env_fallback');
  });

  pushPreset(DEFAULT_DEVNET_RPC, 'Devnet Pública (Solana)', 'default');

  const customUrl = options.customRpcUrl !== undefined ? options.customRpcUrl : loadCustomRpcUrl();
  if (customUrl) {
    pushPreset(customUrl, 'RPC Personalizado', 'custom');
  }

  return presets;
}

export function createInitialRpcPoolState(
  network: SolanaNetworkId,
  options: BuildRpcPresetsOptions = {},
): RpcPoolState {
  const customEndpoint =
    options.customRpcUrl !== undefined ? options.customRpcUrl : loadCustomRpcUrl();
  const validatedCustom =
    customEndpoint && validateCustomRpcUrl(customEndpoint).valid
      ? normalizeRpcUrl(customEndpoint)
      : null;

  const endpoints = buildRpcPresets(network, {
    ...options,
    customRpcUrl: validatedCustom,
  });

  const activeEndpoint =
    (network === 'devnet' || network === 'custom') && validatedCustom
      ? validatedCustom
      : (endpoints[0]?.url ?? (network === 'localnet' ? DEFAULT_LOCALNET_RPC : DEFAULT_DEVNET_RPC));

  return {
    network,
    activeEndpoint,
    customEndpoint: validatedCustom,
    endpoints,
    isFailoverBlocked: false,
    lastFailoverAt: null,
    lastFailoverReason: null,
  };
}

export function isEndpointInCooldown(endpoint: RpcEndpointHealth, now = Date.now()): boolean {
  return endpoint.cooldownUntil !== null && endpoint.cooldownUntil > now;
}

export function shouldTriggerCooldown(error: unknown): boolean {
  const classified = classifySolanaError(error);
  return classified.category === 'rate_limited' || classified.category === 'rpc_unreachable';
}

export function markEndpointSuccess(
  state: RpcPoolState,
  url: string,
  slot: number,
  latencyMs: number,
  now = Date.now(),
): RpcPoolState {
  const normalized = normalizeRpcUrl(url);
  return {
    ...state,
    endpoints: state.endpoints.map((ep) =>
      normalizeRpcUrl(ep.url) === normalized
        ? {
            ...ep,
            status: 'healthy',
            slot,
            latencyMs,
            lastCheckedAt: now,
            cooldownUntil: null,
            lastError: null,
          }
        : ep,
    ),
  };
}

export function markEndpointFailure(
  state: RpcPoolState,
  url: string,
  error: unknown,
  now = Date.now(),
  cooldownMs = RPC_COOLDOWN_MS,
): RpcPoolState {
  const normalized = normalizeRpcUrl(url);
  const classified = classifySolanaError(error);
  const applyCooldown =
    classified.category === 'rate_limited' || classified.category === 'rpc_unreachable';
  const nextStatus = classified.category === 'rate_limited' ? 'degraded' : 'unreachable';

  return {
    ...state,
    endpoints: state.endpoints.map((ep) =>
      normalizeRpcUrl(ep.url) === normalized
        ? {
            ...ep,
            status: nextStatus,
            lastCheckedAt: now,
            cooldownUntil: applyCooldown ? now + cooldownMs : ep.cooldownUntil,
            lastError: classified.message,
          }
        : ep,
    ),
  };
}

async function defaultProbeGetSlot(url: string, timeoutMs: number): Promise<number> {
  const connection = new Connection(url, 'confirmed');
  let timerId: ReturnType<typeof setTimeout> | null = null;
  try {
    const timeoutPromise = new Promise<never>((_, reject) => {
      timerId = setTimeout(() => {
        reject(new Error(`RPC timeout após ${timeoutMs}ms em ${url}`));
      }, timeoutMs);
    });
    return await Promise.race([connection.getSlot('confirmed'), timeoutPromise]);
  } finally {
    if (timerId !== null) {
      clearTimeout(timerId);
    }
  }
}

export interface ProbeRpcOptions {
  timeoutMs?: number;
  cooldownMs?: number;
  now?: number;
  probeFn?: (url: string) => Promise<number>;
}

export async function probeRpcEndpointHealth(
  endpoint: RpcEndpointHealth,
  options: ProbeRpcOptions = {},
): Promise<RpcEndpointHealth> {
  const timeoutMs = options.timeoutMs ?? RPC_PROBE_TIMEOUT_MS;
  const cooldownMs = options.cooldownMs ?? RPC_COOLDOWN_MS;
  const start = typeof performance !== 'undefined' ? performance.now() : Date.now();

  try {
    const slot = options.probeFn
      ? await options.probeFn(endpoint.url)
      : await defaultProbeGetSlot(endpoint.url, timeoutMs);
    const end = typeof performance !== 'undefined' ? performance.now() : Date.now();
    const latencyMs = Math.max(1, Math.round(end - start));
    const checkedAt = options.now ?? Date.now();

    return {
      ...endpoint,
      status: 'healthy',
      slot,
      latencyMs,
      lastCheckedAt: checkedAt,
      cooldownUntil: null,
      lastError: null,
    };
  } catch (err) {
    const checkedAt = options.now ?? Date.now();
    const classified = classifySolanaError(err);
    const applyCooldown =
      classified.category === 'rate_limited' || classified.category === 'rpc_unreachable';

    return {
      ...endpoint,
      status: classified.category === 'rate_limited' ? 'degraded' : 'unreachable',
      lastCheckedAt: checkedAt,
      cooldownUntil: applyCooldown ? checkedAt + cooldownMs : endpoint.cooldownUntil,
      lastError: classified.message,
    };
  }
}

export interface SelectNextHealthyOptions extends ProbeRpcOptions {
  reason?: string;
}

export async function selectNextHealthyEndpoint(
  state: RpcPoolState,
  options: SelectNextHealthyOptions = {},
): Promise<{ nextState: RpcPoolState; selectedEndpoint: string | null }> {
  if (state.isFailoverBlocked || state.endpoints.length <= 1) {
    return { nextState: state, selectedEndpoint: null };
  }

  const now = options.now ?? Date.now();
  const normalizedActive = normalizeRpcUrl(state.activeEndpoint);
  const currentIdx = state.endpoints.findIndex(
    (ep) => normalizeRpcUrl(ep.url) === normalizedActive,
  );
  const orderedCandidates: RpcEndpointHealth[] = [];

  for (let offset = 1; offset < state.endpoints.length; offset++) {
    const idx = ((currentIdx === -1 ? 0 : currentIdx) + offset) % state.endpoints.length;
    const candidate = state.endpoints[idx];
    if (candidate && !isEndpointInCooldown(candidate, now)) {
      orderedCandidates.push(candidate);
    }
  }

  let updatedEndpoints = [...state.endpoints];

  for (const candidate of orderedCandidates) {
    const probed = await probeRpcEndpointHealth(candidate, options);
    updatedEndpoints = updatedEndpoints.map((ep) =>
      normalizeRpcUrl(ep.url) === normalizeRpcUrl(probed.url) ? probed : ep,
    );

    if (probed.status === 'healthy') {
      return {
        nextState: {
          ...state,
          activeEndpoint: probed.url,
          endpoints: updatedEndpoints,
          lastFailoverAt: now,
          lastFailoverReason:
            options.reason ?? 'Failover automático para o próximo endpoint RPC saudável.',
        },
        selectedEndpoint: probed.url,
      };
    }
  }

  return {
    nextState: {
      ...state,
      endpoints: updatedEndpoints,
    },
    selectedEndpoint: null,
  };
}
