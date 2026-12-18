import { useWallet } from '@solana/wallet-adapter-react';
import { PublicKey } from '@solana/web3.js';
import {
  CheckCircle2,
  Cpu,
  ExternalLink,
  FileCode2,
  Loader2,
  Send,
  ShieldCheck,
} from 'lucide-react';
import { type ChangeEvent, type FormEvent, useMemo, useState } from 'react';
import {
  ARKHE_MEMO_VERSION,
  buildAnchorRecordTx,
  encodeArkheMemoPayload,
  MAX_METADATA_URI_BYTES,
  MAX_SPL_MEMO_BYTES,
  SOLANA_TX_PACKET_LIMIT_BYTES,
} from '../anchor/client';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { FileDropzone } from '../components/FileDropzone';
import { FormField } from '../components/FormField';
import { getFormControlClassName } from '../components/formStyles';
import { StatusBanner } from '../components/StatusBanner';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';
import { computeHash } from '../gpu/hash';
import { useSolanaCopy } from '../i18n/solanaCopy';
import { bytesToHex, SPL_MEMO_PROGRAM_ID, truncateAddress } from '../solana/config';
import { DEMO_AUTHORITY_ADDRESS } from '../solana/demoWorkspace';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { useInputBoundResult } from '../solana/useInputBoundResult';

export default function WorkRegistrationC2Pa() {
  const { connected, publicKey } = useWallet();
  const { mode, works, executeAnchorTransaction, registerDemoWork, getRecordExplorerUrl } =
    useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const isDemo = mode === 'demo';
  const effectiveAuthority = useMemo(
    () => (isDemo ? new PublicKey(DEMO_AUTHORITY_ADDRESS) : publicKey),
    [isDemo, publicKey],
  );

  const [selectedFileName, setSelectedFileName] = useState<string | null>(null);
  const [selectedFileSize, setSelectedFileSize] = useState<number | null>(null);
  const [textPayload, setTextPayload] = useState('');
  const [isHashing, setIsHashing] = useState(false);
  const [hashBytes, setHashBytes] = useState<Uint8Array | null>(null);
  const [hashBackend, setHashBackend] = useState<string | null>(null);
  const [hashTimeMs, setHashTimeMs] = useState<number | null>(null);
  const [hashError, setHashError] = useState<string | null>(null);

  const [metadataUri, setMetadataUri] = useState('');
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const hashHex = useMemo(() => (hashBytes ? bytesToHex(hashBytes) : ''), [hashBytes]);
  const registrationInputKey = JSON.stringify([hashHex, metadataUri]);
  const [lastSignature, setLastSignature] = useInputBoundResult<string>(registrationInputKey);

  const memoPreview = useMemo(() => {
    if (!hashBytes || !effectiveAuthority || !metadataUri.trim()) return null;
    try {
      const encoded = encodeArkheMemoPayload({
        authority: effectiveAuthority,
        recordHash: hashBytes,
        metadataUri,
      });
      return {
        bytesLength: encoded.bytes.byteLength,
        serialized: encoded.serialized,
        error: null as string | null,
      };
    } catch (err) {
      return {
        bytesLength: 0,
        serialized: '',
        error: err instanceof Error ? err.message : 'Payload SPL Memo inválido.',
      };
    }
  }, [hashBytes, effectiveAuthority, metadataUri]);

  const runHash = async (bytes: Uint8Array, label: string) => {
    setIsHashing(true);
    setHashError(null);
    setSubmitError(null);
    try {
      const result = await computeHash(bytes);
      setHashBytes(result.hash);
      setHashBackend(result.backend);
      setHashTimeMs(result.timeMs);
      setSelectedFileName(label);
      setSelectedFileSize(bytes.byteLength);
    } catch (err) {
      setHashError(
        err instanceof Error ? err.message : 'Falha ao calcular resumo BLAKE3 no navegador.',
      );
    } finally {
      setIsHashing(false);
    }
  };

  const handleFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const input = event.target;
    const file = input.files?.[0];
    if (!file) return;
    setHashError(null);
    try {
      const buffer = await file.arrayBuffer();
      await runHash(new Uint8Array(buffer), file.name);
    } catch (err) {
      setHashError(
        err instanceof Error ? err.message : 'Falha ao ler o arquivo selecionado no navegador.',
      );
    } finally {
      input.value = '';
    }
  };

  const handleHashText = async () => {
    if (!textPayload.trim()) {
      setHashError(
        'Informe um conteúdo de texto ou selecione um arquivo para gerar o hash BLAKE3.',
      );
      return;
    }
    const bytes = new TextEncoder().encode(textPayload);
    await runHash(bytes, 'Payload textual (UTF-8)');
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    setSubmitError(null);
    setLastSignature(null);

    if (!isDemo && (!connected || !publicKey)) {
      setSubmitError('Conecte sua carteira Solana antes de assinar a ancoragem SPL Memo.');
      return;
    }
    if (!hashBytes) {
      setSubmitError('Selecione um arquivo ou calcule o resumo BLAKE3 antes de ancorar.');
      return;
    }
    const trimmedUri = metadataUri.trim();
    if (!trimmedUri) {
      setSubmitError('Informe uma URI de metadados C2PA válida (ex.: ipfs://... ou https://...).');
      return;
    }

    if (!effectiveAuthority) {
      setSubmitError('Autoridade indisponível para codificação do manifesto SPL Memo.');
      return;
    }

    try {
      encodeArkheMemoPayload({
        authority: effectiveAuthority,
        recordHash: hashBytes,
        metadataUri: trimmedUri,
      });
    } catch (err) {
      setSubmitError(err instanceof Error ? err.message : 'Payload SPL Memo inválido.');
      return;
    }

    if (isDemo) {
      const demoRes = registerDemoWork({
        recordHashHex: hashHex,
        metadataUri: trimmedUri,
        title: selectedFileName ?? undefined,
      });
      setLastSignature(demoRes.signature);
      return;
    }

    setIsSubmitting(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: 'anchorMemo',
        summary: t('registration.summaryLive', {
          hash: hashHex.slice(0, 10),
          uri: trimmedUri,
        }),
        buildTransaction: async () => {
          const { transaction } = await buildAnchorRecordTx({
            authority: effectiveAuthority,
            recordHash: hashBytes,
            metadataUri: trimmedUri,
          });
          return transaction;
        },
        onConfirmed: (sig) => {
          setLastSignature(sig);
        },
      });
      if (!result) {
        setSubmitError(
          'A transação SPL Memo não foi confirmada. Consulte o painel Atividade Anchor & RPC ao lado para detalhes ou tentar novamente.',
        );
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): BLAKE3 Hashing + Work Registration Form */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            {t('registration.title')}
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Calcule o resumo criptográfico BLAKE3 localmente (WebGPU / WASM) e registre o manifesto
            canônico <code className="font-code-sm text-primary">{ARKHE_MEMO_VERSION}</code> via{' '}
            <code className="font-code-sm text-tertiary">SPL Memo v2</code> — sem depósito de
            aluguel (rent) por conta PDA.
          </p>
        </div>

        {!isDemo && !connected && (
          <ConnectWalletBanner actionLabel={t('registration.walletActionLabel')} />
        )}

        {/* Step 1: Local BLAKE3 Hash Computation */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Cpu className="w-4 h-4 text-tertiary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              {t('registration.step1Heading')}
            </h2>
          </div>

          <FileDropzone
            id="c2pa-file-upload"
            onChange={handleFileChange}
            title={
              selectedFileName
                ? t('registration.dropzoneSelected', { fileName: selectedFileName })
                : t('registration.dropzoneEmpty')
            }
            description={t('registration.dropzoneDescription')}
          />

          <FormField id="payload-text" label={t('registration.textInputLabel')}>
            <div className="flex flex-col sm:flex-row gap-2">
              <input
                id="payload-text"
                type="text"
                value={textPayload}
                onChange={(e) => setTextPayload(e.target.value)}
                placeholder="Ex.: urn:c2pa:claim:obra-042"
                className={getFormControlClassName('tertiary', 'flex-1 px-3.5 py-2')}
              />
              <button
                type="button"
                onClick={() => void handleHashText()}
                disabled={isHashing}
                className="px-4 py-2 rounded-lg bg-surface-container-high border border-outline-interactive hover:border-tertiary text-on-surface text-xs font-medium transition-colors inline-flex items-center justify-center gap-1.5 disabled:opacity-60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
              >
                {isHashing ? (
                  <>
                    <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
                    <span>{t('registration.hashingButton')}</span>
                  </>
                ) : (
                  <>
                    <FileCode2 className="w-4 h-4 text-tertiary" aria-hidden="true" />
                    <span>{t('registration.hashButton')}</span>
                  </>
                )}
              </button>
            </div>
          </FormField>

          {hashError && (
            <StatusBanner variant="error">
              <span>{hashError}</span>
            </StatusBanner>
          )}

          {hashBytes && (
            <StatusBanner variant="status" icon={null} className="p-4 rounded-xl">
              <div className="space-y-2">
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <span className="inline-flex items-center gap-1.5 text-secondary-fixed font-medium">
                    <CheckCircle2 className="w-4 h-4" aria-hidden="true" />
                    <span>
                      {t('registration.hashComputed', {
                        backend: hashBackend?.toUpperCase() ?? '',
                      })}
                    </span>
                  </span>
                  <span className="font-code-sm text-on-surface-variant tabular-nums">
                    {hashTimeMs !== null ? `${hashTimeMs.toFixed(2)} ms` : ''}{' '}
                    {selectedFileSize !== null
                      ? `· ${selectedFileSize.toLocaleString('pt-BR')} bytes`
                      : ''}
                  </span>
                </div>
                <div className="font-code-sm text-xs text-tertiary break-all bg-surface-container-lowest/80 rounded-lg p-2.5 border border-outline-variant/40">
                  0x{hashHex}
                </div>
                <div className="text-xs text-on-surface-variant flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span>Programa de registro:</span>
                  <code className="font-code-sm text-on-surface break-all">
                    {SPL_MEMO_PROGRAM_ID.toBase58()}
                  </code>
                  <span className="text-secondary-fixed">
                    · sem custo adicional de armazenamento
                  </span>
                </div>
              </div>
            </StatusBanner>
          )}
        </div>

        {/* Step 2: Metadata URI & Submit SPL Memo */}
        <form
          onSubmit={handleSubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4"
        >
          <div className="flex items-center gap-2">
            <ShieldCheck className="w-4 h-4 text-primary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              {t('registration.step2Heading')}
            </h2>
          </div>

          <FormField
            id="metadata-uri"
            label={`URI de Metadados (IPFS, Arweave ou HTTPS — máx. ${MAX_METADATA_URI_BYTES} bytes UTF-8)`}
          >
            <input
              id="metadata-uri"
              type="text"
              value={metadataUri}
              onChange={(e) => setMetadataUri(e.target.value)}
              placeholder="ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi"
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
            />
          </FormField>

          {memoPreview && !memoPreview.error && (
            <div className="p-3 rounded-lg bg-surface-container border border-outline-variant/60 space-y-1.5 text-xs">
              <div className="flex items-center justify-between gap-2 text-on-surface-variant">
                <span>Payload canônico ({ARKHE_MEMO_VERSION}):</span>
                <code className="font-code-sm text-secondary-fixed tabular-nums">
                  {memoPreview.bytesLength} / {MAX_SPL_MEMO_BYTES} bytes (pacote máx.{' '}
                  {SOLANA_TX_PACKET_LIMIT_BYTES} B)
                </code>
              </div>
              <p className="font-code-sm text-[11px] text-on-surface-variant break-all">
                {memoPreview.serialized}
              </p>
            </div>
          )}

          {memoPreview?.error && (
            <StatusBanner variant="error">
              <span>{memoPreview.error}</span>
            </StatusBanner>
          )}

          {submitError && (
            <StatusBanner variant="error">
              <span>{submitError}</span>
            </StatusBanner>
          )}

          {lastSignature &&
            (() => {
              const lastSignatureExplorerUrl = getRecordExplorerUrl({
                signature: lastSignature,
                isDemo,
              });
              return (
                <StatusBanner
                  variant="success"
                  action={
                    lastSignatureExplorerUrl ? (
                      <a
                        href={lastSignatureExplorerUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="inline-flex items-center gap-1 text-xs font-medium text-tertiary hover:underline shrink-0"
                      >
                        <span>Explorer</span>
                        <ExternalLink className="w-3.5 h-3.5" aria-hidden="true" />
                      </a>
                    ) : undefined
                  }
                >
                  <span>
                    {isDemo ? t('registration.successDemo') : t('registration.successLive')}
                    <code className="font-code-sm break-all">{lastSignature}</code>
                  </span>
                </StatusBanner>
              );
            })()}

          <div className="flex items-center justify-end gap-3 pt-1">
            <button
              type="submit"
              disabled={
                (!isDemo && !connected) || !hashBytes || isSubmitting || Boolean(memoPreview?.error)
              }
              className="px-4 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors inline-flex items-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
            >
              {isSubmitting ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>{t('registration.submitting')}</span>
                </>
              ) : (
                <>
                  <Send className="w-4 h-4" />
                  <span>
                    {isDemo ? t('registration.submitDemo') : t('registration.submitLive')}
                  </span>
                </>
              )}
            </button>
          </div>
        </form>

        {/* Recent Wallet-Scoped Anchored Works */}
        {works.length > 0 && (
          <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 space-y-3">
            <h2 className="font-headline-sm text-sm font-semibold text-on-surface">
              {t('registration.recentHeading', { count: works.length })}
            </h2>
            <div className="divide-y divide-outline-variant/50">
              {works.slice(0, 5).map((item) => {
                const explorerUrl = getRecordExplorerUrl(item);
                return (
                  <div
                    key={item.signature}
                    className="py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs"
                  >
                    <div className="min-w-0">
                      <p className="font-code-sm text-on-surface truncate">{item.metadataUri}</p>
                      <p className="font-code-sm text-[11px] text-tertiary">
                        0x{item.recordHashHex.slice(0, 16)}... · tx{' '}
                        {truncateAddress(item.signature, 6, 6)}
                      </p>
                    </div>
                    {explorerUrl ? (
                      <a
                        href={explorerUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="inline-flex items-center gap-1 text-xs text-tertiary hover:underline shrink-0"
                      >
                        <span>Explorer</span>
                        <ExternalLink className="w-3.5 h-3.5" />
                      </a>
                    ) : (
                      <span className="inline-flex items-center px-2 py-0.5 rounded-md bg-surface-container border border-outline-variant text-[11px] text-on-surface-variant shrink-0">
                        {t('registration.localRecordBadge')}
                      </span>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </section>

      {/* Right Column (35%): Anchor & RPC Activity */}
      <ActivityFeedPanel />
    </div>
  );
}
