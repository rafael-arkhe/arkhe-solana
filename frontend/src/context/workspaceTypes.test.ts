import { describe, expect, it } from 'vitest';
import {
  INITIAL_WORKSPACE_STATE,
  buildWorkJsonLd,
  formatMmrLeaf,
  formatShortHash,
  formatUsdc,
} from './workspaceTypes';

describe('workspaceTypes helpers and initial state', () => {
  it('formats short BLAKE3 hashes, MMR leaf indices, and USDC values', () => {
    expect(
      formatShortHash('8f4a7b2c91d0e3f5a6b8c4d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d492c1'),
    ).toBe('8f4a...92c1');
    expect(formatMmrLeaf(40192)).toBe('#40,192');
    expect(formatUsdc(142.8)).toBe('+142.80 USDC');
  });

  it('builds a valid JSON-LD provenance document for a work', () => {
    const work = INITIAL_WORKSPACE_STATE.works[0];
    const jsonLd = buildWorkJsonLd(work, INITIAL_WORKSPACE_STATE.mmrRoot);
    expect(jsonLd['@type']).toBe('CreativeWork');
    expect(jsonLd.name).toBe(work.title);
    expect(jsonLd['arkhe:blake3Digest']).toBe(work.blake3);
    expect(jsonLd['arkhe:wormgraphMmrLeaf']).toBe(work.mmrLeaf);
    expect(jsonLd['c2pa:validationStatus']).toBe('VALID');
  });

  it('seeds royalty splits summing to 100%', () => {
    const total = INITIAL_WORKSPACE_STATE.royaltySplits.reduce(
      (sum, split) => sum + split.percentage,
      0,
    );
    expect(total).toBe(100);
  });
});
