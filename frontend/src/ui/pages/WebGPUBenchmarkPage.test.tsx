// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BackendType } from '../../gpu/backend';
import WebGPUBenchmarkPage from './WebGPUBenchmarkPage';

const mockDetectBackend = vi.fn<() => Promise<BackendType>>();

vi.mock('../../gpu/backend', async () => {
  const actual = await vi.importActual<typeof import('../../gpu/backend')>('../../gpu/backend');
  return {
    ...actual,
    detectBackend: () => mockDetectBackend(),
  };
});

vi.mock('../../gpu/hash', () => ({
  disposeWebGPUHasher: vi.fn(),
}));

vi.mock('../components/HashBenchmarkUI', () => ({
  default: () => <div data-testid="hash-benchmark-ui" />,
}));

vi.mock('../../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => ({
    mode: 'live' as const,
  }),
}));

describe('WebGPUBenchmarkPage backend detection states', () => {
  beforeEach(() => {
    mockDetectBackend.mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it('renders a neutral detecting state without flashing a fallback warning while detectBackend() is pending', async () => {
    let resolveBackend!: (value: BackendType) => void;
    mockDetectBackend.mockImplementation(
      () =>
        new Promise<BackendType>((resolve) => {
          resolveBackend = resolve;
        }),
    );

    render(
      <MemoryRouter>
        <WebGPUBenchmarkPage />
      </MemoryRouter>,
    );

    const statusBanner = screen.getByTestId('webgpu-accelerator-status');
    expect(statusBanner.textContent).toContain('Detectando...');
    expect(statusBanner.textContent).toContain(
      'Detectando suporte a WebGPU e WebAssembly neste navegador...',
    );
    expect(statusBanner.textContent).not.toContain('WebGPU indisponível');
    expect(statusBanner.textContent).not.toContain('JavaScript');

    resolveBackend('webgpu');

    await waitFor(() => {
      expect(statusBanner.textContent).toContain('WebGPU totalmente suportado neste dispositivo.');
    });
    expect(statusBanner.textContent).not.toContain('Detectando...');
    expect(statusBanner.textContent).not.toContain('WebGPU indisponível');
  });

  it('renders the accurate WASM fallback warning only after detectBackend() resolves to wasm', async () => {
    let resolveBackend!: (value: BackendType) => void;
    mockDetectBackend.mockImplementation(
      () =>
        new Promise<BackendType>((resolve) => {
          resolveBackend = resolve;
        }),
    );

    render(
      <MemoryRouter>
        <WebGPUBenchmarkPage />
      </MemoryRouter>,
    );

    expect(screen.queryByText(/WebGPU indisponível/i)).toBeNull();

    resolveBackend('wasm');

    await waitFor(() => {
      expect(screen.getByTestId('webgpu-accelerator-status').textContent).toContain(
        'WebGPU indisponível neste ambiente. Utilizando fallback via WebAssembly (blake3-wasm-rs).',
      );
    });
  });
});
