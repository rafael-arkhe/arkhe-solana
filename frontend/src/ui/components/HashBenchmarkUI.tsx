import { useState } from 'react';
import { computeHash } from '../../gpu/hash';

interface BenchmarkResult {
  backend: string;
  timeMs: number;
  hashHex: string;
  sizeMb: number;
}

export default function HashBenchmarkUI() {
  const [dataSize, setDataSize] = useState<number>(1024 * 1024 * 10); // 10MB default
  const [results, setResults] = useState<BenchmarkResult[]>([]);
  const [isHashing, setIsHashing] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const runBenchmark = async () => {
    setIsHashing(true);
    setErrorMessage(null);

    try {
      // Generate random data
      const data = new Uint8Array(dataSize);
      crypto.getRandomValues(
        new Uint8Array(data.buffer, 0, Math.min(65536, dataSize))
      );
      // Copy pattern to fill rest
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
          timeMs: result.timeMs,
          hashHex: hashHex.substring(0, 16) + '...',
          sizeMb: dataSize / (1024 * 1024),
        },
        ...prev,
      ]);
    } catch (e) {
      console.error(e);
      setErrorMessage('Erro ao executar benchmark BLAKE3.');
    } finally {
      setIsHashing(false);
    }
  };

  return (
    <section className="p-6 bg-surface-container rounded-xl border border-outline-variant/40">
      <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2 mb-5">
        <div>
          <h2 className="font-headline-md text-xl font-semibold text-on-surface">
            Hash BLAKE3 em WebGPU (Fase 0 POC)
          </h2>
          <p className="text-body-sm text-on-surface-variant mt-0.5">
            Gera payload aleatório em memória e mede latência e vazão do cálculo BLAKE3.
          </p>
        </div>
        <span className="font-code-md text-sm text-tertiary tabular-nums">
          {Math.round(dataSize / 1024 / 1024)} MB
        </span>
      </div>

      <div className="mb-5 bg-surface-container-lowest border border-outline-variant/40 rounded-lg p-4">
        <label
          htmlFor="benchmark-data-size"
          className="block text-xs font-medium text-on-surface-variant mb-2"
        >
          Tamanho dos Dados: {Math.round(dataSize / 1024 / 1024)} MB
        </label>
        <input
          id="benchmark-data-size"
          type="range"
          min={1024 * 1024}
          max={1024 * 1024 * 100}
          step={1024 * 1024}
          value={dataSize}
          onChange={(e) => setDataSize(parseInt(e.target.value, 10))}
          className="w-full accent-primary-container cursor-pointer"
        />
        <div className="flex justify-between font-code-sm text-[11px] text-outline mt-1">
          <span>1 MB</span>
          <span>50 MB</span>
          <span>100 MB</span>
        </div>
      </div>

      <div className="flex items-center gap-3">
        <button
          type="button"
          onClick={runBenchmark}
          disabled={isHashing}
          className="px-4 py-2.5 bg-primary-container hover:bg-inverse-primary text-on-primary-container text-sm font-medium rounded-lg disabled:opacity-50 inline-flex items-center gap-2 transition-colors"
        >
          <span className="material-symbols-outlined text-[18px]">bolt</span>
          <span>{isHashing ? 'Calculando hash...' : 'Executar Benchmark'}</span>
        </button>

        {results.length > 0 && (
          <button
            type="button"
            onClick={() => setResults([])}
            className="px-3.5 py-2.5 bg-surface-container-high hover:bg-surface-container-highest border border-outline-variant/50 text-on-surface-variant hover:text-on-surface text-xs font-medium rounded-lg transition-colors"
          >
            Limpar Resultados
          </button>
        )}
      </div>

      {errorMessage && (
        <p className="mt-4 text-xs text-error bg-error/10 border border-error/30 rounded-lg px-3 py-2">
          {errorMessage}
        </p>
      )}

      {results.length > 0 && (
        <div className="mt-6">
          <h3 className="font-headline-sm text-base font-semibold text-on-surface mb-3">
            Resultados
          </h3>
          <div className="overflow-x-auto rounded-lg border border-outline-variant/40 bg-surface-container-lowest">
            <table className="min-w-full divide-y divide-outline-variant/30 text-left">
              <thead>
                <tr className="border-b border-outline-variant/40">
                  <th className="px-4 py-3 font-code-sm text-xs font-medium text-on-surface-variant uppercase tracking-wider">
                    Backend
                  </th>
                  <th className="px-4 py-3 font-code-sm text-xs font-medium text-on-surface-variant uppercase tracking-wider">
                    Payload
                  </th>
                  <th className="px-4 py-3 font-code-sm text-xs font-medium text-on-surface-variant uppercase tracking-wider">
                    Tempo (ms)
                  </th>
                  <th className="px-4 py-3 font-code-sm text-xs font-medium text-on-surface-variant uppercase tracking-wider">
                    Hash (Prefixo)
                  </th>
                  <th className="px-4 py-3 text-right font-code-sm text-xs font-medium text-on-surface-variant uppercase tracking-wider">
                    Vazão (MB/s)
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-outline-variant/25">
                {results.map((r, i) => (
                  <tr
                    key={i}
                    className="hover:bg-surface-container-high/40 transition-colors"
                  >
                    <td className="px-4 py-3 whitespace-nowrap font-code-sm text-xs font-medium text-tertiary">
                      {r.backend}
                    </td>
                    <td className="px-4 py-3 whitespace-nowrap font-code-sm text-xs text-on-surface-variant tabular-nums">
                      {r.sizeMb.toFixed(0)} MB
                    </td>
                    <td className="px-4 py-3 whitespace-nowrap font-code-sm text-xs text-on-surface tabular-nums">
                      {r.timeMs.toFixed(2)}
                    </td>
                    <td className="px-4 py-3 whitespace-nowrap font-code-sm text-xs text-on-surface-variant tabular-nums">
                      {r.hashHex}
                    </td>
                    <td className="px-4 py-3 whitespace-nowrap text-right font-code-md text-sm font-medium text-secondary tabular-nums">
                      {(r.sizeMb / (Math.max(r.timeMs, 0.01) / 1000)).toFixed(2)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </section>
  );
}
