import { useMemo, useState, type ChangeEvent, type FormEvent } from 'react';
import { useWallet } from '@solana/wallet-adapter-react';
import {
  Upload,
  Cpu,
  ShieldCheck,
  FileCode2,
  Loader2,
  AlertCircle,
  CheckCircle2,
  Send,
} from 'lucide-react';
import { computeHash } from '../gpu/hash';
import { buildAnchorRecordTx, deriveWorkPda } from '../anchor/client';
import { bytesToHex, getArkheProgramId } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';

export default function WorkRegistrationC2Pa() {
  const { connected, publicKey } = useWallet();
  const { executeAnchorTransaction } = useSolanaWorkspace();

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
  const [lastSignature, setLastSignature] = useState<string | null>(null);

  const hashHex = useMemo(() => (hashBytes ? bytesToHex(hashBytes) : ''), [hashBytes]);

  const derivedPda = useMemo(() => {
    if (!hashBytes) return null;
    try {
      const [pda, bump] = deriveWorkPda(hashBytes, getArkheProgramId());
      return { address: pda.toBase58(), bump };
    } catch {
      return null;
    }
  }, [hashBytes]);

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
        err instanceof Error ? err.message : 'Falha ao calcular resumo BLAKE3 no navegador.'
      );
    } finally {
      setIsHashing(false);
    }
  };

  const handleFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    const buffer = await file.arrayBuffer();
    await runHash(new Uint8Array(buffer), file.name);
  };

  const handleHashText = async () => {
    if (!textPayload.trim()) {
      setHashError('Informe um conteúdo de texto ou selecione um arquivo para gerar o hash BLAKE3.');
      return;
    }
    const bytes = new TextEncoder().encode(textPayload);
    await runHash(bytes, 'Payload textual (UTF-8)');
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    setSubmitError(null);
    setLastSignature(null);

    if (!connected || !publicKey) {
      setSubmitError('Conecte sua carteira Solana antes de assinar a transação anchorRecord.');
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

    setIsSubmitting(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: 'anchorRecord',
        summary: `Ancoragem BLAKE3 0x${hashHex.slice(0, 10)}... · ${trimmedUri}`,
        buildTransaction: async () => {
          const { transaction } = await buildAnchorRecordTx({
            authority: publicKey,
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
          'A transação não foi confirmada. Consulte o painel Atividade Anchor & RPC ao lado para detalhes ou tentar novamente.'
        );
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): BLAKE3 Hashing + Anchor Record Form */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Registrar Obra e Ancorar Proveniência
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Calcule o resumo criptográfico BLAKE3 localmente (WebGPU / WASM) e registre o PDA
            determinístico no programa <code className="font-code-sm text-primary">arkhe_verify</code>{' '}
            via <code className="font-code-sm text-tertiary">anchorRecord</code>.
          </p>
        </div>

        {!connected && (
          <ConnectWalletBanner actionLabel="assinar e enviar transações anchorRecord na Solana" />
        )}

        {/* Step 1: Local BLAKE3 Hash Computation */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Cpu className="w-4 h-4 text-tertiary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              1. Cálculo Local do Resumo BLAKE3
            </h2>
          </div>

          <label className="block border border-dashed border-outline-variant hover:border-tertiary rounded-xl p-6 text-center cursor-pointer bg-surface-container/60 transition-colors">
            <input type="file" onChange={handleFileChange} className="sr-only" />
            <Upload className="w-6 h-6 text-tertiary mx-auto" />
            <p className="text-sm font-medium text-on-surface mt-2">
              {selectedFileName
                ? `Selecionado: ${selectedFileName}`
                : 'Clique para selecionar um arquivo (imagem, áudio, modelo ou documento)'}
            </p>
            <p className="text-xs text-on-surface-variant mt-1">
              O arquivo não sai do seu dispositivo — apenas o resumo BLAKE3 de 32 bytes é enviado à
              Solana.
            </p>
          </label>

          <div className="space-y-2">
            <label
              htmlFor="payload-text"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Ou calcule o resumo diretamente a partir de texto / manifesto C2PA JSON:
            </label>
            <div className="flex flex-col sm:flex-row gap-2">
              <input
                id="payload-text"
                type="text"
                value={textPayload}
                onChange={(e) => setTextPayload(e.target.value)}
                placeholder="Ex.: urn:c2pa:claim:obra-042"
                className="flex-1 bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2 text-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-tertiary"
              />
              <button
                type="button"
                onClick={() => void handleHashText()}
                disabled={isHashing}
                className="px-4 py-2 rounded-lg bg-surface-container-high border border-outline-variant hover:border-tertiary text-on-surface text-xs font-medium transition-colors inline-flex items-center justify-center gap-1.5 disabled:opacity-60"
              >
                {isHashing ? (
                  <>
                    <Loader2 className="w-4 h-4 animate-spin" />
                    <span>Calculando...</span>
                  </>
                ) : (
                  <>
                    <FileCode2 className="w-4 h-4 text-tertiary" />
                    <span>Calcular BLAKE3</span>
                  </>
                )}
              </button>
            </div>
          </div>

          {hashError && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>{hashError}</span>
            </div>
          )}

          {hashBytes && (
            <div className="p-4 rounded-xl bg-surface-container border border-secondary-fixed/30 space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <span className="inline-flex items-center gap-1.5 text-secondary-fixed font-medium">
                  <CheckCircle2 className="w-4 h-4" />
                  <span>BLAKE3 calculado ({hashBackend?.toUpperCase()})</span>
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
              {derivedPda && (
                <div className="text-xs text-on-surface-variant flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span>PDA derivado (bump {derivedPda.bump}):</span>
                  <code className="font-code-sm text-on-surface break-all">
                    {derivedPda.address}
                  </code>
                </div>
              )}
            </div>
          )}
        </div>

        {/* Step 2: Metadata URI & Submit anchorRecord */}
        <form
          onSubmit={handleSubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4"
        >
          <div className="flex items-center gap-2">
            <ShieldCheck className="w-4 h-4 text-primary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              2. Metadados C2PA e Assinatura On-Chain
            </h2>
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="metadata-uri"
              className="block text-xs font-medium text-on-surface-variant"
            >
              URI de Metadados (IPFS, Arweave ou HTTPS)
            </label>
            <input
              id="metadata-uri"
              type="text"
              value={metadataUri}
              onChange={(e) => setMetadataUri(e.target.value)}
              placeholder="ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi"
              className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
            />
          </div>

          {submitError && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>{submitError}</span>
            </div>
          )}

          {lastSignature && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-secondary-fixed/10 border border-secondary-fixed/30 text-xs text-secondary-fixed">
              <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" />
              <span>
                Obra ancorada com sucesso! Assinatura:{' '}
                <code className="font-code-sm break-all">{lastSignature}</code>
              </span>
            </div>
          )}

          <div className="flex items-center justify-end gap-3 pt-1">
            <button
              type="submit"
              disabled={!connected || !hashBytes || isSubmitting}
              className="px-4 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors inline-flex items-center gap-2"
            >
              {isSubmitting ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>Aguardando assinatura...</span>
                </>
              ) : (
                <>
                  <Send className="w-4 h-4" />
                  <span>Assinar e Ancorar (anchorRecord)</span>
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
