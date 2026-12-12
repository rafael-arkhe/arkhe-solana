import { useState, type ChangeEvent, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { computeHash } from '../gpu/hash';
import { formatShortHash, saveLocalWork, type RegisteredWork } from '../ui/data/localWorks';

const MEDIA_CATEGORIES = [
  'Imagem Generativa • PNG',
  'Áudio Espacial • WAV',
  'Log Verificável • JSON',
  'Diagrama Vetorial • SVG',
  'Documento Técnico • PDF',
] as const;

const AI_MODELS = [
  { id: 'claude3', name: 'Anthropic Claude 3.5 Sonnet', type: 'LLM / Texto' },
  { id: 'gpt4', name: 'OpenAI GPT-4o', type: 'LLM / Multimodal' },
  { id: 'midjourney', name: 'Midjourney v6', type: 'Difusão / Imagem' },
  { id: 'sora', name: 'OpenAI Sora', type: 'Difusão / Vídeo' },
] as const;

const LICENSES = [
  'CC-BY-NC 4.0 / Arkhe Web3',
  'CC-BY 4.0 / Royalties x402',
  'Licença Comercial Token-2022',
] as const;

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

export default function WorkRegistrationC2Pa() {
  const [title, setTitle] = useState('');
  const [category, setCategory] = useState<string>(MEDIA_CATEGORIES[0]);
  const [modelId, setModelId] = useState<string>(AI_MODELS[0].id);
  const [license, setLicense] = useState<string>(LICENSES[0]);
  const [payloadText, setPayloadText] = useState('');
  const [selectedFile, setSelectedFile] = useState<{
    name: string;
    size: number;
    bytes: Uint8Array;
  } | null>(null);

  const [computedHash, setComputedHash] = useState<string>('');
  const [hashBackend, setHashBackend] = useState<string>('');
  const [isHashing, setIsHashing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [registeredWork, setRegisteredWork] = useState<RegisteredWork | null>(null);
  const [copiedManifest, setCopiedManifest] = useState(false);

  const selectedModel = AI_MODELS.find((m) => m.id === modelId) ?? AI_MODELS[0];

  const handleFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    const bytes = new Uint8Array(await file.arrayBuffer());
    setSelectedFile({ name: file.name, size: file.size, bytes });
    if (!title.trim()) {
      setTitle(file.name.replace(/\.[^.]+$/, ''));
    }
    setIsHashing(true);
    setError(null);
    try {
      const result = await computeHash(bytes);
      setComputedHash(bytesToHex(result.hash));
      setHashBackend(result.backend);
    } catch {
      setError('Não foi possível calcular o hash BLAKE3 do arquivo.');
    } finally {
      setIsHashing(false);
    }
  };

  const handleRegister = async (event: FormEvent) => {
    event.preventDefault();
    setError(null);

    const trimmedTitle = title.trim();
    if (!trimmedTitle) {
      setError('Informe o título da obra antes de registrar.');
      return;
    }

    setIsHashing(true);
    try {
      let hashHex = computedHash;
      let backendUsed = hashBackend;

      if (!hashHex || !selectedFile) {
        const sourceBytes = selectedFile
          ? selectedFile.bytes
          : new TextEncoder().encode(
              payloadText.trim() || `${trimmedTitle}|${category}|${selectedModel.name}`
            );
        const result = await computeHash(sourceBytes);
        hashHex = bytesToHex(result.hash);
        backendUsed = result.backend;
        setComputedHash(hashHex);
        setHashBackend(backendUsed);
      }

      const work: RegisteredWork = {
        id: `local-${Date.now()}`,
        title: trimmedTitle,
        category,
        blake3Hash: hashHex,
        status: 'Local C2PA',
        royaltiesUsdc: '0,00',
        model: selectedModel.name,
        license,
        createdAt: new Date().toISOString(),
      };

      saveLocalWork(work);
      setRegisteredWork(work);
    } catch {
      setError('Falha ao gerar o manifesto local BLAKE3.');
    } finally {
      setIsHashing(false);
    }
  };

  const manifestPreview = {
    claim_generator: 'Arkhe Provenance Engine v2 (Modo Local)',
    title: title.trim() || 'Nova Obra C2PA',
    category,
    ai_model: selectedModel.name,
    license,
    digest_algorithm: 'BLAKE3-256',
    digest_hex: computedHash || 'Pendente de cálculo local',
    created_at: registeredWork?.createdAt ?? 'Gerado ao registrar',
  };

  const handleCopyManifest = async () => {
    try {
      await navigator.clipboard.writeText(JSON.stringify(manifestPreview, null, 2));
      setCopiedManifest(true);
      window.setTimeout(() => setCopiedManifest(false), 1600);
    } catch {
      setCopiedManifest(false);
    }
  };

  return (
    <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
      <section className="lg:col-span-7 bg-surface-container border border-outline-variant/40 rounded-xl p-6">
        <div className="mb-6">
          <h1 className="font-headline-md text-xl font-semibold text-on-surface tracking-tight">
            Registrar Obra e Manifesto C2PA
          </h1>
          <p className="text-body-sm text-on-surface-variant mt-1">
            Calcule o resumo BLAKE3 localmente e salve um registro de proveniência C2PA no workspace.
          </p>
        </div>

        <form onSubmit={handleRegister} className="space-y-4">
          <div>
            <label
              htmlFor="work-title"
              className="block text-xs font-medium text-on-surface-variant mb-1.5"
            >
              Título da obra
            </label>
            <input
              id="work-title"
              type="text"
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="Ex.: Topografia Latente #043"
              className="w-full bg-surface-container-lowest border border-outline-variant/50 rounded-lg px-3.5 py-2.5 text-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary"
            />
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <div>
              <label
                htmlFor="work-category"
                className="block text-xs font-medium text-on-surface-variant mb-1.5"
              >
                Tipo de mídia
              </label>
              <select
                id="work-category"
                value={category}
                onChange={(e) => setCategory(e.target.value)}
                className="w-full bg-surface-container-lowest border border-outline-variant/50 rounded-lg px-3.5 py-2.5 text-sm text-on-surface focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary"
              >
                {MEDIA_CATEGORIES.map((item) => (
                  <option key={item} value={item}>
                    {item}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label
                htmlFor="work-license"
                className="block text-xs font-medium text-on-surface-variant mb-1.5"
              >
                Licença de uso
              </label>
              <select
                id="work-license"
                value={license}
                onChange={(e) => setLicense(e.target.value)}
                className="w-full bg-surface-container-lowest border border-outline-variant/50 rounded-lg px-3.5 py-2.5 text-sm text-on-surface focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary"
              >
                {LICENSES.map((item) => (
                  <option key={item} value={item}>
                    {item}
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div>
            <span className="block text-xs font-medium text-on-surface-variant mb-2">
              Modelo de IA declarado no manifesto
            </span>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              {AI_MODELS.map((model) => {
                const active = model.id === modelId;
                return (
                  <button
                    key={model.id}
                    type="button"
                    onClick={() => setModelId(model.id)}
                    className={`text-left p-3 rounded-lg border transition-colors ${
                      active
                        ? 'bg-surface-container-high border-tertiary text-on-surface'
                        : 'bg-surface-container-lowest border-outline-variant/40 text-on-surface-variant hover:border-outline-variant'
                    }`}
                  >
                    <div className="text-sm font-medium">{model.name}</div>
                    <div className="text-xs text-outline mt-0.5">{model.type}</div>
                  </button>
                );
              })}
            </div>
          </div>

          <div>
            <label
              htmlFor="registration-file"
              className="block text-xs font-medium text-on-surface-variant mb-1.5"
            >
              Arquivo da obra (opcional — gera hash BLAKE3 automático)
            </label>
            <label
              htmlFor="registration-file"
              className="cursor-pointer border border-dashed border-outline-variant/60 hover:border-tertiary/70 bg-surface-container-lowest/70 rounded-xl p-4 flex items-center gap-3 transition-colors"
            >
              <span className="material-symbols-outlined text-[22px] text-tertiary">
                upload_file
              </span>
              <div className="min-w-0">
                <div className="text-sm text-on-surface truncate">
                  {selectedFile
                    ? `${selectedFile.name} (${(selectedFile.size / 1024).toFixed(1)} KB)`
                    : 'Selecionar arquivo local para cálculo BLAKE3'}
                </div>
                <div className="text-xs text-outline">
                  O arquivo permanece exclusivamente no seu navegador
                </div>
              </div>
              <input
                id="registration-file"
                type="file"
                onChange={handleFileChange}
                className="hidden"
              />
            </label>
          </div>

          <div>
            <label
              htmlFor="registration-payload"
              className="block text-xs font-medium text-on-surface-variant mb-1.5"
            >
              Ou metadados / conteúdo textual da obra
            </label>
            <textarea
              id="registration-payload"
              rows={3}
              value={payloadText}
              onChange={(e) => {
                setSelectedFile(null);
                setPayloadText(e.target.value);
              }}
              placeholder="Descreva o prompt, metadados ou conteúdo para cálculo do resumo BLAKE3..."
              className="w-full bg-surface-container-lowest border border-outline-variant/50 rounded-lg p-3 font-code-sm text-xs text-on-surface placeholder:text-outline focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary resize-none"
            />
          </div>

          {error && (
            <p className="text-xs text-error bg-error/10 border border-error/30 rounded-lg px-3 py-2">
              {error}
            </p>
          )}

          {registeredWork && (
            <div className="rounded-lg bg-secondary/10 border border-secondary/30 p-3.5 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
              <div className="flex items-start gap-2.5">
                <span className="material-symbols-outlined text-[18px] text-secondary mt-0.5">
                  check_circle
                </span>
                <div className="text-xs">
                  <div className="font-medium text-secondary">
                    Manifesto local registrado com sucesso
                  </div>
                  <div className="text-on-surface-variant font-code-sm mt-0.5">
                    {registeredWork.title} • {formatShortHash(registeredWork.blake3Hash)}
                  </div>
                </div>
              </div>
              <Link
                to="/creator"
                className="text-xs font-medium text-tertiary hover:underline shrink-0"
              >
                Ver no Painel →
              </Link>
            </div>
          )}

          <button
            type="submit"
            disabled={isHashing}
            className="w-full py-2.5 px-4 rounded-lg bg-primary-container hover:bg-inverse-primary disabled:opacity-50 text-on-primary-container text-sm font-medium flex items-center justify-center gap-2 transition-colors"
          >
            <span className="material-symbols-outlined text-[18px]">
              verified_user
            </span>
            <span>
              {isHashing
                ? 'Calculando hash BLAKE3...'
                : 'Registrar Manifesto C2PA Local'}
            </span>
          </button>
        </form>
      </section>

      <aside className="lg:col-span-5 bg-surface-container border border-outline-variant/40 rounded-xl p-6 flex flex-col gap-4">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h2 className="font-headline-md text-lg font-semibold text-on-surface">
              Pré-visualização do Manifesto C2PA
            </h2>
            <p className="text-body-sm text-on-surface-variant mt-0.5">
              Estrutura JSON-LD gerada localmente
            </p>
          </div>
          <button
            type="button"
            onClick={handleCopyManifest}
            className="inline-flex items-center gap-1 text-xs font-medium text-tertiary hover:text-on-surface transition-colors"
          >
            <span className="material-symbols-outlined text-[15px]">
              {copiedManifest ? 'check' : 'content_copy'}
            </span>
            <span>{copiedManifest ? 'Copiado!' : 'Copiar JSON'}</span>
          </button>
        </div>

        <pre className="bg-surface-container-lowest border border-outline-variant/50 rounded-lg p-4 font-code-sm text-xs text-secondary overflow-x-auto custom-scrollbar leading-relaxed">
          {JSON.stringify(manifestPreview, null, 2)}
        </pre>

        <div className="rounded-lg bg-surface-container-lowest border border-outline-variant/40 p-4 space-y-2.5 text-xs">
          <div className="flex items-center justify-between">
            <span className="text-outline">Proprietário</span>
            <span className="font-code-sm text-on-surface">Operador Local (ed25519)</span>
          </div>
          <div className="flex items-center justify-between">
            <span className="text-outline">Motor de Hash</span>
            <span className="font-code-sm text-tertiary">
              {hashBackend ? `BLAKE3 (${hashBackend})` : 'BLAKE3 (WebGPU / WASM)'}
            </span>
          </div>
          <div className="flex items-center justify-between">
            <span className="text-outline">Armazenamento</span>
            <span className="font-code-sm text-secondary">Navegador (Modo Local)</span>
          </div>
        </div>
      </aside>
    </div>
  );
}
