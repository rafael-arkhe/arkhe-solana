import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import * as blake3Wasm from 'blake3-wasm-rs';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { resetBackendCache } from './backend';
import { computeHash, ensureBlake3Wasm } from './hash';
import type { Blake3Hasher, Hasher } from './hasher';

/**
 * Official BLAKE3 test vectors (32-byte canonical digests).
 * Pattern for multi-block inputs follows the official BLAKE3 specification
 * test_vectors.json convention: input[i] = i % 251.
 */
function makeOfficialPattern(length: number): Uint8Array {
  const bytes = new Uint8Array(length);
  for (let i = 0; i < length; i++) {
    bytes[i] = i % 251;
  }
  return bytes;
}

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

const ZERO_HASH_HEX = '00'.repeat(32);

const OFFICIAL_BLAKE3_VECTORS: ReadonlyArray<{
  name: string;
  input: Uint8Array;
  expectedHex: string;
}> = [
  {
    name: 'empty input (0 bytes)',
    input: new Uint8Array(0),
    expectedHex: 'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262',
  },
  {
    name: 'ASCII "abc" (3 bytes)',
    input: new TextEncoder().encode('abc'),
    expectedHex: '6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85',
  },
  {
    name: 'multi-block > 1024 bytes (1025 bytes, i % 251)',
    input: makeOfficialPattern(1025),
    expectedHex: 'd00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444',
  },
  {
    name: 'multi-block > 1024 bytes (2048 bytes, i % 251)',
    input: makeOfficialPattern(2048),
    expectedHex: 'e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a',
  },
];

function describeBlake3HasherContract(label: string, createHasher: () => Hasher): void {
  describe(`Blake3Hasher contract: ${label}`, () => {
    for (const vector of OFFICIAL_BLAKE3_VECTORS) {
      it(`produces canonical 32-byte BLAKE3 digest for ${vector.name}`, async () => {
        const hasher: Blake3Hasher = createHasher();
        const digest = await hasher.hash(vector.input);

        expect(digest).toBeInstanceOf(Uint8Array);
        expect(digest.byteLength).toBe(32);
        expect(bytesToHex(digest)).toBe(vector.expectedHex);
        expect(bytesToHex(digest)).not.toBe(ZERO_HASH_HEX);
      });
    }

    it('is deterministic across repeated invocations on identical multi-block input', async () => {
      const hasher: Blake3Hasher = createHasher();
      const input = makeOfficialPattern(2048);

      const first = await hasher.hash(input);
      const second = await hasher.hash(input);

      expect(bytesToHex(first)).toBe(bytesToHex(second));
    });
  });
}

const directWasmHasher: Blake3Hasher = {
  backend: 'wasm',
  async hash(data: Uint8Array): Promise<Uint8Array> {
    return blake3Wasm.hash(data);
  },
};

const productionComputeHasher: Blake3Hasher = {
  backend: 'wasm',
  async hash(data: Uint8Array): Promise<Uint8Array> {
    const result = await computeHash(data);
    return result.hash;
  },
};

describeBlake3HasherContract('blake3-wasm-rs reference', () => directWasmHasher);
describeBlake3HasherContract('production computeHash', () => productionComputeHasher);

describe('production computeHash fail-closed & WebGPU immunity contract', () => {
  const originalNavigator = globalThis.navigator;
  const originalWebAssembly = globalThis.WebAssembly;

  afterEach(() => {
    resetBackendCache();
    Object.defineProperty(globalThis, 'navigator', {
      value: originalNavigator,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'WebAssembly', {
      value: originalWebAssembly,
      writable: true,
      configurable: true,
    });
    vi.restoreAllMocks();
  });

  it('fails closed when WebAssembly is unavailable instead of returning 32 zero bytes', async () => {
    Object.defineProperty(globalThis, 'navigator', {
      value: { gpu: undefined },
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'WebAssembly', {
      value: undefined,
      writable: true,
      configurable: true,
    });
    resetBackendCache();

    const payload = new TextEncoder().encode('abc');
    await expect(computeHash(payload)).rejects.toThrow();
  });

  it('produces canonical BLAKE3 digest via WASM even when navigator.gpu is present', async () => {
    const requestAdapter = vi.fn().mockResolvedValue({
      requestDevice: vi.fn().mockResolvedValue({}),
    });
    Object.defineProperty(globalThis, 'navigator', {
      value: { gpu: { requestAdapter } },
      writable: true,
      configurable: true,
    });
    resetBackendCache();

    const result = await computeHash(new TextEncoder().encode('abc'));
    expect(result.backend).toBe('wasm');
    expect(bytesToHex(result.hash)).toBe(
      '6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85',
    );
  });

  it('loads blake3-wasm-rs dynamically on demand and memoizes the initialized module', async () => {
    const hashSource = readFileSync(resolve(__dirname, 'hash.ts'), 'utf8');
    expect(hashSource).not.toMatch(/^\s*import\s+[^;]*from\s+['"]blake3-wasm-rs['"]/m);
    expect(hashSource).toMatch(/import\(\s*['"]blake3-wasm-rs['"]\s*\)/);

    const [first, second] = await Promise.all([ensureBlake3Wasm(), ensureBlake3Wasm()]);
    expect(first).toBe(second);
  });
});
