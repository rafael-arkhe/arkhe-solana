import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { hash as blake3WasmHash } from "blake3-wasm-rs";
import { resetBackendCache } from "./backend";
import {
    Blake3UnavailableError,
    WasmBlake3Hasher,
    computeHash,
    disposeWebGPUHasher,
    wasmBlake3Hasher,
} from "./hash";

describe("computeHash (production blake3-wasm-rs + fail-closed)", () => {
    const originalNavigator = globalThis.navigator;
    const originalWebAssembly = globalThis.WebAssembly;

    beforeEach(() => {
        disposeWebGPUHasher();
        resetBackendCache();
        vi.restoreAllMocks();
    });

    afterEach(() => {
        disposeWebGPUHasher();
        resetBackendCache();
        Object.defineProperty(globalThis, "navigator", {
            value: originalNavigator,
            writable: true,
            configurable: true,
        });
        Object.defineProperty(globalThis, "WebAssembly", {
            value: originalWebAssembly,
            writable: true,
            configurable: true,
        });
    });

    it("routes to blake3-wasm-rs even when navigator.gpu is present and never touches WebGPU", async () => {
        const requestAdapter = vi.fn().mockResolvedValue({
            requestDevice: vi.fn().mockResolvedValue({}),
        });
        Object.defineProperty(globalThis, "navigator", {
            value: { gpu: { requestAdapter } },
            writable: true,
            configurable: true,
        });

        const payload = new Uint8Array(64 * 1024);
        for (let i = 0; i < payload.length; i++) {
            payload[i] = i & 0xff;
        }
        const expectedHash = blake3WasmHash(payload);

        const first = await computeHash(payload);
        const second = await computeHash(payload);

        expect(first.backend).toBe("wasm");
        expect(second.backend).toBe("wasm");
        expect(first.hash).toEqual(expectedHash);
        expect(second.hash).toEqual(expectedHash);
        expect(requestAdapter).not.toHaveBeenCalled();
    });

    it("produces identical canonical 32-byte digests across large and concurrent runs", async () => {
        const largePayload = new Uint8Array(2 * 1024 * 1024);
        for (let i = 0; i < largePayload.length; i++) {
            largePayload[i] = (i * 13) & 0xff;
        }
        const expectedHash = blake3WasmHash(largePayload);

        const [r1, r2, r3] = await Promise.all([
            computeHash(largePayload),
            computeHash(largePayload),
            computeHash(largePayload),
        ]);

        for (const result of [r1, r2, r3]) {
            expect(result.backend).toBe("wasm");
            expect(result.hash).toHaveLength(32);
            expect(result.hash).toEqual(expectedHash);
        }
    });

    it("fails closed with Blake3UnavailableError when WebAssembly is unavailable", async () => {
        Object.defineProperty(globalThis, "navigator", {
            value: { gpu: undefined },
            writable: true,
            configurable: true,
        });
        Object.defineProperty(globalThis, "WebAssembly", {
            value: undefined,
            writable: true,
            configurable: true,
        });

        const payload = new TextEncoder().encode("arkhe-fail-closed");

        await expect(computeHash(payload)).rejects.toThrow(
            Blake3UnavailableError,
        );
        await expect(computeHash(payload)).rejects.toThrow(/FAIL_CLOSED/);
        await expect(wasmBlake3Hasher.hash(payload)).rejects.toThrow(
            Blake3UnavailableError,
        );
    });

    it("exports WasmBlake3Hasher conforming to Blake3Hasher interface", async () => {
        const hasher = new WasmBlake3Hasher();
        const payload = new TextEncoder().encode("abc");

        expect(hasher.backend).toBe("wasm");
        expect(await hasher.hash(payload)).toEqual(blake3WasmHash(payload));
    });

    it("excludes WebGPUHasher and blake3.wgsl from the production hash.ts import graph", () => {
        const hashSource = readFileSync(resolve(__dirname, "hash.ts"), "utf8");
        expect(hashSource).not.toMatch(/from\s+['"]\.\/webgpuHasher['"]/);
        expect(hashSource).not.toMatch(/blake3\.wgsl/);
    });
});
