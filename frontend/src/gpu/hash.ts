import { detectBackend } from './backend';
import { WebGPUHasher } from './webgpuHasher';
import * as blake3Wasm from 'blake3-wasm-rs';

let wasmInitPromise: Promise<unknown> | null = null;

async function ensureBlake3WasmInitialized(): Promise<void> {
  const maybeDefault = (blake3Wasm as unknown as { default?: () => Promise<unknown> }).default;
  if (typeof maybeDefault === 'function') {
    if (!wasmInitPromise) {
      wasmInitPromise = maybeDefault().catch((err) => {
        wasmInitPromise = null;
        throw err;
      });
    }
    await wasmInitPromise;
  }
}

let sharedHasher: WebGPUHasher | null = null;

function getSharedHasher(): WebGPUHasher {
  if (!sharedHasher) {
    sharedHasher = new WebGPUHasher();
  }
  return sharedHasher;
}

export function disposeWebGPUHasher(): void {
  if (sharedHasher) {
    sharedHasher.dispose();
    sharedHasher = null;
  }
}

export async function computeHash(data: Uint8Array): Promise<{ hash: Uint8Array; timeMs: number; backend: string }> {
  const backend = await detectBackend();
  const start = performance.now();

  let hash: Uint8Array;

  if (backend === 'webgpu') {
    try {
      hash = await computeHashWebGPU(data);
    } catch (e) {
      console.warn('Falha no hash via WebGPU; alternando para WASM.', e);
      hash = await computeHashWasm(data);
    }
  } else if (backend === 'wasm') {
    hash = await computeHashWasm(data);
  } else {
    // JS Fallback (Mock for now, would use noble-hashes in reality)
    hash = new Uint8Array(32); // Mock 32-byte hash
  }

  const end = performance.now();

  return {
    hash,
    timeMs: end - start,
    backend
  };
}

async function computeHashWasm(data: Uint8Array): Promise<Uint8Array> {
  await ensureBlake3WasmInitialized();
  return blake3Wasm.hash(data);
}

async function computeHashWebGPU(data: Uint8Array): Promise<Uint8Array> {
  return getSharedHasher().hash(data);
}
