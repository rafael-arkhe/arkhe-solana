import { describe, it, expect, vi, afterEach } from 'vitest';
import { detectBackend, initWebGPU, resetWebGPUCache } from './backend';

describe('detectBackend', () => {
  afterEach(() => {
    resetWebGPUCache();
  });

  it('detects webgpu if navigator.gpu exists and requestAdapter resolves', async () => {
    // Mock navigator.gpu
    Object.defineProperty(globalThis, 'navigator', {
      value: {
        gpu: {
          requestAdapter: vi.fn().mockResolvedValue({})
        }
      },
      writable: true
    });

    const backend = await detectBackend();
    expect(backend).toBe('webgpu');
  });

  it('detects wasm if webgpu fails but WebAssembly exists', async () => {
    Object.defineProperty(globalThis, 'navigator', {
      value: { gpu: undefined },
      writable: true
    });

    // We run in Node which has WebAssembly
    const backend = await detectBackend();
    expect(backend).toBe('wasm');
  });

  it('caches GPUAdapter and GPUDevice across repeated calls until resetWebGPUCache is called', async () => {
    const mockDevice = { lost: new Promise(() => {}) };
    const requestDevice = vi.fn().mockResolvedValue(mockDevice);
    const mockAdapter = { requestDevice };
    const requestAdapter = vi.fn().mockResolvedValue(mockAdapter);

    Object.defineProperty(globalThis, 'navigator', {
      value: { gpu: { requestAdapter } },
      writable: true
    });

    expect(await detectBackend()).toBe('webgpu');
    expect(await detectBackend()).toBe('webgpu');

    const first = await initWebGPU();
    const second = await initWebGPU();

    expect(first).toEqual({ adapter: mockAdapter, device: mockDevice });
    expect(second).toEqual({ adapter: mockAdapter, device: mockDevice });
    expect(requestAdapter).toHaveBeenCalledTimes(1);
    expect(requestDevice).toHaveBeenCalledTimes(1);

    resetWebGPUCache();

    const third = await initWebGPU();
    expect(third).toEqual({ adapter: mockAdapter, device: mockDevice });
    expect(requestAdapter).toHaveBeenCalledTimes(2);
    expect(requestDevice).toHaveBeenCalledTimes(2);
  });

  it('invalidates cached adapter and device on device.lost and recovers on next initWebGPU call', async () => {
    let resolveLost!: (info: { reason: string; message: string }) => void;
    const lostPromise = new Promise<{ reason: string; message: string }>((resolve) => {
      resolveLost = resolve;
    });

    const firstDevice = { id: 'device-1', lost: lostPromise };
    const secondDevice = { id: 'device-2', lost: new Promise(() => {}) };

    const requestDevice = vi
      .fn()
      .mockResolvedValueOnce(firstDevice)
      .mockResolvedValueOnce(secondDevice);
    const mockAdapter = { requestDevice };
    const requestAdapter = vi.fn().mockResolvedValue(mockAdapter);

    Object.defineProperty(globalThis, 'navigator', {
      value: { gpu: { requestAdapter } },
      writable: true
    });

    const initial = await initWebGPU();
    expect(initial?.device).toBe(firstDevice);
    expect(requestAdapter).toHaveBeenCalledTimes(1);
    expect(requestDevice).toHaveBeenCalledTimes(1);

    // Trigger device.lost and flush microtasks
    resolveLost({ reason: 'unknown', message: 'GPU reset' });
    await Promise.resolve();
    await Promise.resolve();

    const recovered = await initWebGPU();
    expect(recovered?.device).toBe(secondDevice);
    expect(requestAdapter).toHaveBeenCalledTimes(2);
    expect(requestDevice).toHaveBeenCalledTimes(2);
  });
});
