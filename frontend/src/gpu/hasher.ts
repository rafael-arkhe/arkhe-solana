export interface HashResult {
    hash: Uint8Array;
    timeMs: number;
    backend: string;
}

/**
 * Formal cryptographic BLAKE3 hasher contract.
 * Implementations must produce canonical 32-byte BLAKE3 digests
 * conforming to the official BLAKE3 specification and fail closed
 * when their underlying backend is unavailable.
 */
export interface Blake3Hasher {
    readonly backend: string;
    hash(data: Uint8Array): Promise<Uint8Array>;
}

export type Hasher = Blake3Hasher;
