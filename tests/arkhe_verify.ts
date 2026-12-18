import crypto from 'node:crypto';
import * as anchor from '@coral-xyz/anchor';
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
const ROYALTY_VOUCHER_DOMAIN_V2 = Buffer.from('ARKHE-ROYALTY-V2', 'utf8');
const ROYALTY_SETTLEMENT_MODE_DIRECT = 0x00;
const ROYALTY_SETTLEMENT_MODE_MMR = 0x01;
const ANCHOR_AUTH_DOMAIN = Buffer.concat([
  Buffer.from('ARKHE-ANCHOR-V1', 'utf8'),
  Buffer.from([0]),
]);
const ED25519_PKCS8_PREFIX = Buffer.from('302e020100300506032b657004220420', 'hex');

function encodeU64LE(value: bigint): Buffer {
  const buf = Buffer.alloc(8);
  buf.writeBigUInt64LE(value, 0);
  return buf;
}

function buildSettlementVoucherMessage(params: {
  programId: PublicKey;
  recordHash: Buffer;
  recipient: PublicKey;
  amount: bigint;
  settlementId: Buffer;
  expirySlot: bigint;
  settlementMode: number;
}): Buffer {
  return Buffer.concat([
    ROYALTY_VOUCHER_DOMAIN_V2,
    params.programId.toBuffer(),
    params.recordHash,
    params.recipient.toBuffer(),
    encodeU64LE(params.amount),
    params.settlementId,
    encodeU64LE(params.expirySlot),
    Buffer.from([params.settlementMode]),
  ]);
}

function buildAnchorAuthorizationMessage(params: {
  programId: PublicKey;
  recordHash: Buffer;
  authority: PublicKey;
  expirySlot: bigint;
}): Buffer {
  return Buffer.concat([
    ANCHOR_AUTH_DOMAIN,
    params.programId.toBuffer(),
    params.recordHash,
    params.authority.toBuffer(),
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

  it('anchors deterministic Work PDAs with checkpoint.authority Ed25519 authorization and rejects invalid inputs or duplicates', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);

    const recordHash = Buffer.alloc(32, 0xaa);
    const [workPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), recordHash],
      program.programId,
    );
    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    const makeAnchorAuthIx = (
      signer: Keypair,
      hash: Buffer,
      authorityPubkey: PublicKey,
      expiry: bigint,
    ) => {
      const msg = buildAnchorAuthorizationMessage({
        programId: program.programId,
        recordHash: hash,
        authority: authorityPubkey,
        expirySlot: expiry,
      });
      return Ed25519Program.createInstructionWithPublicKey({
        publicKey: signer.publicKey.toBytes(),
        message: msg,
        signature: signEd25519(signer, msg),
      });
    };

    // Rejects all-zero record_hash
    const zeroHash = Buffer.alloc(32, 0);
    const [zeroWorkPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), zeroHash],
      program.programId,
    );
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(zeroHash), metadataUri, new BN(validExpirySlot.toString()))
          .accounts({
            checkpoint: checkpointPda,
            work: zeroWorkPda,
            authority: creator.publicKey,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([
            makeAnchorAuthIx(rotatedAuthority, zeroHash, creator.publicKey, validExpirySlot),
          ])
          .signers([creator])
          .rpc(),
      'anchorRecord with all-zero record_hash',
    );

    // Rejects empty metadata_uri
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), '   ', new BN(validExpirySlot.toString()))
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            authority: creator.publicKey,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([
            makeAnchorAuthIx(rotatedAuthority, recordHash, creator.publicKey, validExpirySlot),
          ])
          .signers([creator])
          .rpc(),
      'anchorRecord with empty metadata_uri',
    );

    // Succeeds for valid record_hash, metadata_uri, and Ed25519 authorization from checkpoint.authority
    await program.methods
      .anchorRecord(
        Array.from(recordHash),
        `  ${metadataUri}  `,
        new BN(validExpirySlot.toString()),
      )
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        authority: creator.publicKey,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([
        makeAnchorAuthIx(rotatedAuthority, recordHash, creator.publicKey, validExpirySlot),
      ])
      .signers([creator])
      .rpc();

    const work = await accounts.work.fetch(workPda);
    expect(work.authority.toBase58()).to.equal(creator.publicKey.toBase58());
    expect(Array.from(work.recordHash)).to.deep.equal(Array.from(recordHash));
    expect(work.metadataUri).to.equal(metadataUri);

    // Rejects duplicate anchoring of the same record_hash
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), metadataUri, new BN(validExpirySlot.toString()))
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            authority: attacker.publicKey,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([
            makeAnchorAuthIx(rotatedAuthority, recordHash, attacker.publicKey, validExpirySlot),
          ])
          .signers([attacker])
          .rpc(),
      'duplicate anchorRecord for same record_hash',
    );
  });

  it('rejects front-run anchor_record without valid checkpoint.authority Ed25519 authorization', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);

    const recordHash = Buffer.alloc(32, 0xcc);
    const [workPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), recordHash],
      program.programId,
    );
    const metadataUri = 'ipfs://bafybeigarkhefrontrunprotectedwork';
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    // Legitimate authorization issued for `creator`
    const creatorAuthMsg = buildAnchorAuthorizationMessage({
      programId: program.programId,
      recordHash,
      authority: creator.publicKey,
      expirySlot: validExpirySlot,
    });
    const creatorAuthIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: creatorAuthMsg,
      signature: signEd25519(rotatedAuthority, creatorAuthMsg),
    });

    // 1. Front-runner without Ed25519 instruction is rejected
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), metadataUri, new BN(validExpirySlot.toString()))
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            authority: attacker.publicKey,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .signers([attacker])
          .rpc(),
      'front-run anchor_record without Ed25519 instruction',
    );

    // 2. Front-runner replaying creator's valid authorization with attacker wallet is rejected
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), metadataUri, new BN(validExpirySlot.toString()))
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            authority: attacker.publicKey,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([creatorAuthIx])
          .signers([attacker])
          .rpc(),
      'front-run anchor_record replaying creator authorization with attacker wallet',
    );

    // 3. Front-runner self-signing authorization for itself is rejected
    const attackerSelfMsg = buildAnchorAuthorizationMessage({
      programId: program.programId,
      recordHash,
      authority: attacker.publicKey,
      expirySlot: validExpirySlot,
    });
    const attackerSelfIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: attacker.publicKey.toBytes(),
      message: attackerSelfMsg,
      signature: signEd25519(attacker, attackerSelfMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .anchorRecord(Array.from(recordHash), metadataUri, new BN(validExpirySlot.toString()))
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            authority: attacker.publicKey,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([attackerSelfIx])
          .signers([attacker])
          .rpc(),
      'front-run anchor_record signed by unauthorized key',
    );

    // 4. Legitimate creator succeeds on the exact same global [b"work", record_hash] PDA
    await program.methods
      .anchorRecord(Array.from(recordHash), metadataUri, new BN(validExpirySlot.toString()))
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        authority: creator.publicKey,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([creatorAuthIx])
      .signers([creator])
      .rpc();

    const work = await accounts.work.fetch(workPda);
    expect(work.authority.toBase58()).to.equal(creator.publicKey.toBase58());
  });

  it('settles SOL royalty only for anchored Work PDAs with valid Ed25519 voucher, matching authority, and blocks replay', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);
    const recipient = creator.publicKey;
    const recordHash = Buffer.alloc(32, 0xab);
    const amountLamports = 100_000_000n; // 0.1 SOL
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    const deriveWorkPda = (hash: Buffer): PublicKey =>
      PublicKey.findProgramAddressSync([Buffer.from('work'), hash], program.programId)[0];

    const deriveReceiptPda = (settlementId: Buffer): PublicKey =>
      PublicKey.findProgramAddressSync(
        [Buffer.from('receipt'), settlementId],
        program.programId,
      )[0];

    const workPda = deriveWorkPda(recordHash);

    // 0. Unanchored work is rejected even with a valid Ed25519 voucher
    const unanchoredSettlementId = Buffer.alloc(32, 0x05);
    const unanchoredMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: unanchoredSettlementId,
      expirySlot: validExpirySlot,
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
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

    // Anchor the Work PDA to creator with Ed25519 authorization from checkpoint.authority
    const anchorAuthMsg = buildAnchorAuthorizationMessage({
      programId: program.programId,
      recordHash,
      authority: creator.publicKey,
      expirySlot: validExpirySlot,
    });
    const anchorAuthIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: anchorAuthMsg,
      signature: signEd25519(rotatedAuthority, anchorAuthMsg),
    });
    await program.methods
      .anchorRecord(
        Array.from(recordHash),
        'ipfs://bafybeigarkheworksettlement',
        new BN(validExpirySlot.toString()),
      )
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        authority: creator.publicKey,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([anchorAuthIx])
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
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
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
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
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
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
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
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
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
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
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

  it('rejects v2 voucher mode mismatch between settle_royalty and settle_royalty_with_mmr_proof', async () => {
    const creator = Keypair.generate();
    await airdrop(provider, creator.publicKey);
    const recipient = creator.publicKey;
    // Canonical 5-leaf AKG-MMR-v2 conformance vector (tests/vectors/akg_federated_conformance_v1.json)
    const mmrRoot = Buffer.from(
      'ee920177eec7fb7222df7ad4bfd2b7296ed9701d40d752a4353347ec723bee93',
      'hex',
    );
    const recordHash = Buffer.from(
      '4e72da1ba1c323826d500e3c935fd26029f01e6e3b250f2bcd3ef56e00289b2c',
      'hex',
    );
    const validMmrProof = {
      leafIndex: new BN(2),
      totalLeaves: new BN(5),
      siblings: [
        Array.from(
          Buffer.from('3759cff88a5531cd47ebd9fa8e0cdb3e662567186fa09744ac9001020e7e987d', 'hex'),
        ),
        Array.from(
          Buffer.from('97c1d540abddca22d7f7c6296dbb92d8245c959cd4ecb0e2536791f027eb9401', 'hex'),
        ),
      ],
      leftPeaks: [],
      rightPeaks: [
        Array.from(
          Buffer.from('12536b7e56c823b404f4d73e4aa68a1bbcf785d7148166def4cd58220ad4d743', 'hex'),
        ),
      ],
    };

    // Advance checkpoint to the 5-leaf conformance root so MMR proof verification passes on-chain
    await program.methods
      .postMmrRoot(Array.from(mmrRoot), new BN(5))
      .accounts({
        checkpoint: checkpointPda,
        authority: rotatedAuthority.publicKey,
      })
      .signers([rotatedAuthority])
      .rpc();

    const amountLamports = 50_000_000n;
    const currentSlot = BigInt(await provider.connection.getSlot('confirmed'));
    const validExpirySlot = currentSlot + 500n;

    const [workPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('work'), recordHash],
      program.programId,
    );

    const anchorAuthMsg = buildAnchorAuthorizationMessage({
      programId: program.programId,
      recordHash,
      authority: creator.publicKey,
      expirySlot: validExpirySlot,
    });
    const anchorAuthIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: anchorAuthMsg,
      signature: signEd25519(rotatedAuthority, anchorAuthMsg),
    });
    await program.methods
      .anchorRecord(
        Array.from(recordHash),
        'ipfs://bafybeigarkhemodemismatchwork',
        new BN(validExpirySlot.toString()),
      )
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        authority: creator.publicKey,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([anchorAuthIx])
      .signers([creator])
      .rpc();

    // 1. Voucher issued for MMR mode (0x01) MUST be rejected by direct settle_royalty (expects 0x00)
    const mmrModeSettlementId = Buffer.alloc(32, 0x61);
    const [mmrModeReceiptPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('receipt'), mmrModeSettlementId],
      program.programId,
    );
    const mmrModeMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: mmrModeSettlementId,
      expirySlot: validExpirySlot,
      settlementMode: ROYALTY_SETTLEMENT_MODE_MMR,
    });
    const mmrModeIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: mmrModeMsg,
      signature: signEd25519(rotatedAuthority, mmrModeMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(mmrModeSettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: mmrModeReceiptPda,
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([mmrModeIx])
          .rpc(),
      'MMR-mode (0x01) v2 voucher submitted to settle_royalty',
    );

    // 2. Legacy 160-byte ARKHE-ROYALTY-V1 voucher MUST be rejected by settle_royalty
    const legacySettlementId = Buffer.alloc(32, 0x62);
    const [legacyReceiptPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('receipt'), legacySettlementId],
      program.programId,
    );
    const legacyV1Msg = Buffer.concat([
      Buffer.from('ARKHE-ROYALTY-V1', 'utf8'),
      program.programId.toBuffer(),
      recordHash,
      recipient.toBuffer(),
      encodeU64LE(amountLamports),
      legacySettlementId,
      encodeU64LE(validExpirySlot),
    ]);
    const legacyV1Ix = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: legacyV1Msg,
      signature: signEd25519(rotatedAuthority, legacyV1Msg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyalty(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(legacySettlementId),
            new BN(validExpirySlot.toString()),
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: legacyReceiptPda,
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([legacyV1Ix])
          .rpc(),
      'legacy 160-byte ARKHE-ROYALTY-V1 voucher submitted to settle_royalty',
    );

    // 3. Direct-mode (0x00) v2 voucher MUST be rejected by settle_royalty_with_mmr_proof even with valid MMR proof
    const directModeSettlementId = Buffer.alloc(32, 0x63);
    const [directModeReceiptPda] = PublicKey.findProgramAddressSync(
      [Buffer.from('receipt'), directModeSettlementId],
      program.programId,
    );
    const directModeMsg = buildSettlementVoucherMessage({
      programId: program.programId,
      recordHash,
      recipient,
      amount: amountLamports,
      settlementId: directModeSettlementId,
      expirySlot: validExpirySlot,
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
    });
    const directModeIx = Ed25519Program.createInstructionWithPublicKey({
      publicKey: rotatedAuthority.publicKey.toBytes(),
      message: directModeMsg,
      signature: signEd25519(rotatedAuthority, directModeMsg),
    });
    await expectRejection(
      () =>
        program.methods
          .settleRoyaltyWithMmrProof(
            Array.from(recordHash),
            new BN(amountLamports.toString()),
            Array.from(directModeSettlementId),
            new BN(validExpirySlot.toString()),
            validMmrProof,
          )
          .accounts({
            checkpoint: checkpointPda,
            work: workPda,
            receipt: directModeReceiptPda,
            payer: provider.wallet.publicKey,
            recipient,
            instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
            systemProgram: SystemProgram.programId,
          })
          .preInstructions([directModeIx])
          .rpc(),
      'direct-mode (0x00) v2 voucher submitted to settle_royalty_with_mmr_proof',
    );

    // 4. The exact same MMR-mode (0x01) v2 voucher SUCCEEDS in settle_royalty_with_mmr_proof with valid MMR proof
    await program.methods
      .settleRoyaltyWithMmrProof(
        Array.from(recordHash),
        new BN(amountLamports.toString()),
        Array.from(mmrModeSettlementId),
        new BN(validExpirySlot.toString()),
        validMmrProof,
      )
      .accounts({
        checkpoint: checkpointPda,
        work: workPda,
        receipt: mmrModeReceiptPda,
        payer: provider.wallet.publicKey,
        recipient,
        instructionsSysvar: SYSVAR_INSTRUCTIONS_PUBKEY,
        systemProgram: SystemProgram.programId,
      })
      .preInstructions([mmrModeIx])
      .rpc();

    const mmrReceipt = await accounts.royaltyReceipt.fetch(mmrModeReceiptPda);
    expect(Array.from(mmrReceipt.settlementId)).to.deep.equal(Array.from(mmrModeSettlementId));
    expect(mmrReceipt.amount.toString()).to.equal(amountLamports.toString());
  });
});
