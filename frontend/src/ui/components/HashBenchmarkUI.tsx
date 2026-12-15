import { Loader2, Play } from 'lucide-react';
import { useId, useState } from 'react';
import { StatusBanner } from '../../components/StatusBanner';
import { computeHash } from '../../gpu/hash';

interface BenchmarkRow {
  backend: string;
  sizeMb: number;
  timeMs: number;
  hashHex: string;
}

export default function HashBenchmarkUI() {
  const dataSizeId = useId();
  const [dataSize, setDataSize] = useState<number>(1024 * 1024 * 10); // 10MB default
  const dataSizeMb = Math.round(dataSize / 1024 / 1024);
  const [results, setResults] = useState<BenchmarkRow[]>([]);
  const [isHashing, setIsHashing] = useState(false);
  const [error, setError] = useState<string | null>(null);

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
          sizeMb: Math.round(dataSize / 1024 / 1024),
          timeMs: result.timeMs,
          hashHex: `${hashHex.substring(0, 16)}...`,
        },
        ...prev,
      ]);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Erro ao executar benchmark BLAKE3.');
    } finally {
      setIsHashing(false);
    }
  };

  const latestResult = results[0] ?? null;
  const latestThroughput = latestResult
    ? (latestResult.sizeMb / Math.max(0.001, latestResult.timeMs / 1000)).toFixed(2)
    : null;

  return (
    <div className="p-5 sm:p-6 bg-surface-container-low rounded-xl border border-outline-variant space-y-5">
      <div>
        <h2 className="font-headline-sm text-lg font-semibold text-on-surface">
          Hash BLAKE3 em WebGPU / WASM
        </h2>
        <p className="text-xs text-on-surface-variant mt-1">
          Ajuste o tamanho do payload aleatório e meça a vazão local em MB/s.
        </p>
      </div>

      <div className="space-y-2">
        <div className="flex items-center justify-between text-xs">
          <label htmlFor={dataSizeId} className="font-medium text-on-surface-variant">
            Tamanho dos Dados
          </label>
          <span className="font-code-sm tabular-nums text-tertiary">{dataSizeMb} MB</span>
        </div>
        <input
          id={dataSizeId}
          type="range"
          min={1024 * 1024}
          max={1024 * 1024 * 64}
          step={1024 * 1024}
          value={dataSize}
          aria-valuetext={`${dataSizeMb} MB`}
          onChange={(e) => setDataSize(parseInt(e.target.value, 10))}
          className="w-full accent-[#7c3aed]"
        />
      </div>

      {error && (
        <StatusBanner variant="error">
          <span>{error}</span>
        </StatusBanner>
      )}

      <button
        type="button"
        onClick={() => void runBenchmark()}
        disabled={isHashing}
        className="px-4 py-2.5 bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium rounded-lg transition-colors disabled:opacity-50 inline-flex items-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
      >
        {isHashing ? (
          <>
            <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
            <span>Calculando hash...</span>
          </>
        ) : (
          <>
            <Play className="w-4 h-4" aria-hidden="true" />
            <span>Executar Benchmark</span>
          </>
        )}
      </button>

      <div
        role="status"
        aria-live="polite"
        aria-atomic="true"
        data-testid="benchmark-latest-status"
        className={
          latestResult
            ? 'p-3 rounded-lg bg-surface-container border border-secondary-fixed/40 text-xs text-on-surface flex flex-wrap items-center justify-between gap-2'
            : 'sr-only'
        }
      >
        {latestResult && latestThroughput && (
          <>
            <span className="font-medium text-secondary-fixed">
              Último resultado ({latestResult.backend.toUpperCase()}):
            </span>
            <span className="font-code-sm tabular-nums text-on-surface-variant">
              {latestResult.sizeMb} MB em {latestResult.timeMs.toFixed(2)} ms ·{' '}
              <strong className="text-secondary-fixed">{latestThroughput} MB/s</strong>
            </span>
          </>
        )}
      </div>

      {results.length > 0 && (
        <div className="pt-2 overflow-x-auto">
          <h3 className="text-sm font-semibold text-on-surface mb-3">Resultados</h3>
          <table className="min-w-full divide-y divide-outline-variant/60 text-xs">
            <thead className="bg-surface-container">
              <tr>
                <th className="px-4 py-2.5 text-left font-medium text-on-surface-variant uppercase tracking-wider">
                  Backend
                </th>
                <th className="px-4 py-2.5 text-left font-medium text-on-surface-variant uppercase tracking-wider">
                  Tamanho
                </th>
                <th className="px-4 py-2.5 text-left font-medium text-on-surface-variant uppercase tracking-wider">
                  Tempo (ms)
                </th>
                <th className="px-4 py-2.5 text-left font-medium text-on-surface-variant uppercase tracking-wider">
                  Hash (Prefixo)
                </th>
                <th className="px-4 py-2.5 text-left font-medium text-on-surface-variant uppercase tracking-wider">
                  Vazão (MB/s)
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-outline-variant/40">
              {results.map((r) => (
                <tr
                  key={`${r.backend}-${r.sizeMb}-${r.timeMs}`}
                  className="hover:bg-surface-container/50"
                >
                  <td className="px-4 py-3 whitespace-nowrap font-code-sm uppercase text-on-surface">
                    {r.backend}
                  </td>
                  <td className="px-4 py-3 whitespace-nowrap font-code-sm tabular-nums text-on-surface-variant">
                    {r.sizeMb} MB
                  </td>
                  <td className="px-4 py-3 whitespace-nowrap font-code-sm tabular-nums text-on-surface">
                    {r.timeMs.toFixed(2)}
                  </td>
                  <td className="px-4 py-3 whitespace-nowrap font-code-sm text-tertiary">
                    {r.hashHex}
                  </td>
                  <td className="px-4 py-3 whitespace-nowrap font-code-sm tabular-nums text-secondary-fixed">
                    {(r.sizeMb / Math.max(0.001, r.timeMs / 1000)).toFixed(2)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
