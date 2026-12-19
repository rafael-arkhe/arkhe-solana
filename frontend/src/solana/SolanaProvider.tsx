import type { Adapter } from '@solana/wallet-adapter-base';
import { ConnectionProvider, WalletProvider } from '@solana/wallet-adapter-react';
import { WalletModalProvider } from '@solana/wallet-adapter-react-ui';
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  type CustomRpcValidationResult,
  type RpcEndpointHealth,
  type RpcPoolState,
  SOLANA_CUSTOM_RPC_STORAGE_KEY,
  SOLANA_NETWORK_STORAGE_KEY,
  type SolanaNetworkId,
  validateCustomRpcUrl,
} from './config';
import {
  createInitialRpcPoolState,
  markEndpointFailure,
  markEndpointSuccess,
  probeRpcEndpointHealth,
  saveCustomRpcUrl,
  selectNextHealthyEndpoint,
  shouldTriggerCooldown,
} from './rpcPool';
import { SolanaWorkspaceProvider } from './SolanaWorkspaceContext';

export interface SolanaProviderProps {
  children: ReactNode;
  probeFn?: (url: string) => Promise<number>;
  initialFallbackRpcs?: string;
}

function readStoredCustomRpcUrl(): string {
  if (typeof window === 'undefined') return '';
  try {
    const stored = window.localStorage.getItem(SOLANA_CUSTOM_RPC_STORAGE_KEY);
    if (!stored) return '';
    const validation = validateCustomRpcUrl(stored);
    return validation.valid && validation.normalizedUrl ? validation.normalizedUrl : '';
  } catch {
    return '';
  }
}

function readStoredNetwork(hasValidCustomRpc: boolean): SolanaNetworkId {
  if (typeof window === 'undefined') return 'devnet';
  try {
    const stored = window.localStorage.getItem(SOLANA_NETWORK_STORAGE_KEY);
    if (stored === 'devnet' || stored === 'localnet') {
      return stored;
    }
    if (stored === 'custom' && hasValidCustomRpc) {
      return 'custom';
    }
    return 'devnet';
  } catch {
    return 'devnet';
  }
}

function persistStorageValue(key: string, value: string): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Ignore storage quota or private browsing errors
  }
}

export function SolanaProvider({ children, probeFn, initialFallbackRpcs }: SolanaProviderProps) {
  const [customRpcUrl, setCustomRpcUrlState] = useState<string>(() => readStoredCustomRpcUrl());
  const [network, setNetworkState] = useState<SolanaNetworkId>(() =>
    readStoredNetwork(readStoredCustomRpcUrl().length > 0),
  );
  const [rpcPool, setRpcPool] = useState<RpcPoolState>(() =>
    createInitialRpcPoolState(readStoredNetwork(readStoredCustomRpcUrl().length > 0), {
      customRpcUrl: readStoredCustomRpcUrl() || null,
      envFallbacks: initialFallbackRpcs,
    }),
  );
  const [isTransactionInFlight, setIsTransactionInFlightState] = useState(false);

  const rpcPoolRef = useRef<RpcPoolState>(rpcPool);
  const isSigningRef = useRef<boolean>(false);

  useEffect(() => {
    rpcPoolRef.current = rpcPool;
  }, [rpcPool]);

  const setNetwork = useCallback(
    (nextNetwork: SolanaNetworkId) => {
      setNetworkState(nextNetwork);
      persistStorageValue(SOLANA_NETWORK_STORAGE_KEY, nextNetwork);
      const nextPool = createInitialRpcPoolState(nextNetwork, {
        customRpcUrl: customRpcUrl || null,
        envFallbacks: initialFallbackRpcs,
      });
      const updated = { ...nextPool, isFailoverBlocked: isSigningRef.current };
      rpcPoolRef.current = updated;
      setRpcPool(updated);
    },
    [customRpcUrl, initialFallbackRpcs],
  );

  const setTransactionInFlight = useCallback((inFlight: boolean) => {
    isSigningRef.current = inFlight;
    setIsTransactionInFlightState(inFlight);
    setRpcPool((prev) => {
      const next = { ...prev, isFailoverBlocked: inFlight };
      rpcPoolRef.current = next;
      return next;
    });
  }, []);

  const reportRpcSuccess = useCallback((endpointUrl: string, slot: number, latencyMs: number) => {
    setRpcPool((prev) => {
      const next = markEndpointSuccess(prev, endpointUrl, slot, latencyMs);
      rpcPoolRef.current = next;
      return next;
    });
  }, []);

  const failoverToNextHealthyRpc = useCallback(
    async (reason?: string): Promise<string | null> => {
      if (isSigningRef.current) {
        return null;
      }
      const snapshot = { ...rpcPoolRef.current, isFailoverBlocked: isSigningRef.current };
      const { nextState, selectedEndpoint } = await selectNextHealthyEndpoint(snapshot, {
        probeFn,
        reason,
      });
      rpcPoolRef.current = nextState;
      setRpcPool(nextState);
      return selectedEndpoint;
    },
    [probeFn],
  );

  const reportRpcFailure = useCallback(
    async (endpointUrl: string, error: unknown, autoFailover: boolean): Promise<string | null> => {
      const degraded = markEndpointFailure(rpcPoolRef.current, endpointUrl, error);
      const updated = { ...degraded, isFailoverBlocked: isSigningRef.current };
      rpcPoolRef.current = updated;
      setRpcPool(updated);

      if (autoFailover && !isSigningRef.current && shouldTriggerCooldown(error)) {
        const { nextState, selectedEndpoint } = await selectNextHealthyEndpoint(updated, {
          probeFn,
          reason: 'Failover automático após falha ou HTTP 429 no RPC.',
        });
        rpcPoolRef.current = nextState;
        setRpcPool(nextState);
        return selectedEndpoint;
      }

      return null;
    },
    [probeFn],
  );

  const probeRpcEndpoint = useCallback(
    async (targetUrl?: string): Promise<RpcEndpointHealth | null> => {
      const current = rpcPoolRef.current;
      const urlToProbe = targetUrl ?? current.activeEndpoint;
      const target = current.endpoints.find((ep) => ep.url === urlToProbe);
      if (!target) return null;

      const probed = await probeRpcEndpointHealth(target, { probeFn });
      setRpcPool((prev) => {
        const next: RpcPoolState = {
          ...prev,
          endpoints: prev.endpoints.map((ep) => (ep.url === probed.url ? probed : ep)),
        };
        rpcPoolRef.current = next;
        return next;
      });
      return probed;
    },
    [probeFn],
  );

  const setCustomRpcUrl = useCallback(
    (rawUrl: string | null): CustomRpcValidationResult & { ok: boolean } => {
      if (rawUrl === null || rawUrl.trim() === '') {
        saveCustomRpcUrl(null);
        setCustomRpcUrlState('');
        const nextNetwork: SolanaNetworkId = network === 'custom' ? 'devnet' : network;
        if (nextNetwork !== network) {
          setNetworkState(nextNetwork);
          persistStorageValue(SOLANA_NETWORK_STORAGE_KEY, nextNetwork);
        }
        const rebuilt = createInitialRpcPoolState(nextNetwork, {
          customRpcUrl: null,
          envFallbacks: initialFallbackRpcs,
        });
        const updated = { ...rebuilt, isFailoverBlocked: isSigningRef.current };
        rpcPoolRef.current = updated;
        setRpcPool(updated);
        return { valid: true, ok: true };
      }

      const result = validateCustomRpcUrl(rawUrl);
      if (!result.valid || !result.normalizedUrl) {
        return { ...result, ok: false };
      }

      setCustomRpcUrlState(result.normalizedUrl);
      persistStorageValue(SOLANA_CUSTOM_RPC_STORAGE_KEY, result.normalizedUrl);
      setNetworkState('custom');
      persistStorageValue(SOLANA_NETWORK_STORAGE_KEY, 'custom');
      const rebuilt = createInitialRpcPoolState('custom', {
        customRpcUrl: result.normalizedUrl,
        envFallbacks: initialFallbackRpcs,
      });
      const updated = { ...rebuilt, isFailoverBlocked: isSigningRef.current };
      rpcPoolRef.current = updated;
      setRpcPool(updated);
      return { ...result, ok: true };
    },
    [network, initialFallbackRpcs],
  );

  const selectRpcEndpoint = useCallback((endpointUrl: string) => {
    if (isSigningRef.current) return;
    setRpcPool((prev) => {
      const exists = prev.endpoints.some((ep) => ep.url === endpointUrl);
      if (!exists) return prev;
      const next = { ...prev, activeEndpoint: endpointUrl };
      rpcPoolRef.current = next;
      return next;
    });
  }, []);

  const endpoint = rpcPool.activeEndpoint;

  // Modern Phantom, Solflare, and Backpack wallets register automatically via Solana Wallet Standard.
  const wallets = useMemo<Adapter[]>(() => [], []);

  return (
    <ConnectionProvider endpoint={endpoint} config={{ commitment: 'confirmed' }}>
      <WalletProvider wallets={wallets} autoConnect>
        <WalletModalProvider>
          <SolanaWorkspaceProvider
            network={network}
            setNetwork={setNetwork}
            customRpcUrl={customRpcUrl}
            rpcPool={rpcPool}
            probeRpcEndpoint={probeRpcEndpoint}
            failoverToNextHealthyRpc={failoverToNextHealthyRpc}
            setCustomRpcUrl={setCustomRpcUrl}
            selectRpcEndpoint={selectRpcEndpoint}
            reportRpcSuccess={reportRpcSuccess}
            reportRpcFailure={reportRpcFailure}
            isTransactionInFlight={isTransactionInFlight}
            setTransactionInFlight={setTransactionInFlight}
          >
            {children}
          </SolanaWorkspaceProvider>
        </WalletModalProvider>
      </WalletProvider>
    </ConnectionProvider>
  );
}
