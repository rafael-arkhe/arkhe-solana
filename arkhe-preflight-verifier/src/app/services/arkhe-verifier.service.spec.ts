import {TestBed} from '@angular/core/testing';
import {vi} from 'vitest';
import {ArkheVerifierService} from './arkhe-verifier.service';
import {buildSampleScenarios} from './sample-ledgers';

describe('ArkheVerifierService.runPreflightVerification audio checks (I1a & I1b)', () => {
  let service: ArkheVerifierService;

  beforeEach(() => {
    TestBed.configureTestingModule({});
    service = TestBed.inject(ArkheVerifierService);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('passes I1a and I1b using sha256Memoized when audio buffers match ledger targets', async () => {
    const scenario = buildSampleScenarios()[0];
    const report = await service.runPreflightVerification({
      ledger: scenario.ledger,
      mode: 'release',
      trustPolicy: scenario.ledger.trust_policy,
      audioABytes: scenario.audioABytes,
      audioBBytes: scenario.audioBBytes,
      c2paAVerified: scenario.c2paAVerified,
      c2paBVerified: scenario.c2paBVerified,
      online: false,
    });

    const i1a = report.checks.find(c => c.id === 'I1a');
    const i1b = report.checks.find(c => c.id === 'I1b');

    expect(i1a?.result).toBe('PASS');
    expect(i1a?.detail).toContain(scenario.ledger.target_a.sha256.slice(0, 16));
    expect(i1b?.result).toBe('PASS');
    expect(i1b?.detail).toContain(scenario.ledger.target_b.sha256.slice(0, 16));
  });

  it('fails I1a and I1b when audio buffers do not match ledger targets', async () => {
    const scenario = buildSampleScenarios()[0];
    const tamperedA = new Uint8Array([1, 2, 3, 4]);
    const tamperedB = new Uint8Array([5, 6, 7, 8]);

    const report = await service.runPreflightVerification({
      ledger: scenario.ledger,
      mode: 'release',
      trustPolicy: scenario.ledger.trust_policy,
      audioABytes: tamperedA,
      audioBBytes: tamperedB,
      c2paAVerified: scenario.c2paAVerified,
      c2paBVerified: scenario.c2paBVerified,
      online: false,
    });

    const i1a = report.checks.find(c => c.id === 'I1a');
    const i1b = report.checks.find(c => c.id === 'I1b');

    expect(i1a?.result).toBe('FAIL');
    expect(i1a?.detail).toContain('≠ Esperado');
    expect(i1b?.result).toBe('FAIL');
    expect(i1b?.detail).toContain('≠ Esperado');
  });

  it('uses precomputed audioASha256 and audioBSha256 without invoking crypto.subtle.digest', async () => {
    const scenario = buildSampleScenarios()[0];
    const digestSpy = vi.spyOn(crypto.subtle, 'digest');

    const passReport = await service.runPreflightVerification({
      ledger: scenario.ledger,
      mode: 'release',
      trustPolicy: scenario.ledger.trust_policy,
      audioABytes: new Uint8Array([10, 20, 30]),
      audioBBytes: new Uint8Array([40, 50, 60]),
      audioASha256: scenario.ledger.target_a.sha256,
      audioBSha256: scenario.ledger.target_b.sha256,
      c2paAVerified: scenario.c2paAVerified,
      c2paBVerified: scenario.c2paBVerified,
      online: false,
    });

    expect(passReport.checks.find(c => c.id === 'I1a')?.result).toBe('PASS');
    expect(passReport.checks.find(c => c.id === 'I1b')?.result).toBe('PASS');
    expect(digestSpy).not.toHaveBeenCalled();

    const failReport = await service.runPreflightVerification({
      ledger: scenario.ledger,
      mode: 'release',
      trustPolicy: scenario.ledger.trust_policy,
      audioASha256: '0'.repeat(64),
      audioBSha256: 'f'.repeat(64),
      c2paAVerified: scenario.c2paAVerified,
      c2paBVerified: scenario.c2paBVerified,
      online: false,
    });

    expect(failReport.checks.find(c => c.id === 'I1a')?.result).toBe('FAIL');
    expect(failReport.checks.find(c => c.id === 'I1b')?.result).toBe('FAIL');
    expect(digestSpy).not.toHaveBeenCalled();
  });

  it('reports missing audio files when neither bytes nor precomputed digests are provided', async () => {
    const scenario = buildSampleScenarios()[0];
    const report = await service.runPreflightVerification({
      ledger: scenario.ledger,
      mode: 'release',
      trustPolicy: scenario.ledger.trust_policy,
      online: false,
    });

    const i1a = report.checks.find(c => c.id === 'I1a');
    const i1b = report.checks.find(c => c.id === 'I1b');

    expect(i1a?.result).toBe('FAIL');
    expect(i1a?.name).toBe('Audio A existe');
    expect(i1b?.result).toBe('FAIL');
    expect(i1b?.name).toBe('Audio B existe');
  });
});
