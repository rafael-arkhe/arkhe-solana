import {vi} from 'vitest';
import {sha256Memoized, sha256Sync} from './crypto-utils';

describe('crypto-utils sha256Memoized', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('returns identical lowercase 64-char hex digest to sha256Sync', async () => {
    const payload = new TextEncoder().encode('arkhe-preflight-audio-payload-v21');
    const syncDigest = sha256Sync(payload);
    const asyncDigest = await sha256Memoized(payload);

    expect(asyncDigest).toMatch(/^[0-9a-f]{64}$/);
    expect(asyncDigest).toBe(syncDigest);
  });

  it('caches digests by Uint8Array reference and deduplicates in-flight promises', async () => {
    const digestSpy = vi.spyOn(crypto.subtle, 'digest');
    const bufferA = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);
    const bufferB = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);

    const p1 = sha256Memoized(bufferA);
    const p2 = sha256Memoized(bufferA);
    expect(p1).toBe(p2);

    const [d1, d2] = await Promise.all([p1, p2]);
    const d3 = await sha256Memoized(bufferA);

    expect(d1).toBe(sha256Sync(bufferA));
    expect(d2).toBe(d1);
    expect(d3).toBe(d1);
    expect(digestSpy).toHaveBeenCalledTimes(1);

    // Distinct Uint8Array instance creates a separate cache entry
    const dB = await sha256Memoized(bufferB);
    expect(dB).toBe(d1);
    expect(digestSpy).toHaveBeenCalledTimes(2);
  });

  it('evicts rejected promises from cache so callers can retry', async () => {
    const originalDigest = crypto.subtle.digest.bind(crypto.subtle);
    const digestSpy = vi
      .spyOn(crypto.subtle, 'digest')
      .mockRejectedValueOnce(new Error('transient subtle failure'))
      .mockImplementation((algorithm, data) => originalDigest(algorithm, data));

    const payload = new Uint8Array([9, 8, 7, 6]);
    await expect(sha256Memoized(payload)).rejects.toThrow('transient subtle failure');

    const retried = await sha256Memoized(payload);
    expect(retried).toBe(sha256Sync(payload));
    expect(digestSpy).toHaveBeenCalledTimes(2);
  });

  it('falls back to sha256Sync and caches per buffer when crypto.subtle is undefined', async () => {
    vi.stubGlobal('crypto', {});

    const payload = new TextEncoder().encode('ssr-or-plain-http-audio-buffer');
    const p1 = sha256Memoized(payload);
    const p2 = sha256Memoized(payload);

    expect(p1).toBe(p2);
    const digest = await p1;
    expect(digest).toMatch(/^[0-9a-f]{64}$/);
    expect(digest).toBe(sha256Sync(payload));
  });
});
