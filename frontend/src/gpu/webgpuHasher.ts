import { initWebGPU } from "./backend";
import blake3WGSL from "./shaders/blake3.wgsl?raw";

export const WEBGPU_MOCK_SHADER_VERSION = "v1.0-mock-poc" as const;
export const HASH_BYTE_LENGTH = 32;
export const BLOCK_BYTE_LENGTH = 64;
export const WORKGROUP_SIZE = 64;
export const DEFAULT_CHUNK_BYTE_SIZE = 16 * 1024 * 1024; // 16 MB
const PARAMS_BYTE_LENGTH = 16; // 4 x u32 uniform struct

export interface WebGPUHasherOptions {
    maxChunkBytes?: number;
}

interface PooledResources {
    device: GPUDevice;
    computePipeline: GPUComputePipeline;
    bindGroupLayout: GPUBindGroupLayout;
    bindGroup: GPUBindGroup;
    inputBuffer: GPUBuffer;
    outputBuffer: GPUBuffer;
    paramsBuffer: GPUBuffer;
    stagingBuffer: GPUBuffer;
    chunkByteSize: number;
}

function getBufferUsage(): {
    MAP_READ: number;
    COPY_SRC: number;
    COPY_DST: number;
    UNIFORM: number;
    STORAGE: number;
} {
    const usage =
        typeof GPUBufferUsage !== "undefined" ? GPUBufferUsage : undefined;
    return {
        MAP_READ: usage?.MAP_READ ?? 0x0001,
        COPY_SRC: usage?.COPY_SRC ?? 0x0004,
        COPY_DST: usage?.COPY_DST ?? 0x0008,
        UNIFORM: usage?.UNIFORM ?? 0x0040,
        STORAGE: usage?.STORAGE ?? 0x0080,
    };
}

function getComputeShaderStage(): number {
    return typeof GPUShaderStage !== "undefined"
        ? GPUShaderStage.COMPUTE
        : 0x0004;
}

function getMapModeRead(): number {
    return typeof GPUMapMode !== "undefined" ? GPUMapMode.READ : 0x0001;
}

function computeBoundedChunkByteSize(
    device: GPUDevice,
    requestedMaxBytes: number,
): number {
    const maxStorage =
        device.limits?.maxStorageBufferBindingSize ?? requestedMaxBytes;
    const maxBuffer = device.limits?.maxBufferSize ?? maxStorage;
    const maxWorkgroups =
        device.limits?.maxComputeWorkgroupsPerDimension ?? 65535;

    const maxBytesByStorage = Math.min(maxStorage, maxBuffer);
    const maxBytesByWorkgroups =
        maxWorkgroups * WORKGROUP_SIZE * BLOCK_BYTE_LENGTH;
    const bounded = Math.min(
        requestedMaxBytes,
        maxBytesByStorage,
        maxBytesByWorkgroups,
    );

    return Math.max(
        BLOCK_BYTE_LENGTH,
        Math.floor(bounded / BLOCK_BYTE_LENGTH) * BLOCK_BYTE_LENGTH,
    );
}

/**
 * @experimental Non-production WebGPU compute pipeline simulation (`v1.0-mock-poc`).
 *
 * Uses the simplified POC shader (`shaders/blake3.wgsl`) which does NOT implement
 * full canonical BLAKE3 Merkle chaining or message scheduling. Excluded from the
 * production `computeHash` import graph — use `computeHash` (`blake3-wasm-rs`)
 * for all cryptographic hashing and on-chain anchoring.
 */
export class WebGPUHasher {
    readonly shaderVersion = WEBGPU_MOCK_SHADER_VERSION;
    readonly isExperimentalMock = true as const;
    private readonly requestedChunkBytes: number;
    private resources: PooledResources | null = null;
    private queueTail: Promise<void> = Promise.resolve();
    private readonly paramsData = new Uint32Array(4);
    private readonly tailBuffer = new Uint8Array(4);

    constructor(options: WebGPUHasherOptions = {}) {
        this.requestedChunkBytes = Math.max(
            BLOCK_BYTE_LENGTH,
            options.maxChunkBytes ?? DEFAULT_CHUNK_BYTE_SIZE,
        );
    }

    get chunkByteSize(): number {
        return this.resources?.chunkByteSize ?? 0;
    }

    get isInitialized(): boolean {
        return this.resources !== null;
    }

    async hash(data: Uint8Array): Promise<Uint8Array> {
        return this.enqueue(() => this.hashInternal(data));
    }

    dispose(): void {
        const current = this.resources;
        this.resources = null;
        if (!current) {
            return;
        }

        const buffers = [
            current.inputBuffer,
            current.outputBuffer,
            current.paramsBuffer,
            current.stagingBuffer,
        ];

        for (const buffer of buffers) {
            try {
                buffer.destroy();
            } catch {
                // Ignore errors if the buffer or device was already destroyed
            }
        }
    }

    private async enqueue<T>(task: () => Promise<T>): Promise<T> {
        const previous = this.queueTail;
        let release!: () => void;
        this.queueTail = new Promise<void>((resolve) => {
            release = resolve;
        });

        await previous;
        try {
            return await task();
        } finally {
            release();
        }
    }

    private async ensureResources(): Promise<PooledResources> {
        const gpu = await initWebGPU();
        if (!gpu) {
            throw new Error("WebGPU indisponível neste navegador.");
        }

        const { device } = gpu;
        if (this.resources && this.resources.device === device) {
            return this.resources;
        }

        if (this.resources && this.resources.device !== device) {
            this.dispose();
        }

        const usage = getBufferUsage();
        const chunkByteSize = computeBoundedChunkByteSize(
            device,
            this.requestedChunkBytes,
        );
        const maxBlocksPerChunk = chunkByteSize / BLOCK_BYTE_LENGTH;
        const outputByteSize = maxBlocksPerChunk * HASH_BYTE_LENGTH;

        const shaderModule = device.createShaderModule({
            code: blake3WGSL,
        });

        const inputBuffer = device.createBuffer({
            size: chunkByteSize,
            usage: usage.STORAGE | usage.COPY_DST,
        });

        const outputBuffer = device.createBuffer({
            size: outputByteSize,
            usage: usage.STORAGE | usage.COPY_SRC,
        });

        const paramsBuffer = device.createBuffer({
            size: PARAMS_BYTE_LENGTH,
            usage: usage.UNIFORM | usage.COPY_DST,
        });

        const stagingBuffer = device.createBuffer({
            size: HASH_BYTE_LENGTH,
            usage: usage.MAP_READ | usage.COPY_DST,
        });

        const computeStage = getComputeShaderStage();
        const bindGroupLayout = device.createBindGroupLayout({
            entries: [
                {
                    binding: 0,
                    visibility: computeStage,
                    buffer: { type: "read-only-storage" },
                },
                {
                    binding: 1,
                    visibility: computeStage,
                    buffer: { type: "storage" },
                },
                {
                    binding: 2,
                    visibility: computeStage,
                    buffer: { type: "uniform" },
                },
            ],
        });

        const bindGroup = device.createBindGroup({
            layout: bindGroupLayout,
            entries: [
                { binding: 0, resource: { buffer: inputBuffer } },
                { binding: 1, resource: { buffer: outputBuffer } },
                { binding: 2, resource: { buffer: paramsBuffer } },
            ],
        });

        const pipelineLayout = device.createPipelineLayout({
            bindGroupLayouts: [bindGroupLayout],
        });

        const computePipeline = device.createComputePipeline({
            layout: pipelineLayout,
            compute: {
                module: shaderModule,
                entryPoint: "main",
            },
        });

        const pooled: PooledResources = {
            device,
            computePipeline,
            bindGroupLayout,
            bindGroup,
            inputBuffer,
            outputBuffer,
            paramsBuffer,
            stagingBuffer,
            chunkByteSize,
        };

        this.resources = pooled;

        if (device.lost && typeof device.lost.then === "function") {
            device.lost.then(() => {
                if (this.resources?.device === device) {
                    this.dispose();
                }
            });
        }

        return pooled;
    }

    private writeChunkInput(
        device: GPUDevice,
        inputBuffer: GPUBuffer,
        data: Uint8Array,
        byteOffset: number,
        chunkLength: number,
    ): void {
        if (chunkLength === 0) {
            return;
        }

        const alignedBytes = Math.floor(chunkLength / 4) * 4;
        if (alignedBytes > 0) {
            const alignedView = data.subarray(
                byteOffset,
                byteOffset + alignedBytes,
            );
            device.queue.writeBuffer(inputBuffer, 0, alignedView);
        }

        const remainingBytes = chunkLength - alignedBytes;
        if (remainingBytes > 0) {
            this.tailBuffer.fill(0);
            this.tailBuffer.set(
                data.subarray(
                    byteOffset + alignedBytes,
                    byteOffset + chunkLength,
                ),
                0,
            );
            device.queue.writeBuffer(
                inputBuffer,
                alignedBytes,
                this.tailBuffer,
            );
        }
    }

    private async hashInternal(data: Uint8Array): Promise<Uint8Array> {
        const {
            device,
            computePipeline,
            bindGroup,
            inputBuffer,
            outputBuffer,
            paramsBuffer,
            stagingBuffer,
            chunkByteSize,
        } = await this.ensureResources();

        const totalBytes = data.byteLength;
        const totalChunks = Math.max(1, Math.ceil(totalBytes / chunkByteSize));

        for (let chunkIndex = 0; chunkIndex < totalChunks; chunkIndex++) {
            const byteOffset = chunkIndex * chunkByteSize;
            const chunkLength = Math.min(
                chunkByteSize,
                totalBytes - byteOffset,
            );
            const activeBlocks = Math.max(
                1,
                Math.ceil(chunkLength / BLOCK_BYTE_LENGTH),
            );
            const inputU32Count = Math.ceil(chunkLength / 4);

            this.writeChunkInput(
                device,
                inputBuffer,
                data,
                byteOffset,
                chunkLength,
            );

            this.paramsData[0] = activeBlocks;
            this.paramsData[1] = inputU32Count;
            this.paramsData[2] = 0;
            this.paramsData[3] = 0;
            device.queue.writeBuffer(paramsBuffer, 0, this.paramsData);

            const commandEncoder = device.createCommandEncoder();
            const passEncoder = commandEncoder.beginComputePass();
            passEncoder.setPipeline(computePipeline);
            passEncoder.setBindGroup(0, bindGroup);
            passEncoder.dispatchWorkgroups(
                Math.ceil(activeBlocks / WORKGROUP_SIZE),
            );
            passEncoder.end();

            // Copy block 0's 32-byte digest from the first chunk to match single-buffer output
            if (chunkIndex === 0) {
                commandEncoder.copyBufferToBuffer(
                    outputBuffer,
                    0,
                    stagingBuffer,
                    0,
                    HASH_BYTE_LENGTH,
                );
            }

            device.queue.submit([commandEncoder.finish()]);
        }

        if (
            totalChunks > 1 &&
            typeof device.queue.onSubmittedWorkDone === "function"
        ) {
            await device.queue.onSubmittedWorkDone();
        }

        let isMapped = false;
        try {
            await stagingBuffer.mapAsync(getMapModeRead());
            isMapped = true;
            const mappedRange = stagingBuffer.getMappedRange(
                0,
                HASH_BYTE_LENGTH,
            );
            return new Uint8Array(mappedRange.slice(0, HASH_BYTE_LENGTH));
        } finally {
            if (isMapped || stagingBuffer.mapState === "mapped") {
                try {
                    stagingBuffer.unmap();
                } catch {
                    // Ignore unmap errors if buffer was destroyed or device was lost
                }
            }
        }
    }
}
