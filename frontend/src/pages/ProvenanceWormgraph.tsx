import { useEffect, useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useConnection } from '@solana/wallet-adapter-react';
import {
  Search,
  GitBranch,
  FileCheck2,
  Loader2,
  AlertCircle,
  CheckCircle2,
  ExternalLink,
  RefreshCw,
  ShieldCheck,
} from 'lucide-react';
import {
  fetchAnchoredMemoBySignature,
  formatSolanaError,
  type AnchoredMemoRecord,
} from '../anchor/client';
import {
  AKG_MMR_PROFILE_ID,
  verifyAkgMmrV2InclusionProof,
  type MmrVerificationResult,
} from '../mmr/verifier';
import { getSolanaExplorerUrl, truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';

export default function ProvenanceWormgraph() {
  const [searchParams] = useSearchParams();
  const { connection } = useConnection();
  const { mode, works, network, mmrCheckpoint, isLoadingCheckpoint, refreshMmrCheckpoint } =
    useSolanaWorkspace();
  const isDemo = mode === 'demo';

  const initialQuery = searchParams.get('sig') ?? searchParams.get('pda') ?? '';
  const [lookupInput, setLookupInput] = useState(initialQuery);
  const [selectedWork, setSelectedWork] = useState<AnchoredMemoRecord | null>(null);
  const [isSearching, setIsSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [recordHashHex, setRecordHashHex] = useState('');
  const [expectedRootOverride, setExpectedRootOverride] = useState<string | null>(null);
  const [proofInput, setProofInput] = useState('');
  const [verifyError, setVerifyError] = useState<string | null>(null);
  const [isVerifying, setIsVerifying] = useState(false);
  const [verificationResult, setVerificationResult] = useState<MmrVerificationResult | null>(null);

  const expectedRootHex = expectedRootOverride ?? mmrCheckpoint?.rootHex ?? '';

  const lookupWork = async (query: string) => {
    const trimmed = query.trim();
    if (!trimmed) return;
    setIsSearching(true);
    setSearchError(null);

    try {
      // First check loaded wallet-scoped memo records by signature or 64-char BLAKE3 hash
      const normalizedHex = trimmed.replace(/^0x/i, '').toLowerCase();
      const localMatch = works.find(
        (w) => w.signature === trimmed || w.recordHashHex === normalizedHex
      );
      if (localMatch) {
        setSelectedWork(localMatch);
        setRecordHashHex(localMatch.recordHashHex);
        return;
      }

      if (isDemo) {
        setSelectedWork(null);
        setSearchError(
          `Nenhuma obra local encontrada para "${truncateAddress(trimmed, 8, 8)}" no Modo Demo Offline.`
        );
        return;
      }

      // Otherwise look up SPL Memo transaction directly by Solana signature
      const record = await fetchAnchoredMemoBySignature(connection, trimmed);
      if (!record) {
        setSelectedWork(null);
        setSearchError(
          `Nenhum registro SPL Memo (arkhe-memo-v1) encontrado para "${truncateAddress(trimmed, 8, 8)}" nesta rede.`
        );
        return;
      }

      setSelectedWork(record);
      setRecordHashHex(record.recordHashHex);
    } catch (err) {
      setSelectedWork(null);
      setSearchError(formatSolanaError(err));
    } finally {
      setIsSearching(false);
    }
  };

  useEffect(() => {
    const param = searchParams.get('sig') ?? searchParams.get('pda');
    if (!param) return;

    let cancelled = false;
    const run = async () => {
      try {
        const trimmed = param.trim();
        const normalizedHex = trimmed.replace(/^0x/i, '').toLowerCase();
        const localMatch = works.find(
          (w) => w.signature === trimmed || w.recordHashHex === normalizedHex
        );
        if (localMatch) {
          if (!cancelled) {
            setSelectedWork(localMatch);
            setRecordHashHex(localMatch.recordHashHex);
            setSearchError(null);
          }
          return;
        }
        if (isDemo) {
          if (!cancelled) {
            setSelectedWork(null);
            setSearchError(
              `Nenhuma obra local encontrada para "${truncateAddress(trimmed, 8, 8)}" no Modo Demo Offline.`
            );
          }
          return;
        }
        const record = await fetchAnchoredMemoBySignature(connection, trimmed);
        if (cancelled) return;
        if (record) {
          setSelectedWork(record);
          setRecordHashHex(record.recordHashHex);
          setSearchError(null);
        } else {
          setSelectedWork(null);
          setSearchError(
            `Nenhum registro SPL Memo encontrado para a assinatura ${truncateAddress(trimmed, 8, 8)} nesta rede.`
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
  }, [searchParams, connection, isDemo, works]);

  const handleLookupSubmit = (event: FormEvent) => {
    event.preventDefault();
    void lookupWork(lookupInput);
  };

  const handleVerifySubmit = async (event: FormEvent) => {
    event.preventDefault();
    setVerifyError(null);
    setVerificationResult(null);

    const trimmedProof = proofInput.trim();
    if (!trimmedProof) {
      setVerifyError(
        'Informe uma prova de inclusão AKG-MMR-v2 em JSON válida. Provas vazias são rejeitadas.'
      );
      return;
    }

    const activeRoot = expectedRootHex.trim() || mmrCheckpoint?.rootHex || '';
    if (!activeRoot) {
      setVerifyError(
        'Nenhuma raiz MMR de checkpoint disponível. Aguarde o checkpoint on-chain ou informe uma raiz MMR hexadecimal de 64 caracteres.'
      );
      return;
    }

    setIsVerifying(true);
    try {
      const result = await verifyAkgMmrV2InclusionProof({
        leafHex: recordHashHex,
        proofJson: trimmedProof,
        expectedRootHex: activeRoot,
      });
      setVerificationResult(result);
      if (!result.valid && result.reason) {
        setVerifyError(result.reason);
      }
    } catch (err) {
      setVerifyError(
        err instanceof Error
          ? err.message
          : 'Falha ao executar o verificador WASM arkhe-mmr no navegador.'
      );
    } finally {
      setIsVerifying(false);
    }
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): SPL Memo Lookup + Client-Side AKG-MMR-v2 WASM Verifier */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Explorador WormGraph e Verificação {AKG_MMR_PROFILE_ID}
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Consulte obras ancoradas via <code className="font-code-sm text-primary">SPL Memo</code>{' '}
            por assinatura de transação e verifique provas de inclusão{' '}
            <code className="font-code-sm text-tertiary">{AKG_MMR_PROFILE_ID}</code> localmente via
            WASM (<code className="font-code-sm text-secondary">arkhe-mmr</code>) contra o
            checkpoint de raiz MMR on-chain — sem taxas de transação.
          </p>
        </div>

        {/* On-Chain MMR Root Checkpoint Banner */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-4 sm:p-5 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <ShieldCheck className="w-4 h-4 text-secondary-fixed" />
              <h2 className="font-headline-sm text-sm font-semibold text-on-surface">
                Checkpoint de Raiz MMR On-Chain (MmrRootCheckpoint PDA)
              </h2>
            </div>
            <button
              type="button"
              onClick={() => void refreshMmrCheckpoint()}
              disabled={isLoadingCheckpoint || isDemo}
              className="px-2.5 py-1 rounded-md bg-surface-container border border-outline-variant hover:border-tertiary text-xs text-on-surface inline-flex items-center gap-1.5 disabled:opacity-50"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${isLoadingCheckpoint ? 'animate-spin' : ''}`} />
              <span>{isDemo ? 'Checkpoint Local' : 'Atualizar'}</span>
            </button>
          </div>
          {mmrCheckpoint ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 text-xs">
              <div className="sm:col-span-2">
                <span className="text-on-surface-variant">Raiz MMR: </span>
                <code className="font-code-sm text-tertiary break-all">
                  0x{mmrCheckpoint.rootHex}
                </code>
              </div>
              <div>
                <span className="text-on-surface-variant">Folhas: </span>
                <code className="font-code-sm text-on-surface">
                  {mmrCheckpoint.leafCount.toString()}
                </code>
                <span className="text-on-surface-variant"> · Slot </span>
                <code className="font-code-sm text-on-surface">
                  {mmrCheckpoint.updatedAtSlot.toString()}
                </code>
              </div>
              <div>
                <span className="text-on-surface-variant">Autoridade: </span>
                <code className="font-code-sm text-on-surface">
                  {truncateAddress(mmrCheckpoint.authority, 6, 6)}
                </code>
              </div>
            </div>
          ) : (
            <p className="text-xs text-on-surface-variant">
              Nenhum checkpoint <code className="font-code-sm text-primary">MmrRootCheckpoint</code>{' '}
              publicado neste cluster ainda. Você ainda pode informar uma raiz MMR hexadecimal abaixo
              para verificação determinística local via WASM.
            </p>
          )}
        </div>

        {/* Read-Only SPL Memo Lookup */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Search className="w-4 h-4 text-tertiary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Consultar Obra Ancorada (SPL Memo)
            </h2>
          </div>

          <form onSubmit={handleLookupSubmit} className="space-y-2">
            <label
              htmlFor="spl-memo-lookup"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Assinatura da transação SPL Memo ou hash BLAKE3
            </label>
            <div className="flex flex-col sm:flex-row gap-2">
              <input
                id="spl-memo-lookup"
                type="text"
                value={lookupInput}
                onChange={(e) => setLookupInput(e.target.value)}
                placeholder="Assinatura da transação SPL Memo ou hash BLAKE3 (carteira conectada)..."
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
                    <span>Buscar Memo</span>
                  </>
                )}
              </button>
            </div>
          </form>

          {works.length > 0 && (
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-on-surface-variant">Suas ancoragens:</span>
              {works.slice(0, 4).map((w) => (
                <button
                  key={w.signature}
                  type="button"
                  onClick={() => {
                    setLookupInput(w.signature);
                    setSelectedWork(w);
                    setRecordHashHex(w.recordHashHex);
                    setSearchError(null);
                  }}
                  className="px-2.5 py-1 rounded-md bg-surface-container border border-outline-variant hover:border-tertiary text-xs font-code-sm text-on-surface transition-colors"
                >
                  {truncateAddress(w.signature, 6, 4)}
                </button>
              ))}
            </div>
          )}

          {searchError && (
            <div
              role="alert"
              className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error"
            >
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
                    Registro SPL Memo ({selectedWork.version})
                  </span>
                </div>
                <a
                  href={getSolanaExplorerUrl('tx', selectedWork.signature, network)}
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
                  <dt className="text-on-surface-variant">Assinatura da Transação</dt>
                  <dd className="font-code-sm text-on-surface break-all mt-0.5">
                    {selectedWork.signature}
                  </dd>
                </div>
                <div>
                  <dt className="text-on-surface-variant">Autoridade (Signatário)</dt>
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

        {/* Client-Side AKG-MMR-v2 WASM Verification Form (No Wallet / Gas Needed) */}
        <form
          onSubmit={handleVerifySubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4"
        >
          <div className="flex items-center gap-2">
            <FileCheck2 className="w-4 h-4 text-primary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Verificação Local de Inclusão ({AKG_MMR_PROFILE_ID} via WASM)
            </h2>
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="verify-hash"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Resumo BLAKE3 da Obra (folha hexadecimal de 64 caracteres)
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
            <div className="flex items-center justify-between gap-2">
              <label
                htmlFor="verify-root"
                className="block text-xs font-medium text-on-surface-variant"
              >
                Raiz MMR Esperada (Checkpoint On-Chain ou Hex de 64 caracteres)
              </label>
              {mmrCheckpoint && (
                <button
                  type="button"
                  onClick={() => setExpectedRootOverride(null)}
                  className="text-[11px] text-tertiary hover:underline"
                >
                  Usar raiz do checkpoint on-chain
                </button>
              )}
            </div>
            <input
              id="verify-root"
              type="text"
              value={expectedRootHex}
              onChange={(e) => setExpectedRootOverride(e.target.value)}
              placeholder="Raiz MMR BLAKE3 de 64 caracteres hexadecimais..."
              className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
            />
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="verify-proof"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Prova de Inclusão {AKG_MMR_PROFILE_ID} (JSON obrigatório)
            </label>
            <textarea
              id="verify-proof"
              rows={4}
              value={proofInput}
              onChange={(e) => setProofInput(e.target.value)}
              placeholder='{"profile":"AKG-MMR-v2","leaf_index":0,"total_leaves":1,"hashes":[],"directions":[]}'
              className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
            />
          </div>

          {verifyError && (
            <div
              role="alert"
              className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error"
            >
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>{verifyError}</span>
            </div>
          )}

          {verificationResult?.valid && (
            <div
              role="status"
              aria-live="polite"
              className="flex items-start gap-2 p-3 rounded-lg bg-secondary-fixed/10 border border-secondary-fixed/30 text-xs text-secondary-fixed"
            >
              <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" />
              <span>
                Prova <code className="font-code-sm">{verificationResult.profile}</code> verificada
                localmente via WASM contra a raiz{' '}
                <code className="font-code-sm">
                  0x{verificationResult.expectedRootHex.slice(0, 16)}...
                </code>
                !
              </span>
            </div>
          )}

          <div className="flex justify-end">
            <button
              type="submit"
              disabled={!recordHashHex.trim() || !proofInput.trim() || isVerifying}
              className="px-4 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors inline-flex items-center gap-2"
            >
              {isVerifying ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>Verificando via WASM...</span>
                </>
              ) : (
                <>
                  <FileCheck2 className="w-4 h-4" />
                  <span>Verificar Inclusão ({AKG_MMR_PROFILE_ID})</span>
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
