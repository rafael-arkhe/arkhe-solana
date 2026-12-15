import * as blake3Wasm from "blake3-wasm-rs";
import type { Blake3Hasher, HashResult, Hasher } from "./hasher";

export type { Blake3Hasher, HashResult, Hasher };

export class Blake3UnavailableError extends Error {
    constructor(
        message = "FAIL_CLOSED: WebAssembly is unavailable; cannot compute canonical BLAKE3 digest.",
    ) {
        super(message);
        this.name = "Blake3UnavailableError";
    }
}

let wasmInitPromise: Promise<unknown> | null = null;

function assertWebAssemblyAvailable(): void {
    if (typeof WebAssembly !== "object" || WebAssembly === null) {
        throw new Blake3UnavailableError();
    }
}

async function ensureBlake3WasmInitialized(): Promise<void> {
    assertWebAssemblyAvailable();
    const maybeDefault = (
        blake3Wasm as unknown as { default?: () => Promise<unknown> }
    ).default;
    if (typeof maybeDefault === "function") {
        if (!wasmInitPromise) {
            wasmInitPromise = maybeDefault().catch((err) => {
                wasmInitPromise = null;
                throw err;
            });
        }
        await wasmInitPromise;
    }
}

export async function computeHashWasm(data: Uint8Array): Promise<Uint8Array> {
    await ensureBlake3WasmInitialized();
    return blake3Wasm.hash(data);
}

export class WasmBlake3Hasher implements Blake3Hasher {
    readonly backend = "wasm" as const;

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
        backend: "wasm",
    };
}
