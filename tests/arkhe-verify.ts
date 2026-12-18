import crypto from 'node:crypto';
import * as anchor from '@coral-xyz/anchor';
import { blake3 } from '@noble/hashes/blake3';
import {
  Ed25519Program,
  Keypair,
  LAMPORTS_PER_SOL,
  PublicKey,
  SYSVAR_INSTRUCTIONS_PUBKEY,
  SystemProgram,
} from '@solana/web3.js';
import BN from 'bn.js';
import { expect } from 'chai';

const BPF_LOADER_UPGRADEABLE_ID = new PublicKey('BPFLoaderUpgradeab1e11111111111111111111111');
const ROYALTY_VOUCHER_DOMAIN = Buffer.from('ARKHE-ROYALTY-V1', 'utf8');
const ROYALTY_MMR_VOUCHER_DOMAIN = Buffer.from('ARKHE-ROY-MMR-V1', 'utf8');
const ED25519_PKCS8_PREFIX = Buffer.from('302e020100300506032b657004220420', 'hex');

function mmrLeafHash(leaf: Buffer): Buffer {
  return Buffer.from(blake3(Buffer.concat([Buffer.from([0x00]), leaf])));
}

function mmrNodeHash(left: Buffer, right: Buffer): Buffer {
  return Buffer.from(blake3(Buffer.concat([Buffer.from([0x01]), left, right])));
}

function encodeU64LE(value: bigint): Buffer {
  const buf = Buffer.alloc(8);
  buf.writeBigUInt64LE(value, 0);
  return buf;
}

function buildSettlementVoucherMessage(params: {
  domain?: Buffer;
  programId: PublicKey;
  recordHash: Buffer;
  recipient: PublicKey;
  amount: bigint;
  settlementId: Buffer;
  expirySlot: bigint;
}): Buffer {
  return Buffer.concat([
    params.domain ?? ROYALTY_VOUCHER_DOMAIN,
    params.programId.toBuffer(),
    params.recordHash,
    params.recipient.toBuffer(),
    encodeU64LE(params.amount),
    params.settlementId,
    encodeU64LE(params.expirySlot),
  ]);
}

function signEd25519(keypair: Keypair, message: Buffer): Buffer {
  const pkcs8Der = Buffer.concat([
    ED25519_PKCS8_PREFIX,
    Buffer.from(keypair.secretKey.slice(0, 32)),
  ]);
  const privateKey = crypto.createPrivateKey({
    key: pkcs8Der,
    format: 'der',
    type: 'pkcs8',
  });
  return crypto.sign(null, message, privateKey);
}

async function airdrop(provider: anchor.AnchorProvider, pubkey: PublicKey, sol = 2): Promise<void> {
  const sig = await provider.connection.requestAirdrop(pubkey, sol * LAMPORTS_PER_SOL);
  await provider.connection.confirmTransaction(sig, 'confirmed');
}

async function expectRejection(fn: () => Promise<unknown>, label: string): Promise<void> {
  let rejected = false;
  try {
    await fn();
  } catch {
    rejected = true;
  }
  expect(rejected, `expected rejection for: ${label}`).to.equal(true);
}

describe('arkhe_verify checkpoint authority and signed settlement vouchers', () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.ArkheVerify as anchor.Program<anchor.Idl>;
  const accounts = program.account as unknown as {
    mmrRootCheckpoint: {
      fetch(address: PublicKey): Promise<{
        authority: PublicKey;
        root: number[];
        leafCount: BN;
        updatedAtSlot: BN;
        bump: number;
        pendingAuthority: PublicKey;
        slhDsaRootCommitment: number[];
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
        settlementId: number[];
        recordHash: number[];
        payer: PublicKey;
        recipient: PublicKey;
        amount: BN;
        settledAtSlot: BN;
        bump: number;
      }>;
    };
  };
  const [checkpointPda] = PublicKey.findProgramAddressSync(
    [Buffer.from('mmr_root')],
    program.programId,
  );
  const [programDataPda] = PublicKey.findProgramAddressSync(
    [program.programId.toBuffer()],
    BPF_LOADER_UPGRADEABLE_ID,
  );

  const initialAuthority = Keypair.generate();
  const rotatedAuthority = Keypair.generate();
  const attacker = Keypair.generate();

  before(async () => {
    await Promise.all([
      airdrop(provider, initialAuthority.publicKey),
      airdrop(provider, rotatedAuthority.publicKey),
      airdrop(provider, attacker.publicKey),
    ]);
  });

  it('rejects postMmrRoot before checkpoint initialization and gates initializeCheckpoint on BPF upgrade authority', async () => {
    const rootV1 = Array.from(new Uint8Array(32).fill(0x11));

    // Uninitialized checkpoint must reject postMmrRoot
    await expectRejection(
      () =>
        program.methods
          .postMmrRoot(rootV1, new BN(1))
          .accounts({
            checkpoint: checkpointPda,
            authority: initialAuthority.publicKey,
          })
          .signers([initialAuthority])
          .rpc(),
      'postMmrRoot before initializeCheckpoint',
    );

    // Non-upgrade-authority wallet cannot initialize checkpoint
    await expectRejection(
      () =>
        program.methods
          .initializeCheckpoint(attacker.publicKey)
          .accounts({
            checkpoint: checkpointPda,
            upgradeAuthority: attacker.publicKey,
            program: program.programId,
            programData: programDataPda,
            systemProgram: SystemProgram.programId,
          })
          .signers([attacker])
          .rpc(),
      'initializeCheckpoint by non-upgrade-authority',
    );

    // BPF upgrade authority (deployer wallet) initializes checkpoint
    await program.methods
      .initializeCheckpoint(initialAuthority.publicKey)
      .accounts({
        checkpoint: checkpointPda,
        upgradeAuthority: provider.wallet.publicKey,
        program: program.programId,
        programData: programDataPda,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    const state = await accounts.mmrRootCheckpoint.fetch(checkpointPda);
    expect(state.authority.toBase58()).to.equal(initialAuthority.publicKey.toBase58());
    expect(state.pendingAuthority.toBase58()).to.equal(PublicKey.default.toBase58());
    expect(state.leafCount.toNumber()).to.equal(0);

    // Authorized signer can post monotonically advancing MMR roots
    await program.methods
      .postMmrRoot(rootV1, new BN(1))
      .accounts({
        checkpoint: checkpointPda,
        authority: initialAuthority.publicKey,
      })
      .signers([initialAuthority])
      .rpc();

    const updated = await accounts.mmrRootCheckpoint.fetch(checkpointPda);
    expect(Array.from(updated.root)).to.deep.equal(rootV1);
    expect(updated.leafCount.toNumber()).to.equal(1);

    // Unauthorized signer cannot update checkpoint
    await expectRejection(
      () =>
        program.methods
          .postMmrRoot(Array.from(new Uint8Array(32).fill(0x99)), new BN(2))
          .accounts({
            checkpoint: checkpointPda,
            authority: attacker.publicKey,
          })
          .signers([attacker])
          .rpc(),
      'postMmrRoot by unauthorized signer',
    );
  });

  it('supports two-step authority rotation via proposeAuthority and acceptAuthority', async () => {
    // Unauthorized caller cannot propose rotation
    await expectRejection(
      () =>
        program.methods
          .proposeAuthority(attacker.publicKey)
          .accounts({
            checkpoint: checkpointPda,
            authority: attacker.publicKey,
          })
          .signers([attacker])
          .rpc(),
      'proposeAuthority by non-authority',
    );

    // Current authority proposes rotatedAuthority
    await program.methods
      .proposeAuthority(rotatedAuthority.publicKey)
      .accounts({
        checkpoint: checkpointPda,
        authority: initialAuthority.publicKey,
      })
      .signers([initialAuthority])
      .rpc();

    let state = await accounts.mmrRootCheckpoint.fetch(checkpointPda);
    expect(state.pendingAuthority.toBase58()).to.equal(rotatedAuthority.publicKey.toBase58());

    // Wrong wallet cannot accept pending authority
    await expectRejection(
      () =>
        program.methods
          .acceptAuthority()
          .accounts({
            checkpoint: checkpointPda,
            newAuthority: attacker.publicKey,
          })
          .signers([attacker])
          .rpc(),
      'acceptAuthority by wrong signer',
    );

    // Proposed authority accepts ownership
    await program.methods
      .acceptAuthority()
      .accounts({
        checkpoint: checkpointPda,
        newAuthority: rotatedAuthority.publicKey,
      })
      .signers([rotatedAuthority])
      .rpc();

    state = await accounts.mmrRootCheckpoint.fetch(checkpointPda);
    expect(state.authority.toBase58()).to.equal(rotatedAuthority.publicKey.toBase58());
    expect(state.pendingAuthority.toBase58()).to.equal(PublicKey.default.toBase58());

    // Previous authority can no longer update MMR root
    await expectRejection(
      () =>
        program.methods
          .postMmrRoot(Array.from(new Uint8Array(32).fill(0x22)), new BN(2))
          .accounts({
            checkpoint: checkpointPda,
            authority: initialAuthority.publicKey,
          })
          .signers([initialAuthority])
          .rpc(),
      'postMmrRoot by revoked previous authority',
    );

    // New authority can update MMR root
    const rootV2 = Array.from(new Uint8Array(32).fill(0x22));
    await program.methods
      .postMmrRoot(rootV2, new BN(2))
      .accounts({
        checkpoint: checkpointPda,
        authority: rotatedAuthority.publicKey,
      })
      .signers([rotatedAuthority])
      .rpc();

    state = await accounts.mmrRootCheckpoint.fetch(checkpointPda);
    expect(Array.from(state.root)).to.deep.equal(rootV2);
    expect(state.leafCount.toNumber()).to.equal(2);
  });

  it('anchors deterministic Work PDAs and rejects invalid inputs or duplicates', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);

    const recordHash = Buffer.alloc(32, 0xaa);
    const [workPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), creator.publicKey.toBuffer(), recordHash],
      program.programId,
    );
    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';

    // Rejects all-zero record_hash
    const zeroHash = Buffer.alloc(32, 0);
    const [zeroWorkPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), creator.publicKey.toBuffer(), zeroHash],
      program.programId,
    );
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(zeroHash), metadataUri)
          .accounts({
            work: zeroWorkPda,
            authority: creator.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .signers([creator])
          .rpc(),
      'anchorRecord with all-zero record_hash',
    );

    // Rejects empty metadata_uri
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), '   ')
          .accounts({
            work: workPda,
            authority: creator.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .signers([creator])
          .rpc(),
      'anchorRecord with empty metadata_uri',
    );

    // Succeeds for valid record_hash and metadata_uri
    await program.methods
      .anchorRecord(Array.from(recordHash), `  ${metadataUri}  `)
      .accounts({
        work: workPda,
        authority: creator.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .signers([creator])
      .rpc();

    const work = await accounts.work.fetch(workPda);
    expect(work.authority.toBase58()).to.equal(creator.publicKey.toBase58());
    expect(Array.from(work.recordHash)).to.deep.equal(Array.from(recordHash));
    expect(work.metadataUri).to.equal(metadataUri);

    // Rejects duplicate anchoring of the same (authority, record_hash)
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), metadataUri)
          .accounts({
            work: workPda,
            authority: creator.publicKey,
            systemProgram: SystemProgram.programId,
          })
          .signers([creator])
          .rpc(),
      'duplicate anchorRecord for same authority and record_hash',
    );
  });

  it('settles SOL royalty only for anchored Work PDAs with valid Ed25519 voucher, matching authority, and blocks replay', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);
    const recipient = creator.publicKey;
    const recordHash = Buffer.alloc(32, 0xab);
    const amountLamports = 100_000_000n; // 0.1 SOL
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    const deriveWorkPda = (authority: PublicKey, hash: Buffer): PublicKey =>
      PublicKey.findProgramAddressSync(
        [Buffer.from('work'), authority.toBuffer(), hash],
        program.programId,
      )[0];

    const deriveReceiptPda = (settlementId: Buffer): PublicKey =>
      PublicKey.findProgramAddressSync(
        [Buffer.from('receipt'), settlementId],
        program.programId,
      )[0];

    const workPda = deriveWorkPda(creator.publicKey, recordHash);

    // 0. Unanchored work is rejected even with a valid Ed25519 voucher
    const unanchoredSettlementId = Buffer.alloc(32, 0x05);
    const unanchoredMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: unanchoredSettlementId,
      expirySlot: validExpirySlot,
    });
    const unanchoredIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: unanchoredMsg,
      signature: signEd25519(rotatedAuthority, unanchoredMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(unanchoredSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(unanchoredSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([unanchoredIx])
          .rpc(),
      'settleRoyalty for unanchored Work PDA',
    );

    // Anchor the Work PDA to creator
    await program.methods
      .anchorRecord(Array.from(recordHash), 'ipfs://bafybeigarkheworksettlement')
      .accounts({
        work: workPda,
        authority: creator.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .signers([creator])
      .rpc();

    // 0b. Recipient mismatch against work.authority is rejected even with a valid voucher
    const wrongRecipient = Keypair.generate().publicKey;
    const mismatchSettlementId = Buffer.alloc(32, 0x06);
    const mismatchMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient: wrongRecipient,
      amount: amountLamports,
      settlementId: mismatchSettlementId,
      expirySlot: validExpirySlot,
    });
    const mismatchIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: mismatchMsg,
      signature: signEd25519(rotatedAuthority, mismatchMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(mismatchSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(mismatchSettlementId),
            payer: provider.wallet.publicKey,
            recipient: wrongRecipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([mismatchIx])
          .rpc(),
      'settleRoyalty with recipient != work.authority',
    );

    // 1. Missing Ed25519 instruction is rejected
    const missingIxSettlementId = Buffer.alloc(32, 0x10);
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(missingIxSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(missingIxSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .rpc(),
      'settleRoyalty without preceding Ed25519 instruction',
    );

    // 2. Voucher signed by wrong authority (attacker / revoked authority) is rejected
    const wrongSignerSettlementId = Buffer.alloc(32, 0x20);
    const wrongSignerMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: wrongSignerSettlementId,
      expirySlot: validExpirySlot,
    });
    const wrongSignerIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: attacker.publicKey.toBytes(),
      message: wrongSignerMsg,
      signature: signEd25519(attacker, wrongSignerMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(wrongSignerSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(wrongSignerSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([wrongSignerIx])
          .rpc(),
      'settleRoyalty signed by unauthorized key',
    );

    // 3. Tampered amount relative to signed voucher is rejected
    const tamperedSettlementId = Buffer.alloc(32, 0x30);
    const tamperedMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: tamperedSettlementId,
      expirySlot: validExpirySlot,
    });
    const tamperedIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: tamperedMsg,
      signature: signEd25519(rotatedAuthority, tamperedMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN((amountLamports + 1n).toString()),
            Array.from(tamperedSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(tamperedSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([tamperedIx])
          .rpc(),
      'settleRoyalty with tampered amount',
    );

    // 4. Expired voucher (expiry_slot < current_slot) is rejected
    const expiredSettlementId = Buffer.alloc(32, 0x40);
    const expiredSlot = currentSlot > 0n ? currentSlot - 1n : 0n;
    const expiredMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: expiredSettlementId,
      expirySlot: expiredSlot,
    });
    const expiredIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: expiredMsg,
      signature: signEd25519(rotatedAuthority, expiredMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(expiredSettlementId),
            new BN(expiredSlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(expiredSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([expiredIx])
          .rpc(),
      'settleRoyalty with expired voucher',
    );

    // 5. Valid voucher signed by current rotatedAuthority succeeds and creates RoyaltyReceipt PDA
    const validSettlementId = Buffer.alloc(32, 0x50);
    const receiptPda = deriveReceiptPda(validSettlementId);
    const validMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: validSettlementId,
      expirySlot: validExpirySlot,
    });
    const validEd25519Ix = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: validMsg,
      signature: signEd25519(rotatedAuthority, validMsg),
    });

    const beforeBalance = await provider.connection.getBalance(recipient, 'confirmed');

    const sig = await program.methods
      .settleRoyalty(
        Array.from(recordHash),
        new BN(amountLamports.toString()),
        Array.from(validSettlementId),
        new BN(validExpirySlot.toString()),
      )
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        receipt: receiptPda,
        payer: provider.wallet.publicKey,
        recipient,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([validEd25519Ix])
      .rpc();

    await provider.connection.confirmTransaction(sig, 'confirmed');

    const afterBalance = await provider.connection.getBalance(recipient, 'confirmed');
    expect(afterBalance - beforeBalance).to.equal(Number(amountLamports));

    const receipt = await accounts.royaltyReceipt.fetch(receiptPda);
    expect(Array.from(receipt.settlementId)).to.deep.equal(Array.from(validSettlementId));
    expect(Array.from(receipt.recordHash)).to.deep.equal(Array.from(recordHash));
    expect(receipt.payer.toBase58()).to.equal(provider.wallet.publicKey.toBase58());
    expect(receipt.recipient.toBase58()).to.equal(recipient.toBase58());
    expect(receipt.amount.toString()).to.equal(amountLamports.toString());

    // 6. Replay of the same settlement_id is rejected by RoyaltyReceipt PDA init
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(validSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: receiptPda,
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([validEd25519Ix])
          .rpc(),
      'replay of duplicate settlement_id',
    );
  });

  it('rejects MMR voucher replayed into settle_royalty and direct voucher replayed into settle_royalty_with_mmr_proof', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);
    const recipient = creator.publicKey;
    const recordHash = Buffer.alloc(32, 0xc1);
    const siblingRawLeaf = Buffer.alloc(32, 0xc2);
    const amountLamports = 50_000_000n;
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    const [workPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), creator.publicKey.toBuffer(), recordHash],
      program.programId,
    );
    const deriveReceiptPda = (settlementId: Buffer): PublicKey =>
      PublicKey.findProgramAddressSync(
        [Buffer.from('receipt'), settlementId],
        program.programId,
      )[0];

    await program.methods
      .anchorRecord(Array.from(recordHash), 'ipfs://bafybeigarkhemmrvoucher')
      .accounts({
        work: workPda,
        authority: creator.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .signers([creator])
      .rpc();

    // Post a valid 2-leaf AKG-MMR-v2 root containing `recordHash` at index 0
    const leaf0 = mmrLeafHash(recordHash);
    const leaf1 = mmrLeafHash(siblingRawLeaf);
    const mmrRoot = mmrNodeHash(leaf0, leaf1);
    const currentCheckpoint = await accounts.mmrRootCheckpoint.fetch(checkpointPda);
    const totalLeaves = Math.max(2, currentCheckpoint.leafCount.toNumber());
    expect(totalLeaves).to.equal(2);

    await program.methods
      .postMmrRoot(Array.from(mmrRoot), new BN(2))
      .accounts({
        checkpoint: checkpointPda,
        authority: rotatedAuthority.publicKey,
      })
      .signers([rotatedAuthority])
      .rpc();

    const validProof = {
      leafIndex: new BN(0),
      totalLeaves: new BN(2),
      siblings: [Array.from(leaf1)],
      leftPeaks: [],
      rightPeaks: [],
    };

    // 1. MMR voucher (ARKHE-ROY-MMR-V1) MUST be rejected if replayed into settle_royalty
    const mmrSettlementId = Buffer.alloc(32, 0x61);
    const mmrVoucherMsg = buildSettlementVoucherMessage({
      domain: ROYALTY_MMR_VOUCHER_DOMAIN,
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: mmrSettlementId,
      expirySlot: validExpirySlot,
    });
    const mmrVoucherIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: mmrVoucherMsg,
      signature: signEd25519(rotatedAuthority, mmrVoucherMsg),
    });

    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(mmrSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(mmrSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([mmrVoucherIx])
          .rpc(),
      'MMR voucher replayed into settle_royalty',
    );

    // 2. Direct voucher (ARKHE-ROYALTY-V1) MUST be rejected if replayed into settle_royalty_with_mmr_proof
    const directSettlementId = Buffer.alloc(32, 0x62);
    const directVoucherMsg = buildSettlementVoucherMessage({
      domain: ROYALTY_VOUCHER_DOMAIN,
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: directSettlementId,
      expirySlot: validExpirySlot,
    });
    const directVoucherIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: directVoucherMsg,
      signature: signEd25519(rotatedAuthority, directVoucherMsg),
    });

    await expectRejection(
      () =>
        program.methods
          .settleRoyaltyWithMmrProof(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(directSettlementId),
            new BN(validExpirySlot.toString()),
            validProof,
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: deriveReceiptPda(directSettlementId),
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([directVoucherIx])
          .rpc(),
      'direct voucher replayed into settle_royalty_with_mmr_proof',
    );

    // 3. Matching MMR voucher (ARKHE-ROY-MMR-V1) succeeds in settle_royalty_with_mmr_proof
    await program.methods
      .settleRoyaltyWithMmrProof(
        Array.from(recordHash),
        new BN(amountLamports.toString()),
        Array.from(mmrSettlementId),
        new BN(validExpirySlot.toString()),
        validProof,
      )
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        receipt: deriveReceiptPda(mmrSettlementId),
        payer: provider.wallet.publicKey,
        recipient,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([mmrVoucherIx])
      .rpc();
  });

  it('prevents mempool front-running by isolating Work PDA per authority', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);
    const recordHash = Buffer.alloc(32, 0xd4);
    const amountLamports = 25_000_000n;
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    const [attackerWorkPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), attacker.publicKey.toBuffer(), recordHash],
      program.programId,
    );
    const [creatorWorkPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), creator.publicKey.toBuffer(), recordHash],
      program.programId,
    );
    expect(attackerWorkPda.toBase58()).to.not.equal(creatorWorkPda.toBase58());

    // Attacker observes mempool and front-runs anchor_record with the same recordHash
    await program.methods
      .anchorRecord(Array.from(recordHash), 'ipfs://bafybeigattackerfrontrun')
      .accounts({
        work: attackerWorkPda,
        authority: attacker.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .signers([attacker])
      .rpc();

    // Legitimate creator is NOT blocked and anchors their own isolated Work PDA
    await program.methods
      .anchorRecord(Array.from(recordHash), 'ipfs://bafybeigcreatorlegitimate')
      .accounts({
        work: creatorWorkPda,
        authority: creator.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .signers([creator])
      .rpc();

    const creatorWork = await accounts.work.fetch(creatorWorkPda);
    expect(creatorWork.authority.toBase58()).to.equal(creator.publicKey.toBase58());

    // Voucher issued for recipient == creator settles to creator without being hijacked by attacker
    const settlementId = Buffer.alloc(32, 0xd5);
    const [receiptPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('receipt'), settlementId],
      program.programId,
    );
    const creatorVoucherMsg = buildSettlementVoucherMessage({
      domain: ROYALTY_VOUCHER_DOMAIN,
      programId: program.programId,
      recordHash,
      recipient: creator.publicKey,
      amount: amountLamports,
      settlementId,
      expirySlot: validExpirySlot,
    });
    const creatorVoucherIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: creatorVoucherMsg,
      signature: signEd25519(rotatedAuthority, creatorVoucherMsg),
    });

    const beforeBalance = await provider.connection.getBalance(creator.publicKey, 'confirmed');
    await program.methods
      .settleRoyalty(
        Array.from(recordHash),
        new BN(amountLamports.toString()),
        Array.from(settlementId),
        new BN(validExpirySlot.toString()),
      )
      .accounts({
        checkpoint: checkpointPda,
        work: creatorWorkPda,
        receipt: receiptPda,
        payer: provider.wallet.publicKey,
        recipient: creator.publicKey,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([creatorVoucherIx])
      .rpc();

    const afterBalance = await provider.connection.getBalance(creator.publicKey, 'confirmed');
    expect(afterBalance - beforeBalance).to.equal(Number(amountLamports));
  });
});
