import { useEffect, useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useConnection, useWallet } from '@solana/wallet-adapter-react';
import { PublicKey } from '@solana/web3.js';
import {
  Search,
  GitBranch,
  FileCheck2,
  Loader2,
  AlertCircle,
  CheckCircle2,
  ExternalLink,
} from 'lucide-react';
import {
  buildVerifyInclusionTx,
  deriveWorkPda,
  fetchWorkByPda,
  formatSolanaError,
  parseInclusionProofInput,
  type WorkAccount,
} from '../anchor/client';
import { getSolanaExplorerUrl, hexToBytes, truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';

export default function ProvenanceWormgraph() {
  const [searchParams] = useSearchParams();
  const { connection } = useConnection();
  const { connected, publicKey } = useWallet();
  const { works, network, executeAnchorTransaction } = useSolanaWorkspace();

  const [lookupInput, setLookupInput] = useState(searchParams.get('pda') ?? '');
  const [selectedWork, setSelectedWork] = useState<WorkAccount | null>(null);
  const [isSearching, setIsSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [recordHashHex, setRecordHashHex] = useState('');
  const [proofInput, setProofInput] = useState('');
  const [verifyError, setVerifyError] = useState<string | null>(null);
  const [isVerifying, setIsVerifying] = useState(false);
  const [verifiedSig, setVerifiedSig] = useState<string | null>(null);

  const lookupWork = async (query: string) => {
    const trimmed = query.trim();
    if (!trimmed) return;
    setIsSearching(true);
    setSearchError(null);

    try {
      let targetPda: PublicKey;
      if (/^(0x)?[0-9a-fA-F]{64}$/.test(trimmed)) {
        const hashBytes = hexToBytes(trimmed);
        [targetPda] = deriveWorkPda(hashBytes);
      } else {
        targetPda = new PublicKey(trimmed);
      }

      const account = await fetchWorkByPda(connection, targetPda);
      if (!account) {
        setSelectedWork(null);
        setSearchError(
          `Nenhuma conta Work encontrada para o endereço PDA ${truncateAddress(targetPda.toBase58(), 8, 8)} nesta rede.`
        );
        return;
      }

      setSelectedWork(account);
      setRecordHashHex(account.recordHashHex);
    } catch (err) {
      setSelectedWork(null);
      setSearchError(formatSolanaError(err));
    } finally {
      setIsSearching(false);
    }
  };

  useEffect(() => {
    const pdaParam = searchParams.get('pda');
    if (!pdaParam) return;

    let cancelled = false;
    const run = async () => {
      try {
        const trimmed = pdaParam.trim();
        const targetPda = /^(0x)?[0-9a-fA-F]{64}$/.test(trimmed)
          ? deriveWorkPda(hexToBytes(trimmed))[0]
          : new PublicKey(trimmed);
        const account = await fetchWorkByPda(connection, targetPda);
        if (cancelled) return;
        if (account) {
          setSelectedWork(account);
          setRecordHashHex(account.recordHashHex);
          setSearchError(null);
        } else {
          setSelectedWork(null);
          setSearchError(
            `Nenhuma conta Work encontrada para o endereço PDA ${truncateAddress(targetPda.toBase58(), 8, 8)} nesta rede.`
          );
        }
      } catch (err) {
        if (!cancelled) {
          setSelectedWork(null);
          setSearchError(formatSolanaError(err));
        }
      }
    };
    void run();

    return () => {
      cancelled = true;
    };
  }, [searchParams, connection]);

  const handleLookupSubmit = (event: FormEvent) => {
    event.preventDefault();
    void lookupWork(lookupInput);
  };

  const handleVerifySubmit = async (event: FormEvent) => {
    event.preventDefault();
    setVerifyError(null);
    setVerifiedSig(null);

    if (!connected || !publicKey) {
      setVerifyError('Conecte uma carteira Solana para assinar verifyInclusion.');
      return;
    }

    let hashBytes: Uint8Array;
    try {
      hashBytes = hexToBytes(recordHashHex);
    } catch (err) {
      setVerifyError(err instanceof Error ? err.message : 'Hash BLAKE3 inválido.');
      return;
    }

    let proofBytes: Uint8Array;
    try {
      proofBytes = parseInclusionProofInput(proofInput);
    } catch (err) {
      setVerifyError(
        err instanceof Error
          ? err.message
          : 'Prova de inclusão AKG-MMR-v2 inválida ou ausente.'
      );
      return;
    }

    setIsVerifying(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: 'verifyInclusion',
        summary: `Verificação de inclusão para 0x${recordHashHex.replace(/^0x/i, '').slice(0, 10)}...`,
        buildTransaction: async () => {
          const { transaction } = await buildVerifyInclusionTx({
            authority: publicKey,
            recordHash: hashBytes,
            proof: proofBytes,
          });
          return transaction;
        },
        onConfirmed: (sig) => {
          setVerifiedSig(sig);
        },
      });
      if (!result) {
        setVerifyError(
          'A instrução verifyInclusion falhou. Verifique o painel Atividade Anchor & RPC para tentar novamente.'
        );
      }
    } finally {
      setIsVerifying(false);
    }
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): Read-only PDA Explorer + verifyInclusion */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Explorador WormGraph e Verificação de Inclusão
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Consulte contas <code className="font-code-sm text-primary">Work</code> PDA em modo
            somente leitura por endereço ou resumo BLAKE3 e execute{' '}
            <code className="font-code-sm text-tertiary">verifyInclusion</code> on-chain.
          </p>
        </div>

        {/* Read-Only Work PDA Lookup */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Search className="w-4 h-4 text-tertiary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Consultar Conta Work PDA
            </h2>
          </div>

          <form onSubmit={handleLookupSubmit} className="flex flex-col sm:flex-row gap-2">
            <input
              type="text"
              value={lookupInput}
              onChange={(e) => setLookupInput(e.target.value)}
              placeholder="Endereço PDA Solana ou hash BLAKE3 (64 hex)..."
              className="flex-1 bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-tertiary"
            />
            <button
              type="submit"
              disabled={isSearching || !lookupInput.trim()}
              className="px-4 py-2 rounded-lg bg-surface-container-high border border-outline-variant hover:border-tertiary text-on-surface text-xs font-medium transition-colors inline-flex items-center justify-center gap-1.5 disabled:opacity-50"
            >
              {isSearching ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>Consultando...</span>
                </>
              ) : (
                <>
                  <Search className="w-4 h-4 text-tertiary" />
                  <span>Buscar On-Chain</span>
                </>
              )}
            </button>
          </form>

          {works.length > 0 && (
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-on-surface-variant">Suas contas:</span>
              {works.slice(0, 4).map((w) => (
                <button
                  key={w.pda}
                  type="button"
                  onClick={() => {
                    setLookupInput(w.pda);
                    setSelectedWork(w);
                    setRecordHashHex(w.recordHashHex);
                    setSearchError(null);
                  }}
                  className="px-2.5 py-1 rounded-md bg-surface-container border border-outline-variant hover:border-tertiary text-xs font-code-sm text-on-surface transition-colors"
                >
                  {truncateAddress(w.pda, 6, 4)}
                </button>
              ))}
            </div>
          )}

          {searchError && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>{searchError}</span>
            </div>
          )}

          {selectedWork && (
            <div className="p-4 rounded-xl bg-surface-container border border-outline-variant space-y-2.5">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <GitBranch className="w-4 h-4 text-secondary-fixed" />
                  <span className="text-sm font-semibold text-on-surface">
                    Conta Work Decodificada
                  </span>
                </div>
                <a
                  href={getSolanaExplorerUrl('address', selectedWork.pda, network)}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-1 text-xs text-tertiary hover:underline"
                >
                  <span>Solana Explorer</span>
                  <ExternalLink className="w-3.5 h-3.5" />
                </a>
              </div>
              <dl className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs pt-1">
                <div>
                  <dt className="text-on-surface-variant">Endereço PDA</dt>
                  <dd className="font-code-sm text-on-surface break-all mt-0.5">
                    {selectedWork.pda}
                  </dd>
                </div>
                <div>
                  <dt className="text-on-surface-variant">Autoridade</dt>
                  <dd className="font-code-sm text-on-surface break-all mt-0.5">
                    {selectedWork.authority}
                  </dd>
                </div>
                <div className="sm:col-span-2">
                  <dt className="text-on-surface-variant">Resumo BLAKE3</dt>
                  <dd className="font-code-sm text-tertiary break-all mt-0.5">
                    0x{selectedWork.recordHashHex}
                  </dd>
                </div>
                <div className="sm:col-span-2">
                  <dt className="text-on-surface-variant">URI de Metadados</dt>
                  <dd className="font-code-sm text-on-surface break-all mt-0.5">
                    {selectedWork.metadataUri || '—'}
                  </dd>
                </div>
              </dl>
            </div>
          )}
        </div>

        {/* Interactive verifyInclusion Form */}
        {!connected && (
          <ConnectWalletBanner actionLabel="assinar e executar a instrução verifyInclusion" />
        )}

        <form
          onSubmit={handleVerifySubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4"
        >
          <div className="flex items-center gap-2">
            <FileCheck2 className="w-4 h-4 text-primary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Executar Prova de Inclusão (verifyInclusion)
            </h2>
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="verify-hash"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Resumo BLAKE3 da Obra (hexadecimal)
            </label>
            <input
              id="verify-hash"
              type="text"
              value={recordHashHex}
              onChange={(e) => setRecordHashHex(e.target.value)}
              placeholder="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
              className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
            />
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="verify-proof"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Prova AKG-MMR-v2 / WormGraph (hexadecimal Borsh ou JSON)
            </label>
            <textarea
              id="verify-proof"
              rows={3}
              required
              value={proofInput}
              onChange={(e) => setProofInput(e.target.value)}
              placeholder='{"expected_root":"...","leaf_index":0,"total_leaves":1,"hashes":[],"directions":[]} ou 0x...'
              className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
            />
          </div>

          {verifyError && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>{verifyError}</span>
            </div>
          )}

          {verifiedSig && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-secondary-fixed/10 border border-secondary-fixed/30 text-xs text-secondary-fixed">
              <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" />
              <span>
                Inclusão verificada on-chain! Assinatura:{' '}
                <code className="font-code-sm break-all">{verifiedSig}</code>
              </span>
            </div>
          )}

          <div className="flex justify-end">
            <button
              type="submit"
              disabled={!connected || !recordHashHex.trim() || !proofInput.trim() || isVerifying}
              className="px-4 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors inline-flex items-center gap-2"
            >
              {isVerifying ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>Verificando on-chain...</span>
                </>
              ) : (
                <>
                  <FileCheck2 className="w-4 h-4" />
                  <span>Verificar Inclusão (verifyInclusion)</span>
                </>
              )}
            </button>
          </div>
        </form>
      </section>

      {/* Right Column (35%): Anchor & RPC Activity */}
      <ActivityFeedPanel />
    </div>
  );
}
