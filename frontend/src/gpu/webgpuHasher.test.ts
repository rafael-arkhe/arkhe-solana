import { describe, it, expect, vi, afterEach } from "vitest";
import { resetWebGPUCache } from "./backend";
import {
    BLOCK_BYTE_LENGTH,
    HASH_BYTE_LENGTH,
    WEBGPU_MOCK_SHADER_VERSION,
    WebGPUHasher,
    WORKGROUP_SIZE,
} from "./webgpuHasher";

const IV = new Uint32Array([
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
    0x1f83d9ab, 0x5be0cd19,
]);

function rotr(x: number, n: number): number {
    return ((x >>> n) | (x << (32 - n))) >>> 0;
}

function g(
    state: Uint32Array,
    a: number,
    b: number,
    c: number,
    d: number,
    x: number,
    y: number,
): void {
    state[a] = (state[a] + state[b] + x) >>> 0;
    state[d] = rotr((state[d] ^ state[a]) >>> 0, 16);
    state[c] = (state[c] + state[d]) >>> 0;
    state[b] = rotr((state[b] ^ state[c]) >>> 0, 12);
    state[a] = (state[a] + state[b] + y) >>> 0;
    state[d] = rotr((state[d] ^ state[a]) >>> 0, 8);
    state[c] = (state[c] + state[d]) >>> 0;
    state[b] = rotr((state[b] ^ state[c]) >>> 0, 7);
}

/**
 * Software reference implementation of blake3.wgsl main() for deterministic verification.
 */
function runWgslShaderReference(
    inputBytes: Uint8Array,
    outputBytes: Uint8Array,
    activeBlocks: number,
    inputU32Count: number,
    workgroupCount: number,
): void {
    const inputU32 = new Uint32Array(
        inputBytes.buffer,
        inputBytes.byteOffset,
        inputBytes.byteLength / 4,
    );
    const outputU32 = new Uint32Array(
        outputBytes.buffer,
        outputBytes.byteOffset,
        outputBytes.byteLength / 4,
    );
    const maxThreads = workgroupCount * WORKGROUP_SIZE;
    const maxBlocks = Math.min(activeBlocks, Math.floor(outputU32.length / 8));
    const inputLimit = Math.min(inputU32Count, inputU32.length);

    for (let index = 0; index < maxThreads; index++) {
        if (index >= maxBlocks) {
            break;
        }

        const dataIdx = index * 16;
        const m = new Uint32Array(16);
        for (let i = 0; i < 16; i++) {
            m[i] = dataIdx + i < inputLimit ? inputU32[dataIdx + i] : 0;
        }

        const state = new Uint32Array(16);
        for (let i = 0; i < 8; i++) {
            state[i] = IV[i];
            state[i + 8] = IV[i];
        }
        state[12] = 0;
        state[13] = 0;
        state[14] = 64;
        state[15] = 0x01;

        for (let r = 0; r < 7; r++) {
            g(state, 0, 4, 8, 12, m[0], m[1]);
            g(state, 1, 5, 9, 13, m[2], m[3]);
            g(state, 2, 6, 10, 14, m[4], m[5]);
            g(state, 3, 7, 11, 15, m[6], m[7]);
            g(state, 0, 5, 10, 15, m[8], m[9]);
            g(state, 1, 6, 11, 12, m[10], m[11]);
            g(state, 2, 7, 8, 13, m[12], m[13]);
            g(state, 3, 4, 9, 14, m[14], m[15]);
        }

        const outIdx = index * 8;
        for (let i = 0; i < 8; i++) {
            outputU32[outIdx + i] = (state[i] ^ state[i + 8]) >>> 0;
        }
    }
}

interface MockBuffer {
    size: number;
    usage: number;
    data: Uint8Array;
    destroyed: boolean;
    mapState: "unmapped" | "pending" | "mapped";
    destroy: ReturnType<typeof vi.fn>;
    mapAsync: ReturnType<typeof vi.fn>;
    getMappedRange: ReturnType<typeof vi.fn>;
    unmap: ReturnType<typeof vi.fn>;
}

interface MockWebGPUOptions {
    limits?: Partial<GPUSupportedLimits>;
    mapAsyncDelayMs?: number;
    failOnMapAsync?: Error;
    failOnMapAsyncWhileMapped?: Error;
    failOnWriteBuffer?: Error;
    failOnSubmit?: Error;
}

function createMockWebGPUDevice(options: MockWebGPUOptions = {}) {
    let resolveLost!: (info: { reason: string; message: string }) => void;
    const lost = new Promise<{ reason: string; message: string }>((resolve) => {
        resolveLost = resolve;
    });

    const createdBuffers: MockBuffer[] = [];
    const copySizes: number[] = [];
    const dispatchCalls: {
        workgroups: number;
        activeBlocks: number;
        inputU32Count: number;
    }[] = [];
    const timeline: string[] = [];

    let activeBindings: Map<number, MockBuffer> = new Map();
    let mapAsyncFailOnce = options.failOnMapAsync ?? null;
    let mapAsyncFailMappedOnce = options.failOnMapAsyncWhileMapped ?? null;
    let writeBufferFailOnce = options.failOnWriteBuffer ?? null;
    let submitFailOnce = options.failOnSubmit ?? null;

    const createBuffer = vi.fn(
        ({ size, usage }: { size: number; usage: number }) => {
            const buffer: MockBuffer = {
                size,
                usage,
                data: new Uint8Array(size),
                destroyed: false,
                mapState: "unmapped",
                destroy: vi.fn(() => {
                    buffer.destroyed = true;
                    buffer.mapState = "unmapped";
                }),
                mapAsync: vi.fn(async () => {
                    timeline.push("mapAsync:start");
                    if (buffer.mapState !== "unmapped") {
                        throw new Error("Buffer already mapped concurrently");
                    }
                    buffer.mapState = "pending";
                    if (options.mapAsyncDelayMs) {
                        await new Promise((r) =>
                            setTimeout(r, options.mapAsyncDelayMs),
                        );
                    }
                    if (mapAsyncFailMappedOnce) {
                        const err = mapAsyncFailMappedOnce;
                        mapAsyncFailMappedOnce = null;
                        buffer.mapState = "mapped";
                        throw err;
                    }
                    if (mapAsyncFailOnce) {
                        const err = mapAsyncFailOnce;
                        mapAsyncFailOnce = null;
                        buffer.mapState = "unmapped";
                        throw err;
                    }
                    buffer.mapState = "mapped";
                    timeline.push("mapAsync:end");
                }),
                getMappedRange: vi.fn((offset = 0, byteLength?: number) => {
                    const end =
                        byteLength !== undefined
                            ? offset + byteLength
                            : buffer.data.byteLength;
                    return buffer.data.slice(offset, end).buffer;
                }),
                unmap: vi.fn(() => {
                    buffer.mapState = "unmapped";
                    timeline.push("unmap");
                }),
            };
            createdBuffers.push(buffer);
            return buffer;
        },
    );

    const createShaderModule = vi.fn(({ code }: { code: string }) => ({
        code,
    }));
    const createBindGroupLayout = vi.fn((desc: unknown) => ({ desc }));
    const createBindGroup = vi.fn(
        ({
            entries,
        }: {
            entries: { binding: number; resource: { buffer: MockBuffer } }[];
        }) => {
            const bindings = new Map<number, MockBuffer>();
            for (const entry of entries) {
                bindings.set(entry.binding, entry.resource.buffer);
            }
            return { bindings };
        },
    );
    const createPipelineLayout = vi.fn((desc: unknown) => ({ desc }));
    const createComputePipeline = vi.fn((desc: unknown) => ({ desc }));

    const writeBuffer = vi.fn(
        (
            buffer: MockBuffer,
            bufferOffset: number,
            source: ArrayBufferView | ArrayBuffer,
        ) => {
            timeline.push("writeBuffer");
            if (writeBufferFailOnce) {
                const err = writeBufferFailOnce;
                writeBufferFailOnce = null;
                throw err;
            }
            const bytes = ArrayBuffer.isView(source)
                ? new Uint8Array(
                      source.buffer,
                      source.byteOffset,
                      source.byteLength,
                  )
                : new Uint8Array(source);
            if (bufferOffset + bytes.byteLength > buffer.size) {
                throw new RangeError(
                    `writeBuffer out of bounds: ${bufferOffset + bytes.byteLength} > ${buffer.size}`,
                );
            }
            buffer.data.set(bytes, bufferOffset);
        },
    );

    type CommandOp =
        | {
              type: "dispatch";
              workgroups: number;
              bindings: Map<number, MockBuffer>;
          }
        | {
              type: "copy";
              src: MockBuffer;
              srcOffset: number;
              dst: MockBuffer;
              dstOffset: number;
              size: number;
          };

    const createCommandEncoder = vi.fn(() => {
        const ops: CommandOp[] = [];
        return {
            beginComputePass: vi.fn(() => {
                return {
                    setPipeline: vi.fn(),
                    setBindGroup: vi.fn(
                        (
                            _index: number,
                            bg: { bindings: Map<number, MockBuffer> },
                        ) => {
                            activeBindings = bg.bindings;
                        },
                    ),
                    dispatchWorkgroups: vi.fn((workgroups: number) => {
                        ops.push({
                            type: "dispatch",
                            workgroups,
                            bindings: activeBindings,
                        });
                    }),
                    end: vi.fn(),
                };
            }),
            copyBufferToBuffer: vi.fn(
                (
                    src: MockBuffer,
                    srcOffset: number,
                    dst: MockBuffer,
                    dstOffset: number,
                    size: number,
                ) => {
                    copySizes.push(size);
                    ops.push({
                        type: "copy",
                        src,
                        srcOffset,
                        dst,
                        dstOffset,
                        size,
                    });
                },
            ),
            finish: vi.fn(() => ({ ops })),
        };
    });

    const submit = vi.fn((commandBuffers: { ops: CommandOp[] }[]) => {
        timeline.push("submit");
        if (submitFailOnce) {
            const err = submitFailOnce;
            submitFailOnce = null;
            throw err;
        }

        for (const cmd of commandBuffers) {
            for (const op of cmd.ops) {
                if (op.type === "dispatch") {
                    const inputBuf = op.bindings.get(0)!;
                    const outputBuf = op.bindings.get(1)!;
                    const paramsBuf = op.bindings.get(2)!;
                    const paramsU32 = new Uint32Array(
                        paramsBuf.data.buffer,
                        paramsBuf.data.byteOffset,
                        paramsBuf.data.byteLength / 4,
                    );
                    const activeBlocks = paramsU32[0];
                    const inputU32Count = paramsU32[1];
                    dispatchCalls.push({
                        workgroups: op.workgroups,
                        activeBlocks,
                        inputU32Count,
                    });
                    runWgslShaderReference(
                        inputBuf.data,
                        outputBuf.data,
                        activeBlocks,
                        inputU32Count,
                        op.workgroups,
                    );
                } else if (op.type === "copy") {
                    op.dst.data.set(
                        op.src.data.subarray(
                            op.srcOffset,
                            op.srcOffset + op.size,
                        ),
                        op.dstOffset,
                    );
                }
            }
        }
    });

    const onSubmittedWorkDone = vi.fn().mockResolvedValue(undefined);

    const device = {
        limits: {
            maxStorageBufferBindingSize: 128 * 1024 * 1024,
            maxBufferSize: 256 * 1024 * 1024,
            maxComputeWorkgroupsPerDimension: 65535,
            ...options.limits,
        },
        lost,
        createBuffer,
        createShaderModule,
        createBindGroupLayout,
        createBindGroup,
        createPipelineLayout,
        createComputePipeline,
        createCommandEncoder,
        queue: {
            writeBuffer,
            submit,
            onSubmittedWorkDone,
        },
    };

    return {
        device,
        createdBuffers,
        copySizes,
        dispatchCalls,
        timeline,
        triggerLost: () =>
            resolveLost({ reason: "destroyed", message: "simulated loss" }),
    };
}

function installMockNavigatorGPU(
    devices: ReturnType<typeof createMockWebGPUDevice>[],
) {
    let idx = 0;
    const requestDevice = vi.fn(async () => {
        const mock = devices[Math.min(idx, devices.length - 1)];
        idx++;
        return mock.device;
    });
    const requestAdapter = vi.fn(async () => ({ requestDevice }));

    Object.defineProperty(globalThis, "navigator", {
        value: { gpu: { requestAdapter } },
        writable: true,
    });

    return { requestAdapter, requestDevice };
}

describe("WebGPUHasher", () => {
    afterEach(() => {
        resetWebGPUCache();
    });

    it("reuses pooled buffers and pipeline across multiple calls and copies only 32 bytes to stagingBuffer", async () => {
        const mock = createMockWebGPUDevice();
        installMockNavigatorGPU([mock]);

        const hasher = new WebGPUHasher({ maxChunkBytes: 4096 });
        const payloadA = new Uint8Array(1024);
        payloadA.fill(0xab);
        const payloadB = new Uint8Array(2048);
        payloadB.fill(0xcd);

        const hashA1 = await hasher.hash(payloadA);
        const hashB = await hasher.hash(payloadB);
        const hashA2 = await hasher.hash(payloadA);

        expect(hashA1).toHaveLength(HASH_BYTE_LENGTH);
        expect(hashA2).toEqual(hashA1);
        expect(hashB).not.toEqual(hashA1);

        // Zero additional allocations after warm-up: 4 pooled buffers total (input, output, params, staging)
        expect(mock.device.createBuffer).toHaveBeenCalledTimes(4);
        expect(mock.device.createShaderModule).toHaveBeenCalledTimes(1);
        expect(mock.device.createBindGroupLayout).toHaveBeenCalledTimes(1);
        expect(mock.device.createBindGroup).toHaveBeenCalledTimes(1);
        expect(mock.device.createComputePipeline).toHaveBeenCalledTimes(1);

        // Staging buffer is strictly 32 bytes and every copyBufferToBuffer is strictly 32 bytes
        const stagingBuffer = mock.createdBuffers[3];
        expect(stagingBuffer.size).toBe(HASH_BYTE_LENGTH);
        expect(mock.copySizes).toEqual([32, 32, 32]);
        expect(stagingBuffer.unmap).toHaveBeenCalledTimes(3);

        hasher.dispose();
    });

    it("bounds chunk capacity to device.limits.maxStorageBufferBindingSize and maxComputeWorkgroupsPerDimension", async () => {
        const storageLimited = createMockWebGPUDevice({
            limits: {
                maxStorageBufferBindingSize: 512,
                maxBufferSize: 1024 * 1024,
                maxComputeWorkgroupsPerDimension: 65535,
            },
        });
        installMockNavigatorGPU([storageLimited]);

        const hasherA = new WebGPUHasher({ maxChunkBytes: 16 * 1024 * 1024 });
        await hasherA.hash(new Uint8Array(256));
        expect(hasherA.chunkByteSize).toBe(512);
        expect(storageLimited.createdBuffers[0].size).toBe(512);
        expect(storageLimited.createdBuffers[1].size).toBe(256);
        hasherA.dispose();

        resetWebGPUCache();

        const workgroupLimited = createMockWebGPUDevice({
            limits: {
                maxStorageBufferBindingSize: 128 * 1024 * 1024,
                maxBufferSize: 128 * 1024 * 1024,
                maxComputeWorkgroupsPerDimension: 2, // 2 * 64 * 64 = 8192 bytes
            },
        });
        installMockNavigatorGPU([workgroupLimited]);

        const hasherB = new WebGPUHasher({ maxChunkBytes: 16 * 1024 * 1024 });
        await hasherB.hash(new Uint8Array(256));
        expect(hasherB.chunkByteSize).toBe(
            2 * WORKGROUP_SIZE * BLOCK_BYTE_LENGTH,
        );
        expect(workgroupLimited.createdBuffers[0].size).toBe(8192);
        hasherB.dispose();
    });

    it("dispatches multi-chunk payloads without exceeding pooled buffer size and matches single-buffer hash", async () => {
        // 1003 bytes (non-4-byte-aligned) tested against both a single-buffer capacity and a 256-byte chunk capacity
        const payload = new Uint8Array(1003);
        for (let i = 0; i < payload.length; i++) {
            payload[i] = (i * 31 + 7) & 0xff;
        }

        const singleMock = createMockWebGPUDevice();
        installMockNavigatorGPU([singleMock]);
        const singleHasher = new WebGPUHasher({ maxChunkBytes: 4096 });
        const singleHash = await singleHasher.hash(payload);
        expect(singleMock.dispatchCalls).toHaveLength(1);
        singleHasher.dispose();

        resetWebGPUCache();

        const chunkedMock = createMockWebGPUDevice();
        installMockNavigatorGPU([chunkedMock]);
        const chunkedHasher = new WebGPUHasher({ maxChunkBytes: 256 });
        const chunkedHash = await chunkedHasher.hash(payload);

        // 1003 bytes / 256 bytes = 4 chunks (256, 256, 256, 235)
        expect(chunkedMock.dispatchCalls).toHaveLength(4);
        expect(chunkedMock.createdBuffers[0].size).toBe(256);
        expect(chunkedMock.createdBuffers[1].size).toBe(128);
        expect(chunkedMock.copySizes).toEqual([HASH_BYTE_LENGTH]);
        expect(chunkedHash).toEqual(singleHash);

        // Also verify empty payload works identically
        const emptyHash = await chunkedHasher.hash(new Uint8Array(0));
        expect(emptyHash).toHaveLength(HASH_BYTE_LENGTH);

        chunkedHasher.dispose();
    });

    it("serializes concurrent hash() calls without overlapping buffer writes or mapAsync", async () => {
        const mock = createMockWebGPUDevice({ mapAsyncDelayMs: 15 });
        installMockNavigatorGPU([mock]);

        const hasher = new WebGPUHasher({ maxChunkBytes: 1024 });
        const data1 = new Uint8Array(128).fill(0x11);
        const data2 = new Uint8Array(128).fill(0x22);
        const data3 = new Uint8Array(128).fill(0x33);

        const [h1, h2, h3] = await Promise.all([
            hasher.hash(data1),
            hasher.hash(data2),
            hasher.hash(data3),
        ]);

        // Verify each concurrent call produced its own deterministic digest
        expect(h1).toEqual(await hasher.hash(data1));
        expect(h2).toEqual(await hasher.hash(data2));
        expect(h3).toEqual(await hasher.hash(data3));
        expect(h1).not.toEqual(h2);
        expect(h2).not.toEqual(h3);

        // Verify no mapAsync overlapped: every mapAsync:start must be followed by mapAsync:end then unmap
        let inMap = false;
        for (const event of mock.timeline) {
            if (event === "mapAsync:start") {
                expect(inMap).toBe(false);
                inMap = true;
            } else if (event === "unmap") {
                expect(inMap).toBe(true);
                inMap = false;
            }
        }
        expect(inMap).toBe(false);

        hasher.dispose();
    });

    it("destroys every pooled buffer on dispose() and device.lost and recovers cleanly", async () => {
        const firstMock = createMockWebGPUDevice();
        const secondMock = createMockWebGPUDevice();
        installMockNavigatorGPU([firstMock, secondMock]);

        const hasher = new WebGPUHasher({ maxChunkBytes: 1024 });
        const data = new Uint8Array(128).fill(0x55);

        const hash1 = await hasher.hash(data);
        expect(firstMock.createdBuffers).toHaveLength(4);
        expect(firstMock.createdBuffers.every((b) => !b.destroyed)).toBe(true);

        // Explicit dispose destroys all 4 buffers
        hasher.dispose();
        expect(firstMock.createdBuffers.every((b) => b.destroyed)).toBe(true);
        expect(hasher.isInitialized).toBe(false);

        // Re-initialize on same cached device, then simulate device.lost
        const hash2 = await hasher.hash(data);
        expect(hash2).toEqual(hash1);
        const secondSet = firstMock.createdBuffers.slice(4);
        expect(secondSet).toHaveLength(4);
        expect(secondSet.every((b) => !b.destroyed)).toBe(true);

        firstMock.triggerLost();
        await Promise.resolve();
        await Promise.resolve();

        expect(secondSet.every((b) => b.destroyed)).toBe(true);
        expect(hasher.isInitialized).toBe(false);

        // Next call recovers with secondMock device
        const hash3 = await hasher.hash(data);
        expect(hash3).toEqual(hash1);
        expect(secondMock.createdBuffers).toHaveLength(4);
        expect(secondMock.createdBuffers.every((b) => !b.destroyed)).toBe(true);

        hasher.dispose();
        expect(secondMock.createdBuffers.every((b) => b.destroyed)).toBe(true);
    });

    it("releases the async lock, unmaps stagingBuffer if mapped, and recovers on subsequent calls after mapAsync error", async () => {
        const mock = createMockWebGPUDevice({
            failOnMapAsyncWhileMapped: new Error(
                "mapAsync failed after mapping",
            ),
        });
        installMockNavigatorGPU([mock]);

        const hasher = new WebGPUHasher({ maxChunkBytes: 1024 });
        const data = new Uint8Array(256);
        for (let i = 0; i < data.length; i++) data[i] = i & 0xff;

        // First call hits mapAsync failure and must reject without leaking the lock
        await expect(hasher.hash(data)).rejects.toThrow(
            "mapAsync failed after mapping",
        );

        // stagingBuffer was unmapped in finally even though mapAsync threw while mapped
        const stagingBuffer = mock.createdBuffers[3];
        expect(stagingBuffer.unmap).toHaveBeenCalledTimes(1);
        expect(stagingBuffer.mapState).toBe("unmapped");

        // Subsequent call must not deadlock (lock was released) and succeeds on WebGPU
        const nextHash = await hasher.hash(data);
        expect(nextHash).toHaveLength(HASH_BYTE_LENGTH);
        expect(mock.device.createBuffer).toHaveBeenCalledTimes(4);

        hasher.dispose();
    });

    it("explicitly identifies itself as a non-production v1.0-mock-poc simulation", () => {
        const hasher = new WebGPUHasher();
        expect(WEBGPU_MOCK_SHADER_VERSION).toBe("v1.0-mock-poc");
        expect(hasher.shaderVersion).toBe("v1.0-mock-poc");
        expect(hasher.isExperimentalMock).toBe(true);
    });

    it("throws a pt-BR error message when WebGPU is unavailable", async () => {
        Object.defineProperty(globalThis, "navigator", {
            value: {},
            writable: true,
            configurable: true,
        });

        const hasher = new WebGPUHasher();
        await expect(hasher.hash(new Uint8Array(64))).rejects.toThrow(
            "WebGPU indisponível neste navegador.",
        );
    });
});
