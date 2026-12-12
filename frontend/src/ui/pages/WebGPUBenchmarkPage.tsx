import { useEffect, useState } from 'react';
import HashBenchmarkUI from '../components/HashBenchmarkUI';
import { detectBackend } from '../../gpu/backend';
import { disposeWebGPUHasher } from '../../gpu/hash';
import { Link } from "react-router-dom";

export default function WebGPUBenchmarkPage() {
  const [backend, setBackend] = useState<string>('detectando...');

  useEffect(() => {
    let isMounted = true;
    detectBackend().then((detected) => {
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
    <div className="min-h-screen bg-gray-50 text-gray-900 font-sans p-8">
      <div className="max-w-4xl mx-auto">
        <header className="mb-8 flex justify-between items-center">
          <div>
            <h1 className="text-4xl font-extrabold tracking-tight">Arkhe WebGPU WebApp</h1>
            <p className="text-xl text-gray-600 mt-2">Fase 0: Prova de Conceito de Hash BLAKE3</p>
          </div>
          <Link to="/" className="text-blue-600 hover:underline">Voltar ao Painel</Link>
        </header>

        <div className="mb-6 p-4 rounded bg-blue-50 text-blue-800 border border-blue-200">
          <h2 className="font-semibold text-lg">Status do Sistema</h2>
          <p>Capacidade de Backend Detectada: <strong>{backend}</strong></p>
          {backend === 'webgpu' ? (
            <p className="text-sm mt-1">✓ WebGPU totalmente suportado neste dispositivo.</p>
          ) : (
            <p className="text-sm mt-1">
              ⚠️ WebGPU não detectado. Usando fallback para {backend === 'wasm' ? 'WebAssembly' : 'JavaScript'}.
            </p>
          )}
        </div>

        <HashBenchmarkUI />
      </div>
    </div>
  );
}
