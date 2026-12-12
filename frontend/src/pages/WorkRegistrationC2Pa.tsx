import { useState, type ChangeEvent, type FormEvent } from 'react';
import { useNavigate } from 'react-router-dom';
import {
  ArrowRight,
  CheckCircle2,
  Cpu,
  FileUp,
  Fingerprint,
  Loader2,
  ShieldCheck,
} from 'lucide-react';
import { computeHash } from '../gpu/hash';
import { useArkheWorkspace } from '../context/useArkheWorkspace';

const AI_MODELS = [
  'Anthropic Claude 3.5 Sonnet',
  'OpenAI GPT-4o',
  'Midjourney v6',
  'OpenAI Sora',
  'Criação Humana / Sem IA',
];

const LICENSES = [
  'CC-BY-NC 4.0 / Arkhe Web3',
  'CC-BY 4.0 / Token-2022',
  'MIT / Open Provenance',
  'Todos os Direitos Reservados',
];

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

export default function WorkRegistrationC2Pa() {
  const { registerWork } = useArkheWorkspace();
  const navigate = useNavigate();

  const [title, setTitle] = useState('');
  const [promptText, setPromptText] = useState('');
  const [aiModel, setAiModel] = useState(AI_MODELS[0]);
  const [license, setLicense] = useState(LICENSES[0]);
  const [hookFeePercent, setHookFeePercent] = useState(4.5);
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [isHashing, setIsHashing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hashPreview, setHashPreview] = useState<{
    hex: string;
    backend: string;
    timeMs: number;
    byteLength: number;
  } | null>(null);
  const [registeredId, setRegisteredId] = useState<string | null>(null);

  const buildPayloadBytes = async (): Promise<Uint8Array> => {
    if (selectedFile) {
      const buffer = await selectedFile.arrayBuffer();
      return new Uint8Array(buffer);
    }
    const encoder = new TextEncoder();
    const combined = `${title.trim()}\n${promptText.trim()}\n${aiModel}\n${license}`;
    return encoder.encode(combined);
  };

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0] ?? null;
    setSelectedFile(file);
    setHashPreview(null);
    setError(null);
    if (file && !title.trim()) {
      setTitle(file.name.replace(/\.[^.]+$/, ''));
    }
  };

  const handleComputePreview = async () => {
    if (!selectedFile && !title.trim() && !promptText.trim()) {
      setError('Informe um título/prompt ou selecione um arquivo para calcular o digest BLAKE3.');
      return;
    }
    setError(null);
    setIsHashing(true);
    try {
      const payload = await buildPayloadBytes();
      const result = await computeHash(payload);
      setHashPreview({
        hex: bytesToHex(result.hash),
        backend: result.backend,
        timeMs: result.timeMs,
        byteLength: payload.byteLength,
      });
    } catch (e) {
      console.error(e);
      setError('Não foi possível calcular o digest BLAKE3 localmente.');
    } finally {
      setIsHashing(false);
    }
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!title.trim()) {
      setError('Informe o título da obra antes de registrar.');
      return;
    }
    setError(null);
    setIsHashing(true);

    try {
      const payload = await buildPayloadBytes();
      const result = await computeHash(payload);
      const hex = bytesToHex(result.hash);

      setHashPreview({
        hex,
        backend: result.backend,
        timeMs: result.timeMs,
        byteLength: payload.byteLength,
      });

      const created = registerWork({
        title: title.trim(),
        blake3: hex,
        aiModel,
        license,
        hookFeePercent,
        promptOrSummary:
          promptText.trim() ||
          (selectedFile ? `Arquivo anexado: ${selectedFile.name}` : 'Manifesto C2PA assinado.'),
        hashBackend: result.backend,
        hashTimeMs: result.timeMs,
      });

      setRegisteredId(created.id);
    } catch (e) {
      console.error(e);
      setError('Falha ao calcular digest BLAKE3 e registrar a obra.');
    } finally {
      setIsHashing(false);
    }
  };

  return (
    <div className="space-y-6">
      <div>
        <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
          Registrar Nova Obra &amp; Manifesto C2PA
        </h1>
        <p className="text-sm text-on-surface-variant mt-1">
          Calcule o digest BLAKE3 de 32 bytes diretamente no navegador e adicione a obra ao estado
          compartilhado do painel.
        </p>
      </div>

      {registeredId && (
        <div
          data-testid="registration-success-banner"
          className="rounded-xl bg-secondary/10 border border-secondary/40 p-4 flex flex-wrap items-center justify-between gap-3"
        >
          <div className="flex items-center gap-3">
            <CheckCircle2 className="w-5 h-5 text-secondary shrink-0" />
            <div>
              <p className="text-sm font-medium text-on-surface">
                Obra registrada com digest BLAKE3 real!
              </p>
              <p className="font-code-sm text-xs text-secondary">
                Adicionada ao Painel do Criador e à trilha WormGraph MMR.
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={() => navigate('/creator')}
            className="h-9 px-4 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary transition-colors inline-flex items-center gap-1.5"
          >
            <span>Ver no Painel do Criador</span>
            <ArrowRight className="w-4 h-4" />
          </button>
        </div>
      )}

      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
        {/* Registration Form */}
        <form
          onSubmit={handleSubmit}
          className="xl:col-span-7 rounded-xl bg-surface-container-low border border-outline-variant/60 p-6 space-y-5"
        >
          <div className="space-y-1.5">
            <label htmlFor="work-title" className="block text-xs font-medium text-on-surface-variant">
              Título da Obra
            </label>
            <input
              id="work-title"
              type="text"
              required
              value={title}
              onChange={(e) => {
                setTitle(e.target.value);
                setRegisteredId(null);
              }}
              placeholder="Ex.: Topografia Latente Neural #043"
              className="w-full h-10 px-3 rounded-lg bg-surface-container-lowest border border-outline-variant/70 text-sm text-on-surface placeholder-outline focus:outline-none focus:border-tertiary"
            />
          </div>

          <div className="space-y-1.5">
            <label htmlFor="work-prompt" className="block text-xs font-medium text-on-surface-variant">
              Prompt, Conteúdo ou Notas de Proveniência
            </label>
            <textarea
              id="work-prompt"
              rows={4}
              value={promptText}
              onChange={(e) => {
                setPromptText(e.target.value);
                setHashPreview(null);
              }}
              placeholder="Descreva o prompt generativo, metadados ou conteúdo textual a ser hashed com BLAKE3..."
              className="w-full p-3 rounded-lg bg-surface-container-lowest border border-outline-variant/70 text-sm text-on-surface placeholder-outline focus:outline-none focus:border-tertiary"
            />
          </div>

          {/* File Picker */}
          <div className="space-y-1.5">
            <span className="block text-xs font-medium text-on-surface-variant">
              Arquivo de Mídia Opcional (Hash dos bytes reais)
            </span>
            <label
              htmlFor="work-file"
              className="flex flex-col items-center justify-center gap-2 p-5 rounded-xl border border-dashed border-outline-variant hover:border-tertiary bg-surface-container-lowest/70 cursor-pointer transition-colors"
            >
              <FileUp className="w-6 h-6 text-tertiary" />
              <span className="text-sm text-on-surface font-medium">
                {selectedFile ? selectedFile.name : 'Selecionar arquivo local (PNG, WAV, PDF, JSON...)'}
              </span>
              <span className="font-code-sm text-xs text-outline">
                {selectedFile
                  ? `${(selectedFile.size / 1024).toFixed(1)} KB prontos para hash BLAKE3`
                  : 'Se nenhum arquivo for enviado, o hash será calculado sobre os dados do formulário'}
              </span>
              <input id="work-file" type="file" onChange={handleFileChange} className="hidden" />
            </label>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <div className="space-y-1.5">
              <label htmlFor="work-model" className="block text-xs font-medium text-on-surface-variant">
                Modelo de IA / Origem
              </label>
              <select
                id="work-model"
                value={aiModel}
                onChange={(e) => setAiModel(e.target.value)}
                className="w-full h-10 px-3 rounded-lg bg-surface-container-lowest border border-outline-variant/70 text-sm text-on-surface focus:outline-none focus:border-tertiary"
              >
                {AI_MODELS.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </div>

            <div className="space-y-1.5">
              <label htmlFor="work-license" className="block text-xs font-medium text-on-surface-variant">
                Licença On-Chain
              </label>
              <select
                id="work-license"
                value={license}
                onChange={(e) => setLicense(e.target.value)}
                className="w-full h-10 px-3 rounded-lg bg-surface-container-lowest border border-outline-variant/70 text-sm text-on-surface focus:outline-none focus:border-tertiary"
              >
                {LICENSES.map((l) => (
                  <option key={l} value={l}>
                    {l}
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between text-xs">
              <label htmlFor="hook-fee" className="font-medium text-on-surface-variant">
                Taxa Token-2022 Transfer Hook
              </label>
              <span className="font-code-sm text-secondary font-semibold tabular-nums">
                {hookFeePercent.toFixed(1)}%
              </span>
            </div>
            <input
              id="hook-fee"
              type="range"
              min={1}
              max={15}
              step={0.5}
              value={hookFeePercent}
              onChange={(e) => setHookFeePercent(parseFloat(e.target.value))}
              className="w-full accent-primary-container"
            />
          </div>

          {error && (
            <div className="p-3 rounded-lg bg-error-container/40 border border-error/50 text-xs text-error">
              {error}
            </div>
          )}

          <div className="flex flex-wrap items-center gap-3 pt-2">
            <button
              type="button"
              disabled={isHashing}
              onClick={handleComputePreview}
              className="h-10 px-4 rounded-lg bg-surface-container border border-outline-variant/70 text-sm font-medium text-on-surface hover:border-tertiary hover:text-tertiary disabled:opacity-50 transition-colors inline-flex items-center gap-2"
            >
              <Fingerprint className="w-4 h-4" />
              <span>Pré-calcular BLAKE3</span>
            </button>

            <button
              type="submit"
              disabled={isHashing}
              data-testid="register-work-submit"
              className="h-10 px-5 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary disabled:opacity-50 transition-colors inline-flex items-center gap-2"
            >
              {isHashing ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>Calculando BLAKE3...</span>
                </>
              ) : (
                <>
                  <ShieldCheck className="w-4 h-4" />
                  <span>Registrar Obra com BLAKE3</span>
                </>
              )}
            </button>
          </div>
        </form>

        {/* Live C2PA Manifest & Digest Preview */}
        <aside className="xl:col-span-5 space-y-4">
          <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-6 space-y-4">
            <div className="flex items-center justify-between pb-3 border-b border-outline-variant/60">
              <div className="flex items-center gap-2">
                <Cpu className="w-4 h-4 text-tertiary" />
                <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                  Digest BLAKE3 (32 bytes)
                </h2>
              </div>
              <span className="px-2 py-0.5 rounded-full bg-surface-container-high border border-outline-variant text-xs font-code-sm text-tertiary">
                {hashPreview ? hashPreview.backend.toUpperCase() : 'PRONTO'}
              </span>
            </div>

            {hashPreview ? (
              <div className="space-y-3">
                <div className="p-3 rounded-lg bg-surface-container-lowest border border-tertiary/40">
                  <span className="block text-[11px] font-code-sm text-outline mb-1">
                    DIGEST HEX (64 CARACTERES)
                  </span>
                  <code
                    data-testid="computed-blake3-hex"
                    className="font-code-sm text-xs text-tertiary break-all tabular-nums"
                  >
                    {hashPreview.hex}
                  </code>
                </div>
                <div className="grid grid-cols-2 gap-3 text-xs font-code-sm">
                  <div className="p-3 rounded-lg bg-surface-container border border-outline-variant/50">
                    <span className="block text-outline">Tempo de Cálculo</span>
                    <span className="text-secondary font-medium tabular-nums">
                      {hashPreview.timeMs.toFixed(2)} ms
                    </span>
                  </div>
                  <div className="p-3 rounded-lg bg-surface-container border border-outline-variant/50">
                    <span className="block text-outline">Tamanho do Payload</span>
                    <span className="text-on-surface font-medium tabular-nums">
                      {hashPreview.byteLength.toLocaleString('pt-BR')} bytes
                    </span>
                  </div>
                </div>
              </div>
            ) : (
              <p className="text-sm text-on-surface-variant">
                Clique em <strong className="text-on-surface">Pré-calcular BLAKE3</strong> ou envie
                o formulário para executar <code className="font-code-sm text-tertiary">computeHash</code>{' '}
                usando WebGPU ou WebAssembly local.
              </p>
            )}
          </div>

          <div className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-6 space-y-3">
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Declarações do Manifesto C2PA
            </h2>
            <dl className="divide-y divide-outline-variant/40 text-xs">
              <div className="py-2.5 flex justify-between gap-2">
                <dt className="text-on-surface-variant">Assinante</dt>
                <dd className="font-code-sm text-on-surface">Arkhe Studio (ed25519)</dd>
              </div>
              <div className="py-2.5 flex justify-between gap-2">
                <dt className="text-on-surface-variant">Modelo Declarado</dt>
                <dd className="font-code-sm text-on-surface">{aiModel}</dd>
              </div>
              <div className="py-2.5 flex justify-between gap-2">
                <dt className="text-on-surface-variant">Licença</dt>
                <dd className="font-code-sm text-on-surface">{license}</dd>
              </div>
              <div className="py-2.5 flex justify-between gap-2">
                <dt className="text-on-surface-variant">Royalty Hook Fee</dt>
                <dd className="font-code-sm text-secondary">{hookFeePercent.toFixed(1)}%</dd>
              </div>
              <div className="py-2.5 flex justify-between gap-2">
                <dt className="text-on-surface-variant">Modo de Persistência</dt>
                <dd className="font-code-sm text-primary">Estado Local (Demo)</dd>
              </div>
            </dl>
          </div>
        </aside>
      </div>
    </div>
  );
}
