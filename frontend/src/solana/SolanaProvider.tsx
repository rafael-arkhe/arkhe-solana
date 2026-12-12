import { useMemo, useState, type ReactNode } from 'react';
import { ConnectionProvider, WalletProvider } from '@solana/wallet-adapter-react';
import { WalletModalProvider } from '@solana/wallet-adapter-react-ui';
import type { Adapter } from '@solana/wallet-adapter-base';
import { getNetworkOptions, type SolanaNetworkId } from './config';
import { SolanaWorkspaceProvider } from './SolanaWorkspaceContext';

interface SolanaProviderProps {
  children: ReactNode;
}

export function SolanaProvider({ children }: SolanaProviderProps) {
  const [network, setNetwork] = useState<SolanaNetworkId>('devnet');

  const endpoint = useMemo(() => {
    return getNetworkOptions()[network].endpoint;
  }, [network]);

  // Modern Phantom, Solflare, and Backpack wallets register automatically via Solana Wallet Standard.
  const wallets = useMemo<Adapter[]>(() => [], []);

  return (
    <ConnectionProvider endpoint={endpoint} config={{ commitment: 'confirmed' }}>
      <WalletProvider wallets={wallets} autoConnect>
        <WalletModalProvider>
          <SolanaWorkspaceProvider network={network} setNetwork={setNetwork}>
            {children}
          </SolanaWorkspaceProvider>
        </WalletModalProvider>
      </WalletProvider>
    </ConnectionProvider>
  );
}
