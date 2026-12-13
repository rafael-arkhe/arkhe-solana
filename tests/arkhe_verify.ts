import * as anchor from "@coral-xyz/anchor";
import { Keypair, LAMPORTS_PER_SOL, PublicKey, SystemProgram } from "@solana/web3.js";
import { blake3 } from "@noble/hashes/blake3";
import { expect } from "chai";

const BN = (
  anchor.BN ?? (anchor as unknown as { default: typeof anchor }).default.BN
) as typeof anchor.BN;
type BN = InstanceType<typeof anchor.BN>;

const MMR_ROOT_SEED = Buffer.from("mmr_root");
const WORK_SEED = Buffer.from("work");
const RECEIPT_SEED = Buffer.from("receipt");
const BPF_LOADER_UPGRADEABLE_PROGRAM_ID = new PublicKey(
  "BPFLoaderUpgradeab1e11111111111111111111111"
);

function deriveMmrRootPda(programId: PublicKey): [PublicKey, number] {
  return PublicKey.findProgramAddressSync([MMR_ROOT_SEED], programId);
}

function deriveWorkPda(recordHash: Uint8Array, programId: PublicKey): [PublicKey, number] {
  return PublicKey.findProgramAddressSync([WORK_SEED, Buffer.from(recordHash)], programId);
}

function deriveReceiptPda(
  recordHash: Uint8Array,
  settlementId: Uint8Array,
  programId: PublicKey
): [PublicKey, number] {
  return PublicKey.findProgramAddressSync(
    [RECEIPT_SEED, Buffer.from(recordHash), Buffer.from(settlementId)],
    programId
  );
}

function deriveProgramDataPda(programId: PublicKey): [PublicKey, number] {
  return PublicKey.findProgramAddressSync(
    [programId.toBuffer()],
    BPF_LOADER_UPGRADEABLE_PROGRAM_ID
  );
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

async function airdropSol(
  provider: anchor.AnchorProvider,
  pubkey: PublicKey,
  sol = 2
): Promise<void> {
  const sig = await provider.connection.requestAirdrop(pubkey, sol * LAMPORTS_PER_SOL);
  await provider.connection.confirmTransaction(sig, "confirmed");
}

describe("arkhe_verify", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.ArkheVerify as anchor.Program;
  const programAccounts = program.account as unknown as {
    mmrRootCheckpoint: {
      fetch(address: PublicKey): Promise<{
        authority: PublicKey;
        pendingAuthority: PublicKey;
        root: number[];
        leafCount: BN;
        updatedAtSlot: BN;
        bump: number;
      }>;
    };
    work: {
      fetch(address: PublicKey): Promise<{
        authority: PublicKey;
        recordHash: number[];
        metadataUri: string;
        anchoredAtSlot: BN;
        bump: number;
      }>;
    };
    royaltyReceipt: {
      fetch(address: PublicKey): Promise<{
        recordHash: number[];
        settlementId: number[];
        payer: PublicKey;
        recipient: PublicKey;
        amount: BN;
        settledAtSlot: BN;
        bump: number;
      }>;
    };
  };
  const [checkpointPda, checkpointBump] = deriveMmrRootPda(program.programId);
  const [programDataPda] = deriveProgramDataPda(program.programId);

  const zeroHash = Array.from(new Uint8Array(32));
  const workHash1 = blake3(new TextEncoder().encode("arkhe-work-1"));
  const workHash2 = blake3(new TextEncoder().encode("arkhe-work-2"));
  const unanchoredHash = blake3(new TextEncoder().encode("arkhe-work-unanchored"));

  describe("checkpoint initialization and two-step authority rotation", () => {
    it("rejects post_mmr_root before initialize_checkpoint is called", async () => {
      try {
        await program.methods
          .postMmrRoot(Array.from(new Uint8Array(32).fill(0x11)), new BN(1))
          .accounts({
            checkpoint: checkpointPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected post_mmr_root to fail on uninitialized checkpoint");
      } catch (err) {
        expectAnchorErrorCode(err, "AccountNotInitialized");
      }
    });

    it("rejects initialize_checkpoint from a non-upgrade-authority signer", async () => {
      const attacker = Keypair.generate();
      await airdropSol(provider, attacker.publicKey, 1);

      try {
        await program.methods
          .initializeCheckpoint()
          .accounts({
            checkpoint: checkpointPda,
            authority: attacker.publicKey,
            program: program.programId,
            programData: programDataPda,
            systemProgram: SystemProgram.programId,
          })
          .signers([attacker])
          .rpc();
        expect.fail("Expected initialize_checkpoint to reject non-upgrade-authority");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedUpgradeAuthority");
      }
    });

    it("initializes MmrRootCheckpoint for the program upgrade authority and enforces post_mmr_root guards", async () => {
      await program.methods
        .initializeCheckpoint()
        .accounts({
          checkpoint: checkpointPda,
          authority: provider.wallet.publicKey,
          program: program.programId,
          programData: programDataPda,
          systemProgram: SystemProgram.programId,
        })
        .rpc();

      const initialized = await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
      expect(initialized.authority.toBase58()).to.equal(provider.wallet.publicKey.toBase58());
      expect(initialized.pendingAuthority.toBase58()).to.equal(PublicKey.default.toBase58());
      expect(initialized.leafCount.toNumber()).to.equal(0);
      expect(initialized.bump).to.equal(checkpointBump);

      const rootV1 = Array.from(new Uint8Array(32).fill(0x11));
      await program.methods
        .postMmrRoot(rootV1, new BN(5))
        .accounts({
          checkpoint: checkpointPda,
          authority: provider.wallet.publicKey,
        })
        .rpc();

      const updated = await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
      expect(Array.from(updated.root)).to.deep.equal(rootV1);
      expect(updated.leafCount.toNumber()).to.equal(5);

      // Untrusted signer cannot post MMR root
      const attacker = Keypair.generate();
      await airdropSol(provider, attacker.publicKey, 1);
      try {
        await program.methods
          .postMmrRoot(Array.from(new Uint8Array(32).fill(0x99)), new BN(6))
          .accounts({
            checkpoint: checkpointPda,
            authority: attacker.publicKey,
          })
          .signers([attacker])
          .rpc();
        expect.fail("Expected post_mmr_root to reject unauthorized signer");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedRootAuthority");
      }

      // Leaf count regression rejected
      try {
        await program.methods
          .postMmrRoot(Array.from(new Uint8Array(32).fill(0x22)), new BN(4))
          .accounts({
            checkpoint: checkpointPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected post_mmr_root to reject non-monotonic leaf_count");
      } catch (err) {
        expectAnchorErrorCode(err, "NonMonotonicLeafCount");
      }
    });

    it("rotates checkpoint authority via propose_authority and accept_authority and revokes the previous key", async () => {
      const nextAuthority = Keypair.generate();
      const outsider = Keypair.generate();
      await Promise.all([
        airdropSol(provider, nextAuthority.publicKey, 1),
        airdropSol(provider, outsider.publicKey, 1),
      ]);

      // Outsider cannot propose rotation
      try {
        await program.methods
          .proposeAuthority(outsider.publicKey)
          .accounts({
            checkpoint: checkpointPda,
            authority: outsider.publicKey,
          })
          .signers([outsider])
          .rpc();
        expect.fail("Expected propose_authority to reject unauthorized signer");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedRootAuthority");
      }

      // Current authority proposes nextAuthority
      await program.methods
        .proposeAuthority(nextAuthority.publicKey)
        .accounts({
          checkpoint: checkpointPda,
          authority: provider.wallet.publicKey,
        })
        .rpc();

      const pendingState = await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
      expect(pendingState.authority.toBase58()).to.equal(provider.wallet.publicKey.toBase58());
      expect(pendingState.pendingAuthority.toBase58()).to.equal(nextAuthority.publicKey.toBase58());

      // Outsider cannot accept pending authority
      try {
        await program.methods
          .acceptAuthority()
          .accounts({
            checkpoint: checkpointPda,
            newAuthority: outsider.publicKey,
          })
          .signers([outsider])
          .rpc();
        expect.fail("Expected accept_authority to reject non-pending signer");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedPendingAuthority");
      }

      // nextAuthority confirms ownership
      await program.methods
        .acceptAuthority()
        .accounts({
          checkpoint: checkpointPda,
          newAuthority: nextAuthority.publicKey,
        })
        .signers([nextAuthority])
        .rpc();

      const rotatedState = await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
      expect(rotatedState.authority.toBase58()).to.equal(nextAuthority.publicKey.toBase58());
      expect(rotatedState.pendingAuthority.toBase58()).to.equal(PublicKey.default.toBase58());

      // Previous authority can no longer post MMR roots
      try {
        await program.methods
          .postMmrRoot(Array.from(new Uint8Array(32).fill(0x33)), new BN(6))
          .accounts({
            checkpoint: checkpointPda,
            authority: provider.wallet.publicKey,
          })
          .rpc();
        expect.fail("Expected previous authority to be rejected after rotation");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedRootAuthority");
      }

      // New authority can post MMR roots
      const rootV2 = Array.from(new Uint8Array(32).fill(0x44));
      await program.methods
        .postMmrRoot(rootV2, new BN(6))
        .accounts({
          checkpoint: checkpointPda,
          authority: nextAuthority.publicKey,
        })
        .signers([nextAuthority])
        .rpc();

      const postRotated = await programAccounts.mmrRootCheckpoint.fetch(checkpointPda);
      expect(Array.from(postRotated.root)).to.deep.equal(rootV2);
      expect(postRotated.leafCount.toNumber()).to.equal(6);
    });
  });

  describe("anchor_record", () => {
    it("anchors a 32-byte BLAKE3 work hash and metadata URI into a deterministic Work PDA", async () => {
      const metadataUri = "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi";
      const [workPda, expectedBump] = deriveWorkPda(workHash1, program.programId);

      await program.methods
        .anchorRecord(Array.from(workHash1), metadataUri)
        .accounts({
          work: workPda,
          authority: provider.wallet.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .rpc();

      const account = await programAccounts.work.fetch(workPda);
      expect(account.authority.toBase58()).to.equal(provider.wallet.publicKey.toBase58());
      expect(Buffer.from(account.recordHash)).to.deep.equal(Buffer.from(workHash1));
      expect(account.metadataUri).to.equal(metadataUri);
      expect(account.anchoredAtSlot.toNumber()).to.be.greaterThan(0);
      expect(account.bump).to.equal(expectedBump);
    });

    it("rejects zero record_hash, empty metadata_uri, and oversized metadata_uri", async () => {
      const [zeroWorkPda] = deriveWorkPda(new Uint8Array(32), program.programId);
      try {
        await program.methods
          .anchorRecord(zeroHash, "ipfs://valid-uri")
          .accounts({
            work: zeroWorkPda,
            authority: provider.wallet.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected anchor_record to reject zero record_hash");
      } catch (err) {
        expectAnchorErrorCode(err, "InvalidRecordHash");
      }

      const [workPda2] = deriveWorkPda(workHash2, program.programId);
      try {
        await program.methods
          .anchorRecord(Array.from(workHash2), "   ")
          .accounts({
            work: workPda2,
            authority: provider.wallet.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected anchor_record to reject empty metadata_uri");
      } catch (err) {
        expectAnchorErrorCode(err, "EmptyMetadataUri");
      }

      const oversizedUri = "https://arkhe.dev/" + "a".repeat(190);
      try {
        await program.methods
          .anchorRecord(Array.from(workHash2), oversizedUri)
          .accounts({
            work: workPda2,
            authority: provider.wallet.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected anchor_record to reject oversized metadata_uri");
      } catch (err) {
        expectAnchorErrorCode(err, "MetadataUriTooLong");
      }
    });
  });

  describe("settle_royalty", () => {
    it("rejects unanchored record_hash without transferring SOL", async () => {
      const recipient = Keypair.generate().publicKey;
      const settlementId = blake3(new TextEncoder().encode("settlement-unanchored"));
      const [unanchoredWorkPda] = deriveWorkPda(unanchoredHash, program.programId);
      const [receiptPda] = deriveReceiptPda(unanchoredHash, settlementId, program.programId);

      const before = await provider.connection.getBalance(recipient, "confirmed");
      try {
        await program.methods
          .settleRoyalty(Array.from(unanchoredHash), Array.from(settlementId), new BN(50_000_000))
          .accounts({
            work: unanchoredWorkPda,
            receipt: receiptPda,
            payer: provider.wallet.publicKey,
            recipient,
            systemProgram: SystemProgram.programId,
          })
          .rpc();
        expect.fail("Expected settle_royalty to reject unanchored work");
      } catch (err) {
        expectAnchorErrorCode(err, "AccountNotInitialized");
      }
      const after = await provider.connection.getBalance(recipient, "confirmed");
      expect(after).to.equal(before);
    });

    it("transfers SOL only to work.authority, records RoyaltyReceipt PDA, and blocks recipient mismatch and replay", async () => {
      const creator = Keypair.generate();
      const payer = Keypair.generate();
      const attacker = Keypair.generate();
      await Promise.all([
        airdropSol(provider, creator.publicKey, 1),
        airdropSol(provider, payer.publicKey, 2),
      ]);

      const royaltyHash = blake3(new TextEncoder().encode("royalty-work-settlement"));
      const [workPda] = deriveWorkPda(royaltyHash, program.programId);

      await program.methods
        .anchorRecord(Array.from(royaltyHash), "ipfs://bafy-royalty-work")
        .accounts({
          work: workPda,
          authority: creator.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .signers([creator])
        .rpc();

      const settlementId1 = blake3(new TextEncoder().encode("invoice-001"));
      const [receiptPda1, expectedReceiptBump] = deriveReceiptPda(
        royaltyHash,
        settlementId1,
        program.programId
      );
      const royaltyLamports = 50_000_000; // 0.05 SOL

      // Recipient mismatch must fail without transferring SOL
      const attackerBefore = await provider.connection.getBalance(attacker.publicKey, "confirmed");
      try {
        await program.methods
          .settleRoyalty(
            Array.from(royaltyHash),
            Array.from(settlementId1),
            new BN(royaltyLamports)
          )
          .accounts({
            work: workPda,
            receipt: receiptPda1,
            payer: payer.publicKey,
            recipient: attacker.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .signers([payer])
          .rpc();
        expect.fail("Expected settle_royalty to reject recipient != work.authority");
      } catch (err) {
        expectAnchorErrorCode(err, "UnauthorizedRecipient");
      }
      const attackerAfter = await provider.connection.getBalance(attacker.publicKey, "confirmed");
      expect(attackerAfter).to.equal(attackerBefore);

      // Valid settlement succeeds and creates RoyaltyReceipt PDA
      const creatorBefore = await provider.connection.getBalance(creator.publicKey, "confirmed");
      const settleSig1 = await program.methods
        .settleRoyalty(Array.from(royaltyHash), Array.from(settlementId1), new BN(royaltyLamports))
        .accounts({
          work: workPda,
          receipt: receiptPda1,
          payer: payer.publicKey,
          recipient: creator.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .signers([payer])
        .rpc({ commitment: "confirmed" });
      await provider.connection.confirmTransaction(settleSig1, "confirmed");

      const creatorAfter = await provider.connection.getBalance(creator.publicKey, "confirmed");
      expect(creatorAfter - creatorBefore).to.equal(royaltyLamports);

      const receipt = await programAccounts.royaltyReceipt.fetch(receiptPda1);
      expect(Buffer.from(receipt.recordHash)).to.deep.equal(Buffer.from(royaltyHash));
      expect(Buffer.from(receipt.settlementId)).to.deep.equal(Buffer.from(settlementId1));
      expect(receipt.payer.toBase58()).to.equal(payer.publicKey.toBase58());
      expect(receipt.recipient.toBase58()).to.equal(creator.publicKey.toBase58());
      expect(receipt.amount.toNumber()).to.equal(royaltyLamports);
      expect(receipt.bump).to.equal(expectedReceiptBump);

      // Replaying the same (record_hash, settlement_id) must fail without transferring SOL
      let replayed = true;
      try {
        await program.methods
          .settleRoyalty(
            Array.from(royaltyHash),
            Array.from(settlementId1),
            new BN(royaltyLamports)
          )
          .accounts({
            work: workPda,
            receipt: receiptPda1,
            payer: payer.publicKey,
            recipient: creator.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .signers([payer])
          .rpc();
        replayed = false;
      } catch {
        replayed = true;
      }
      expect(replayed).to.equal(true);
      const creatorAfterReplay = await provider.connection.getBalance(
        creator.publicKey,
        "confirmed"
      );
      expect(creatorAfterReplay).to.equal(creatorAfter);

      // A new distinct settlement_id for the same work succeeds
      const settlementId2 = blake3(new TextEncoder().encode("invoice-002"));
      const [receiptPda2] = deriveReceiptPda(royaltyHash, settlementId2, program.programId);
      const settleSig2 = await program.methods
        .settleRoyalty(Array.from(royaltyHash), Array.from(settlementId2), new BN(25_000_000))
        .accounts({
          work: workPda,
          receipt: receiptPda2,
          payer: payer.publicKey,
          recipient: creator.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .signers([payer])
        .rpc({ commitment: "confirmed" });
      await provider.connection.confirmTransaction(settleSig2, "confirmed");

      const creatorAfterSecond = await provider.connection.getBalance(
        creator.publicKey,
        "confirmed"
      );
      expect(creatorAfterSecond - creatorAfter).to.equal(25_000_000);
    });
  });
});
