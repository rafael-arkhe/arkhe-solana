import { useWallet } from '@solana/wallet-adapter-react';
import { PublicKey } from '@solana/web3.js';
import {
  CheckCircle2,
  Cpu,
  ExternalLink,
  FileCode2,
  KeyRound,
  Loader2,
  Send,
  ShieldCheck,
  Upload,
} from 'lucide-react';
import { type ChangeEvent, type FormEvent, useMemo, useState } from 'react';
import {
  ANCHOR_AUTH_DOMAIN,
  buildAnchorRecordTx,
  encodeArkheMemoPayload,
  MAX_WORK_METADATA_URI_BYTES,
  parseAnchorAuthorization,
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
import {
  bytesToHex,
  getArkheProgramId,
  isLiveAnchorIssuerConfigured,
  truncateAddress,
} from '../solana/config';
import { DEMO_AUTHORITY_ADDRESS } from '../solana/demoWorkspace';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { useInputBoundResult } from '../solana/useInputBoundResult';

export default function WorkRegistrationC2Pa() {
  const { connected, publicKey } = useWallet();
  const {
    mode,
    setMode,
    works,
    mmrCheckpoint,
    telemetry,
    programId,
    executeAnchorTransaction,
    registerDemoWork,
    getRecordExplorerUrl,
  } = useSolanaWorkspace();
  const { t } = useSolanaCopy();
  const isDemo = mode === 'demo';
  const liveAnchorIssuerAvailable = isLiveAnchorIssuerConfigured();
  const activeProgramId = programId || getArkheProgramId().toBase58();
  const checkpointAuthority = mmrCheckpoint?.authority ?? null;
  const currentSlot = telemetry?.slot ?? null;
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
  const [anchorAuthInput, setAnchorAuthInput] = useState('');
  const [anchorAuthFileName, setAnchorAuthFileName] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const hashHex = useMemo(() => (hashBytes ? bytesToHex(hashBytes) : ''), [hashBytes]);
  const registrationInputKey = JSON.stringify([hashHex, metadataUri, anchorAuthInput]);
  const [lastSignature, setLastSignature] = useInputBoundResult<string>(registrationInputKey);

  const parsedAnchorAuth = useMemo(() => {
    if (isDemo || !anchorAuthInput.trim()) return null;
    return parseAnchorAuthorization(anchorAuthInput, {
      expectedCheckpointAuthority: checkpointAuthority,
      currentSlot,
    });
  }, [isDemo, anchorAuthInput, checkpointAuthority, currentSlot]);

  const metadataPreview = useMemo(() => {
    if (!hashBytes || !effectiveAuthority || !metadataUri.trim()) return null;
    try {
      const encoded = encodeArkheMemoPayload({
        authority: effectiveAuthority,
        recordHash: hashBytes,
        metadataUri,
      });
      const uriBytes = new TextEncoder().encode(encoded.payload.metadata_uri).byteLength;
      if (uriBytes > MAX_WORK_METADATA_URI_BYTES) {
        return {
          uriBytes,
          serialized: '',
          error: `A URI de metadados C2PA excede o limite máximo de ${MAX_WORK_METADATA_URI_BYTES} bytes UTF-8 para a conta PDA Work (${uriBytes} bytes).`,
        };
      }
      return {
        uriBytes,
        serialized: encoded.serialized,
        error: null as string | null,
      };
    } catch (err) {
      return {
        uriBytes: 0,
        serialized: '',
        error:
          err instanceof Error ? err.message : 'Metadados da obra inválidos para anchor_record.',
      };
    }
  }, [hashBytes, effectiveAuthority, metadataUri]);

  const runHash = async (bytes: Uint8Array, label: string) => {
    setIsHashing(true);
    setHashError(null);
    setSubmitError(null);
    setLastSignature(null);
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

  const handleFileSelect = async (file: File) => {
    setHashError(null);
    try {
      const buffer = await file.arrayBuffer();
      await runHash(new Uint8Array(buffer), file.name);
    } catch (err) {
      setLastSignature(null);
      setHashError(
        err instanceof Error ? err.message : 'Falha ao ler o arquivo selecionado no navegador.',
      );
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

  const handleAnchorAuthFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    setSubmitError(null);
    try {
      const text = await file.text();
      setAnchorAuthInput(text);
      setAnchorAuthFileName(file.name);
    } catch (err) {
      setSubmitError(
        err instanceof Error
          ? err.message
          : 'Não foi possível ler o arquivo de pré-autorização ARKHE-ANCHOR-V1.',
      );
    } finally {
      event.target.value = '';
    }
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    setSubmitError(null);
    setLastSignature(null);

    if (!isDemo && (!connected || !publicKey)) {
      setSubmitError('Conecte sua carteira Solana antes de assinar a ancoragem anchor_record.');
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
      setSubmitError('Autoridade indisponível para codificação dos metadados da conta PDA Work.');
      return;
    }

    try {
      const encoded = encodeArkheMemoPayload({
        authority: effectiveAuthority,
        recordHash: hashBytes,
        metadataUri: trimmedUri,
      });
      const uriBytes = new TextEncoder().encode(encoded.payload.metadata_uri).byteLength;
      if (uriBytes > MAX_WORK_METADATA_URI_BYTES) {
        setSubmitError(
          `A URI de metadados C2PA excede o limite máximo de ${MAX_WORK_METADATA_URI_BYTES} bytes UTF-8 para a conta PDA Work.`,
        );
        return;
      }
    } catch (err) {
      setSubmitError(
        err instanceof Error ? err.message : 'Metadados da obra inválidos para anchor_record.',
      );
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

    const authResult = parseAnchorAuthorization(anchorAuthInput, {
      expectedCheckpointAuthority: checkpointAuthority,
      currentSlot,
    });
    if (!authResult.ok) {
      setSubmitError(authResult.error);
      return;
    }

    setIsSubmitting(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: 'anchorRecord',
        summary: t('registration.summaryLive', {
          hash: hashHex.slice(0, 12),
          uri: trimmedUri,
        }),
        buildTransaction: async () => {
          const { transaction } = await buildAnchorRecordTx({
            authority: publicKey!,
            recordHash: hashBytes,
            metadataUri: trimmedUri,
            authorization: authResult.authorization,
          });
          return transaction;
        },
        onConfirmed: (sig) => setLastSignature(sig),
      });
      if (!result) {
        setSubmitError(t('registration.errorTxUnconfirmed'));
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  const isLiveAuthReady = isDemo || Boolean(parsedAnchorAuth?.ok);
  const showLiveIssuerBanner = !isDemo && !liveAnchorIssuerAvailable && !parsedAnchorAuth?.ok;

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): BLAKE3 Hashing + Work Registration Form */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            {t('registration.title')}
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Calcule o resumo criptográfico BLAKE3 localmente (WebGPU / WASM) e registre a obra via{' '}
            <code className="font-code-sm text-primary">anchor_record</code> inicializando a conta
            PDA <code className="font-code-sm text-tertiary">Work</code> (
            <code className="font-code-sm">[b&quot;work&quot;, record_hash]</code>) com
            pré-autorização Ed25519{' '}
            <code className="font-code-sm text-primary">{ANCHOR_AUTH_DOMAIN}</code>.
          </p>
        </div>

        {showLiveIssuerBanner && (
          <StatusBanner
            variant="info"
            dataTestId="live-anchor-issuer-banner"
            title={t('registration.liveIssuerMissingTitle')}
            className="rounded-xl p-4 sm:items-center border-solana-warning-border bg-solana-warning-soft"
            action={
              <button
                type="button"
                onClick={() => setMode('demo')}
                className="px-3.5 py-2 rounded-lg border border-solana-warning-border bg-surface-container hover:bg-surface-container-high text-solana-warning text-xs font-medium transition-colors whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container"
              >
                {t('registration.switchToDemoCta')}
              </button>
            }
          >
            <p className="text-xs text-on-surface-variant">
              {t('registration.liveIssuerMissingDescription')}
            </p>
          </StatusBanner>
        )}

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
            onFileSelect={(file) => void handleFileSelect(file)}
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
                  <span>Programa de ancoragem (arkhe_verify):</span>
                  <code className="font-code-sm text-on-surface break-all">{activeProgramId}</code>
                  <span className="text-secondary-fixed">· anchor_record (PDA Work)</span>
                </div>
              </div>
            </StatusBanner>
          )}
        </div>

        {/* Step 2: Metadata URI, ARKHE-ANCHOR-V1 Pre-Authorization & Submit anchor_record */}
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
            label={`URI de Metadados C2PA (IPFS, Arweave ou HTTPS — máx. ${MAX_WORK_METADATA_URI_BYTES} bytes UTF-8 na PDA Work)`}
          >
            <input
              id="metadata-uri"
              type="text"
              value={metadataUri}
              onChange={(e) => {
                setMetadataUri(e.target.value);
                setLastSignature(null);
              }}
              placeholder="ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi"
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
            />
          </FormField>

          {metadataPreview && !metadataPreview.error && (
            <div className="p-3 rounded-lg bg-surface-container border border-outline-variant/60 space-y-1.5 text-xs">
              <div className="flex items-center justify-between gap-2 text-on-surface-variant">
                <span>Metadados para anchor_record (PDA Work):</span>
                <code className="font-code-sm text-secondary-fixed tabular-nums">
                  {metadataPreview.uriBytes} / {MAX_WORK_METADATA_URI_BYTES} bytes UTF-8 (pacote
                  máx. {SOLANA_TX_PACKET_LIMIT_BYTES} B)
                </code>
              </div>
              <p className="font-code-sm text-[11px] text-on-surface-variant break-all">
                {metadataPreview.serialized}
              </p>
            </div>
          )}

          {metadataPreview?.error && (
            <StatusBanner variant="error">
              <span>{metadataPreview.error}</span>
            </StatusBanner>
          )}

          {!isDemo && (
            <div className="space-y-3 pt-2 border-t border-outline-variant/60">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="inline-flex items-center gap-1.5 text-xs font-medium text-on-surface">
                  <KeyRound className="w-3.5 h-3.5 text-primary" aria-hidden="true" />
                  <span>Pré-autorização Ed25519 ({ANCHOR_AUTH_DOMAIN})</span>
                </span>
                <label
                  htmlFor="anchor-auth-file"
                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-surface-container-high border border-outline-interactive hover:border-tertiary text-xs text-on-surface cursor-pointer focus-within:ring-2 focus-within:ring-tertiary"
                >
                  <Upload className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                  <span>{anchorAuthFileName ?? 'Importar JSON / base64'}</span>
                  <input
                    id="anchor-auth-file"
                    type="file"
                    accept=".json,.txt,application/json,text/plain"
                    onChange={(e) => void handleAnchorAuthFileChange(e)}
                    className="sr-only"
                  />
                </label>
              </div>

              <FormField
                id="anchor-authorization"
                label={`Pré-autorização ${ANCHOR_AUTH_DOMAIN} (JSON ou base64 com authority, signature e expiry)`}
              >
                <textarea
                  id="anchor-authorization"
                  rows={3}
                  value={anchorAuthInput}
                  onChange={(e) => {
                    setAnchorAuthInput(e.target.value);
                    setAnchorAuthFileName(null);
                  }}
                  placeholder='{"authority":"...","expirySlot":295000000,"signature":"..."} ou payload base64'
                  className={getFormControlClassName(
                    'primary',
                    'w-full px-3.5 py-2 text-xs font-code-sm',
                  )}
                />
              </FormField>

              {!anchorAuthInput.trim() && (
                <StatusBanner variant="info">
                  <span>
                    Para enviar <code className="font-code-sm">anchor_record</code> em modo Live,
                    informe ou importe uma pré-autorização Ed25519{' '}
                    <code className="font-code-sm">{ANCHOR_AUTH_DOMAIN}</code> assinada por{' '}
                    <code className="font-code-sm">checkpoint.authority</code>. O envio permanece
                    desabilitado até que uma pré-autorização válida seja fornecida.
                  </span>
                </StatusBanner>
              )}

              {parsedAnchorAuth && !parsedAnchorAuth.ok && (
                <StatusBanner variant="error">
                  <span>{parsedAnchorAuth.error}</span>
                </StatusBanner>
              )}

              {parsedAnchorAuth?.ok && (
                <StatusBanner variant="success">
                  <span>
                    Pré-autorização <code className="font-code-sm">{ANCHOR_AUTH_DOMAIN}</code>{' '}
                    validada · autoridade{' '}
                    <code className="font-code-sm">
                      {truncateAddress(parsedAnchorAuth.authorization.authority.toBase58(), 6, 6)}
                    </code>{' '}
                    · expira no slot{' '}
                    <code className="font-code-sm tabular-nums">
                      {parsedAnchorAuth.authorization.expirySlot.toLocaleString('pt-BR')}
                    </code>
                    .
                  </span>
                </StatusBanner>
              )}
            </div>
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
                (!isDemo && !connected) ||
                !hashBytes ||
                !isLiveAuthReady ||
                isSubmitting ||
                Boolean(metadataPreview?.error)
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
