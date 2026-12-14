export type BackendType = "webgpu" | "wasm" | "js";

let cachedBackend: BackendType | null = null;
let cachedAdapter: GPUAdapter | null = null;
let cachedDevice: GPUDevice | null = null;
let adapterPromise: Promise<GPUAdapter | null> | null = null;
let initPromise: Promise<{
    device: GPUDevice;
    adapter: GPUAdapter;
} | null> | null = null;
let cacheGeneration = 0;

export function resetBackendCache(): void {
    cacheGeneration += 1;
    cachedBackend = null;
    cachedAdapter = null;
    cachedDevice = null;
    adapterPromise = null;
    initPromise = null;
}

export const resetWebGPUCache = resetBackendCache;

async function getAdapter(): Promise<GPUAdapter | null> {
    if (cachedAdapter) {
        return cachedAdapter;
    }

    if (typeof navigator === "undefined" || !navigator.gpu) {
        return null;
    }

    if (adapterPromise) {
        return adapterPromise;
    }

    const generation = cacheGeneration;
    const promise = (async () => {
        try {
            const adapter = await navigator.gpu.requestAdapter();
            if (generation === cacheGeneration && adapter) {
                cachedAdapter = adapter;
            }
            return adapter ?? null;
        } finally {
            if (generation === cacheGeneration) {
                adapterPromise = null;
            }
        }
    })();

    adapterPromise = promise;
    return promise;
}

export async function detectBackend(): Promise<BackendType> {
    if (cachedBackend !== null) {
        return cachedBackend;
    }

    const generation = cacheGeneration;

    if (typeof navigator !== "undefined" && navigator.gpu) {
        try {
            const adapter = await getAdapter();
            if (adapter) {
                if (generation === cacheGeneration) {
                    cachedBackend = "webgpu";
                }
                return "webgpu";
            }
        } catch (e) {
            console.warn("WebGPU requestAdapter failed, falling back", e);
        }
    }

    const fallback: BackendType =
        typeof WebAssembly === "object" ? "wasm" : "js";
    if (generation === cacheGeneration) {
        cachedBackend = fallback;
    }
    return fallback;
}

export async function initWebGPU(): Promise<{
    device: GPUDevice;
    adapter: GPUAdapter;
} | null> {
    if (cachedDevice && cachedAdapter) {
        return { device: cachedDevice, adapter: cachedAdapter };
    }

    if (typeof navigator === "undefined" || !navigator.gpu) {
        return null;
    }

    if (initPromise) {
        return initPromise;
    }

    const generation = cacheGeneration;
    const promise = (async () => {
        try {
            const adapter = await getAdapter();
            if (!adapter) {
                return null;
            }

            const device = await adapter.requestDevice();
            if (!device) {
                return null;
            }

            if (generation === cacheGeneration) {
                cachedAdapter = adapter;
                cachedDevice = device;
                cachedBackend = "webgpu";

                if (device.lost && typeof device.lost.then === "function") {
                    const clearOnLoss = () => {
                        if (cachedDevice === device) {
                            resetBackendCache();
                        }
                    };
                    device.lost.then(clearOnLoss, clearOnLoss);
                }
            }

            return { device, adapter };
        } finally {
            if (generation === cacheGeneration) {
                initPromise = null;
            }
        }
    })();

    initPromise = promise;
    return promise;
}
