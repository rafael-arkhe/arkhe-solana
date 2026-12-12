import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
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
      <header className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 pb-5 border-b border-outline-variant/30">
        <div>
          <span className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full bg-primary-container/20 border border-primary/35 font-code-sm text-xs text-primary mb-2">
            <span className="material-symbols-outlined text-[14px]">speed</span>
            <span>Benchmark Local BLAKE3</span>
          </span>
          <h1 className="font-headline-lg text-2xl sm:text-3xl font-bold tracking-tight text-on-surface">
            Arkhe WebGPU Benchmark
          </h1>
          <p className="text-body-sm text-on-surface-variant mt-1">
            Fase 0: Prova de Conceito de Hash BLAKE3 acelerado por GPU com fallback WebAssembly
          </p>
        </div>

        <Link
          to="/creator"
          className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-surface-container border border-outline-variant/50 hover:border-tertiary text-sm font-medium text-on-surface hover:text-tertiary transition-colors self-start sm:self-center shrink-0"
        >
          <span className="material-symbols-outlined text-[18px]">
            arrow_back
          </span>
          <span>Voltar ao Painel</span>
        </Link>
      </header>

      <section className="p-5 rounded-xl bg-surface-container border border-outline-variant/40 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
        <div className="flex items-start gap-3">
          <div
            className={`w-10 h-10 rounded-lg border flex items-center justify-center shrink-0 ${
              isWebGPU
                ? 'bg-secondary/10 border-secondary/35 text-secondary'
                : 'bg-tertiary/10 border-tertiary/35 text-tertiary'
            }`}
          >
            <span className="material-symbols-outlined text-[22px]">
              {isWebGPU ? 'memory' : 'developer_board'}
            </span>
          </div>
          <div>
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Status do Sistema
            </h2>
            <p className="text-sm text-on-surface-variant mt-0.5">
              Capacidade de Backend Detectada:{' '}
              <strong className="font-code-md text-on-surface">{backend}</strong>
            </p>
            <p className="text-xs text-outline mt-1">
              {isWebGPU
                ? 'WebGPU totalmente suportado neste dispositivo.'
                : `WebGPU não detectado. Usando fallback para ${
                    backend === 'wasm' ? 'WebAssembly' : 'JavaScript'
                  }.`}
            </p>
          </div>
        </div>

        <span
          className={`inline-flex items-center gap-1.5 px-3 py-1 rounded-full font-code-sm text-xs border shrink-0 self-start sm:self-center ${
            isWebGPU
              ? 'bg-secondary/10 border-secondary/30 text-secondary'
              : 'bg-surface-container-lowest border-outline-variant/50 text-tertiary'
          }`}
        >
          <span
            className={`w-1.5 h-1.5 rounded-full ${
              isWebGPU ? 'bg-secondary' : 'bg-tertiary'
            }`}
          />
          <span>{isWebGPU ? 'WebGPU Ativo' : 'Fallback Ativo'}</span>
        </span>
      </section>

      <HashBenchmarkUI />
    </div>
  );
}
