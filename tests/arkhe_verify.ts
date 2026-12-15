import * as anchor from "@coral-xyz/anchor";
import { BN } from "@coral-xyz/anchor";
import {
    Keypair,
    LAMPORTS_PER_SOL,
    PublicKey,
    SystemProgram,
} from "@solana/web3.js";
import { blake3 } from "@noble/hashes/blake3";
import { expect } from "chai";

const MMR_ROOT_SEED = Buffer.from("mmr_root");
const RECEIPT_SEED = Buffer.from("receipt");
const BPF_LOADER_UPGRADEABLE_ID = new PublicKey(
    "BPFLoaderUpgradeab1e11111111111111111111111",
);
const SOLANA_TX_PACKET_LIMIT_BYTES = 1232;
const MAX_SETTLE_COMPUTE_UNITS = 200_000;
const MMR_ROOT_HISTORY_LEN = 16;

const DOMAIN_LEAF = new Uint8Array([0x00]);
const DOMAIN_NODE = new Uint8Array([0x01]);
const DOMAIN_BAG = new Uint8Array([0x02]);

function concatBytes(parts: Uint8Array[]): Uint8Array {
    const total = parts.reduce((sum, p) => sum + p.length, 0);
    const out = new Uint8Array(total);
    let offset = 0;
    for (const part of parts) {
        out.set(part, offset);
        offset += part.length;
    }
    return out;
}

function encodeU32LE(value: number): Uint8Array {
    const buf = new Uint8Array(4);
    new DataView(buf.buffer).setUint32(0, value, true);
    return buf;
}

function encodeU64LE(value: bigint): Uint8Array {
    const buf = new Uint8Array(8);
    new DataView(buf.buffer).setBigUint64(0, value, true);
    return buf;
}

function mmrLeafHash(leaf: Uint8Array): Uint8Array {
    return blake3(concatBytes([DOMAIN_LEAF, leaf]));
}

function mmrNodeHash(left: Uint8Array, right: Uint8Array): Uint8Array {
    return blake3(concatBytes([DOMAIN_NODE, left, right]));
}

function mmrBagHash(
    totalLeaves: bigint,
    rightAcc: Uint8Array,
    leftPeak: Uint8Array,
): Uint8Array {
    return blake3(
        concatBytes([DOMAIN_BAG, encodeU64LE(totalLeaves), rightAcc, leftPeak]),
    );
}

function encodeSettlementLeaf(
    recordHash: Uint8Array,
    recipient: PublicKey,
): Uint8Array {
    return concatBytes([recordHash, recipient.toBytes()]);
}

interface SerializedInclusionProof {
    expectedRoot: Uint8Array;
    leafIndex: bigint;
    totalLeaves: bigint;
    hashes: Uint8Array[];
    directions: string[];
}

function encodeSerializedInclusionProof(
    proof: SerializedInclusionProof,
): Buffer {
    const encoder = new TextEncoder();
    const parts: Uint8Array[] = [
        proof.expectedRoot,
        encodeU64LE(proof.leafIndex),
        encodeU64LE(proof.totalLeaves),
        encodeU32LE(proof.hashes.length),
        ...proof.hashes,
        encodeU32LE(proof.directions.length),
        ...proof.directions.map((dir) => {
            const encoded = encoder.encode(dir);
            return concatBytes([encodeU32LE(encoded.length), encoded]);
        }),
    ];
    return Buffer.from(concatBytes(parts));
}

/**
 * Reference `AKG-MMR-v2` tree builder & O(log N) inclusion proof generator
 * matching `crates/arkhe-mmr`.
 */
function buildMmrAndProof(
    rawLeaves: Uint8Array[],
    targetIndex: number,
): { root: Uint8Array; proof: SerializedInclusionProof; proofBytes: Buffer } {
    const totalLeaves = BigInt(rawLeaves.length);
    const nodes: Uint8Array[] = [];
    const mountains: Array<{ startOffset: number; height: number }> = [];

    for (const leaf of rawLeaves) {
        let current = mmrLeafHash(leaf);
        let startOffset = nodes.length;
        let height = 0;
        nodes.push(current);

        while (
            mountains.length > 0 &&
            mountains[mountains.length - 1].height === height
        ) {
            const left = mountains.pop()!;
            const leftRoot = nodes[startOffset - 1];
            current = mmrNodeHash(leftRoot, current);
            nodes.push(current);
            startOffset = left.startOffset;
            height += 1;
        }
        mountains.push({ startOffset, height });
    }

    const peaks = mountains.map(({ startOffset, height }) => {
        const subtreeNodes = (1 << (height + 1)) - 1;
        return nodes[startOffset + subtreeNodes - 1];
    });

    let root: Uint8Array;
    if (peaks.length === 0) {
        root = blake3(new Uint8Array(0));
    } else if (peaks.length === 1) {
        root = peaks[0];
    } else {
        let acc = peaks[peaks.length - 1];
        for (let i = peaks.length - 2; i >= 0; i--) {
            acc = mmrBagHash(totalLeaves, acc, peaks[i]);
        }
        root = acc;
    }

    let leafStart = 0;
    let targetPeakIdx = 0;
    let targetMountainOffset = 0;
    let targetHeight = 0;
    let localLeafIdx = 0;

    for (let i = 0; i < mountains.length; i++) {
        const { startOffset, height } = mountains[i];
        const mountainLeaves = 1 << height;
        if (
            targetIndex >= leafStart &&
            targetIndex - leafStart < mountainLeaves
        ) {
            targetPeakIdx = i;
            targetMountainOffset = startOffset;
            targetHeight = height;
            localLeafIdx = targetIndex - leafStart;
            break;
        }
        leafStart += mountainLeaves;
    }

    const mountainHashes: Uint8Array[] = [];
    const mountainDirs: string[] = [];
    let offset = targetMountainOffset;

    for (let h = targetHeight; h >= 1; h--) {
        const childNodes = (1 << h) - 1;
        const goRight = ((localLeafIdx >> (h - 1)) & 1) === 1;
        if (goRight) {
            mountainHashes.push(nodes[offset + childNodes - 1]);
            mountainDirs.push("left");
            offset += childNodes;
        } else {
            mountainHashes.push(nodes[offset + 2 * childNodes - 1]);
            mountainDirs.push("right");
        }
    }

    mountainHashes.reverse();
    mountainDirs.reverse();

    const hashes = [...mountainHashes];
    const directions = [...mountainDirs];

    for (let i = 0; i < peaks.length; i++) {
        if (i !== targetPeakIdx) {
            hashes.push(peaks[i]);
            directions.push(`bag_peak_${i}`);
        }
    }

    const proof: SerializedInclusionProof = {
        expectedRoot: root,
        leafIndex: BigInt(targetIndex),
        totalLeaves,
        hashes,
        directions,
    };

    return { root, proof, proofBytes: encodeSerializedInclusionProof(proof) };
}

function makeSeqLeaf(n: number): Uint8Array {
    const leaf = new Uint8Array(32);
    leaf[31] = n;
    return leaf;
}

function deriveCheckpointPda(programId: PublicKey): [PublicKey, number] {
    return PublicKey.findProgramAddressSync([MMR_ROOT_SEED], programId);
}

function deriveReceiptPda(
    recordHash: Uint8Array,
    settlementId: Uint8Array,
    programId: PublicKey,
): [PublicKey, number] {
    return PublicKey.findProgramAddressSync(
        [RECEIPT_SEED, Buffer.from(recordHash), Buffer.from(settlementId)],
        programId,
    );
}

function deriveProgramDataAddress(programId: PublicKey): PublicKey {
    const [programData] = PublicKey.findProgramAddressSync(
        [programId.toBuffer()],
        BPF_LOADER_UPGRADEABLE_ID,
    );
    return programData;
}

function expectAnchorErrorCode(err: unknown, expectedCode: string): void {
    const errorObj = err as {
        error?: { errorCode?: { code?: string } };
        logs?: string[];
        message?: string;
    };
    const code = errorObj?.error?.errorCode?.code;
    const message = errorObj?.message ?? String(err);
    const logs = (errorObj?.logs ?? []).join("\n");
    expect(
        code === expectedCode ||
            message.includes(expectedCode) ||
            logs.includes(expectedCode),
        `Expected Anchor error '${expectedCode}', got code='${code}', message='${message}'`,
    ).to.equal(true);
}

describe("arkhe_verify", () => {
    const provider = anchor.AnchorProvider.env();
    anchor.setProvider(provider);

    const program = anchor.workspace.ArkheVerify as anchor.Program;
    const programAccounts = program.account as Record<
        string,
        { fetch: (address: PublicKey) => Promise<any> }
    >;
    const [checkpointPda] = deriveCheckpointPda(program.programId);
    const programDataAddress = deriveProgramDataAddress(program.programId);

    async function fundAccount(
        pubkey: PublicKey,
        lamports = 2 * LAMPORTS_PER_SOL,
    ) {
        const sig = await provider.connection.requestAirdrop(pubkey, lamports);
        await provider.connection.confirmTransaction(sig, "confirmed");
    }

    describe("AKG-MMR-v2 golden vector parity", () => {
        it("matches crates/arkhe-mmr golden roots for sizes 1, 3, 4, 5, and 7", () => {
            const cases = [
                {
                    size: 1,
                    targetIdx: 0,
                    expectedRoot:
                        "60499eb380feaca0c5b5385982e20abe3b4b3ef7ff5037dfad344b5f8a802c7b",
                    expectedDirs: [],
                },
                {
                    size: 3,
                    targetIdx: 2,
                    expectedRoot:
                        "ec10fcf94642ccc8a34d4cf20238df552f645513a0d0edeb9b5c224dbb9c0fa6",
                    expectedDirs: ["bag_peak_0"],
                },
                {
                    size: 4,
                    targetIdx: 2,
                    expectedRoot:
                        "ff55b1c86c203cbc5c84a79803d4f921e317a8e72c0645535db4c1cc2e7d5d94",
                    expectedDirs: ["right", "left"],
                },
                {
                    size: 5,
                    targetIdx: 2,
                    expectedRoot:
                        "0fe4f06ecbc8bde7d1b8ce50c19575f050d1d69110f1112a3109e7fccc86582f",
                    expectedDirs: ["right", "left", "bag_peak_1"],
                },
                {
                    size: 7,
                    targetIdx: 2,
                    expectedRoot:
                        "4a31cdeab4b3724e5b70bf417f6c790d0493daa0ccacaa04fc7e74d5e2db0cfe",
                    expectedDirs: ["right", "left", "bag_peak_1", "bag_peak_2"],
                },
            ];

            for (const c of cases) {
                const leaves = Array.from({ length: c.size }, (_, i) =>
                    makeSeqLeaf(i + 1),
                );
                const { root, proof } = buildMmrAndProof(leaves, c.targetIdx);
                expect(Buffer.from(root).toString("hex")).to.equal(
                    c.expectedRoot,
                );
                expect(proof.directions).to.deep.equal(c.expectedDirs);
            }
        });
    });

    describe("checkpoint initialization and two-step authority rotation", () => {
        const attacker = Keypair.generate();
        const rotatedAuthority = Keypair.generate();

        before(async () => {
            await Promise.all([
                fundAccount(attacker.publicKey),
                fundAccount(rotatedAuthority.publicKey),
            ]);
        });

        it("rejects initialize_checkpoint from non-upgrade-authority", async () => {
            try {
                await program.methods
                    .initializeCheckpoint()
                    .accounts({
                        checkpoint: checkpointPda,
                        program: program.programId,
                        programData: programDataAddress,
                        upgradeAuthority: attacker.publicKey,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([attacker])
                    .rpc();
                expect.fail(
                    "Expected non-upgrade-authority initialization to fail",
                );
            } catch (err) {
                expectAnchorErrorCode(err, "UnauthorizedUpgradeAuthority");
            }
        });

        it("initializes MmrRootCheckpoint for the BPF upgrade authority", async () => {
            await program.methods
                .initializeCheckpoint()
                .accounts({
                    checkpoint: checkpointPda,
                    program: program.programId,
                    programData: programDataAddress,
                    upgradeAuthority: provider.wallet.publicKey,
                    systemProgram: SystemProgram.programId,
                })
                .rpc();

            const state =
                await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
            expect(state.authority.toBase58()).to.equal(
                provider.wallet.publicKey.toBase58(),
            );
            expect(state.pendingAuthority.toBase58()).to.equal(
                PublicKey.default.toBase58(),
            );
            expect(state.leafCount.toNumber()).to.equal(0);
            expect(state.rootHistoryLen).to.equal(0);
        });

        it("rotates authority via two-step propose_authority -> accept_authority handshake", async () => {
            // Attacker cannot propose
            try {
                await program.methods
                    .proposeAuthority(attacker.publicKey)
                    .accounts({
                        checkpoint: checkpointPda,
                        authority: attacker.publicKey,
                    })
                    .signers([attacker])
                    .rpc();
                expect.fail("Expected unauthorized proposeAuthority to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "UnauthorizedRootAuthority");
            }

            // Current authority proposes rotatedAuthority
            await program.methods
                .proposeAuthority(rotatedAuthority.publicKey)
                .accounts({
                    checkpoint: checkpointPda,
                    authority: provider.wallet.publicKey,
                })
                .rpc();

            // Attacker cannot accept on behalf of rotatedAuthority
            try {
                await program.methods
                    .acceptAuthority()
                    .accounts({
                        checkpoint: checkpointPda,
                        newAuthority: attacker.publicKey,
                    })
                    .signers([attacker])
                    .rpc();
                expect.fail("Expected wrong signer acceptAuthority to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "UnauthorizedPendingAuthority");
            }

            // rotatedAuthority accepts control
            await program.methods
                .acceptAuthority()
                .accounts({
                    checkpoint: checkpointPda,
                    newAuthority: rotatedAuthority.publicKey,
                })
                .signers([rotatedAuthority])
                .rpc();

            const afterRotate =
                await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
            expect(afterRotate.authority.toBase58()).to.equal(
                rotatedAuthority.publicKey.toBase58(),
            );
            expect(afterRotate.pendingAuthority.toBase58()).to.equal(
                PublicKey.default.toBase58(),
            );

            // Previous authority can no longer post roots
            try {
                await program.methods
                    .postMmrRoot(
                        Array.from(new Uint8Array(32).fill(0x11)),
                        new BN(1),
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        authority: provider.wallet.publicKey,
                    })
                    .rpc();
                expect.fail("Expected old authority postMmrRoot to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "UnauthorizedRootAuthority");
            }

            // Rotate back to provider.wallet for settlement tests
            await program.methods
                .proposeAuthority(provider.wallet.publicKey)
                .accounts({
                    checkpoint: checkpointPda,
                    authority: rotatedAuthority.publicKey,
                })
                .signers([rotatedAuthority])
                .rpc();

            await program.methods
                .acceptAuthority()
                .accounts({
                    checkpoint: checkpointPda,
                    newAuthority: provider.wallet.publicKey,
                })
                .rpc();
        });
    });

    describe("post_mmr_root and settle_royalty with on-chain MMR proofs and receipts", () => {
        const creators = Array.from({ length: 7 }, () => Keypair.generate());
        const records = Array.from({ length: 7 }, (_, i) =>
            blake3(new TextEncoder().encode(`arkhe-work-${i + 1}`)),
        );
        const leaves = records.map((rec, i) =>
            encodeSettlementLeaf(rec, creators[i].publicKey),
        );

        const mmr1 = buildMmrAndProof(leaves.slice(0, 1), 0);
        const mmr3 = buildMmrAndProof(leaves.slice(0, 3), 1);
        const mmr7 = buildMmrAndProof(leaves.slice(0, 7), 2);

        const payer = Keypair.generate();

        before(async () => {
            await fundAccount(payer.publicKey, 5 * LAMPORTS_PER_SOL);

            // Post 1-leaf, 3-leaf, and 7-leaf roots into the checkpoint ring buffer
            await program.methods
                .postMmrRoot(Array.from(mmr1.root), new BN(1))
                .accounts({
                    checkpoint: checkpointPda,
                    authority: provider.wallet.publicKey,
                })
                .rpc();

            await program.methods
                .postMmrRoot(Array.from(mmr3.root), new BN(3))
                .accounts({
                    checkpoint: checkpointPda,
                    authority: provider.wallet.publicKey,
                })
                .rpc();

            await program.methods
                .postMmrRoot(Array.from(mmr7.root), new BN(7))
                .accounts({
                    checkpoint: checkpointPda,
                    authority: provider.wallet.publicKey,
                })
                .rpc();
        });

        it("rejects leaf_count rollback in post_mmr_root", async () => {
            try {
                await program.methods
                    .postMmrRoot(Array.from(mmr3.root), new BN(6))
                    .accounts({
                        checkpoint: checkpointPda,
                        authority: provider.wallet.publicKey,
                    })
                    .rpc();
                expect.fail("Expected non-monotonic leaf_count to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "NonMonotonicLeafCount");
            }
        });

        it("settles royalty against an older root in the ring buffer and creates RoyaltyReceipt PDA", async () => {
            const recordHash = records[0];
            const recipient = creators[0].publicKey;
            const settlementId = blake3(
                new TextEncoder().encode("settlement-1-leaf"),
            );
            const amount = new BN(50_000_000);
            const [receiptPda, expectedBump] = deriveReceiptPda(
                recordHash,
                settlementId,
                program.programId,
            );

            const beforeBalance =
                await provider.connection.getBalance(recipient);

            const tx = await program.methods
                .settleRoyalty(
                    Array.from(recordHash),
                    amount,
                    Array.from(settlementId),
                    mmr1.proofBytes,
                )
                .accounts({
                    checkpoint: checkpointPda,
                    receipt: receiptPda,
                    payer: payer.publicKey,
                    recipient,
                    systemProgram: SystemProgram.programId,
                })
                .transaction();

            tx.feePayer = payer.publicKey;
            tx.recentBlockhash = (
                await provider.connection.getLatestBlockhash()
            ).blockhash;
            tx.sign(payer);
            expect(tx.serialize().length).to.be.lessThanOrEqual(
                SOLANA_TX_PACKET_LIMIT_BYTES,
            );

            const sig = await provider.connection.sendRawTransaction(
                tx.serialize(),
            );
            await provider.connection.confirmTransaction(sig, "confirmed");

            const afterBalance =
                await provider.connection.getBalance(recipient);
            expect(afterBalance - beforeBalance).to.equal(50_000_000);

            const receipt =
                await programAccounts.royaltyReceipt.fetch(receiptPda);
            expect(Buffer.from(receipt.recordHash)).to.deep.equal(
                Buffer.from(recordHash),
            );
            expect(Buffer.from(receipt.settlementId)).to.deep.equal(
                Buffer.from(settlementId),
            );
            expect(receipt.payer.toBase58()).to.equal(
                payer.publicKey.toBase58(),
            );
            expect(receipt.recipient.toBase58()).to.equal(recipient.toBase58());
            expect(receipt.amount.toNumber()).to.equal(50_000_000);
            expect(Buffer.from(receipt.root)).to.deep.equal(
                Buffer.from(mmr1.root),
            );
            expect(receipt.bump).to.equal(expectedBump);

            // Replaying the same (record_hash, settlement_id) must fail
            let replayed = false;
            try {
                await program.methods
                    .settleRoyalty(
                        Array.from(recordHash),
                        amount,
                        Array.from(settlementId),
                        mmr1.proofBytes,
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        receipt: receiptPda,
                        payer: payer.publicKey,
                        recipient,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([payer])
                    .rpc();
            } catch {
                replayed = true;
            }
            expect(replayed).to.equal(true);
        });

        it("verifies a 7-leaf multi-peak proof under 200,000 CU and 1,232 bytes", async () => {
            const recordHash = records[2];
            const recipient = creators[2].publicKey;
            const settlementId = blake3(
                new TextEncoder().encode("settlement-7-leaf"),
            );
            const amount = new BN(25_000_000);
            const [receiptPda] = deriveReceiptPda(
                recordHash,
                settlementId,
                program.programId,
            );

            const tx = await program.methods
                .settleRoyalty(
                    Array.from(recordHash),
                    amount,
                    Array.from(settlementId),
                    mmr7.proofBytes,
                )
                .accounts({
                    checkpoint: checkpointPda,
                    receipt: receiptPda,
                    payer: payer.publicKey,
                    recipient,
                    systemProgram: SystemProgram.programId,
                })
                .transaction();

            tx.feePayer = payer.publicKey;
            tx.recentBlockhash = (
                await provider.connection.getLatestBlockhash()
            ).blockhash;
            tx.sign(payer);
            const rawBytes = tx.serialize();
            expect(rawBytes.length).to.be.lessThanOrEqual(
                SOLANA_TX_PACKET_LIMIT_BYTES,
            );

            const sig = await provider.connection.sendRawTransaction(rawBytes);
            await provider.connection.confirmTransaction(sig, "confirmed");

            const confirmed = await provider.connection.getTransaction(sig, {
                commitment: "confirmed",
                maxSupportedTransactionVersion: 0,
            });
            expect(confirmed?.meta?.err).to.equal(null);
            const computeUnits = confirmed?.meta?.computeUnitsConsumed ?? 0;
            expect(computeUnits).to.be.greaterThan(0);
            expect(computeUnits).to.be.lessThan(MAX_SETTLE_COMPUTE_UNITS);
        });

        it("rejects tampered record_hash, wrong recipient, empty proof, and trailing bytes", async () => {
            const recordHash = records[1];
            const recipient = creators[1].publicKey;

            // 1. Tampered record_hash
            const tamperedHash = new Uint8Array(recordHash);
            tamperedHash[0] ^= 0xff;
            const sid1 = blake3(new TextEncoder().encode("bad-hash"));
            const [receipt1] = deriveReceiptPda(
                tamperedHash,
                sid1,
                program.programId,
            );
            try {
                await program.methods
                    .settleRoyalty(
                        Array.from(tamperedHash),
                        new BN(10_000),
                        Array.from(sid1),
                        mmr3.proofBytes,
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        receipt: receipt1,
                        payer: payer.publicKey,
                        recipient,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([payer])
                    .rpc();
                expect.fail("Expected tampered record_hash to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "InvalidInclusionProof");
            }

            // 2. Wrong recipient
            const wrongRecipient = Keypair.generate().publicKey;
            const sid2 = blake3(new TextEncoder().encode("bad-recipient"));
            const [receipt2] = deriveReceiptPda(
                recordHash,
                sid2,
                program.programId,
            );
            try {
                await program.methods
                    .settleRoyalty(
                        Array.from(recordHash),
                        new BN(10_000),
                        Array.from(sid2),
                        mmr3.proofBytes,
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        receipt: receipt2,
                        payer: payer.publicKey,
                        recipient: wrongRecipient,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([payer])
                    .rpc();
                expect.fail("Expected wrong recipient to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "InvalidInclusionProof");
            }

            // 3. Empty proof
            const sid3 = blake3(new TextEncoder().encode("empty-proof"));
            const [receipt3] = deriveReceiptPda(
                recordHash,
                sid3,
                program.programId,
            );
            try {
                await program.methods
                    .settleRoyalty(
                        Array.from(recordHash),
                        new BN(10_000),
                        Array.from(sid3),
                        Buffer.alloc(0),
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        receipt: receipt3,
                        payer: payer.publicKey,
                        recipient,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([payer])
                    .rpc();
                expect.fail("Expected empty proof to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "EmptyProof");
            }

            // 4. Trailing garbage bytes
            const sid4 = blake3(new TextEncoder().encode("trailing-bytes"));
            const [receipt4] = deriveReceiptPda(
                recordHash,
                sid4,
                program.programId,
            );
            const withTrailing = Buffer.concat([
                mmr3.proofBytes,
                Buffer.from([0xde, 0xad]),
            ]);
            try {
                await program.methods
                    .settleRoyalty(
                        Array.from(recordHash),
                        new BN(10_000),
                        Array.from(sid4),
                        withTrailing,
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        receipt: receipt4,
                        payer: payer.publicKey,
                        recipient,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([payer])
                    .rpc();
                expect.fail("Expected trailing proof bytes to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "MalformedProof");
            }
        });

        it("rejects stale roots evicted from the 16-entry checkpoint ring buffer", async () => {
            // Push 16 fresh roots to evict mmr1.root completely
            for (let i = 0; i < MMR_ROOT_HISTORY_LEN; i++) {
                const freshRoot = blake3(
                    new TextEncoder().encode(`eviction-root-${i + 1}`),
                );
                await program.methods
                    .postMmrRoot(Array.from(freshRoot), new BN(8 + i))
                    .accounts({
                        checkpoint: checkpointPda,
                        authority: provider.wallet.publicKey,
                    })
                    .rpc();
            }

            const staleSid = blake3(
                new TextEncoder().encode("stale-root-attempt"),
            );
            const [receiptPda] = deriveReceiptPda(
                records[0],
                staleSid,
                program.programId,
            );

            try {
                await program.methods
                    .settleRoyalty(
                        Array.from(records[0]),
                        new BN(10_000),
                        Array.from(staleSid),
                        mmr1.proofBytes,
                    )
                    .accounts({
                        checkpoint: checkpointPda,
                        receipt: receiptPda,
                        payer: payer.publicKey,
                        recipient: creators[0].publicKey,
                        systemProgram: SystemProgram.programId,
                    })
                    .signers([payer])
                    .rpc();
                expect.fail("Expected evicted stale root to fail");
            } catch (err) {
                expectAnchorErrorCode(err, "UnknownOrStaleMmrRoot");
            }
        });
    });
});
