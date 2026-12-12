import { detectBackend } from './backend';
import { WebGPUHasher } from './webgpuHasher';
import * as blake3WasmModule from 'blake3-wasm-rs';

let wasmInitPromise: Promise<unknown> | null = null;

async function ensureWasmInitialized(): Promise<void> {
  const maybeDefaultInit = (blake3WasmModule as unknown as { default?: () => Promise<unknown> }).default;
  if (typeof maybeDefaultInit === 'function') {
    if (!wasmInitPromise) {
      wasmInitPromise = maybeDefaultInit().catch((err) => {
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
      console.warn("WebGPU hashing failed, falling back to WASM", e);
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
  await ensureWasmInitialized();
  return blake3WasmModule.hash(data);
}

async function computeHashWebGPU(data: Uint8Array): Promise<Uint8Array> {
  return getSharedHasher().hash(data);
}
