import type { Adapter } from '@solana/wallet-adapter-base';
import { ConnectionProvider, WalletProvider } from '@solana/wallet-adapter-react';
import { WalletModalProvider } from '@solana/wallet-adapter-react-ui';
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { RpcEndpointHealth, RpcPoolState, SolanaNetworkId } from './config';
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

export function SolanaProvider({ children, probeFn, initialFallbackRpcs }: SolanaProviderProps) {
  const [network, setNetworkState] = useState<SolanaNetworkId>('devnet');
  const [rpcPool, setRpcPool] = useState<RpcPoolState>(() =>
    createInitialRpcPoolState('devnet', { envFallbacks: initialFallbackRpcs }),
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
      const nextPool = createInitialRpcPoolState(nextNetwork, {
        envFallbacks: initialFallbackRpcs,
      });
      const updated = { ...nextPool, isFailoverBlocked: isSigningRef.current };
      rpcPoolRef.current = updated;
      setRpcPool(updated);
    },
    [initialFallbackRpcs],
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
    (rawUrl: string | null): { ok: boolean; error?: string } => {
      const saved = saveCustomRpcUrl(rawUrl);
      if (!saved.ok) {
        return { ok: false, error: saved.error };
      }
      const rebuilt = createInitialRpcPoolState(network, {
        customRpcUrl: saved.normalizedUrl,
        envFallbacks: initialFallbackRpcs,
      });
      const updated = { ...rebuilt, isFailoverBlocked: isSigningRef.current };
      rpcPoolRef.current = updated;
      setRpcPool(updated);
      return { ok: true };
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
