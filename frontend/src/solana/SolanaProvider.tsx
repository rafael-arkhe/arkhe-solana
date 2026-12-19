import type { Adapter } from '@solana/wallet-adapter-base';
import { ConnectionProvider, WalletProvider } from '@solana/wallet-adapter-react';
import { WalletModalProvider } from '@solana/wallet-adapter-react-ui';
import { type ReactNode, useCallback, useMemo, useState } from 'react';
import {
  type CustomRpcValidationResult,
  getNetworkOptions,
  SOLANA_CUSTOM_RPC_STORAGE_KEY,
  SOLANA_NETWORK_STORAGE_KEY,
  type SolanaNetworkId,
  validateCustomRpcUrl,
} from './config';
import { SolanaWorkspaceProvider } from './SolanaWorkspaceContext';

interface SolanaProviderProps {
  children: ReactNode;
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

export function SolanaProvider({ children }: SolanaProviderProps) {
  const [customRpcUrl, setCustomRpcUrlState] = useState<string>(() => readStoredCustomRpcUrl());
  const [network, setNetworkState] = useState<SolanaNetworkId>(() =>
    readStoredNetwork(readStoredCustomRpcUrl().length > 0),
  );

  const setNetwork = useCallback((next: SolanaNetworkId) => {
    setNetworkState(next);
    persistStorageValue(SOLANA_NETWORK_STORAGE_KEY, next);
  }, []);

  const setCustomRpcUrl = useCallback((rawUrl: string): CustomRpcValidationResult => {
    const result = validateCustomRpcUrl(rawUrl);
    if (!result.valid || !result.normalizedUrl) {
      return result;
    }
    setCustomRpcUrlState(result.normalizedUrl);
    persistStorageValue(SOLANA_CUSTOM_RPC_STORAGE_KEY, result.normalizedUrl);
    setNetworkState('custom');
    persistStorageValue(SOLANA_NETWORK_STORAGE_KEY, 'custom');
    return result;
  }, []);

  const endpoint = useMemo(() => {
    return getNetworkOptions(customRpcUrl)[network].endpoint;
  }, [network, customRpcUrl]);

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
            setCustomRpcUrl={setCustomRpcUrl}
          >
            {children}
          </SolanaWorkspaceProvider>
        </WalletModalProvider>
      </WalletProvider>
    </ConnectionProvider>
  );
}
