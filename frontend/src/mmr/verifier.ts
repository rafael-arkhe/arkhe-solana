export const AKG_MMR_PROFILE_ID = 'AKG-MMR-v2';

export interface MmrVerificationResult {
  valid: boolean;
  profile: string;
  leafHex: string;
  expectedRootHex: string;
  reason?: string;
}

export interface VerificationReceipt {
  profile: string;
  valid: boolean;
  leafHex: string;
  expectedRootHex: string;
  verifiedAt: string;
}

export interface GeneratedMmrProof {
  profile: string;
  root_hash_hex: string;
  leaf_index: number;
  total_leaves: number;
  inclusion_proof_hashes: string[];
  inclusion_proof_directions: string[];
}

export interface ArkheMmrWasmModule {
  compute_mmr_root_json: (leavesHexJson: string) => string;
  mmr_root_and_proof_json: (leavesHexJson: string, targetIndex: number) => string;
  verify_inclusion_proof_json: (
    leafHex: string,
    proofJson: string,
    expectedRootHex: string,
  ) => boolean;
}

let wasmReadyPromise: Promise<ArkheMmrWasmModule> | null = null;

function isNodeRuntime(): boolean {
  const g = globalThis as {
    process?: { versions?: { node?: string } };
  };
  return typeof g.process?.versions?.node === 'string';
}

/**
 * Loads and initializes the `@arkhe/mmr-wasm` module (published from `rafael-arkhe/arkhe`)
 * exactly once via a memoized single-flight promise in browser (Vite) or Node (Vitest).
 */
export async function loadArkheMmrWasm(): Promise<ArkheMmrWasmModule> {
  if (!wasmReadyPromise) {
    wasmReadyPromise = (async (): Promise<ArkheMmrWasmModule> => {
      const mod = await import('@arkhe/mmr-wasm');
      if (isNodeRuntime()) {
        const fsMod = 'node:fs/promises';
        const moduleMod = 'node:module';
        const [{ readFile }, { createRequire }] = (await Promise.all([
          import(/* @vite-ignore */ fsMod),
          import(/* @vite-ignore */ moduleMod),
        ])) as [
          { readFile: (path: string) => Promise<Uint8Array> },
          {
            createRequire: (url: string) => {
              resolve: (id: string) => string;
            };
          },
        ];
        const require = createRequire(import.meta.url);
        const wasmPath = require.resolve('@arkhe/mmr-wasm/arkhe_mmr_bg.wasm');
        const wasmBytes = await readFile(wasmPath);
        mod.initSync({ module: wasmBytes });
      } else {
        await mod.default();
      }
      return {
        compute_mmr_root_json: mod.compute_mmr_root_json,
        mmr_root_and_proof_json: mod.mmr_root_and_proof_json,
        verify_inclusion_proof_json: mod.verify_inclusion_proof_json,
      };
    })().catch((err) => {
      wasmReadyPromise = null;
      throw err;
    });
  }
  return wasmReadyPromise;
}

/**
 * Ensures the `@arkhe/mmr-wasm` module (published from `rafael-arkhe/arkhe`)
 * is initialized exactly once in either browser (Vite) or Node (Vitest) environments.
 */
export async function ensureArkheMmrWasm(): Promise<void> {
  await loadArkheMmrWasm();
}

function normalizeHashHex(value: string, label: string): string {
  const cleaned = value.trim().replace(/^0x/i, '').toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(cleaned)) {
    throw new Error(
      `${label} inválido: informe exatamente 64 caracteres hexadecimais (resumo BLAKE3 de 32 bytes).`,
    );
  }
  return cleaned;
}

/**
 * Verifies an `AKG-MMR-v2` inclusion proof JSON locally using the `arkhe-mmr` WASM verifier
 * against an anchored MMR root checkpoint. Rejects empty proofs, malformed JSON, and
 * mismatched profiles deterministically without sending any on-chain transaction.
 */
export async function verifyAkgMmrV2InclusionProof(params: {
  leafHex: string;
  proofJson: string;
  expectedRootHex: string;
}): Promise<MmrVerificationResult> {
  const trimmedProof = params.proofJson.trim();
  if (!trimmedProof) {
    return {
      valid: false,
      profile: AKG_MMR_PROFILE_ID,
      leafHex: params.leafHex.trim(),
      expectedRootHex: params.expectedRootHex.trim(),
      reason: 'A prova de inclusão AKG-MMR-v2 não pode estar vazia.',
    };
  }

  let normalizedLeaf: string;
  let normalizedRoot: string;
  try {
    normalizedLeaf = normalizeHashHex(params.leafHex, 'Resumo BLAKE3 da obra');
    normalizedRoot = normalizeHashHex(params.expectedRootHex, 'Raiz MMR esperada');
  } catch (err) {
    return {
      valid: false,
      profile: AKG_MMR_PROFILE_ID,
      leafHex: params.leafHex.trim(),
      expectedRootHex: params.expectedRootHex.trim(),
      reason: err instanceof Error ? err.message : 'Hash hexadecimal inválido.',
    };
  }

  let parsedProof: Record<string, unknown>;
  try {
    const parsed: unknown = JSON.parse(trimmedProof);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      throw new Error('JSON de prova deve ser um objeto.');
    }
    parsedProof = parsed as Record<string, unknown>;
  } catch {
    return {
      valid: false,
      profile: AKG_MMR_PROFILE_ID,
      leafHex: normalizedLeaf,
      expectedRootHex: normalizedRoot,
      reason: 'Formato JSON da prova AKG-MMR-v2 inválido.',
    };
  }

  if (parsedProof.profile !== AKG_MMR_PROFILE_ID) {
    return {
      valid: false,
      profile: typeof parsedProof.profile === 'string' ? parsedProof.profile : 'desconhecido',
      leafHex: normalizedLeaf,
      expectedRootHex: normalizedRoot,
      reason: `Perfil MMR inválido: esperado "${AKG_MMR_PROFILE_ID}".`,
    };
  }

  const wasm = await loadArkheMmrWasm();
  const valid = wasm.verify_inclusion_proof_json(normalizedLeaf, trimmedProof, normalizedRoot);

  return {
    valid,
    profile: AKG_MMR_PROFILE_ID,
    leafHex: normalizedLeaf,
    expectedRootHex: normalizedRoot,
    reason: valid
      ? undefined
      : 'A prova AKG-MMR-v2 não corresponde à raiz MMR do checkpoint informado.',
  };
}

/**
 * Computes the `AKG-MMR-v2` root hash from an ordered list of 64-char hex leaf hashes.
 */
export async function computeAkgMmrV2Root(leavesHex: string[]): Promise<string> {
  const normalized = leavesHex.map((leaf, idx) => normalizeHashHex(leaf, `Folha MMR #${idx}`));
  const wasm = await loadArkheMmrWasm();
  return wasm.compute_mmr_root_json(JSON.stringify(normalized));
}

/**
 * Generates an `AKG-MMR-v2` root and inclusion proof JSON for `targetIndex`.
 */
export async function generateAkgMmrV2RootAndProof(
  leavesHex: string[],
  targetIndex: number,
): Promise<GeneratedMmrProof> {
  const normalized = leavesHex.map((leaf, idx) => normalizeHashHex(leaf, `Folha MMR #${idx}`));
  const wasm = await loadArkheMmrWasm();
  const raw = wasm.mmr_root_and_proof_json(JSON.stringify(normalized), targetIndex);
  const parsed = JSON.parse(raw) as {
    profile: string;
    root_hash_hex: string;
    inclusion_proof_hashes: string[];
    inclusion_proof_directions: string[];
  };
  return {
    profile: parsed.profile,
    root_hash_hex: parsed.root_hash_hex,
    leaf_index: targetIndex,
    total_leaves: normalized.length,
    inclusion_proof_hashes: parsed.inclusion_proof_hashes,
    inclusion_proof_directions: parsed.inclusion_proof_directions,
  };
}

/**
 * Builds a structured JSON verification receipt from a completed `AKG-MMR-v2` verification result.
 */
export function buildVerificationReceipt(
  result: MmrVerificationResult,
  verifiedAt: string = new Date().toISOString(),
): VerificationReceipt {
  return {
    profile: result.profile,
    valid: result.valid,
    leafHex: result.leafHex,
    expectedRootHex: result.expectedRootHex,
    verifiedAt,
  };
}
