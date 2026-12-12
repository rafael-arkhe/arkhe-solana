export type BackendType = 'webgpu' | 'wasm' | 'js';

export interface WebGPUContext {
  device: GPUDevice;
  adapter: GPUAdapter;
}

let cachedGpu: GPU | undefined;
let cachedAdapter: GPUAdapter | null = null;
let cachedAdapterPromise: Promise<GPUAdapter | null> | null = null;
let cachedDevice: GPUDevice | null = null;
let cachedDevicePromise: Promise<GPUDevice | null> | null = null;

export function resetWebGPUCache(): void {
  cachedGpu = undefined;
  cachedAdapter = null;
  cachedAdapterPromise = null;
  cachedDevice = null;
  cachedDevicePromise = null;
}

function syncCacheWithNavigator(): GPU | undefined {
  const gpu = typeof navigator !== 'undefined' ? navigator.gpu : undefined;
  if (gpu !== cachedGpu) {
    resetWebGPUCache();
    cachedGpu = gpu;
  }
  return gpu;
}

async function getCachedAdapter(gpu: GPU): Promise<GPUAdapter | null> {
  if (cachedAdapter) {
    return cachedAdapter;
  }

  if (!cachedAdapterPromise) {
    cachedAdapterPromise = gpu
      .requestAdapter()
      .then((adapter) => {
        if (cachedGpu === gpu) {
          cachedAdapter = adapter;
        }
        return adapter;
      })
      .catch((err) => {
        if (cachedGpu === gpu) {
          cachedAdapter = null;
        }
        throw err;
      })
      .finally(() => {
        if (cachedGpu === gpu) {
          cachedAdapterPromise = null;
        }
      });
  }

  return cachedAdapterPromise;
}

export async function detectBackend(): Promise<BackendType> {
  const gpu = syncCacheWithNavigator();
  if (gpu) {
    try {
      const adapter = await getCachedAdapter(gpu);
      if (adapter) {
        return 'webgpu';
      }
    } catch (e) {
      console.warn('WebGPU requestAdapter failed, falling back', e);
    }
  }

  if (typeof WebAssembly === 'object') {
    return 'wasm';
  }

  return 'js';
}

export async function initWebGPU(): Promise<WebGPUContext | null> {
  const gpu = syncCacheWithNavigator();
  if (!gpu) {
    return null;
  }

  const adapter = await getCachedAdapter(gpu);
  if (!adapter) {
    return null;
  }

  if (cachedDevice) {
    return { device: cachedDevice, adapter };
  }

  if (!cachedDevicePromise) {
    cachedDevicePromise = adapter
      .requestDevice()
      .then((device) => {
        if (cachedGpu === gpu && cachedAdapter === adapter) {
          cachedDevice = device;
          if (device.lost && typeof device.lost.then === 'function') {
            device.lost.then(() => {
              if (cachedDevice === device) {
                resetWebGPUCache();
              }
            });
          }
        }
        return device;
      })
      .catch((err) => {
        if (cachedGpu === gpu) {
          cachedDevice = null;
        }
        throw err;
      })
      .finally(() => {
        if (cachedGpu === gpu) {
          cachedDevicePromise = null;
        }
      });
  }

  const device = await cachedDevicePromise;
  if (!device) {
    return null;
  }

  return { device, adapter };
}
