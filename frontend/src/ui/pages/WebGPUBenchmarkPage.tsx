import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { AlertTriangle, ArrowLeft, CheckCircle2, Cpu } from 'lucide-react';
import HashBenchmarkUI from '../components/HashBenchmarkUI';
import { detectBackend } from '../../gpu/backend';

export default function WebGPUBenchmarkPage() {
  const [backend, setBackend] = useState<string>('detectando...');

  useEffect(() => {
    detectBackend().then(setBackend);
  }, []);

  const isWebGPU = backend === 'webgpu';

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Benchmark WebGPU BLAKE3
          </h1>
          <p className="text-sm text-on-surface-variant mt-0.5">
            Medição local de vazão e latência de hash criptográfico BLAKE3 (WebGPU / WebAssembly).
          </p>
        </div>

        <Link
          to="/creator"
          className="h-9 px-3.5 rounded-lg bg-surface-container-low border border-outline-variant/70 text-sm font-medium text-on-surface hover:border-tertiary hover:text-tertiary transition-colors inline-flex items-center gap-1.5"
        >
          <ArrowLeft className="w-4 h-4" />
          <span>Voltar ao Painel</span>
        </Link>
      </div>

      {/* System Status Banner */}
      <section className="rounded-xl bg-surface-container-low border border-outline-variant/60 p-5 flex flex-wrap items-center justify-between gap-4">
        <div className="flex items-start gap-3">
          <div className="w-10 h-10 rounded-lg bg-tertiary/10 border border-tertiary/30 flex items-center justify-center text-tertiary shrink-0">
            <Cpu className="w-5 h-5" />
          </div>
          <div>
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Status do Sistema de Hash
            </h2>
            <p className="text-sm text-on-surface-variant mt-0.5">
              Backend detectado:{' '}
              <strong
                data-testid="detected-backend"
                className="font-code-md text-tertiary uppercase"
              >
                {backend}
              </strong>
            </p>
            {isWebGPU ? (
              <p className="text-xs text-secondary mt-1.5 inline-flex items-center gap-1.5">
                <CheckCircle2 className="w-3.5 h-3.5" />
                <span>WebGPU totalmente suportado neste dispositivo.</span>
              </p>
            ) : (
              <p className="text-xs text-primary mt-1.5 inline-flex items-center gap-1.5">
                <AlertTriangle className="w-3.5 h-3.5" />
                <span>
                  WebGPU não detectado. Executando fallback em{' '}
                  {backend === 'wasm' ? 'WebAssembly (blake3-wasm-rs)' : 'JavaScript'}.
                </span>
              </p>
            )}
          </div>
        </div>

        <span className="px-3 py-1 rounded-full bg-secondary/10 border border-secondary/30 text-secondary font-code-sm text-xs uppercase">
          {backend}
        </span>
      </section>

      <HashBenchmarkUI />
    </div>
  );
}
