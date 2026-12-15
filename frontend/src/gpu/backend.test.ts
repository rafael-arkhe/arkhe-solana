import { describe, it, expect, vi, beforeEach } from "vitest";
import { detectBackend, initWebGPU, resetBackendCache } from "./backend";

describe("detectBackend", () => {
    beforeEach(() => {
        resetBackendCache();
    });

    it("detects webgpu if navigator.gpu exists and requestAdapter resolves", async () => {
        // Mock navigator.gpu
        Object.defineProperty(globalThis, "navigator", {
            value: {
                gpu: {
                    requestAdapter: vi.fn().mockResolvedValue({}),
                },
            },
            writable: true,
        });

        const backend = await detectBackend();
        expect(backend).toBe("webgpu");
    });

    it("detects wasm if webgpu fails but WebAssembly exists", async () => {
        Object.defineProperty(globalThis, "navigator", {
            value: { gpu: undefined },
            writable: true,
        });

        // We run in Node which has WebAssembly
        const backend = await detectBackend();
        expect(backend).toBe("wasm");
    });

    it("reuses cached adapter, device, and backend across repeated calls until reset", async () => {
        const mockDevice = {
            lost: new Promise<GPUDeviceLostInfo>(() => {}),
        } as unknown as GPUDevice;
        const requestDevice = vi.fn().mockResolvedValue(mockDevice);
        const mockAdapter = { requestDevice } as unknown as GPUAdapter;
        const requestAdapter = vi.fn().mockResolvedValue(mockAdapter);

        Object.defineProperty(globalThis, "navigator", {
            value: { gpu: { requestAdapter } },
            writable: true,
        });

        expect(await detectBackend()).toBe("webgpu");
        expect(await detectBackend()).toBe("webgpu");

        const first = await initWebGPU();
        const second = await initWebGPU();

        expect(first).toEqual({ device: mockDevice, adapter: mockAdapter });
        expect(second).toEqual({ device: mockDevice, adapter: mockAdapter });
        expect(requestAdapter).toHaveBeenCalledTimes(1);
        expect(requestDevice).toHaveBeenCalledTimes(1);

        resetBackendCache();

        expect(await detectBackend()).toBe("webgpu");
        await initWebGPU();
        expect(requestAdapter).toHaveBeenCalledTimes(2);
        expect(requestDevice).toHaveBeenCalledTimes(2);
    });

    it("clears cached handles when device.lost resolves", async () => {
        let resolveLost!: (info: GPUDeviceLostInfo) => void;
        const lostPromise = new Promise<GPUDeviceLostInfo>((resolve) => {
            resolveLost = resolve;
        });

        const firstDevice = { lost: lostPromise } as unknown as GPUDevice;
        const secondDevice = {
            lost: new Promise<GPUDeviceLostInfo>(() => {}),
        } as unknown as GPUDevice;

        const requestDevice = vi
            .fn()
            .mockResolvedValueOnce(firstDevice)
            .mockResolvedValueOnce(secondDevice);
        const firstAdapter = { requestDevice } as unknown as GPUAdapter;
        const secondAdapter = { requestDevice } as unknown as GPUAdapter;
        const requestAdapter = vi
            .fn()
            .mockResolvedValueOnce(firstAdapter)
            .mockResolvedValueOnce(secondAdapter);

        Object.defineProperty(globalThis, "navigator", {
            value: { gpu: { requestAdapter } },
            writable: true,
        });

        const initial = await initWebGPU();
        expect(initial?.device).toBe(firstDevice);
        expect(requestAdapter).toHaveBeenCalledTimes(1);
        expect(requestDevice).toHaveBeenCalledTimes(1);

        resolveLost({
            reason: "unknown",
            message: "GPU context lost",
        } as GPUDeviceLostInfo);
        await Promise.resolve();
        await Promise.resolve();

        expect(await detectBackend()).toBe("webgpu");
        const recovered = await initWebGPU();
        expect(recovered?.device).toBe(secondDevice);
        expect(recovered?.adapter).toBe(secondAdapter);
        expect(requestAdapter).toHaveBeenCalledTimes(2);
        expect(requestDevice).toHaveBeenCalledTimes(2);
    });
});
