import * as anchor from "@coral-xyz/anchor";
import { Program, BN } from "@coral-xyz/anchor";
import { Keypair, LAMPORTS_PER_SOL, PublicKey, SystemProgram } from "@solana/web3.js";
import { blake3 } from "@noble/hashes/blake3";
import { expect } from "chai";
import { ArkheVerify } from "../target/types/arkhe_verify";

const WORK_SEED = Buffer.from("work");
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

function mmrBagHash(totalLeaves: bigint, rightAcc: Uint8Array, leftPeak: Uint8Array): Uint8Array {
  return blake3(concatBytes([DOMAIN_BAG, encodeU64LE(totalLeaves), rightAcc, leftPeak]));
}

interface SerializedInclusionProof {
  expectedRoot: Uint8Array;
  leafIndex: bigint;
  totalLeaves: bigint;
  hashes: Uint8Array[];
  directions: string[];
}

function encodeSerializedInclusionProof(proof: SerializedInclusionProof): Buffer {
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

function deriveWorkPda(recordHash: Buffer, programId: PublicKey): [PublicKey, number] {
  return PublicKey.findProgramAddressSync([WORK_SEED, recordHash], programId);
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
    code === expectedCode || message.includes(expectedCode) || logs.includes(expectedCode),
    `Expected Anchor error '${expectedCode}', got code='${code}', message='${message}'`
  ).to.equal(true);
}

describe("arkhe_verify", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.ArkheVerify as Program<ArkheVerify>;

  const leaf1 = Buffer.from(
    "0000000000000000000000000000000000000000000000000000000000000001",
    "hex"
  );
  const leaf2 = Buffer.from(
    "0000000000000000000000000000000000000000000000000000000000000002",
    "hex"
  );
  const leaf3 = Buffer.from(
    "0000000000000000000000000000000000000000000000000000000000000003",
    "hex"
  );
  const leaf4 = Buffer.from(
    "0000000000000000000000000000000000000000000000000000000000000004",
    "hex"
  );

  describe("anchor_record", () => {
    it("anchors a 32-byte BLAKE3 hash with C2PA metadata URI into a deterministic Work PDA", async () => {
      const metadataUri = "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi";
      const [workPda, expectedBump] = deriveWorkPda(leaf1, program.programId);

      await program.methods
        .anchorRecord(leaf1, metadataUri)
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .rpc();

      const account = await program.account.work.fetch(workPda);
      expect(account.authority.toBase58()).to.equal(provider.wallet.publicKey.toBase58());
      expect(Buffer.from(account.recordHash)).to.deep.equal(leaf1);
      expect(account.metadataUri).to.equal(metadataUri);
      expect(account.bump).to.equal(expectedBump);

      // Verify raw Borsh account size matches Work::SPACE (281 bytes)
      const rawInfo = await provider.connection.getAccountInfo(workPda);
      expect(rawInfo).to.not.equal(null);
      expect(rawInfo!.data.length).to.equal(281);
    });

    it("rejects record_hash shorter than 32 bytes with InvalidRecordHashLength", async () => {
      const shortHash = Buffer.alloc(16, 0xaa);
      const [workPda] = deriveWorkPda(shortHash, program.programId);

      try {
        await program.methods
          .anchorRecord(shortHash, "https://arkhe.example/meta.json")
          .accounts({
            work: workPda,
            authority: provider.wallet.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected anchorRecord to reject short record_hash");
      } catch (err) {
        expectAnchorErrorCode(err, "InvalidRecordHashLength");
      }
    });

    it("rejects empty and whitespace-only metadata_uri with EmptyMetadataUri", async () => {
      const hash = Buffer.from(blake3(new TextEncoder().encode("empty-uri-test")));
      const [workPda] = deriveWorkPda(hash, program.programId);

      for (const badUri of ["", "   "]) {
        try {
          await program.methods
            .anchorRecord(hash, badUri)
            .accounts({
              work: workPda,
              authority: provider.wallet.publicKey,
              systemProgram: SystemProgram.programId,
            })
            .rpc();
          expect.fail("Expected anchorRecord to reject empty metadata_uri");
        } catch (err) {
          expectAnchorErrorCode(err, "EmptyMetadataUri");
        }
      }
    });

    it("rejects metadata_uri longer than 200 UTF-8 bytes with MetadataUriTooLong", async () => {
      const hash = Buffer.from(blake3(new TextEncoder().encode("long-uri-test")));
      const [workPda] = deriveWorkPda(hash, program.programId);
      const oversizedUri = "https://arkhe.dev/" + "a".repeat(190); // 208 bytes

      try {
        await program.methods
          .anchorRecord(hash, oversizedUri)
          .accounts({
            work: workPda,
            authority: provider.wallet.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected anchorRecord to reject oversized metadata_uri");
      } catch (err) {
        expectAnchorErrorCode(err, "MetadataUriTooLong");
      }
    });
  });

  describe("verify_inclusion", () => {
    it("verifies a valid 1-leaf AKG-MMR-v2 inclusion proof on-chain", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);
      const expectedRoot = mmrLeafHash(leaf1);

      // Matches MMR-001 golden vector root
      expect(Buffer.from(expectedRoot).toString("hex")).to.equal(
        "60499eb380feaca0c5b5385982e20abe3b4b3ef7ff5037dfad344b5f8a802c7b"
      );

      const proofBytes = encodeSerializedInclusionProof({
        expectedRoot,
        leafIndex: 0n,
        totalLeaves: 1n,
        hashes: [],
        directions: [],
      });

      const sig = await program.methods
        .verifyInclusion(leaf1, proofBytes)
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
        })
        .rpc();

      await provider.connection.confirmTransaction(sig, "confirmed");
      const tx = await provider.connection.getTransaction(sig, {
        commitment: "confirmed",
        maxSupportedTransactionVersion: 0,
      });
      expect(tx?.meta?.err).to.equal(null);
      expect(tx?.meta?.computeUnitsConsumed ?? 0).to.be.lessThan(200_000);
    });

    it("verifies a valid 3-leaf AKG-MMR-v2 proof with peak bagging on-chain", async () => {
      const [workPda] = deriveWorkPda(leaf2, program.programId);
      await program.methods
        .anchorRecord(leaf2, "ipfs://bafy-work-2")
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .rpc();

      const h1 = mmrLeafHash(leaf1);
      const h2 = mmrLeafHash(leaf2);
      const h3 = mmrLeafHash(leaf3);
      const peak0 = mmrNodeHash(h1, h2);
      const peak1 = h3;
      const root3 = mmrBagHash(3n, peak1, peak0);

      // Leaf index 1 is right child of peak0 (left sibling h1), bagged with peak1 (bag_peak_1)
      const proofBytes = encodeSerializedInclusionProof({
        expectedRoot: root3,
        leafIndex: 1n,
        totalLeaves: 3n,
        hashes: [h1, peak1],
        directions: ["left", "bag_peak_1"],
      });

      const sig = await program.methods
        .verifyInclusion(leaf2, proofBytes)
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
        })
        .rpc();

      await provider.connection.confirmTransaction(sig, "confirmed");
      const tx = await provider.connection.getTransaction(sig, {
        commitment: "confirmed",
        maxSupportedTransactionVersion: 0,
      });
      expect(tx?.meta?.err).to.equal(null);
      expect(tx?.meta?.computeUnitsConsumed ?? 0).to.be.lessThan(200_000);
    });

    it("verifies a valid 4-leaf AKG-MMR-v2 proof matching MMR-004 golden vector", async () => {
      const [workPda] = deriveWorkPda(leaf3, program.programId);
      await program.methods
        .anchorRecord(leaf3, "ipfs://bafy-work-3")
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .rpc();

      const h1 = mmrLeafHash(leaf1);
      const h2 = mmrLeafHash(leaf2);
      const h3 = mmrLeafHash(leaf3);
      const h4 = mmrLeafHash(leaf4);
      const n01 = mmrNodeHash(h1, h2);
      const n23 = mmrNodeHash(h3, h4);
      const root4 = mmrNodeHash(n01, n23);

      // Matches MMR-004 golden vector root
      expect(Buffer.from(root4).toString("hex")).to.equal(
        "ff55b1c86c203cbc5c84a79803d4f921e317a8e72c0645535db4c1cc2e7d5d94"
      );

      // Leaf index 2 (leaf3): right sibling h4, then left sibling n01
      const proofBytes = encodeSerializedInclusionProof({
        expectedRoot: root4,
        leafIndex: 2n,
        totalLeaves: 4n,
        hashes: [h4, n01],
        directions: ["right", "left"],
      });

      await program.methods
        .verifyInclusion(leaf3, proofBytes)
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
        })
        .rpc();
    });

    it("rejects empty proof with EmptyProof", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);

      try {
        await program.methods
          .verifyInclusion(leaf1, Buffer.alloc(0))
          .accounts({
            work: workPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected verifyInclusion to reject empty proof");
      } catch (err) {
        expectAnchorErrorCode(err, "EmptyProof");
      }
    });

    it("rejects dummy 1-byte proof [0] with MalformedProof", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);

      try {
        await program.methods
          .verifyInclusion(leaf1, Buffer.from([0]))
          .accounts({
            work: workPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected verifyInclusion to reject dummy [0] proof");
      } catch (err) {
        expectAnchorErrorCode(err, "MalformedProof");
      }
    });

    it("rejects tampered root hash with InvalidInclusionProof", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);
      const tamperedRoot = new Uint8Array(mmrLeafHash(leaf1));
      tamperedRoot[0] ^= 0xff;

      const proofBytes = encodeSerializedInclusionProof({
        expectedRoot: tamperedRoot,
        leafIndex: 0n,
        totalLeaves: 1n,
        hashes: [],
        directions: [],
      });

      try {
        await program.methods
          .verifyInclusion(leaf1, proofBytes)
          .accounts({
            work: workPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected verifyInclusion to reject tampered root");
      } catch (err) {
        expectAnchorErrorCode(err, "InvalidInclusionProof");
      }
    });

    it("rejects proof with trailing garbage bytes with MalformedProof", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);
      const validProof = encodeSerializedInclusionProof({
        expectedRoot: mmrLeafHash(leaf1),
        leafIndex: 0n,
        totalLeaves: 1n,
        hashes: [],
        directions: [],
      });
      const withTrailing = Buffer.concat([validProof, Buffer.from([0xde, 0xad])]);

      try {
        await program.methods
          .verifyInclusion(leaf1, withTrailing)
          .accounts({
            work: workPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected verifyInclusion to reject trailing bytes");
      } catch (err) {
        expectAnchorErrorCode(err, "MalformedProof");
      }
    });
  });

  describe("settle_work_royalty", () => {
    it("transfers SOL lamports to work.authority via System Program CPI", async () => {
      const creator = Keypair.generate();
      const payer = Keypair.generate();

      const [creatorAirdrop, payerAirdrop] = await Promise.all([
        provider.connection.requestAirdrop(creator.publicKey, LAMPORTS_PER_SOL),
        provider.connection.requestAirdrop(payer.publicKey, LAMPORTS_PER_SOL),
      ]);
      await Promise.all([
        provider.connection.confirmTransaction(creatorAirdrop, "confirmed"),
        provider.connection.confirmTransaction(payerAirdrop, "confirmed"),
      ]);

      const royaltyHash = Buffer.from(blake3(new TextEncoder().encode("royalty-work-settlement")));
      const [workPda] = deriveWorkPda(royaltyHash, program.programId);

      await program.methods
        .anchorRecord(royaltyHash, "ipfs://bafy-royalty-work")
        .accounts({
          work: workPda,
          authority: creator.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .signers([creator])
        .rpc();

      const beforeBalance = await provider.connection.getBalance(creator.publicKey);
      const royaltyLamports = 50_000_000; // 0.05 SOL

      await program.methods
        .settleWorkRoyalty(new BN(royaltyLamports))
        .accounts({
          work: workPda,
          payer: payer.publicKey,
          recipient: creator.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .signers([payer])
        .rpc();

      const afterBalance = await provider.connection.getBalance(creator.publicKey);
      expect(afterBalance - beforeBalance).to.equal(royaltyLamports);
    });

    it("rejects zero royalty amount with InvalidRoyaltyAmount", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);

      try {
        await program.methods
          .settleWorkRoyalty(new BN(0))
          .accounts({
            work: workPda,
            payer: provider.wallet.publicKey,
            recipient: provider.wallet.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected settleWorkRoyalty to reject amount == 0");
      } catch (err) {
        expectAnchorErrorCode(err, "InvalidRoyaltyAmount");
      }
    });

    it("rejects unauthorized recipient that does not match work.authority with UnauthorizedRecipient", async () => {
      const [workPda] = deriveWorkPda(leaf1, program.programId);
      const attacker = Keypair.generate();

      try {
        await program.methods
          .settleWorkRoyalty(new BN(10_000))
          .accounts({
            work: workPda,
            payer: provider.wallet.publicKey,
            recipient: attacker.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected settleWorkRoyalty to reject unauthorized recipient");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedRecipient");
      }
    });
  });
});
