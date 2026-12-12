import { describe, it, expect, vi, beforeEach, afterEach, beforeAll, afterAll } from 'vitest';
import { hash as blake3WasmHash } from 'blake3-wasm-rs';
import { resetBackendCache } from './backend';
import { computeHash, disposeWebGPUHasher } from './hash';

interface MockGPUBuffer {
  size: number;
  usage: number;
  destroy: ReturnType<typeof vi.fn>;
  mapAsync: ReturnType<typeof vi.fn>;
  getMappedRange: ReturnType<typeof vi.fn>;
  unmap: ReturnType<typeof vi.fn>;
}

interface MockWebGPUHarness {
  requestAdapter: ReturnType<typeof vi.fn>;
  requestDevice: ReturnType<typeof vi.fn>;
  device: GPUDevice;
  createdBuffers: MockGPUBuffer[];
  copyCalls: Array<{
    source: unknown;
    sourceOffset: number;
    destination: unknown;
    destinationOffset: number;
    size: number;
  }>;
  resolveLost: (info: GPUDeviceLostInfo) => void;
  createShaderModule: ReturnType<typeof vi.fn>;
  createBindGroupLayout: ReturnType<typeof vi.fn>;
  createPipelineLayout: ReturnType<typeof vi.fn>;
  createComputePipeline: ReturnType<typeof vi.fn>;
  createBindGroup: ReturnType<typeof vi.fn>;
}

function createMockWebGPUHarness(options?: {
  mapAsyncError?: Error;
  getMappedRangeError?: Error;
  expectedHash?: Uint8Array;
}): MockWebGPUHarness {
  const createdBuffers: MockGPUBuffer[] = [];
  const copyCalls: MockWebGPUHarness['copyCalls'] = [];
  const expectedHash =
    options?.expectedHash ??
    Uint8Array.from({ length: 32 }, (_, i) => (i + 1) & 0xff);

  let resolveLost!: (info: GPUDeviceLostInfo) => void;
  const lost = new Promise<GPUDeviceLostInfo>((resolve) => {
    resolveLost = resolve;
  });

  const createShaderModule = vi.fn().mockReturnValue({ label: 'shaderModule' });
  const createBindGroupLayout = vi.fn().mockReturnValue({ label: 'bindGroupLayout' });
  const createPipelineLayout = vi.fn().mockReturnValue({ label: 'pipelineLayout' });
  const createComputePipeline = vi.fn().mockReturnValue({ label: 'computePipeline' });
  const createBindGroup = vi.fn().mockReturnValue({ label: 'bindGroup' });

  const createBuffer = vi.fn((desc: GPUBufferDescriptor) => {
    const isStaging = (desc.usage & GPUBufferUsage.MAP_READ) !== 0;
    const buffer: MockGPUBuffer = {
      size: desc.size,
      usage: desc.usage,
      destroy: vi.fn(),
      mapAsync: isStaging && options?.mapAsyncError
        ? vi.fn().mockRejectedValue(options.mapAsyncError)
        : vi.fn().mockResolvedValue(undefined),
      getMappedRange: isStaging && options?.getMappedRangeError
        ? vi.fn(() => {
            throw options.getMappedRangeError;
          })
        : vi.fn(() => expectedHash.buffer.slice(0)),
      unmap: vi.fn(),
    };
    createdBuffers.push(buffer);
    return buffer as unknown as GPUBuffer;
  });

  const createCommandEncoder = vi.fn(() => {
    const passEncoder = {
      setPipeline: vi.fn(),
      setBindGroup: vi.fn(),
      dispatchWorkgroups: vi.fn(),
      end: vi.fn(),
    };
    return {
      beginComputePass: vi.fn().mockReturnValue(passEncoder),
      copyBufferToBuffer: vi.fn(
        (
          source: unknown,
          sourceOffset: number,
          destination: unknown,
          destinationOffset: number,
          size: number
        ) => {
          copyCalls.push({
            source,
            sourceOffset,
            destination,
            destinationOffset,
            size,
          });
        }
      ),
      finish: vi.fn().mockReturnValue({ label: 'commandBuffer' }),
    };
  });

  const device = {
    lost,
    createShaderModule,
    createBindGroupLayout,
    createPipelineLayout,
    createComputePipeline,
    createBindGroup,
    createBuffer,
    createCommandEncoder,
    queue: {
      writeBuffer: vi.fn(),
      submit: vi.fn(),
    },
  } as unknown as GPUDevice;

  const requestDevice = vi.fn().mockResolvedValue(device);
  const adapter = { requestDevice } as unknown as GPUAdapter;
  const requestAdapter = vi.fn().mockResolvedValue(adapter);

  Object.defineProperty(globalThis, 'navigator', {
    value: { gpu: { requestAdapter } },
    writable: true,
    configurable: true,
  });

  return {
    requestAdapter,
    requestDevice,
    device,
    createdBuffers,
    copyCalls,
    resolveLost,
    createShaderModule,
    createBindGroupLayout,
    createPipelineLayout,
    createComputePipeline,
    createBindGroup,
  };
}

const originalGPUBufferUsage = globalThis.GPUBufferUsage;
const originalGPUShaderStage = globalThis.GPUShaderStage;
const originalGPUMapMode = globalThis.GPUMapMode;

describe('computeHash (WebGPU caching, readback, and cleanup)', () => {
  beforeAll(() => {
    Object.defineProperty(globalThis, 'GPUBufferUsage', {
      value: {
        MAP_READ: 0x0001,
        COPY_SRC: 0x0004,
        COPY_DST: 0x0008,
        STORAGE: 0x0080,
      },
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'GPUShaderStage', {
      value: { COMPUTE: 0x4 },
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'GPUMapMode', {
      value: { READ: 0x0001 },
      writable: true,
      configurable: true,
    });
  });

  afterAll(() => {
    Object.defineProperty(globalThis, 'GPUBufferUsage', {
      value: originalGPUBufferUsage,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'GPUShaderStage', {
      value: originalGPUShaderStage,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'GPUMapMode', {
      value: originalGPUMapMode,
      writable: true,
      configurable: true,
    });
  });

  beforeEach(() => {
    disposeWebGPUHasher();
    resetBackendCache();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    disposeWebGPUHasher();
  });

  it('compiles blake3WGSL once across two sequential calls, copies 32 bytes, and reuses pooled buffers until dispose', async () => {
    const expectedHash = Uint8Array.from({ length: 32 }, (_, i) => (i * 7) & 0xff);
    const harness = createMockWebGPUHarness({ expectedHash });
    const payload = new Uint8Array(64 * 1024); // 64 KB (1024 blocks)

    const first = await computeHash(payload);
    const second = await computeHash(payload);

    expect(first.backend).toBe('webgpu');
    expect(second.backend).toBe('webgpu');
    expect(first.hash).toEqual(expectedHash);
    expect(second.hash).toEqual(expectedHash);

    // Device and pipeline resources compiled once
    expect(harness.requestAdapter).toHaveBeenCalledTimes(1);
    expect(harness.requestDevice).toHaveBeenCalledTimes(1);
    expect(harness.createShaderModule).toHaveBeenCalledTimes(1);
    expect(harness.createBindGroupLayout).toHaveBeenCalledTimes(1);
    expect(harness.createPipelineLayout).toHaveBeenCalledTimes(1);
    expect(harness.createComputePipeline).toHaveBeenCalledTimes(1);

    // Exactly 32 bytes copied on every call
    expect(harness.copyCalls).toHaveLength(2);
    for (const copy of harness.copyCalls) {
      expect(copy.sourceOffset).toBe(0);
      expect(copy.destinationOffset).toBe(0);
      expect(copy.size).toBe(32);
    }

    // 4 pooled buffers (input, output, params, staging) reused across both calls
    expect(harness.createdBuffers).toHaveLength(4);
    const stagingBuffers = harness.createdBuffers.filter(
      (b) => (b.usage & GPUBufferUsage.MAP_READ) !== 0
    );
    expect(stagingBuffers).toHaveLength(1);
    expect(stagingBuffers[0].size).toBe(32);
    expect(stagingBuffers[0].unmap).toHaveBeenCalledTimes(2);

    disposeWebGPUHasher();
    for (const buffer of harness.createdBuffers) {
      expect(buffer.destroy).toHaveBeenCalledTimes(1);
    }
  });

  it('falls back to WASM when stagingBuffer.mapAsync rejects and destroys pooled buffers on dispose', async () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const harness = createMockWebGPUHarness({
      mapAsyncError: new Error('Device lost during mapAsync'),
    });

    const payload = new TextEncoder().encode('arkhe-solana-mapAsync-failure');
    const expectedWasmHash = blake3WasmHash(payload);

    const result = await computeHash(payload);

    expect(result.backend).toBe('webgpu');
    expect(result.hash).toEqual(expectedWasmHash);
    expect(warnSpy).toHaveBeenCalled();

    expect(harness.createdBuffers).toHaveLength(4);
    const staging = harness.createdBuffers.find(
      (b) => (b.usage & GPUBufferUsage.MAP_READ) !== 0
    );
    expect(staging?.unmap).not.toHaveBeenCalled();

    disposeWebGPUHasher();
    for (const buffer of harness.createdBuffers) {
      expect(buffer.destroy).toHaveBeenCalledTimes(1);
    }
  });

  it('unmaps stagingBuffer, falls back to WASM when getMappedRange throws, and destroys pooled buffers on dispose', async () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const harness = createMockWebGPUHarness({
      getMappedRangeError: new Error('Failed to read mapped range'),
    });

    const payload = new TextEncoder().encode('arkhe-solana-mapped-range-failure');
    const expectedWasmHash = blake3WasmHash(payload);

    const result = await computeHash(payload);

    expect(result.hash).toEqual(expectedWasmHash);
    expect(warnSpy).toHaveBeenCalled();

    expect(harness.createdBuffers).toHaveLength(4);
    const staging = harness.createdBuffers.find(
      (b) => (b.usage & GPUBufferUsage.MAP_READ) !== 0
    );
    expect(staging?.unmap).toHaveBeenCalledTimes(1);

    disposeWebGPUHasher();
    for (const buffer of harness.createdBuffers) {
      expect(buffer.destroy).toHaveBeenCalledTimes(1);
    }
  });

  it('regression: never copies more than 32 bytes or leaks pooled buffers across large and concurrent runs', async () => {
    const harness = createMockWebGPUHarness();
    const largePayload = new Uint8Array(2 * 1024 * 1024); // 2 MB

    const [r1, r2, r3] = await Promise.all([
      computeHash(largePayload),
      computeHash(largePayload),
      computeHash(largePayload),
    ]);

    expect(r1.hash).toHaveLength(32);
    expect(r2.hash).toHaveLength(32);
    expect(r3.hash).toHaveLength(32);

    expect(harness.createShaderModule).toHaveBeenCalledTimes(1);
    expect(harness.createComputePipeline).toHaveBeenCalledTimes(1);

    expect(harness.copyCalls).toHaveLength(3);
    for (const copy of harness.copyCalls) {
      expect(copy.size).toBeLessThanOrEqual(32);
      expect(copy.size).toBe(32);
    }

    // 4 pooled buffers shared across all concurrent runs, all destroyed on dispose
    expect(harness.createdBuffers).toHaveLength(4);
    disposeWebGPUHasher();
    const leakedBuffers = harness.createdBuffers.filter(
      (b) => b.destroy.mock.calls.length === 0
    );
    expect(leakedBuffers).toHaveLength(0);
    for (const buffer of harness.createdBuffers) {
      expect(buffer.destroy).toHaveBeenCalledTimes(1);
    }
  });
});
