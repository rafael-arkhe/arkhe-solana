import { useConnection } from '@solana/wallet-adapter-react';
import {
  Check,
  Copy,
  Download,
  ExternalLink,
  FileCheck2,
  GitBranch,
  Loader2,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { type FormEvent, useEffect, useState } from 'react';
import { useSearchParams } from 'react-router-dom';
import { fetchAnchoredMemoBySignature, formatSolanaError } from '../anchor/client';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { FileDropzone } from '../components/FileDropzone';
import { FormField } from '../components/FormField';
import { getFormControlClassName } from '../components/formStyles';
import { StatusBanner } from '../components/StatusBanner';
import { useSolanaCopy } from '../i18n/solanaCopy';
import {
  buildVerificationReceipt,
  generateAkgMmrV2RootAndProof,
  type MmrVerificationResult,
  type VerificationReceipt,
  verifyAkgMmrV2InclusionProof,
} from '../mmr/verifier';
import { truncateAddress } from '../solana/config';
import { useSolanaWorkspace, type WorkspaceWorkRecord } from '../solana/SolanaWorkspaceContext';
import { useInputBoundResult } from '../solana/useInputBoundResult';

export async function readProofFileText(file: File): Promise<string> {
  return file.text();
}

export default function ProvenanceWormgraph() {
  const [searchParams] = useSearchParams();
  const { connection } = useConnection();
  const {
    mode,
    works,
    mmrCheckpoint,
    isLoadingCheckpoint,
    refreshMmrCheckpoint,
    getDemoProofForWork,
    getRecordExplorerUrl,
  } = useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const isDemo = mode === 'demo';

  const initialQuery = searchParams.get('sig') ?? searchParams.get('pda') ?? '';
  const [lookupInput, setLookupInput] = useState(initialQuery);
  const [selectedWork, setSelectedWork] = useState<WorkspaceWorkRecord | null>(null);
  const [isSearching, setIsSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [recordHashHex, setRecordHashHex] = useState('');
  const [expectedRootOverride, setExpectedRootOverride] = useState<string | null>(null);
  const [proofInput, setProofInput] = useState('');
  const [proofFileName, setProofFileName] = useState<string | null>(null);
  const [isLoadingDemoProof, setIsLoadingDemoProof] = useState(false);
  const [hasManualProofEdit, setHasManualProofEdit] = useState(false);
  const [proofLoadStatus, setProofLoadStatus] = useState<string | null>(null);
  const [verifyError, setVerifyError] = useState<string | null>(null);
  const [isVerifying, setIsVerifying] = useState(false);
  const [verificationReceipt, setVerificationReceipt] = useState<VerificationReceipt | null>(null);
  const [receiptCopied, setReceiptCopied] = useState(false);
  const [receiptError, setReceiptError] = useState<string | null>(null);

  const queryParam = searchParams.get('sig') ?? searchParams.get('pda') ?? '';
  const expectedRootHex = expectedRootOverride ?? mmrCheckpoint?.rootHex ?? '';
  const verificationInputKey = JSON.stringify([
    queryParam,
    recordHashHex,
    expectedRootHex,
    proofInput,
  ]);
  const [verificationResult, setVerificationResult] =
    useInputBoundResult<MmrVerificationResult>(verificationInputKey);

  const activeDemoProof = isDemo
    ? (getDemoProofForWork(selectedWork?.signature ?? '') ?? getDemoProofForWork(recordHashHex))
    : null;

  useEffect(() => {
    if (!isDemo || !activeDemoProof || hasManualProofEdit) {
      return;
    }
    setProofInput(activeDemoProof);
  }, [isDemo, activeDemoProof, hasManualProofEdit]);

  const clearVerificationState = () => {
    setVerificationResult(null);
    setVerifyError(null);
    setVerificationReceipt(null);
    setReceiptCopied(false);
    setReceiptError(null);
  };

  const lookupWork = async (query: string) => {
    const trimmed = query.trim();
    if (!trimmed) return;
    setIsSearching(true);
    setSearchError(null);

    try {
      // First check loaded wallet-scoped memo records by signature or 64-char BLAKE3 hash
      const normalizedHex = trimmed.replace(/^0x/i, '').toLowerCase();
      const localMatch = works.find(
        (w) => w.signature === trimmed || w.recordHashHex === normalizedHex,
      );
      if (localMatch) {
        setSelectedWork(localMatch);
        setRecordHashHex(localMatch.recordHashHex);
        setHasManualProofEdit(false);
        clearVerificationState();
        setProofLoadStatus(null);
        if (isDemo) {
          const demoProof =
            getDemoProofForWork(localMatch.signature) ??
            getDemoProofForWork(localMatch.recordHashHex);
          if (demoProof) {
            setProofInput(demoProof);
          }
        }
        return;
      }

      if (isDemo) {
        setSelectedWork(null);
        setSearchError(
          `Nenhuma obra local encontrada para "${truncateAddress(trimmed, 8, 8)}" no Modo Demo Offline.`,
        );
        return;
      }

      // Otherwise look up SPL Memo transaction directly by Solana signature
      const record = await fetchAnchoredMemoBySignature(connection, trimmed);
      if (!record) {
        setSelectedWork(null);
        setSearchError(
          `Nenhum registro SPL Memo (arkhe-memo-v1) encontrado para "${truncateAddress(trimmed, 8, 8)}" nesta rede.`,
        );
        return;
      }

      setSelectedWork(record);
      setRecordHashHex(record.recordHashHex);
      clearVerificationState();
      setProofLoadStatus(null);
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

    const trimmed = param.trim();
    setLookupInput(param);
    setVerifyError(null);
    setVerificationReceipt(null);
    setReceiptCopied(false);
    setReceiptError(null);
    if (!trimmed) return;

    let cancelled = false;

    const run = async () => {
      try {
        const normalizedHex = trimmed.replace(/^0x/i, '').toLowerCase();
        const localMatch = works.find(
          (w) => w.signature === trimmed || w.recordHashHex === normalizedHex,
        );
        if (localMatch) {
          if (!cancelled) {
            setSelectedWork(localMatch);
            setRecordHashHex(localMatch.recordHashHex);
            setSearchError(null);
            setHasManualProofEdit(false);
            setProofLoadStatus(null);
            if (isDemo) {
              const demoProof =
                getDemoProofForWork(localMatch.signature) ??
                getDemoProofForWork(localMatch.recordHashHex);
              if (demoProof) {
                setProofInput(demoProof);
              }
            }
          }
          return;
        }
        if (isDemo) {
          if (!cancelled) {
            setSelectedWork(null);
            setSearchError(
              `Nenhuma obra local encontrada para "${truncateAddress(trimmed, 8, 8)}" no Modo Demo Offline.`,
            );
          }
          return;
        }
        setIsSearching(true);
        setSearchError(null);
        const record = await fetchAnchoredMemoBySignature(connection, trimmed);
        if (cancelled) return;
        if (record) {
          setSelectedWork(record);
          setRecordHashHex(record.recordHashHex);
          setSearchError(null);
          setProofLoadStatus(null);
        } else {
          setSelectedWork(null);
          setSearchError(
            `Nenhum registro SPL Memo encontrado para a assinatura ${truncateAddress(trimmed, 8, 8)} nesta rede.`,
          );
        }
      } catch (err) {
        if (!cancelled) {
          setSelectedWork(null);
          setSearchError(formatSolanaError(err));
        }
      } finally {
        if (!cancelled) {
          setIsSearching(false);
        }
      }
    };
    void run();

    return () => {
      cancelled = true;
      setIsSearching(false);
    };
  }, [searchParams, connection, isDemo, works, getDemoProofForWork]);

  const handleLookupSubmit = (event: FormEvent) => {
    event.preventDefault();
    void lookupWork(lookupInput);
  };

  const handleProofFileSelect = async (file: File) => {
    setProofLoadStatus(null);
    setVerifyError(null);
    setVerificationResult(null);
    setVerificationReceipt(null);
    setReceiptCopied(false);
    setReceiptError(null);
    try {
      const text = await readProofFileText(file);
      if (!text.trim()) {
        setVerifyError(t('wormgraph.verifyProofFileEmptyError'));
        return;
      }
      setProofInput(text);
      setProofFileName(file.name);
      setHasManualProofEdit(true);
      setProofLoadStatus(t('wormgraph.verifyProofFileLoadedStatus', { fileName: file.name }));
    } catch {
      setVerifyError(t('wormgraph.verifyProofFileReadError'));
    }
  };

  const handleLoadDemoProof = async () => {
    if (!isDemo) return;
    setProofLoadStatus(null);
    setVerifyError(null);
    setVerificationResult(null);
    setVerificationReceipt(null);
    setReceiptCopied(false);
    setReceiptError(null);

    const leaves = works.map((work) => work.recordHashHex).filter(Boolean);
    if (leaves.length === 0) {
      setVerifyError(t('wormgraph.demoSampleNoWorksError'));
      return;
    }

    setIsLoadingDemoProof(true);
    try {
      const selectedIndex = selectedWork ? leaves.indexOf(selectedWork.recordHashHex) : 0;
      const targetIndex = Math.max(selectedIndex, 0);
      const generated = await generateAkgMmrV2RootAndProof(leaves, targetIndex);
      const formattedProof = JSON.stringify(
        {
          profile: generated.profile,
          leaf_index: generated.leaf_index,
          total_leaves: generated.total_leaves,
          hashes: generated.inclusion_proof_hashes,
          directions: generated.inclusion_proof_directions,
        },
        null,
        2,
      );
      setRecordHashHex(leaves[targetIndex]);
      setExpectedRootOverride(generated.root_hash_hex);
      setProofInput(formattedProof);
      setProofFileName(null);
      setHasManualProofEdit(true);
      setProofLoadStatus(t('wormgraph.demoSampleLoadedStatus'));
    } catch (err) {
      setVerifyError(err instanceof Error ? err.message : t('wormgraph.loadDemoProofError'));
    } finally {
      setIsLoadingDemoProof(false);
    }
  };

  const handleCopyReceipt = async () => {
    if (!verificationReceipt) return;
    setReceiptError(null);
    try {
      await navigator.clipboard.writeText(JSON.stringify(verificationReceipt, null, 2));
      setReceiptCopied(true);
    } catch {
      setReceiptError(t('wormgraph.copyReceiptError'));
    }
  };

  const handleDownloadReceipt = () => {
    if (!verificationReceipt) return;
    setReceiptError(null);
    const payload = JSON.stringify(verificationReceipt, null, 2);
    const blob = new Blob([payload], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = `arkhe-mmr-receipt-${verificationReceipt.leafHex.slice(0, 12)}.json`;
    document.body.appendChild(anchor);
    anchor.click();
    document.body.removeChild(anchor);
    URL.revokeObjectURL(url);
  };
  const handleVerifySubmit = async (event: FormEvent) => {
    event.preventDefault();
    setProofLoadStatus(null);
    setVerifyError(null);
    setVerificationResult(null);
    setVerificationReceipt(null);
    setReceiptCopied(false);
    setReceiptError(null);

    const trimmedProof = proofInput.trim();
    if (!trimmedProof) {
      setVerifyError(
        'Informe uma prova de inclusão AKG-MMR-v2 em JSON válida. Provas vazias são rejeitadas.',
      );
      return;
    }

    const activeRoot = expectedRootHex.trim() || mmrCheckpoint?.rootHex || '';
    if (!activeRoot) {
      setVerifyError(
        'Nenhuma raiz MMR de checkpoint disponível. Aguarde o checkpoint on-chain ou informe uma raiz MMR hexadecimal de 64 caracteres.',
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
      if (result.valid) {
        setVerificationReceipt(buildVerificationReceipt(result));
      } else if (result.reason) {
        setVerifyError(result.reason);
      }
    } catch (err) {
      setVerifyError(
        err instanceof Error
          ? err.message
          : 'Falha ao executar o verificador WASM arkhe-mmr no navegador.',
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
            {t('wormgraph.title')}
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            {t('wormgraph.subtitle')}
          </p>
        </div>

        {/* On-Chain MMR Root Checkpoint Banner */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-4 sm:p-5 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <ShieldCheck className="w-4 h-4 text-secondary-fixed" />
              <h2 className="font-headline-sm text-sm font-semibold text-on-surface">
                {t('wormgraph.checkpointHeading')}
              </h2>
            </div>
            <button
              type="button"
              onClick={() => void refreshMmrCheckpoint()}
              disabled={isLoadingCheckpoint || isDemo}
              className="px-2.5 py-1 rounded-md bg-surface-container border border-outline-interactive hover:border-tertiary text-xs text-on-surface inline-flex items-center gap-1.5 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${isLoadingCheckpoint ? 'animate-spin' : ''}`} />
              <span>
                {isDemo ? t('wormgraph.checkpointLocal') : t('wormgraph.checkpointRefresh')}
              </span>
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
              publicado neste cluster ainda. Você ainda pode informar uma raiz MMR hexadecimal
              abaixo para verificação determinística local via WASM.
            </p>
          )}
        </div>

        {/* Read-Only Work Lookup */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Search className="w-4 h-4 text-tertiary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              {t('wormgraph.lookupHeading')}
            </h2>
          </div>

          <form onSubmit={handleLookupSubmit}>
            <FormField id="wormgraph-lookup" label={t('wormgraph.lookupLabel')}>
              <div className="flex flex-col sm:flex-row gap-2">
                <input
                  id="wormgraph-lookup"
                  type="text"
                  value={lookupInput}
                  onChange={(e) => setLookupInput(e.target.value)}
                  placeholder={t('wormgraph.lookupPlaceholder')}
                  className={getFormControlClassName('tertiary', 'flex-1 px-3.5 py-2 font-code-sm')}
                />
                <button
                  type="submit"
                  disabled={isSearching || !lookupInput.trim()}
                  className="px-4 py-2 rounded-lg bg-surface-container-high border border-outline-interactive hover:border-tertiary text-on-surface text-xs font-medium transition-colors inline-flex items-center justify-center gap-1.5 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                >
                  {isSearching ? (
                    <>
                      <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
                      <span>{t('wormgraph.lookupSearching')}</span>
                    </>
                  ) : (
                    <>
                      <Search className="w-4 h-4 text-tertiary" aria-hidden="true" />
                      <span>{t('wormgraph.lookupButton')}</span>
                    </>
                  )}
                </button>
              </div>
            </FormField>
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
                    setHasManualProofEdit(false);
                    clearVerificationState();
                    setProofLoadStatus(null);
                    setProofFileName(null);
                    if (isDemo) {
                      const demoProof =
                        getDemoProofForWork(w.signature) ?? getDemoProofForWork(w.recordHashHex);
                      if (demoProof) {
                        setProofInput(demoProof);
                      }
                    }
                  }}
                  className="px-2.5 py-1 rounded-md bg-surface-container border border-outline-interactive hover:border-tertiary text-xs font-code-sm text-on-surface transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
                >
                  {truncateAddress(w.signature, 6, 4)}
                </button>
              ))}
            </div>
          )}

          {searchError && (
            <StatusBanner variant="error">
              <span>{searchError}</span>
            </StatusBanner>
          )}

          {selectedWork &&
            (() => {
              const selectedWorkExplorerUrl = getRecordExplorerUrl(selectedWork);
              return (
                <div className="p-4 rounded-xl bg-surface-container border border-outline-variant space-y-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <GitBranch className="w-4 h-4 text-secondary-fixed" />
                      <span className="text-sm font-semibold text-on-surface">
                        Registro SPL Memo ({selectedWork.version})
                      </span>
                    </div>
                    {selectedWorkExplorerUrl ? (
                      <a
                        href={selectedWorkExplorerUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="inline-flex items-center gap-1 text-xs text-tertiary hover:underline"
                      >
                        <span>Solana Explorer</span>
                        <ExternalLink className="w-3.5 h-3.5" />
                      </a>
                    ) : (
                      <span className="inline-flex items-center px-2 py-0.5 rounded-md bg-surface-container-low border border-outline-variant text-[11px] text-on-surface-variant">
                        {t('wormgraph.demoRecordBadge')}
                      </span>
                    )}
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
              );
            })()}
        </div>

        {/* Client-Side AKG-MMR-v2 WASM Verification Form (No Wallet / Gas Needed) */}
        <form
          onSubmit={handleVerifySubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <FileCheck2 className="w-4 h-4 text-primary" aria-hidden="true" />
              <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                {t('wormgraph.verifyHeading')}
              </h2>
            </div>
            {isDemo && (
              <button
                type="button"
                onClick={() => void handleLoadDemoProof()}
                disabled={isLoadingDemoProof || works.length === 0}
                className="px-3 py-1.5 rounded-lg bg-surface-container border border-outline-interactive hover:border-tertiary text-xs font-medium text-on-surface transition-colors inline-flex items-center gap-1.5 disabled:opacity-50 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
              >
                {isLoadingDemoProof ? (
                  <>
                    <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                    <span>{t('wormgraph.loadingDemoProofButton')}</span>
                  </>
                ) : (
                  <>
                    <Sparkles className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                    <span>{t('wormgraph.loadDemoProofButton')}</span>
                  </>
                )}
              </button>
            )}
          </div>

          <FormField id="verify-hash" label={t('wormgraph.verifyHashLabel')}>
            <input
              id="verify-hash"
              type="text"
              value={recordHashHex}
              onChange={(e) => {
                setRecordHashHex(e.target.value);
                clearVerificationState();
              }}
              placeholder="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2 font-code-sm')}
            />
          </FormField>

          <FormField
            id="verify-root"
            label={t('wormgraph.verifyRootLabel')}
            labelAction={
              mmrCheckpoint ? (
                <button
                  type="button"
                  onClick={() => {
                    setExpectedRootOverride(null);
                    clearVerificationState();
                  }}
                  className="text-[11px] text-tertiary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary rounded"
                >
                  {t('wormgraph.verifyUseCheckpointRoot')}
                </button>
              ) : undefined
            }
          >
            <input
              id="verify-root"
              type="text"
              value={expectedRootHex}
              onChange={(e) => {
                setExpectedRootOverride(e.target.value);
                clearVerificationState();
              }}
              placeholder="Raiz MMR BLAKE3 de 64 caracteres hexadecimais..."
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2 font-code-sm')}
            />
          </FormField>

          <FileDropzone
            id="verify-proof-file"
            accept=".json,application/json"
            onFileSelect={(file) => void handleProofFileSelect(file)}
            title={
              proofFileName
                ? t('wormgraph.proofDropzoneSelected', { fileName: proofFileName })
                : t('wormgraph.proofDropzoneEmpty')
            }
            description={t('wormgraph.proofDropzoneDescription')}
          />

          <FormField
            id="verify-proof"
            label={t('wormgraph.verifyProofLabel')}
            labelAction={
              activeDemoProof ? (
                <button
                  type="button"
                  onClick={() => {
                    setProofInput(activeDemoProof);
                    setProofFileName(null);
                    setHasManualProofEdit(false);
                    clearVerificationState();
                    setProofLoadStatus(null);
                  }}
                  className="text-[11px] text-tertiary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary rounded"
                >
                  {t('wormgraph.verifyLoadDemoProof')}
                </button>
              ) : undefined
            }
          >
            <textarea
              id="verify-proof"
              rows={4}
              value={proofInput}
              onChange={(e) => {
                setProofInput(e.target.value);
                clearVerificationState();
                setHasManualProofEdit(true);
                setProofLoadStatus(null);
              }}
              placeholder='{"profile":"AKG-MMR-v2","leaf_index":0,"total_leaves":1,"hashes":[],"directions":[]}'
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2 font-code-sm')}
            />
            {activeDemoProof && (
              <p className="text-[11px] text-secondary-fixed">
                {t('wormgraph.verifyDemoProofReady')}
              </p>
            )}
          </FormField>

          {proofLoadStatus && (
            <StatusBanner variant="status" dataTestId="wormgraph-proof-load-status">
              <span>{proofLoadStatus}</span>
            </StatusBanner>
          )}

          {verifyError && (
            <StatusBanner variant="error">
              <span>{verifyError}</span>
            </StatusBanner>
          )}

          {verificationResult?.valid && verificationReceipt && (
            <StatusBanner
              variant="success"
              action={
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void handleCopyReceipt()}
                    className="px-2.5 py-1.5 rounded-md bg-surface-container-low hover:bg-surface-container border border-outline-interactive hover:border-outline text-xs font-medium text-on-surface inline-flex items-center gap-1.5 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    {receiptCopied ? (
                      <>
                        <Check className="w-3.5 h-3.5 text-secondary-fixed" aria-hidden="true" />
                        <span>{t('wormgraph.receiptCopiedButton')}</span>
                      </>
                    ) : (
                      <>
                        <Copy className="w-3.5 h-3.5" aria-hidden="true" />
                        <span>{t('wormgraph.copyReceiptButton')}</span>
                      </>
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={handleDownloadReceipt}
                    className="px-2.5 py-1.5 rounded-md bg-surface-container-low hover:bg-surface-container border border-outline-interactive hover:border-outline text-xs font-medium text-on-surface inline-flex items-center gap-1.5 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    <Download className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>{t('wormgraph.downloadReceiptButton')}</span>
                  </button>
                </div>
              }
            >
              <div className="space-y-1">
                <span>
                  Prova <code className="font-code-sm">{verificationResult.profile}</code>{' '}
                  verificada localmente via WASM contra a raiz{' '}
                  <code className="font-code-sm">
                    0x{verificationResult.expectedRootHex.slice(0, 16)}...
                  </code>
                  !
                </span>
                {receiptError && <p className="text-error text-[11px]">{receiptError}</p>}
              </div>
            </StatusBanner>
          )}

          <div className="flex justify-end">
            <button
              type="submit"
              disabled={!recordHashHex.trim() || !proofInput.trim() || isVerifying}
              className="px-4 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors inline-flex items-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
            >
              {isVerifying ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>{t('wormgraph.verifyingButton')}</span>
                </>
              ) : (
                <>
                  <FileCheck2 className="w-4 h-4" />
                  <span>{t('wormgraph.verifyButton')}</span>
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
