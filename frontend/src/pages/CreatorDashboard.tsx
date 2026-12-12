import { useCallback, useEffect, useMemo, useState, type ChangeEvent, type DragEvent } from 'react';
import { Link } from 'react-router-dom';
import { detectBackend, type BackendType } from '../gpu/backend';
import { computeHash } from '../gpu/hash';
import { formatShortHash, loadLocalWorks, type RegisteredWork } from '../ui/data/localWorks';

const DEFAULT_PAYLOAD = 'arkhe://solana/c2pa-manifest/v1';

const OPERATOR_PROFILE = {
  name: 'Operador Local',
  network: 'Modo Local',
};

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

function formatBackendLabel(backend: BackendType | 'detectando'): string {
  if (backend === 'webgpu') return 'WebGPU';
  if (backend === 'wasm') return 'WebAssembly';
  if (backend === 'js') return 'JavaScript';
  return 'Detectando...';
}

export default function CreatorDashboard() {
  const [works] = useState<RegisteredWork[]>(() => loadLocalWorks());
  const [searchQuery, setSearchQuery] = useState('');

  const [backend, setBackend] = useState<BackendType | 'detectando'>('detectando');
  const [textInput, setTextInput] = useState(DEFAULT_PAYLOAD);
  const [selectedFile, setSelectedFile] = useState<{
    name: string;
    size: number;
    bytes: Uint8Array;
  } | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);

  const [digestHex, setDigestHex] = useState<string>('');
  const [lastTimeMs, setLastTimeMs] = useState<number | null>(null);
  const [lastBytesLength, setLastBytesLength] = useState<number>(0);
  const [isHashing, setIsHashing] = useState(false);
  const [hashError, setHashError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const filteredWorks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return works;
    return works.filter(
      (work) =>
        work.title.toLowerCase().includes(q) ||
        work.category.toLowerCase().includes(q) ||
        work.blake3Hash.toLowerCase().includes(q) ||
        work.status.toLowerCase().includes(q)
    );
  }, [works, searchQuery]);

  const runHash = useCallback(async (payload: Uint8Array) => {
    setIsHashing(true);
    setHashError(null);
    try {
      const result = await computeHash(payload);
      setDigestHex(bytesToHex(result.hash));
      setLastTimeMs(result.timeMs);
      setLastBytesLength(payload.byteLength);
      if (result.backend === 'webgpu' || result.backend === 'wasm' || result.backend === 'js') {
        setBackend(result.backend);
      }
    } catch (err) {
      console.error('Erro ao calcular hash BLAKE3:', err);
      setHashError('Não foi possível calcular o hash BLAKE3 neste navegador.');
    } finally {
      setIsHashing(false);
    }
  }, []);

  useEffect(() => {
    let active = true;
    const initialBytes = new TextEncoder().encode(DEFAULT_PAYLOAD);

    detectBackend().then((detected) => {
      if (active) setBackend(detected);
    });

    computeHash(initialBytes)
      .then((result) => {
        if (!active) return;
        setDigestHex(bytesToHex(result.hash));
        setLastTimeMs(result.timeMs);
        setLastBytesLength(initialBytes.byteLength);
        if (
          result.backend === 'webgpu' ||
          result.backend === 'wasm' ||
          result.backend === 'js'
        ) {
          setBackend(result.backend);
        }
      })
      .catch((err) => {
        if (!active) return;
        console.error('Erro ao calcular hash BLAKE3 inicial:', err);
        setHashError('Não foi possível calcular o hash BLAKE3 neste navegador.');
      });

    return () => {
      active = false;
    };
  }, []);

  const loadFile = async (file: File) => {
    const buffer = await file.arrayBuffer();
    const bytes = new Uint8Array(buffer);
    setSelectedFile({ name: file.name, size: file.size, bytes });
    await runHash(bytes);
  };

  const handleFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (file) {
      await loadFile(file);
    }
  };

  const handleDrop = async (event: DragEvent<HTMLLabelElement>) => {
    event.preventDefault();
    setIsDragOver(false);
    const file = event.dataTransfer.files?.[0];
    if (file) {
      await loadFile(file);
    }
  };

  const handleComputeClick = async () => {
    const payload = selectedFile
      ? selectedFile.bytes
      : new TextEncoder().encode(textInput);
    await runHash(payload);
  };

  const handleCopyDigest = async () => {
    if (!digestHex) return;
    try {
      await navigator.clipboard.writeText(digestHex);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };

  const throughputLabel = useMemo(() => {
    if (lastTimeMs === null) return 'Pronto para calcular';
    const safeMs = Math.max(lastTimeMs, 0.01);
    const mbPerSec = (lastBytesLength / (1024 * 1024)) / (safeMs / 1000);
    if (lastBytesLength >= 1024 * 1024) {
      return `Vazão: ${mbPerSec.toFixed(2).replace('.', ',')} MB/s`;
    }
    return `Tempo: ${lastTimeMs.toFixed(2).replace('.', ',')} ms (${lastBytesLength} B)`;
  }, [lastTimeMs, lastBytesLength]);

  return (
    <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
      {/* Left Column: Obras Registradas e Manifestos C2PA */}
      <section
        aria-label="Obras Registradas e Manifestos C2PA"
        className="lg:col-span-7 bg-surface-container border border-outline-variant/40 rounded-xl p-6"
      >
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 mb-6">
          <div>
            <h1 className="font-headline-md text-xl font-semibold text-on-surface tracking-tight">
              Obras Registradas e Manifestos C2PA
            </h1>
            <p className="text-body-sm text-on-surface-variant mt-1">
              Registro local sincronizado com atestação criptográfica Solana • {OPERATOR_PROFILE.name}
            </p>
          </div>
          <span className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full bg-surface-container-lowest border border-outline-variant/40 font-code-sm text-xs text-on-surface-variant shrink-0 self-start sm:self-center">
            <span className="material-symbols-outlined text-[15px] text-secondary">
              verified
            </span>
            <span>
              {filteredWorks.length}{' '}
              {filteredWorks.length === 1 ? 'manifesto' : 'manifestos'}
            </span>
          </span>
        </div>

        {/* Search Input */}
        <div className="relative mb-5">
          <span className="material-symbols-outlined text-[18px] text-outline absolute left-3.5 top-1/2 -translate-y-1/2 pointer-events-none">
            search
          </span>
          <input
            id="works-search"
            type="text"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder="Buscar obra ou hash BLAKE3..."
            aria-label="Buscar obra ou hash BLAKE3"
            className="w-full bg-surface-container-lowest border border-outline-variant/50 rounded-lg pl-10 pr-4 py-2.5 text-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary transition-colors"
          />
        </div>

        {/* Data Table */}
        <div className="overflow-x-auto">
          <table className="w-full text-left border-collapse">
            <thead>
              <tr className="border-b border-outline-variant/40">
                <th className="py-3 pr-3 font-code-sm text-xs font-medium text-on-surface-variant">
                  Obra
                </th>
                <th className="py-3 px-3 font-code-sm text-xs font-medium text-on-surface-variant">
                  Hash BLAKE3
                </th>
                <th className="py-3 px-3 font-code-sm text-xs font-medium text-on-surface-variant">
                  Status
                </th>
                <th className="py-3 pl-3 text-right font-code-sm text-xs font-medium text-on-surface-variant">
                  Royalties USDC
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-outline-variant/25">
              {filteredWorks.length === 0 ? (
                <tr>
                  <td
                    colSpan={4}
                    className="py-8 text-center text-sm text-on-surface-variant"
                  >
                    Nenhuma obra encontrada para "{searchQuery}".
                  </td>
                </tr>
              ) : (
                filteredWorks.map((work) => (
                  <tr
                    key={work.id}
                    className="hover:bg-surface-container-high/40 transition-colors"
                  >
                    <td className="py-3.5 pr-3">
                      <div className="text-sm font-medium text-on-surface">
                        {work.title}
                      </div>
                      <div className="text-xs text-outline mt-0.5">
                        {work.category}
                      </div>
                    </td>
                    <td
                      className="py-3.5 px-3 font-code-sm text-xs text-on-surface-variant tabular-nums"
                      title={work.blake3Hash}
                    >
                      {formatShortHash(work.blake3Hash)}
                    </td>
                    <td className="py-3.5 px-3">
                      <span className="inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full bg-secondary/10 border border-secondary/30 text-xs font-medium text-secondary whitespace-nowrap">
                        <span className="material-symbols-outlined text-[14px]">
                          check_circle
                        </span>
                        <span>{work.status}</span>
                      </span>
                    </td>
                    <td className="py-3.5 pl-3 text-right font-code-md text-sm text-secondary tabular-nums">
                      {work.royaltiesUsdc}
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>

        <div className="mt-5 pt-4 border-t border-outline-variant/30 flex items-center justify-between gap-3 text-xs text-outline">
          <span>Armazenamento local ativo no navegador</span>
          <Link
            to="/registration"
            className="inline-flex items-center gap-1 font-medium text-tertiary hover:underline"
          >
            <span className="material-symbols-outlined text-[16px]">
              add_circle
            </span>
            <span>Registrar Nova Obra</span>
          </Link>
        </div>
      </section>

      {/* Right Column: Calculadora Rápida BLAKE3 */}
      <aside
        aria-label="Calculadora Rápida BLAKE3"
        className="lg:col-span-5 bg-surface-container border border-outline-variant/40 rounded-xl p-6 flex flex-col gap-4"
      >
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="font-headline-md text-xl font-semibold text-on-surface tracking-tight">
              Calculadora Rápida BLAKE3
            </h2>
            <p className="text-body-sm text-on-surface-variant mt-1">
              Gere resumos criptográficos de 32 bytes localmente
            </p>
          </div>
          <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-surface-container-lowest border border-outline-variant/50 font-code-sm text-xs text-secondary shrink-0">
            <span className="w-1.5 h-1.5 rounded-full bg-secondary" />
            <span>{formatBackendLabel(backend)}</span>
          </span>
        </div>

        {/* File Drop Zone */}
        <label
          htmlFor="quick-hash-file"
          onDragOver={(e) => {
            e.preventDefault();
            setIsDragOver(true);
          }}
          onDragLeave={() => setIsDragOver(false)}
          onDrop={handleDrop}
          className={`cursor-pointer border border-dashed rounded-xl p-4 flex flex-col items-center justify-center text-center gap-1.5 transition-colors ${
            isDragOver
              ? 'border-tertiary bg-surface-container-high/60'
              : 'border-outline-variant/60 hover:border-tertiary/70 bg-surface-container-lowest/70'
          }`}
        >
          <span className="material-symbols-outlined text-[24px] text-tertiary">
            upload_file
          </span>
          <span className="text-sm text-on-surface">
            {selectedFile
              ? `${selectedFile.name} (${(selectedFile.size / 1024).toFixed(1)} KB)`
              : 'Solte um arquivo aqui ou clique para selecionar'}
          </span>
          <span className="text-xs text-outline">
            Processamento 100% local no navegador
          </span>
          <input
            id="quick-hash-file"
            type="file"
            onChange={handleFileChange}
            className="hidden"
          />
        </label>

        {selectedFile && (
          <div className="flex items-center justify-between text-xs text-on-surface-variant px-1">
            <span>Usando arquivo selecionado para o cálculo</span>
            <button
              type="button"
              onClick={() => setSelectedFile(null)}
              className="text-tertiary hover:underline"
            >
              Usar texto
            </button>
          </div>
        )}

        {/* Text Input */}
        <div>
          <label
            htmlFor="blake3-input"
            className="block text-xs font-medium text-on-surface-variant mb-1.5"
          >
            Ou insira texto para hash
          </label>
          <textarea
            id="blake3-input"
            rows={3}
            value={textInput}
            onChange={(e) => {
              setSelectedFile(null);
              setTextInput(e.target.value);
            }}
            placeholder="Digite ou cole o conteúdo do manifesto, prompt ou payload..."
            className="w-full bg-surface-container-lowest border border-outline-variant/50 rounded-lg p-3 font-code-sm text-xs text-on-surface placeholder:text-outline focus:outline-none focus:border-tertiary focus:ring-1 focus:ring-tertiary transition-colors resize-none"
          />
        </div>

        {/* Primary Action Button */}
        <button
          type="button"
          onClick={handleComputeClick}
          disabled={isHashing}
          className="w-full py-2.5 px-4 rounded-lg bg-primary-container hover:bg-inverse-primary disabled:opacity-50 text-on-primary-container text-sm font-medium flex items-center justify-center gap-2 transition-colors"
        >
          <span className="material-symbols-outlined text-[18px]">bolt</span>
          <span>{isHashing ? 'Calculando...' : 'Calcular Hash BLAKE3'}</span>
        </button>

        {hashError && (
          <p className="text-xs text-error bg-error/10 border border-error/30 rounded-lg px-3 py-2">
            {hashError}
          </p>
        )}

        {/* Monospace Output Box */}
        <div className="bg-surface-container-lowest border border-outline-variant/50 rounded-lg p-3.5">
          <div className="flex items-center justify-between mb-1.5">
            <span className="text-xs font-medium text-on-surface-variant">
              Digest (32 bytes)
            </span>
            <button
              type="button"
              onClick={handleCopyDigest}
              disabled={!digestHex}
              className="inline-flex items-center gap-1 text-xs font-medium text-tertiary hover:text-on-surface disabled:opacity-40 transition-colors"
            >
              <span className="material-symbols-outlined text-[15px]">
                {copied ? 'check' : 'content_copy'}
              </span>
              <span>{copied ? 'Copiado!' : 'Copiar'}</span>
            </button>
          </div>
          <div
            data-testid="blake3-digest-output"
            className="font-code-sm text-xs text-secondary break-all tabular-nums select-all leading-relaxed min-h-[2.5rem]"
          >
            {digestHex || 'Calculando resumo BLAKE3...'}
          </div>
        </div>

        {/* Secondary Footer Link */}
        <div className="pt-2 flex items-center justify-between border-t border-outline-variant/30 gap-2">
          <span className="font-code-sm text-xs text-outline tabular-nums">
            {throughputLabel}
          </span>
          <Link
            to="/benchmark"
            className="inline-flex items-center gap-1 text-sm font-medium text-tertiary hover:underline shrink-0"
          >
            <span>Abrir Benchmark Completo</span>
            <span className="material-symbols-outlined text-[16px]">
              arrow_forward
            </span>
          </Link>
        </div>
      </aside>
    </div>
  );
}
