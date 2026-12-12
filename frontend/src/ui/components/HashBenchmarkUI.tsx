import { useState } from 'react';
import { Gauge, Loader2, Play, Trash2 } from 'lucide-react';
import { computeHash } from '../../gpu/hash';

interface BenchmarkResult {
  backend: string;
  sizeMb: number;
  timeMs: number;
  hashHex: string;
}

export default function HashBenchmarkUI() {
  const [dataSize, setDataSize] = useState<number>(1024 * 1024 * 10); // 10MB default
  const [results, setResults] = useState<BenchmarkResult[]>([]);
  const [isHashing, setIsHashing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const sizeMb = Math.round(dataSize / 1024 / 1024);

  const runBenchmark = async () => {
    setIsHashing(true);
    setError(null);

    try {
      const data = new Uint8Array(dataSize);
      crypto.getRandomValues(new Uint8Array(data.buffer, 0, Math.min(65536, dataSize)));
      for (let i = 65536; i < dataSize; i += 65536) {
        const copyLen = Math.min(65536, dataSize - i);
        data.set(data.subarray(0, copyLen), i);
      }

      const result = await computeHash(data);

      const hashHex = Array.from(result.hash)
        .map((b) => b.toString(16).padStart(2, '0'))
        .join('');

      setResults((prev) => [
        {
          backend: result.backend,
          sizeMb,
          timeMs: result.timeMs,
          hashHex: `${hashHex.substring(0, 16)}...`,
        },
        ...prev,
      ]);
    } catch (e) {
      console.error(e);
      setError('Erro ao executar benchmark BLAKE3 neste navegador.');
    } finally {
      setIsHashing(false);
    }
  };

  return (
    <section className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-6 space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-outline-variant/60">
        <div className="flex items-center gap-2.5">
          <Gauge className="w-5 h-5 text-primary" />
          <div>
            <h2 className="font-headline-sm text-lg font-semibold text-on-surface">
              Hash BLAKE3 em WebGPU / WASM
            </h2>
            <p className="text-xs text-on-surface-variant">
              Selecione o tamanho do payload aleatório e execute medições consecutivas.
            </p>
          </div>
        </div>

        {results.length > 0 && (
          <button
            type="button"
            onClick={() => setResults([])}
            className="h-8 px-3 rounded-lg bg-surface-container border border-outline-variant/60 text-xs font-medium text-on-surface-variant hover:text-on-surface hover:border-outline transition-colors inline-flex items-center gap-1.5"
          >
            <Trash2 className="w-3.5 h-3.5" />
            <span>Limpar Resultados</span>
          </button>
        )}
      </div>

      <div className="space-y-2">
        <div className="flex items-center justify-between text-sm">
          <label htmlFor="benchmark-size" className="font-medium text-on-surface-variant">
            Tamanho dos Dados
          </label>
          <span className="font-code-md text-tertiary font-semibold tabular-nums">
            {sizeMb} MB
          </span>
        </div>
        <input
          id="benchmark-size"
          type="range"
          min={1024 * 1024}
          max={1024 * 1024 * 100}
          step={1024 * 1024}
          value={dataSize}
          onChange={(e) => setDataSize(parseInt(e.target.value, 10))}
          className="w-full accent-primary-container"
        />
        <div className="flex justify-between font-code-sm text-[11px] text-outline">
          <span>1 MB</span>
          <span>50 MB</span>
          <span>100 MB</span>
        </div>
      </div>

      {error && (
        <div className="p-3 rounded-lg bg-error-container/40 border border-error/50 text-xs text-error">
          {error}
        </div>
      )}

      <button
        type="button"
        onClick={runBenchmark}
        disabled={isHashing}
        data-testid="run-benchmark-btn"
        className="h-10 px-5 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary disabled:opacity-50 transition-colors inline-flex items-center gap-2"
      >
        {isHashing ? (
          <>
            <Loader2 className="w-4 h-4 animate-spin" />
            <span>Calculando hash...</span>
          </>
        ) : (
          <>
            <Play className="w-4 h-4" />
            <span>Executar Benchmark</span>
          </>
        )}
      </button>

      {results.length > 0 && (
        <div className="space-y-3 pt-2">
          <h3 className="font-headline-sm text-base font-semibold text-on-surface">
            Resultados ({results.length})
          </h3>
          <div className="overflow-x-auto rounded-lg border border-outline-variant/60">
            <table className="w-full text-left border-collapse">
              <thead>
                <tr className="bg-surface-container/70 border-b border-outline-variant/60 text-xs font-medium text-on-surface-variant">
                  <th className="px-4 py-3">Backend</th>
                  <th className="px-4 py-3">Payload</th>
                  <th className="px-4 py-3">Tempo (ms)</th>
                  <th className="px-4 py-3">Hash (Prefixo)</th>
                  <th className="px-4 py-3 text-right">Vazão (MB/s)</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-outline-variant/40 text-xs font-code-sm">
                {results.map((r, i) => {
                  const throughput = r.timeMs > 0 ? r.sizeMb / (r.timeMs / 1000) : 0;
                  return (
                    <tr key={`${r.hashHex}-${i}`} className="hover:bg-surface-container/40">
                      <td className="px-4 py-3 text-primary uppercase font-semibold">
                        {r.backend}
                      </td>
                      <td className="px-4 py-3 text-on-surface tabular-nums">{r.sizeMb} MB</td>
                      <td className="px-4 py-3 text-on-surface-variant tabular-nums">
                        {r.timeMs.toFixed(2)} ms
                      </td>
                      <td className="px-4 py-3 text-tertiary tabular-nums">{r.hashHex}</td>
                      <td className="px-4 py-3 text-right text-secondary font-semibold tabular-nums">
                        {throughput.toFixed(2)} MB/s
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </section>
  );
}
