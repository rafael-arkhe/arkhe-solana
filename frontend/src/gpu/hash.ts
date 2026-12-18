import * as blake3Wasm from 'blake3-wasm-rs';
import type { Blake3Hasher, Hasher, HashResult } from './hasher';

export type { Blake3Hasher, Hasher, HashResult };

export class Blake3UnavailableError extends Error {
  constructor(
    message = 'FAIL_CLOSED: WebAssembly is unavailable; cannot compute canonical BLAKE3 digest.',
  ) {
    super(message);
    this.name = 'Blake3UnavailableError';
  }
}

export interface Blake3WasmModule {
  hash: (input: Uint8Array) => Uint8Array;
  default?: () => Promise<unknown>;
}

let wasmModulePromise: Promise<Blake3WasmModule> | null = null;

function assertWebAssemblyAvailable(): void {
  if (typeof WebAssembly !== 'object' || WebAssembly === null) {
    throw new Blake3UnavailableError();
  }
}

/**
 * Loads and initializes `blake3-wasm-rs` exactly once via a memoized single-flight promise,
 * failing closed if WebAssembly is unavailable.
 */
export async function ensureBlake3Wasm(): Promise<Blake3WasmModule> {
  assertWebAssemblyAvailable();
  if (!wasmModulePromise) {
    wasmModulePromise = (async (): Promise<Blake3WasmModule> => {
      const mod = blake3Wasm as unknown as Blake3WasmModule;
      if (typeof mod.default === 'function') {
        await mod.default();
      }
      return mod;
    })().catch((err) => {
      wasmModulePromise = null;
      throw err;
    });
  }
  return wasmModulePromise;
}

export async function computeHashWasm(data: Uint8Array): Promise<Uint8Array> {
  const wasm = await ensureBlake3Wasm();
  return wasm.hash(data);
}

export class WasmBlake3Hasher implements Blake3Hasher {
  readonly backend = 'wasm' as const;

  async hash(data: Uint8Array): Promise<Uint8Array> {
    return computeHashWasm(data);
  }
}

export const wasmBlake3Hasher: Blake3Hasher = new WasmBlake3Hasher();

/**
 * Retained as a backwards-compatible no-op for UI cleanup hooks.
 * Production hashing no longer instantiates the experimental mock WebGPU shader.
 */
export function disposeWebGPUHasher(): void {
  // No-op: production computeHash routes exclusively to blake3-wasm-rs.
}

export async function computeHash(data: Uint8Array): Promise<HashResult> {
  assertWebAssemblyAvailable();
  const start = performance.now();
  const hash = await computeHashWasm(data);
  const end = performance.now();

  return {
    hash,
    timeMs: end - start,
    backend: 'wasm',
  };
}
