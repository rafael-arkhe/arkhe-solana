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

vi.mock('../components/HashBenchmarkUI', () => ({
  default: () => <div data-testid="hash-benchmark-ui" />,
}));

vi.mock('../../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => ({
    mode: 'live' as const,
  }),
}));

describe('WebGPUBenchmarkPage accelerator detection state', () => {
  beforeEach(() => {
    mockDetectBackend.mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it('renders a neutral detecting state while detectBackend() is pending without flashing a JavaScript fallback warning', async () => {
    let resolveBackend!: (backend: BackendType) => void;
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

    const statusCard = screen.getByTestId('webgpu-accelerator-status');
    expect(statusCard.textContent).toMatch(/detectando/i);
    expect(screen.queryByText(/WebGPU indisponível/i)).toBeNull();
    expect(screen.queryByText(/fallback via JavaScript/i)).toBeNull();

    resolveBackend('webgpu');

    await waitFor(() => {
      expect(screen.getByText(/WebGPU totalmente suportado neste dispositivo/i)).toBeTruthy();
    });
    expect(screen.queryByText(/WebGPU indisponível/i)).toBeNull();
  });

  it('renders the accurate WASM fallback warning only after detectBackend() resolves to wasm', async () => {
    let resolveBackend!: (backend: BackendType) => void;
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
      expect(
        screen.getByText(
          /WebGPU indisponível neste ambiente\. Utilizando fallback via WebAssembly \(blake3-wasm-rs\)\./i,
        ),
      ).toBeTruthy();
    });
  });
});
