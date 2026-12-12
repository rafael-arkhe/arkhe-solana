import { detectBackend, initWebGPU } from './backend';
import blake3WGSL from './shaders/blake3.wgsl?raw';
import { hash as blake3WasmHash } from 'blake3-wasm-rs';

export async function computeHash(data: Uint8Array): Promise<{ hash: Uint8Array; timeMs: number; backend: string }> {
  const backend = await detectBackend();
  const start = performance.now();

  let hash: Uint8Array;

  if (backend === 'webgpu') {
    try {
      hash = await computeHashWebGPU(data);
    } catch (e) {
      console.warn("WebGPU hashing failed, falling back to WASM", e);
      hash = await computeHashWasm(data);
    }
  } else if (backend === 'wasm') {
    hash = await computeHashWasm(data);
  } else {
    // JS Fallback (Mock for now, would use noble-hashes in reality)
    hash = new Uint8Array(32); // Mock 32-byte hash
  }

  const end = performance.now();

  return {
    hash,
    timeMs: end - start,
    backend
  };
}

async function computeHashWasm(data: Uint8Array): Promise<Uint8Array> {
  // Use blake3-wasm-rs
  return blake3WasmHash(data);
}

const HASH_BYTE_LENGTH = 32;

interface Blake3PipelineResources {
  shaderModule: GPUShaderModule;
  bindGroupLayout: GPUBindGroupLayout;
  pipelineLayout: GPUPipelineLayout;
  computePipeline: GPUComputePipeline;
}

const pipelineCache = new WeakMap<GPUDevice, Blake3PipelineResources>();

function getOrCreateBlake3Pipeline(device: GPUDevice): Blake3PipelineResources {
  const cached = pipelineCache.get(device);
  if (cached) {
    return cached;
  }

  const shaderModule = device.createShaderModule({
    code: blake3WGSL,
  });

  const bindGroupLayout = device.createBindGroupLayout({
    entries: [
      {
        binding: 0,
        visibility: GPUShaderStage.COMPUTE,
        buffer: { type: 'read-only-storage' },
      },
      {
        binding: 1,
        visibility: GPUShaderStage.COMPUTE,
        buffer: { type: 'storage' },
      },
    ],
  });

  const pipelineLayout = device.createPipelineLayout({
    bindGroupLayouts: [bindGroupLayout],
  });

  const computePipeline = device.createComputePipeline({
    layout: pipelineLayout,
    compute: {
      module: shaderModule,
      entryPoint: 'main',
    },
  });

  const resources: Blake3PipelineResources = {
    shaderModule,
    bindGroupLayout,
    pipelineLayout,
    computePipeline,
  };
  pipelineCache.set(device, resources);
  return resources;
}

async function computeHashWebGPU(data: Uint8Array): Promise<Uint8Array> {
  const gpu = await initWebGPU();
  if (!gpu) throw new Error("WebGPU not available");

  const { device } = gpu;
  const { bindGroupLayout, computePipeline } = getOrCreateBlake3Pipeline(device);

  // Pad data to multiple of 4 for u32 array
  const paddedLength = Math.ceil(data.length / 4) * 4;
  const dataU32 = new Uint32Array(paddedLength / 4);
  const dataU8 = new Uint8Array(dataU32.buffer);
  dataU8.set(data);

  // Number of 64-byte blocks to process (simplified)
  const numBlocks = Math.max(1, Math.ceil(data.length / 64));

  let inputBuffer: GPUBuffer | null = null;
  let outputBuffer: GPUBuffer | null = null;
  let stagingBuffer: GPUBuffer | null = null;
  let isStagingMapped = false;

  try {
    // Create per-call isolated buffers
    inputBuffer = device.createBuffer({
      size: dataU32.byteLength,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
    });

    outputBuffer = device.createBuffer({
      size: numBlocks * HASH_BYTE_LENGTH, // 32 bytes per hash output
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC,
    });

    stagingBuffer = device.createBuffer({
      size: HASH_BYTE_LENGTH,
      usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
    });

    device.queue.writeBuffer(inputBuffer, 0, dataU32);

    const bindGroup = device.createBindGroup({
      layout: bindGroupLayout,
      entries: [
        { binding: 0, resource: { buffer: inputBuffer } },
        { binding: 1, resource: { buffer: outputBuffer } },
      ],
    });

    const commandEncoder = device.createCommandEncoder();
    const passEncoder = commandEncoder.beginComputePass();
    passEncoder.setPipeline(computePipeline);
    passEncoder.setBindGroup(0, bindGroup);

    // Dispatch workgroups
    const workgroupCount = Math.ceil(numBlocks / 64);
    passEncoder.dispatchWorkgroups(workgroupCount);
    passEncoder.end();

    commandEncoder.copyBufferToBuffer(outputBuffer, 0, stagingBuffer, 0, HASH_BYTE_LENGTH);
    device.queue.submit([commandEncoder.finish()]);

    await stagingBuffer.mapAsync(GPUMapMode.READ);
    isStagingMapped = true;
    const resultBuffer = stagingBuffer.getMappedRange();

    // We only return the hash of the first block for this POC,
    // in reality this would involve a Merkle tree of block hashes or sequential chaining.
    const result = new Uint8Array(resultBuffer.slice(0, HASH_BYTE_LENGTH));

    stagingBuffer.unmap();
    isStagingMapped = false;

    return result;
  } finally {
    if (isStagingMapped && stagingBuffer) {
      try {
        stagingBuffer.unmap();
      } catch {
        // Ignore unmap errors during cleanup so buffers are still destroyed
      }
    }
    inputBuffer?.destroy();
    outputBuffer?.destroy();
    stagingBuffer?.destroy();
  }
}
