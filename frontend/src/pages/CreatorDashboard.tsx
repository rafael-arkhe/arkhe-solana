import { useState } from 'react';
import { Link } from 'react-router-dom';
import { useWallet } from '@solana/wallet-adapter-react';
import {
  Banknote,
  PlusCircle,
  Layers,
  BadgeCheck,
  Copy,
  Check,
  FileCheck2,
  ExternalLink,
  FolderOpen,
} from 'lucide-react';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { getSolanaExplorerUrl, truncateAddress } from '../solana/config';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { ConnectWalletBanner, RpcErrorBanner } from '../components/WalletPromptBanner';

function WorkRowSkeleton() {
  return (
    <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 animate-pulse">
      <div className="flex items-start justify-between gap-4">
        <div className="flex items-start gap-3.5 flex-1">
          <div className="w-10 h-10 rounded-lg bg-surface-container-high shrink-0" />
          <div className="space-y-2.5 flex-1 max-w-md">
            <div className="h-4 bg-surface-container-high rounded w-2/3" />
            <div className="h-3 bg-surface-container-high rounded w-full" />
          </div>
        </div>
        <div className="h-8 w-32 bg-surface-container-high rounded-lg shrink-0" />
      </div>
    </div>
  );
}

export default function CreatorDashboard() {
  const { connected, publicKey } = useWallet();
  const { works, isLoadingWorks, worksError, refreshWorks, network, programId } =
    useSolanaWorkspace();
  const [copiedPda, setCopiedPda] = useState<string | null>(null);

  const handleCopy = async (value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedPda(value);
      window.setTimeout(() => {
        setCopiedPda((prev) => (prev === value ? null : prev));
      }, 1800);
    } catch {
      // Ignore clipboard failures in restricted contexts
    }
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65% width): Obras Ancoradas na Solana */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        {/* Section Header & Actions */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
          <div className="min-w-0">
            <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
              Obras Ancoradas na Solana
            </h1>
            <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
              Registro determinístico de proveniência C2PA e liquidação de royalties via Anchor PDA.
            </p>
            <p className="font-code-sm text-[11px] text-outline mt-2 truncate">
              Programa <code className="text-primary">{truncateAddress(programId, 8, 8)}</code>
              {connected && publicKey && (
                <>
                  {' '}
                  · Autoridade{' '}
                  <code className="text-secondary">{truncateAddress(publicKey.toBase58(), 6, 6)}</code>
                </>
              )}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2.5 shrink-0">
            <Link
              to="/royalties"
              className="px-3.5 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-outline text-on-surface text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5"
            >
              <Banknote className="w-4 h-4 text-secondary-fixed" />
              <span>Liquidar Royalty (settleRoyalty)</span>
            </Link>
            <Link
              to="/registration"
              className="px-3.5 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5"
            >
              <PlusCircle className="w-4 h-4" />
              <span>Ancorar Nova Obra (anchorRecord)</span>
            </Link>
          </div>
        </div>

        {/* Inline Connect Wallet Prompt when disconnected */}
        {!connected && (
          <ConnectWalletBanner actionLabel="filtrar suas contas Work PDA, ancorar novas obras e liquidar royalties" />
        )}

        {/* Inline RPC Error Banner with Retry */}
        {worksError && <RpcErrorBanner message={worksError} onRetry={() => void refreshWorks()} />}

        {/* On-Chain Work PDA Rows */}
        {isLoadingWorks ? (
          <div className="flex flex-col gap-3" aria-label="Carregando contas Work on-chain">
            <WorkRowSkeleton />
            <WorkRowSkeleton />
            <WorkRowSkeleton />
          </div>
        ) : works.length === 0 ? (
          <div className="bg-surface-container-low border border-outline-variant rounded-xl p-8 text-center">
            <div className="w-12 h-12 rounded-xl bg-surface-container border border-outline-variant flex items-center justify-center mx-auto text-tertiary">
              <FolderOpen className="w-6 h-6" />
            </div>
            <h2 className="font-headline-sm text-base font-semibold text-on-surface mt-4">
              {connected
                ? 'Nenhuma obra ancorada encontrada para esta carteira'
                : 'Nenhuma conta Work encontrada nesta rede'}
            </h2>
            <p className="text-sm text-on-surface-variant mt-1.5 max-w-lg mx-auto">
              Calcule o resumo criptográfico BLAKE3 de um arquivo no navegador e ancore o registro
              de proveniência on-chain com a instrução{' '}
              <code className="font-code-sm text-primary">anchorRecord</code>.
            </p>
            <div className="mt-5 flex flex-wrap items-center justify-center gap-3">
              <Link
                to="/registration"
                className="px-4 py-2 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors inline-flex items-center gap-1.5"
              >
                <PlusCircle className="w-4 h-4" />
                <span>Ancorar Primeira Obra</span>
              </Link>
              <Link
                to="/wormgraph"
                className="px-4 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-outline text-on-surface text-xs font-medium transition-colors inline-flex items-center gap-1.5"
              >
                <FileCheck2 className="w-4 h-4 text-tertiary" />
                <span>Explorar WormGraph</span>
              </Link>
            </div>
          </div>
        ) : (
          <div className="flex flex-col gap-3">
            {works.map((work) => {
              const shortHash =
                work.recordHashHex.length > 20
                  ? `0x${work.recordHashHex.slice(0, 12)}...${work.recordHashHex.slice(-8)}`
                  : `0x${work.recordHashHex}`;
              const displayTitle = work.metadataUri || `Work PDA ${truncateAddress(work.pda, 6, 6)}`;

              return (
                <article
                  key={work.pda}
                  className="bg-surface-container-low border border-outline-variant hover:border-outline rounded-xl p-5 transition-colors duration-150"
                >
                  <div className="flex flex-col sm:flex-row sm:items-start justify-between gap-4">
                    <div className="flex items-start gap-3.5 min-w-0 flex-1">
                      <div className="w-10 h-10 rounded-lg bg-surface-container border border-outline-variant flex items-center justify-center shrink-0 text-tertiary">
                        <Layers className="w-5 h-5" />
                      </div>
                      <div className="space-y-2 min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <h2 className="font-headline-sm text-base font-semibold text-on-surface truncate max-w-full">
                            {displayTitle}
                          </h2>
                          <span className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full bg-secondary-fixed/10 border border-secondary-fixed/30 text-secondary-fixed text-xs font-medium shrink-0">
                            <BadgeCheck className="w-3.5 h-3.5" />
                            <span>Verificado On-Chain</span>
                          </span>
                        </div>
                        <div className="flex flex-wrap items-center gap-y-1.5 gap-x-4 text-xs">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <span className="text-on-surface-variant font-medium">PDA:</span>
                            <code className="font-code-sm tabular-nums text-on-surface">
                              {truncateAddress(work.pda, 10, 8)}
                            </code>
                            <button
                              type="button"
                              onClick={() => void handleCopy(work.pda)}
                              className="text-on-surface-variant hover:text-on-surface transition-colors"
                              title="Copiar endereço PDA"
                            >
                              {copiedPda === work.pda ? (
                                <Check className="w-3.5 h-3.5 text-secondary-fixed" />
                              ) : (
                                <Copy className="w-3.5 h-3.5" />
                              )}
                            </button>
                            <a
                              href={getSolanaExplorerUrl('address', work.pda, network)}
                              target="_blank"
                              rel="noopener noreferrer"
                              className="text-on-surface-variant hover:text-tertiary transition-colors"
                              title="Abrir PDA no Solana Explorer"
                            >
                              <ExternalLink className="w-3.5 h-3.5" />
                            </a>
                          </div>
                          <div className="flex items-center gap-1.5">
                            <span className="text-on-surface-variant font-medium">BLAKE3:</span>
                            <code className="font-code-sm tabular-nums text-tertiary">
                              {shortHash}
                            </code>
                          </div>
                        </div>
                      </div>
                    </div>

                    <Link
                      to={`/wormgraph?pda=${encodeURIComponent(work.pda)}`}
                      className="shrink-0 px-3 py-1.5 rounded-lg bg-surface-container border border-outline-variant hover:border-tertiary text-on-surface hover:text-tertiary text-xs font-medium transition-colors duration-150 inline-flex items-center gap-1.5 self-start whitespace-nowrap"
                    >
                      <FileCheck2 className="w-4 h-4" />
                      <span>Verificar Inclusão</span>
                    </Link>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </section>

      {/* Right Column (35% width): Atividade Anchor & RPC */}
      <ActivityFeedPanel />
    </div>
  );
}
