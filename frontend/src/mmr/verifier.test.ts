import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  AKG_MMR_PROFILE_ID,
  buildVerificationReceipt,
  computeAkgMmrV2Root,
  generateAkgMmrV2RootAndProof,
  loadArkheMmrWasm,
  verifyAkgMmrV2InclusionProof,
} from './verifier';

const LEAVES = [
  '11'.repeat(32),
  '22'.repeat(32),
  '33'.repeat(32),
  '44'.repeat(32),
  '55'.repeat(32),
];

describe('arkhe-mmr WASM verifier', () => {
  it('verifies a valid AKG-MMR-v2 inclusion proof against the computed root', async () => {
    const generated = await generateAkgMmrV2RootAndProof(LEAVES, 2);
    const computedRoot = await computeAkgMmrV2Root(LEAVES);
    expect(generated.root_hash_hex).toBe(computedRoot);
    expect(generated.profile).toBe(AKG_MMR_PROFILE_ID);

    const proofJson = JSON.stringify({
      profile: generated.profile,
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    });

    const result = await verifyAkgMmrV2InclusionProof({
      leafHex: LEAVES[2],
      proofJson,
      expectedRootHex: computedRoot,
    });

    expect(result.valid).toBe(true);
    expect(result.profile).toBe(AKG_MMR_PROFILE_ID);
    expect(result.reason).toBeUndefined();
  });

  it('rejects empty proofs without fallback', async () => {
    const root = await computeAkgMmrV2Root(LEAVES);
    const result = await verifyAkgMmrV2InclusionProof({
      leafHex: LEAVES[0],
      proofJson: '   ',
      expectedRootHex: root,
    });

    expect(result.valid).toBe(false);
    expect(result.reason).toContain('não pode estar vazia');
  });

  it('rejects proofs with mismatched root or tampered leaf', async () => {
    const generated = await generateAkgMmrV2RootAndProof(LEAVES, 1);
    const proofJson = JSON.stringify({
      profile: generated.profile,
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    });

    const wrongRoot = await verifyAkgMmrV2InclusionProof({
      leafHex: LEAVES[1],
      proofJson,
      expectedRootHex: 'ff'.repeat(32),
    });
    expect(wrongRoot.valid).toBe(false);

    const wrongLeaf = await verifyAkgMmrV2InclusionProof({
      leafHex: LEAVES[0],
      proofJson,
      expectedRootHex: generated.root_hash_hex,
    });
    expect(wrongLeaf.valid).toBe(false);
  });

  it('rejects unversioned or non-AKG-MMR-v2 profiles', async () => {
    const generated = await generateAkgMmrV2RootAndProof(LEAVES, 0);
    const badProfileProof = JSON.stringify({
      profile: 'AKG-MMR-v1',
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    });

    const result = await verifyAkgMmrV2InclusionProof({
      leafHex: LEAVES[0],
      proofJson: badProfileProof,
      expectedRootHex: generated.root_hash_hex,
    });
    expect(result.valid).toBe(false);
    expect(result.reason).toContain(AKG_MMR_PROFILE_ID);
  });

  it('builds a structured VerificationReceipt with profile, leafHex, expectedRootHex, and verifiedAt', async () => {
    const generated = await generateAkgMmrV2RootAndProof(LEAVES, 0);
    const proofJson = JSON.stringify({
      profile: generated.profile,
      leaf_index: generated.leaf_index,
      total_leaves: generated.total_leaves,
      hashes: generated.inclusion_proof_hashes,
      directions: generated.inclusion_proof_directions,
    });
    const result = await verifyAkgMmrV2InclusionProof({
      leafHex: LEAVES[0],
      proofJson,
      expectedRootHex: generated.root_hash_hex,
    });
    const receipt = buildVerificationReceipt(result, '2026-12-16T00:00:00.000Z');
    expect(receipt).toEqual({
      profile: AKG_MMR_PROFILE_ID,
      valid: true,
      leafHex: LEAVES[0],
      expectedRootHex: generated.root_hash_hex,
      verifiedAt: '2026-12-16T00:00:00.000Z',
    });
  });

  it('loads @arkhe/mmr-wasm dynamically on demand and memoizes the initialized module', async () => {
    const verifierSource = readFileSync(resolve(__dirname, 'verifier.ts'), 'utf8');
    expect(verifierSource).not.toMatch(/^\s*import\s+[^;]*from\s+['"]@arkhe\/mmr-wasm['"]/m);
    expect(verifierSource).toMatch(/import\(\s*['"]@arkhe\/mmr-wasm['"]\s*\)/);

    const [first, second] = await Promise.all([loadArkheMmrWasm(), loadArkheMmrWasm()]);
    expect(first).toBe(second);
  });
});
