import { AlertTriangle, ArrowLeft, CheckCircle2, Cpu, Loader2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { StatusBanner } from '../../components/StatusBanner';
import { WorkspaceLink } from '../../components/WorkspaceLink';
import { type BackendType, detectBackend } from '../../gpu/backend';
import { disposeWebGPUHasher } from '../../gpu/hash';
import HashBenchmarkUI from '../components/HashBenchmarkUI';

export default function WebGPUBenchmarkPage() {
  const [backend, setBackend] = useState<'detecting' | BackendType>('detecting');

  useEffect(() => {
    let isMounted = true;
    void detectBackend().then((detected) => {
      if (isMounted) {
        setBackend(detected);
      }
    });
    return () => {
      isMounted = false;
      disposeWebGPUHasher();
    };
  }, []);

  return (
    <div className="max-w-4xl mx-auto space-y-5">
      <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
        <div>
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Benchmark BLAKE3 (WebGPU / WASM)
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Avaliação local de vazão criptográfica para geração de resumos determinísticos no
            navegador.
          </p>
        </div>
        <WorkspaceLink
          to="/creator"
          className="px-3.5 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-outline text-on-surface text-xs font-medium transition-colors inline-flex items-center gap-1.5 self-start sm:self-center"
        >
          <ArrowLeft className="w-4 h-4 text-tertiary" aria-hidden="true" />
          <span>Voltar ao Painel</span>
        </WorkspaceLink>
      </div>

      <StatusBanner
        variant={backend === 'webgpu' ? 'success' : 'status'}
        dataTestId="webgpu-accelerator-status"
        className="bg-surface-container-low border-outline-variant rounded-xl p-5"
        icon={
          <div className="w-10 h-10 rounded-lg bg-surface-container border border-outline-variant flex items-center justify-center text-tertiary shrink-0">
            <Cpu className="w-5 h-5" aria-hidden="true" />
          </div>
        }
      >
        <div className="space-y-1">
          <h2 className="font-headline-sm text-base font-semibold text-on-surface">
            Status do Acelerador Local
          </h2>
          <p className="text-sm text-on-surface-variant">
            Backend detectado:{' '}
            <strong className="font-code-sm text-tertiary uppercase">
              {backend === 'detecting' ? 'Detectando...' : backend}
            </strong>
          </p>
          {backend === 'detecting' ? (
            <p className="text-xs text-on-surface-variant flex items-center gap-1.5 pt-0.5">
              <Loader2 className="w-4 h-4 animate-spin text-tertiary shrink-0" aria-hidden="true" />
              <span>Detectando suporte a WebGPU e WebAssembly neste navegador...</span>
            </p>
          ) : backend === 'webgpu' ? (
            <p className="text-xs text-secondary-fixed flex items-center gap-1.5 pt-0.5">
              <CheckCircle2 className="w-4 h-4 shrink-0" aria-hidden="true" />
              <span>WebGPU totalmente suportado neste dispositivo.</span>
            </p>
          ) : (
            <p className="text-xs text-on-surface-variant flex items-center gap-1.5 pt-0.5">
              <AlertTriangle className="w-4 h-4 text-primary shrink-0" aria-hidden="true" />
              <span>
                WebGPU indisponível neste ambiente. Utilizando fallback via{' '}
                {backend === 'wasm' ? 'WebAssembly (blake3-wasm-rs)' : 'JavaScript'}.
              </span>
            </p>
          )}
        </div>
      </StatusBanner>

      <HashBenchmarkUI />
    </div>
  );
}
