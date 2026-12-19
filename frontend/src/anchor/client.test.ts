import {
  type Connection,
  Ed25519Program,
  Keypair,
  type ParsedTransactionWithMeta,
  PublicKey,
  SYSVAR_INSTRUCTIONS_PUBKEY,
  SystemProgram,
} from '@solana/web3.js';
import { describe, expect, it, vi } from 'vitest';
import {
  DEFAULT_ARKHE_PROGRAM_ID,
  DEFAULT_DEVNET_RPC,
  getSolanaExplorerUrl,
  SOLANA_FAUCET_URL,
  SPL_MEMO_PROGRAM_ID,
  validateCustomRpcUrl as validateConfigCustomRpcUrl,
} from '../solana/config';
import { validateCustomRpcUrl } from '../solana/rpcPool';
import { IDL } from './arkhe_verify';
import {
  ANCHOR_AUTH_DOMAIN,
  ANCHOR_AUTH_MESSAGE_BYTES,
  ARKHE_MEMO_VERSION,
  assertSolanaTxPacketSize,
  buildAnchorAuthorizationMessage,
  buildAnchorRecordTx,
  buildPostMmrRootTx,
  buildSettlementVoucherMessage,
  buildSettleRoyaltyTx,
  buildSettleRoyaltyWithMmrProofTx,
  buildVerifyMmrInclusionTx,
  classifySolanaError,
  computeAnchorDiscriminator,
  decodeMmrInclusionProofHex,
  decodeMmrRootCheckpointData,
  deriveMmrRootPda,
  deriveRoyaltyReceiptPda,
  deriveWorkPda,
  encodeArkheMemoPayload,
  encodeMmrInclusionProofArgs,
  encodeMmrRootCheckpointData,
  extractAnchoredMemoFromParsedTx,
  fetchAnchoredMemoBySignature,
  fetchAnchoredMemoRecords,
  formatSolanaError,
  MAX_METADATA_URI_BYTES,
  MAX_MMR_PROOF_DEPTH,
  MAX_SETTLE_MMR_SINGLE_TX_HASHES,
  MAX_SPL_MEMO_BYTES,
  MAX_VERIFY_MMR_SINGLE_TX_HASHES,
  MAX_WORK_METADATA_URI_BYTES,
  MMR_ROOT_CHECKPOINT_BYTE_LEN,
  parseAnchorAuthorization,
  parseArkheMemoPayload,
  ROYALTY_SETTLEMENT_MODE_DIRECT,
  ROYALTY_SETTLEMENT_MODE_MMR,
  ROYALTY_VOUCHER_DOMAIN_V2,
  ROYALTY_VOUCHER_MESSAGE_BYTES,
  SOLANA_TX_PACKET_LIMIT_BYTES,
  toSnakeCase,
} from './client';

const TEST_PROGRAM_ID = new PublicKey(DEFAULT_ARKHE_PROGRAM_ID);

describe('arkhe_verify SPL Memo & minimal Anchor client', () => {
  it('converts camelCase IDL names to snake_case discriminators', () => {
    expect(toSnakeCase('initializeCheckpoint')).toBe('initialize_checkpoint');
    expect(toSnakeCase('proposeAuthority')).toBe('propose_authority');
    expect(toSnakeCase('acceptAuthority')).toBe('accept_authority');
    expect(toSnakeCase('postMmrRoot')).toBe('post_mmr_root');
    expect(toSnakeCase('setSlhDsaCommitment')).toBe('set_slh_dsa_commitment');
    expect(toSnakeCase('verifyMmrInclusion')).toBe('verify_mmr_inclusion');
    expect(toSnakeCase('anchorRecord')).toBe('anchor_record');
    expect(toSnakeCase('settleRoyalty')).toBe('settle_royalty');
    expect(toSnakeCase('settleRoyaltyWithMmrProof')).toBe('settle_royalty_with_mmr_proof');
  });

  it('declares all 12 instructions, MmrInclusionProofArgs, CompactStarkRotationProof, MMR/SLH-DSA events, and errors in IDL', () => {
    expect(IDL.instructions).toHaveLength(12);
    expect(IDL.instructions.map((ix) => ix.name)).toContain('setSlhDsaCommitment');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('proposeEmergencyVerifier');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('activateEmergencyVerifier');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('emergencyRotateAuthorityWithStark');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('verifyMmrInclusion');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('settleRoyaltyWithMmrProof');
    expect(IDL.types.map((t) => t.name)).toContain('MmrInclusionProofArgs');
    expect(IDL.types.map((t) => t.name)).toContain('CompactStarkRotationProof');
    expect(IDL.events.map((e) => e.name)).toContain('MmrInclusionVerifiedEvent');
    expect(IDL.events.map((e) => e.name)).toContain('SlhDsaCommitmentUpdatedEvent');
    expect(IDL.errors.find((e) => e.code === 6021)?.name).toBe('MmrProofDepthExceeded');
    expect(IDL.errors.find((e) => e.code === 6022)?.name).toBe('InvalidMmrProof');
    expect(IDL.errors.find((e) => e.code === 6028)?.name).toBe('InvalidSlhDsaCommitment');
    expect(IDL.errors.find((e) => e.code === 6029)?.name).toBe(
      'UnauthorizedSlhDsaCommitmentAuthority',
    );
  });

  it('derives deterministic 8-byte Anchor discriminators', async () => {
    const disc = await computeAnchorDiscriminator('global', 'settle_royalty');
    expect(disc).toBeInstanceOf(Uint8Array);
    expect(disc.length).toBe(8);
  });

  it('builds anchorRecord transaction with preceding Ed25519 ARKHE-ANCHOR-V1 authorization and deterministic Work PDA', async () => {
    const checkpointAuthority = Keypair.generate().publicKey;
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x42);
    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';
    const expirySlot = 888_000n;
    const signature = new Uint8Array(64).fill(0x77);
    const [expectedCheckpointPda] = deriveMmrRootPda(TEST_PROGRAM_ID);
    const [expectedWorkPda] = deriveWorkPda(recordHash, TEST_PROGRAM_ID);

    const expectedAuthMsg = buildAnchorAuthorizationMessage({
      programId: TEST_PROGRAM_ID,
      recordHash,
      authority,
      expirySlot,
    });
    expect(expectedAuthMsg.length).toBe(ANCHOR_AUTH_MESSAGE_BYTES);
    expect(new TextDecoder().decode(expectedAuthMsg.slice(0, 15))).toBe(ANCHOR_AUTH_DOMAIN);
    expect(expectedAuthMsg[15]).toBe(0);

    const {
      transaction,
      checkpointPda,
      workPda,
      authorizationMessage,
      memoPayload,
      memoSerialized,
      memoBytes,
    } = await buildAnchorRecordTx({
      authority,
      recordHash,
      metadataUri,
      authorization: {
        authority: checkpointAuthority,
        expirySlot,
        signature,
      },
      programId: TEST_PROGRAM_ID,
    });

    expect(checkpointPda.equals(expectedCheckpointPda)).toBe(true);
    expect(workPda.equals(expectedWorkPda)).toBe(true);
    expect(authorizationMessage).toEqual(expectedAuthMsg);
    expect(transaction.instructions).toHaveLength(2);

    const ed25519Ix = transaction.instructions[0];
    expect(ed25519Ix.programId.equals(Ed25519Program.programId)).toBe(true);
    expect(ed25519Ix.keys).toHaveLength(0);
    expect(ed25519Ix.data[0]).toBe(1);

    const ix = transaction.instructions[1];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(5);
    expect(ix.keys[0].pubkey.equals(expectedCheckpointPda)).toBe(true);
    expect(ix.keys[0].isWritable).toBe(false);
    expect(ix.keys[1].pubkey.equals(expectedWorkPda)).toBe(true);
    expect(ix.keys[1].isWritable).toBe(true);
    expect(ix.keys[2].pubkey.equals(authority)).toBe(true);
    expect(ix.keys[2].isSigner).toBe(true);
    expect(ix.keys[2].isWritable).toBe(true);
    expect(ix.keys[3].pubkey.equals(SYSVAR_INSTRUCTIONS_PUBKEY)).toBe(true);
    expect(ix.keys[4].pubkey.equals(SystemProgram.programId)).toBe(true);
    // 8-byte discriminator + 32-byte record_hash + 4-byte u32 len + UTF-8 metadata_uri bytes + 8-byte expiry_slot
    expect(ix.data.length).toBe(8 + 32 + 4 + new TextEncoder().encode(metadataUri).byteLength + 8);
    expect(memoBytes.byteLength).toBeLessThanOrEqual(MAX_SPL_MEMO_BYTES);
    expect(memoPayload).toEqual({
      v: ARKHE_MEMO_VERSION,
      record_hash: '42'.repeat(32),
      metadata_uri: metadataUri,
      authority: authority.toBase58(),
    });
    expect(parseArkheMemoPayload(memoSerialized)).toEqual(memoPayload);

    // Rejects metadataUri > 200 UTF-8 bytes
    await expect(
      buildAnchorRecordTx({
        authority,
        recordHash,
        metadataUri: `ipfs://${'a'.repeat(MAX_WORK_METADATA_URI_BYTES)}`,
        authorization: {
          authority: checkpointAuthority,
          expirySlot,
          signature,
        },
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/200 bytes/);
  });

  it('enforces metadata_uri byte bounds and rejects invalid memo inputs', () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x11);
    const oversizedUri = `https://arkhe.example/${'a'.repeat(MAX_METADATA_URI_BYTES)}`;

    expect(() =>
      encodeArkheMemoPayload({
        authority,
        recordHash,
        metadataUri: oversizedUri,
      }),
    ).toThrow(/excede o limite/);

    expect(() =>
      encodeArkheMemoPayload({
        authority,
        recordHash: new Uint8Array(16).fill(1),
        metadataUri: 'ipfs://ok',
      }),
    ).toThrow(/32 bytes/);

    expect(() =>
      encodeArkheMemoPayload({
        authority,
        recordHash,
        metadataUri: 'ipfs://bad\u0000uri',
      }),
    ).toThrow(/caracteres de controle/);
  });

  it('reads anchored SPL Memo records by signature and creator wallet while rejecting spoofed authority', async () => {
    const creator = Keypair.generate().publicKey;
    const spoofed = Keypair.generate().publicKey;
    const validMemo = encodeArkheMemoPayload({
      authority: creator,
      recordHash: new Uint8Array(32).fill(0xab),
      metadataUri: 'https://arkhe.example/c2pa/1.json',
    }).serialized;
    const spoofedMemo = encodeArkheMemoPayload({
      authority: spoofed,
      recordHash: new Uint8Array(32).fill(0xcd),
      metadataUri: 'https://arkhe.example/c2pa/spoof.json',
    }).serialized;

    const makeParsedTx = (memo: string, signer: PublicKey): ParsedTransactionWithMeta =>
      ({
        slot: 12345,
        blockTime: 1700000000,
        meta: { err: null, logMessages: [] },
        transaction: {
          signatures: ['sig'],
          message: {
            accountKeys: [{ pubkey: signer, signer: true, writable: true }],
            recentBlockhash: '11111111111111111111111111111111',
            instructions: [
              {
                program: 'spl-memo',
                programId: SPL_MEMO_PROGRAM_ID,
                parsed: memo,
              },
            ],
          },
        },
      }) as unknown as ParsedTransactionWithMeta;

    // Spoofed authority (not in signers) must be rejected
    expect(
      extractAnchoredMemoFromParsedTx('sig-spoof', makeParsedTx(spoofedMemo, creator)),
    ).toBeNull();

    const mockConnection = {
      getParsedTransaction: vi.fn().mockResolvedValue(makeParsedTx(validMemo, creator)),
      getSignaturesForAddress: vi.fn().mockResolvedValue([
        { signature: 'sig-valid', err: null },
        { signature: 'sig-spoof', err: null },
      ]),
      getParsedTransactions: vi
        .fn()
        .mockResolvedValue([makeParsedTx(validMemo, creator), makeParsedTx(spoofedMemo, creator)]),
    } as unknown as Connection;

    const single = await fetchAnchoredMemoBySignature(mockConnection, 'sig-valid');
    expect(single).not.toBeNull();
    expect(single?.recordHashHex).toBe('ab'.repeat(32));
    expect(single?.authority).toBe(creator.toBase58());

    const list = await fetchAnchoredMemoRecords(mockConnection, creator);
    expect(list).toHaveLength(1);
    expect(list[0].signature).toBe('sig-valid');
  });

  it('decodes and encodes 747-byte MmrRootCheckpoint with slhDsaRootCommitment, rootHistory, and verifier timelock fields in IDL', async () => {
    const authority = Keypair.generate().publicKey;
    const pendingAuthority = Keypair.generate().publicKey;
    const emergencyVerifierProgram = Keypair.generate().publicKey;
    const pendingVerifierProgram = Keypair.generate().publicKey;
    const root = new Uint8Array(32).fill(0x77);
    const slhDsaRootCommitment = new Uint8Array(32).fill(0xab);
    const [pda, bump] = deriveMmrRootPda(TEST_PROGRAM_ID);

    expect(MMR_ROOT_CHECKPOINT_BYTE_LEN).toBe(747);

    const checkpointAccountIdl = IDL.accounts.find((a) => a.name === 'MmrRootCheckpoint');
    const checkpointFieldNames = checkpointAccountIdl?.type.fields.map((f) => f.name) ?? [];
    expect(checkpointFieldNames).toContain('slhDsaRootCommitment');
    expect(checkpointFieldNames).toContain('rootHistory');
    expect(checkpointFieldNames).toContain('emergencyRotationEpoch');
    expect(checkpointFieldNames).toContain('emergencyVerifierProgram');
    expect(checkpointFieldNames).toContain('pendingVerifierProgram');
    expect(checkpointFieldNames).toContain('verifierActivationSlot');
    const setSlhIx = IDL.instructions.find((ix) => ix.name === 'setSlhDsaCommitment');
    expect(setSlhIx).toBeDefined();
    expect(setSlhIx?.args).toEqual([{ name: 'commitment', type: { array: ['u8', 32] } }]);
    expect(IDL.instructions.map((ix) => ix.name)).toContain('proposeEmergencyVerifier');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('activateEmergencyVerifier');
    expect(IDL.instructions.map((ix) => ix.name)).toContain('emergencyRotateAuthorityWithStark');
    expect(IDL.events.map((e) => e.name)).toContain('SlhDsaCommitmentUpdatedEvent');
    expect(IDL.events.map((e) => e.name)).toContain('EmergencyVerifierProposedEvent');
    expect(IDL.events.map((e) => e.name)).toContain('EmergencyVerifierActivatedEvent');
    expect(IDL.errors.find((e) => e.code === 6028)?.name).toBe('InvalidSlhDsaCommitment');
    expect(IDL.errors.find((e) => e.code === 6029)?.name).toBe(
      'UnauthorizedSlhDsaCommitmentAuthority',
    );

    const encoded = await encodeMmrRootCheckpointData({
      authority,
      root,
      leafCount: 12n,
      updatedAtSlot: 99_001n,
      bump,
      pendingAuthority,
      slhDsaRootCommitment,
      emergencyRotationEpoch: 2n,
      emergencyVerifierProgram,
      pendingVerifierProgram,
      verifierActivationSlot: 315_001n,
    });
    expect(encoded.length).toBe(747);

    // Truncated 153-byte legacy buffer must be rejected
    expect(() => decodeMmrRootCheckpointData(pda, encoded.slice(0, 153))).toThrow(/truncados/);

    const decoded = decodeMmrRootCheckpointData(pda, encoded);
    expect(decoded.pda).toBe(pda.toBase58());
    expect(decoded.authority).toBe(authority.toBase58());
    expect(decoded.rootHex).toBe('77'.repeat(32));
    expect(decoded.leafCount).toBe(12n);
    expect(decoded.updatedAtSlot).toBe(99_001n);
    expect(decoded.rootHistoryLen).toBe(1);
    expect(decoded.rootHistoryHex).toEqual(['77'.repeat(32)]);
    expect(decoded.bump).toBe(bump);
    expect(decoded.pendingAuthority).toBe(pendingAuthority.toBase58());
    expect(decoded.slhDsaRootCommitment).toEqual(slhDsaRootCommitment);
    expect(decoded.slhDsaRootCommitmentHex).toBe('ab'.repeat(32));
    expect(decoded.emergencyRotationEpoch).toBe(2n);
    expect(decoded.emergencyVerifierProgram).toBe(emergencyVerifierProgram.toBase58());
    expect(decoded.pendingVerifierProgram).toBe(pendingVerifierProgram.toBase58());
    expect(decoded.verifierActivationSlot).toBe(315_001n);

    const { transaction, checkpointPda } = await buildPostMmrRootTx({
      authority,
      root,
      leafCount: 12n,
      programId: TEST_PROGRAM_ID,
    });
    expect(checkpointPda.equals(pda)).toBe(true);
    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(2);
    expect(ix.keys[0].pubkey.equals(pda)).toBe(true);
    expect(ix.keys[0].isWritable).toBe(true);
    expect(ix.keys[1].pubkey.equals(authority)).toBe(true);
    expect(ix.keys[1].isSigner).toBe(true);
    expect(ix.data.length).toBe(48); // 8 disc + 32 root + 8 u64
  });

  it('builds canonical 161-byte v2 voucher message with settlementMode and two-instruction settleRoyalty transaction', async () => {
    const authority = Keypair.generate().publicKey;
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);
    const settlementId = new Uint8Array(32).fill(0x88);
    const signature = new Uint8Array(64).fill(0x99);
    const amountLamports = 150_000_000n;
    const expirySlot = 500_000n;

    const expectedMsg = buildSettlementVoucherMessage({
      programId: TEST_PROGRAM_ID,
      recordHash,
      recipient,
      amountLamports,
      settlementId,
      expirySlot,
      settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
    });
    expect(expectedMsg.length).toBe(ROYALTY_VOUCHER_MESSAGE_BYTES);
    expect(expectedMsg.length).toBe(161);
    expect(new TextDecoder().decode(expectedMsg.slice(0, 16))).toBe(ROYALTY_VOUCHER_DOMAIN_V2);
    expect(expectedMsg[160]).toBe(ROYALTY_SETTLEMENT_MODE_DIRECT);

    const mmrModeMsg = buildSettlementVoucherMessage({
      programId: TEST_PROGRAM_ID,
      recordHash,
      recipient,
      amountLamports,
      settlementId,
      expirySlot,
      settlementMode: ROYALTY_SETTLEMENT_MODE_MMR,
    });
    expect(mmrModeMsg.length).toBe(161);
    expect(mmrModeMsg[160]).toBe(ROYALTY_SETTLEMENT_MODE_MMR);
    expect(mmrModeMsg).not.toEqual(expectedMsg);

    const [expectedCheckpoint] = deriveMmrRootPda(TEST_PROGRAM_ID);
    const [expectedWork] = deriveWorkPda(recordHash, TEST_PROGRAM_ID);
    const [expectedReceipt] = deriveRoyaltyReceiptPda(settlementId, TEST_PROGRAM_ID);

    const { transaction, checkpointPda, workPda, receiptPda, voucherMessage } =
      await buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports,
        voucher: {
          authority,
          settlementId,
          expirySlot,
          signature,
        },
        programId: TEST_PROGRAM_ID,
      });

    expect(checkpointPda.equals(expectedCheckpoint)).toBe(true);
    expect(workPda.equals(expectedWork)).toBe(true);
    expect(receiptPda.equals(expectedReceipt)).toBe(true);
    expect(voucherMessage).toEqual(expectedMsg);

    expect(transaction.instructions).toHaveLength(2);

    // Instruction 0: native Ed25519SigVerify precompile with inline offsets
    const ed25519Ix = transaction.instructions[0];
    expect(ed25519Ix.programId.equals(Ed25519Program.programId)).toBe(true);
    expect(ed25519Ix.keys).toHaveLength(0);
    expect(ed25519Ix.data[0]).toBe(1); // num_signatures
    expect(ed25519Ix.data[1]).toBe(0); // padding

    // Instruction 1: arkhe_verify::settle_royalty with 7 accounts and 88-byte payload
    const settleIx = transaction.instructions[1];
    expect(settleIx.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(settleIx.keys).toHaveLength(7);
    expect(settleIx.keys[0].pubkey.equals(expectedCheckpoint)).toBe(true);
    expect(settleIx.keys[0].isWritable).toBe(false);
    expect(settleIx.keys[1].pubkey.equals(expectedWork)).toBe(true);
    expect(settleIx.keys[1].isWritable).toBe(false);
    expect(settleIx.keys[2].pubkey.equals(expectedReceipt)).toBe(true);
    expect(settleIx.keys[2].isWritable).toBe(true);
    expect(settleIx.keys[3].pubkey.equals(payer)).toBe(true);
    expect(settleIx.keys[3].isSigner).toBe(true);
    expect(settleIx.keys[4].pubkey.equals(recipient)).toBe(true);
    expect(settleIx.keys[4].isWritable).toBe(true);
    expect(settleIx.keys[5].pubkey.equals(SYSVAR_INSTRUCTIONS_PUBKEY)).toBe(true);
    expect(settleIx.keys[6].pubkey.equals(SystemProgram.programId)).toBe(true);
    expect(settleIx.data.length).toBe(88); // 8 disc + 32 record_hash + 8 amount + 32 settlement_id + 8 expiry_slot

    // Zero-amount rejected
    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 0n,
        voucher: { authority, settlementId, expirySlot, signature },
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/maior que zero/);

    // Invalid signature length rejected
    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports,
        voucher: {
          authority,
          settlementId,
          expirySlot,
          signature: new Uint8Array(32).fill(1),
        },
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/64 bytes/);

    // Zero settlementId rejected
    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports,
        voucher: {
          authority,
          settlementId: new Uint8Array(32),
          expirySlot,
          signature,
        },
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/apenas por zeros/);
  });

  it('builds verifyMmrInclusion and settleRoyaltyWithMmrProof transactions with exact discriminators, accounts, and Borsh encoding', async () => {
    const authority = Keypair.generate().publicKey;
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);
    const settlementId = new Uint8Array(32).fill(0x88);
    const signature = new Uint8Array(64).fill(0x99);
    const amountLamports = 250_000_000n;
    const expirySlot = 750_000n;
    const sibling = new Uint8Array(32).fill(0x11);
    const leftPeak = new Uint8Array(32).fill(0x22);
    const rightPeak = new Uint8Array(32).fill(0x33);

    const proof = {
      leafIndex: 2n,
      totalLeaves: 7n,
      siblings: [sibling],
      leftPeaks: [leftPeak],
      rightPeaks: [rightPeak],
    };

    const encodedProof = encodeMmrInclusionProofArgs(proof);
    // 8 (leaf_index) + 8 (total_leaves) + (4 + 32) + (4 + 32) + (4 + 32) = 124 bytes
    expect(encodedProof.length).toBe(124);
    const view = new DataView(
      encodedProof.buffer,
      encodedProof.byteOffset,
      encodedProof.byteLength,
    );
    expect(view.getBigUint64(0, true)).toBe(2n);
    expect(view.getBigUint64(8, true)).toBe(7n);
    expect(view.getUint32(16, true)).toBe(1);
    expect(encodedProof.slice(20, 52)).toEqual(sibling);
    expect(view.getUint32(52, true)).toBe(1);
    expect(encodedProof.slice(56, 88)).toEqual(leftPeak);
    expect(view.getUint32(88, true)).toBe(1);
    expect(encodedProof.slice(92, 124)).toEqual(rightPeak);

    const [expectedCheckpoint] = deriveMmrRootPda(TEST_PROGRAM_ID);
    const [expectedWork] = deriveWorkPda(recordHash, TEST_PROGRAM_ID);
    const [expectedReceipt] = deriveRoyaltyReceiptPda(settlementId, TEST_PROGRAM_ID);

    const expectedVerifyDisc = await computeAnchorDiscriminator('global', 'verify_mmr_inclusion');
    const { transaction: verifyTx, checkpointPda: verifyCheckpoint } =
      await buildVerifyMmrInclusionTx({
        leaf: recordHash,
        proof,
        programId: TEST_PROGRAM_ID,
      });
    expect(verifyCheckpoint.equals(expectedCheckpoint)).toBe(true);
    expect(verifyTx.instructions).toHaveLength(1);
    const verifyIx = verifyTx.instructions[0];
    expect(verifyIx.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(verifyIx.keys).toHaveLength(1);
    expect(verifyIx.keys[0].pubkey.equals(expectedCheckpoint)).toBe(true);
    expect(verifyIx.keys[0].isWritable).toBe(false);
    expect(verifyIx.keys[0].isSigner).toBe(false);
    expect(new Uint8Array(verifyIx.data.subarray(0, 8))).toEqual(expectedVerifyDisc);
    expect(new Uint8Array(verifyIx.data.subarray(8, 40))).toEqual(recordHash);
    expect(new Uint8Array(verifyIx.data.subarray(40))).toEqual(encodedProof);

    const expectedSettleDisc = await computeAnchorDiscriminator(
      'global',
      'settle_royalty_with_mmr_proof',
    );
    const {
      transaction: settleTx,
      checkpointPda,
      workPda,
      receiptPda,
      voucherMessage: mmrVoucherMessage,
    } = await buildSettleRoyaltyWithMmrProofTx({
      recordHash,
      payer,
      recipient,
      amountLamports,
      voucher: { authority, settlementId, expirySlot, signature },
      proof,
      programId: TEST_PROGRAM_ID,
    });
    expect(checkpointPda.equals(expectedCheckpoint)).toBe(true);
    expect(workPda.equals(expectedWork)).toBe(true);
    expect(receiptPda.equals(expectedReceipt)).toBe(true);
    expect(mmrVoucherMessage.length).toBe(161);
    expect(mmrVoucherMessage[160]).toBe(ROYALTY_SETTLEMENT_MODE_MMR);
    expect(settleTx.instructions).toHaveLength(2);
    expect(settleTx.instructions[0].programId.equals(Ed25519Program.programId)).toBe(true);

    const settleIx = settleTx.instructions[1];
    expect(settleIx.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(settleIx.keys).toHaveLength(7);
    expect(settleIx.keys[0].pubkey.equals(expectedCheckpoint)).toBe(true);
    expect(settleIx.keys[1].pubkey.equals(expectedWork)).toBe(true);
    expect(settleIx.keys[2].pubkey.equals(expectedReceipt)).toBe(true);
    expect(settleIx.keys[2].isWritable).toBe(true);
    expect(settleIx.keys[3].pubkey.equals(payer)).toBe(true);
    expect(settleIx.keys[3].isSigner).toBe(true);
    expect(settleIx.keys[4].pubkey.equals(recipient)).toBe(true);
    expect(settleIx.keys[4].isWritable).toBe(true);
    expect(settleIx.keys[5].pubkey.equals(SYSVAR_INSTRUCTIONS_PUBKEY)).toBe(true);
    expect(settleIx.keys[6].pubkey.equals(SystemProgram.programId)).toBe(true);
    expect(new Uint8Array(settleIx.data.subarray(0, 8))).toEqual(expectedSettleDisc);
    // 88-byte base settle payload + 124-byte proof = 212 bytes
    expect(settleIx.data.length).toBe(88 + encodedProof.length);
    expect(new Uint8Array(settleIx.data.subarray(88))).toEqual(encodedProof);

    // Proof depth exceeding MAX_MMR_PROOF_DEPTH is rejected
    await expect(
      buildVerifyMmrInclusionTx({
        leaf: recordHash,
        proof: {
          ...proof,
          siblings: Array.from({ length: MAX_MMR_PROOF_DEPTH + 1 }, () => sibling),
        },
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/excede o limite/);
  });

  it('enforces MAX_SETTLE_MMR_SINGLE_TX_HASHES = 13 with 161-byte v2 voucher under 1232 bytes', async () => {
    const authority = Keypair.generate().publicKey;
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);
    const settlementId = new Uint8Array(32).fill(0x88);
    const signature = new Uint8Array(64).fill(0x99);
    const amountLamports = 250_000_000n;
    const expirySlot = 750_000n;
    const hash32 = new Uint8Array(32).fill(0x11);

    expect(MAX_VERIFY_MMR_SINGLE_TX_HASHES).toBe(30);
    expect(MAX_SETTLE_MMR_SINGLE_TX_HASHES).toBe(13);

    const makeProof = (hashCount: number) => ({
      leafIndex: 0n,
      totalLeaves: 1n << 31n,
      siblings: Array.from({ length: hashCount }, () => hash32),
      leftPeaks: [] as Uint8Array[],
      rightPeaks: [] as Uint8Array[],
    });

    // Combined hashes > MAX_VERIFY_MMR_SINGLE_TX_HASHES rejected even when siblings and peaks < 32 individually
    expect(() =>
      encodeMmrInclusionProofArgs({
        leafIndex: 0n,
        totalLeaves: 1n << 31n,
        siblings: Array.from({ length: 16 }, () => hash32),
        leftPeaks: Array.from({ length: MAX_VERIFY_MMR_SINGLE_TX_HASHES - 15 }, () => hash32),
        rightPeaks: [],
      }),
    ).toThrow(/excedendo o limite combinado de 30 hashes/);

    // verifyMmrInclusion: 30 hashes fits in 1231 bytes (<= 1232); 31 hashes is rejected
    const { transaction: verifyTx30 } = await buildVerifyMmrInclusionTx({
      leaf: recordHash,
      proof: makeProof(MAX_VERIFY_MMR_SINGLE_TX_HASHES),
      programId: TEST_PROGRAM_ID,
    });
    const verify30Bytes = assertSolanaTxPacketSize(verifyTx30, {
      context: 'verifyMmrInclusion',
    });
    expect(verify30Bytes).toBe(1231);
    expect(verify30Bytes).toBeLessThanOrEqual(SOLANA_TX_PACKET_LIMIT_BYTES);

    await expect(
      buildVerifyMmrInclusionTx({
        leaf: recordHash,
        proof: makeProof(MAX_VERIFY_MMR_SINGLE_TX_HASHES + 1),
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/1232 bytes/);

    // settleRoyaltyWithMmrProof with 161-byte v2 voucher (distinct payer & recipient):
    // 13 hashes fits in 1210 bytes (<= 1232); 14 hashes is rejected by MAX_SETTLE_MMR_SINGLE_TX_HASHES = 13
    const { transaction: settleTx13, voucherMessage } = await buildSettleRoyaltyWithMmrProofTx({
      recordHash,
      payer,
      recipient,
      amountLamports,
      voucher: { authority, settlementId, expirySlot, signature },
      proof: makeProof(MAX_SETTLE_MMR_SINGLE_TX_HASHES),
      programId: TEST_PROGRAM_ID,
    });
    expect(voucherMessage.length).toBe(161);
    const settle13Bytes = assertSolanaTxPacketSize(settleTx13, {
      context: 'settleRoyaltyWithMmrProof',
      fallbackFeePayer: payer,
    });
    expect(settle13Bytes).toBe(1210);
    expect(settle13Bytes).toBeLessThanOrEqual(SOLANA_TX_PACKET_LIMIT_BYTES);

    for (const hashCount of [
      MAX_SETTLE_MMR_SINGLE_TX_HASHES + 1,
      MAX_SETTLE_MMR_SINGLE_TX_HASHES + 2,
    ]) {
      await expect(
        buildSettleRoyaltyWithMmrProofTx({
          recordHash,
          payer,
          recipient,
          amountLamports,
          voucher: { authority, settlementId, expirySlot, signature },
          proof: makeProof(hashCount),
          programId: TEST_PROGRAM_ID,
        }),
      ).rejects.toThrow(/13 hashes.*1232 bytes.*verifyMmrInclusion.*settleRoyalty/);
    }
  });

  it('formats user rejection and RPC timeout errors clearly in pt-BR', () => {
    expect(formatSolanaError(new Error('User rejected the request'))).toContain(
      'Assinatura cancelada',
    );
    expect(formatSolanaError(new Error('Failed to fetch'))).toContain('Falha de comunicação');
  });

  it('parses and validates ARKHE-ANCHOR-V1 pre-authorizations from JSON and base64', () => {
    const checkpointAuthority = Keypair.generate().publicKey;
    const otherAuthority = Keypair.generate().publicKey;
    const sigBytes = new Uint8Array(64).fill(0xab);
    const sigHex = 'ab'.repeat(64);
    const sigBase64 = Buffer.from(sigBytes).toString('base64');

    const jsonPayload = JSON.stringify({
      domain: ANCHOR_AUTH_DOMAIN,
      authority: checkpointAuthority.toBase58(),
      expiry: 900_000,
      signature: sigHex,
    });
    const parsedJson = parseAnchorAuthorization(jsonPayload, {
      expectedCheckpointAuthority: checkpointAuthority.toBase58(),
      currentSlot: 899_000,
    });
    expect(parsedJson.ok).toBe(true);
    if (parsedJson.ok) {
      expect(parsedJson.domain).toBe(ANCHOR_AUTH_DOMAIN);
      expect(parsedJson.authorization.authority.equals(checkpointAuthority)).toBe(true);
      expect(parsedJson.authorization.expirySlot).toBe(900_000n);
      expect(parsedJson.authorization.signature).toEqual(sigBytes);
    }

    const base64Payload = Buffer.from(
      JSON.stringify({
        checkpoint_authority: checkpointAuthority.toBase58(),
        expiry_slot: '910000',
        signature: sigBase64,
      }),
      'utf8',
    ).toString('base64');
    const parsedBase64 = parseAnchorAuthorization(base64Payload, {
      expectedCheckpointAuthority: checkpointAuthority.toBase58(),
      currentSlot: 900_000,
    });
    expect(parsedBase64.ok).toBe(true);
    if (parsedBase64.ok) {
      expect(parsedBase64.authorization.expirySlot).toBe(910_000n);
      expect(parsedBase64.authorization.signature).toEqual(sigBytes);
    }

    const mismatch = parseAnchorAuthorization(jsonPayload, {
      expectedCheckpointAuthority: otherAuthority.toBase58(),
      currentSlot: 899_000,
    });
    expect(mismatch.ok).toBe(false);
    if (!mismatch.ok) {
      expect(mismatch.error).toMatch(/checkpoint\.authority/i);
    }

    const expired = parseAnchorAuthorization(jsonPayload, {
      expectedCheckpointAuthority: checkpointAuthority.toBase58(),
      currentSlot: 900_001,
    });
    expect(expired.ok).toBe(false);
    if (!expired.ok) {
      expect(expired.error).toMatch(/expirada/i);
    }

    const wrongDomain = parseAnchorAuthorization(
      JSON.stringify({
        domain: 'WRONG-DOMAIN',
        authority: checkpointAuthority.toBase58(),
        expiry: 900_000,
        signature: sigHex,
      }),
    );
    expect(wrongDomain.ok).toBe(false);
  });

  it('decodes Borsh-serialized MmrInclusionProofArgs hex and rejects malformed proofs', () => {
    const proof = {
      leafIndex: 2n,
      totalLeaves: 7n,
      siblings: [new Uint8Array(32).fill(0x11)],
      leftPeaks: [new Uint8Array(32).fill(0x22)],
      rightPeaks: [new Uint8Array(32).fill(0x33)],
    };
    const encoded = encodeMmrInclusionProofArgs(proof, MAX_SETTLE_MMR_SINGLE_TX_HASHES);
    const proofHex = Buffer.from(encoded).toString('hex');

    const decoded = decodeMmrInclusionProofHex(proofHex);
    expect(decoded.leafIndex).toBe(2n);
    expect(decoded.totalLeaves).toBe(7n);
    expect(decoded.siblings).toEqual(proof.siblings);
    expect(decoded.leftPeaks).toEqual(proof.leftPeaks);
    expect(decoded.rightPeaks).toEqual(proof.rightPeaks);

    expect(() => decodeMmrInclusionProofHex('not-hex')).toThrow(/hexadecimal inválido/i);
    expect(() => decodeMmrInclusionProofHex('aa'.repeat(10))).toThrow(/truncada/i);
    expect(() => decodeMmrInclusionProofHex(`${proofHex}00`)).toThrow(/bytes extras/i);
  });

  it('classifies HTTP 429 and insufficient-funds errors into structured recovery categories', () => {
    const rateLimited = classifySolanaError(new Error('429 Too Many Requests'));
    expect(rateLimited.category).toBe('rate_limited');
    expect(rateLimited.recoveryAction).toBe('failover_rpc');
    expect(rateLimited.onboardingStep).toBe(1);
    expect(formatSolanaError(new Error('429 Too Many Requests'))).toContain('429');

    const insufficient = classifySolanaError(
      new Error('Attempt to debit an account but found no record of a prior credit'),
    );
    expect(insufficient.category).toBe('insufficient_funds');
    expect(insufficient.recoveryAction).toBe('open_faucet');
    expect(insufficient.onboardingStep).toBe(3);

    const unreachable = classifySolanaError(new Error('RPC request timed out'));
    expect(unreachable.category).toBe('rpc_unreachable');
    expect(unreachable.recoveryAction).toBe('failover_rpc');
    expect(unreachable.onboardingStep).toBe(1);

    const rejected = classifySolanaError(new Error('User rejected the request'));
    expect(rejected.category).toBe('user_rejected');
    expect(rejected.recoveryAction).toBe('none');

    // Explorer URL emits ?cluster=custom&customUrl=... whenever endpoint differs from default Devnet
    expect(getSolanaExplorerUrl('tx', 'sig123', 'devnet', DEFAULT_DEVNET_RPC)).toBe(
      'https://explorer.solana.com/tx/sig123?cluster=devnet',
    );
    const customRpc = 'https://devnet.helius-rpc.com/?api-key=demo';
    expect(getSolanaExplorerUrl('tx', 'sig123', 'devnet', customRpc)).toBe(
      `https://explorer.solana.com/tx/sig123?cluster=custom&customUrl=${encodeURIComponent(customRpc)}`,
    );

    // Custom RPC URL validation accepts HTTPS / localhost and rejects insecure remote HTTP
    expect(validateCustomRpcUrl('https://devnet.example.org/')).toEqual({
      valid: true,
      normalizedUrl: 'https://devnet.example.org',
    });
    expect(validateCustomRpcUrl('http://127.0.0.1:8899').valid).toBe(true);
    expect(validateCustomRpcUrl('http://rpc.insecure.example').valid).toBe(false);
    expect(validateCustomRpcUrl('javascript:alert(1)').valid).toBe(false);
  });

  it('formats HTTP 429 rate-limit and insufficient-funds errors with recovery guidance in pt-BR', () => {
    const rateLimitMessage = formatSolanaError(
      new Error('429 Too Many Requests: Public Devnet RPC limit reached'),
    );
    expect(rateLimitMessage).toContain('HTTP 429');
    expect(rateLimitMessage).toContain('RPC Personalizado');
    expect(rateLimitMessage).toContain(SOLANA_FAUCET_URL);

    const insufficientMessage = formatSolanaError(
      new Error('Attempt to debit an account but found no record of a prior credit'),
    );
    expect(insufficientMessage).toContain('Saldo insuficiente em SOL');
    expect(insufficientMessage).toContain('Solicitar 1 SOL');
    expect(insufficientMessage).toContain(SOLANA_FAUCET_URL);

    expect(validateConfigCustomRpcUrl('https://devnet.helius-rpc.com/?api-key=demo')).toEqual({
      valid: true,
      normalizedUrl: 'https://devnet.helius-rpc.com/?api-key=demo',
    });
    expect(validateConfigCustomRpcUrl('http://127.0.0.1:8899').valid).toBe(true);
    expect(validateConfigCustomRpcUrl('http://localhost:8899').valid).toBe(true);
    expect(validateConfigCustomRpcUrl('javascript:alert(1)').valid).toBe(false);
    expect(validateConfigCustomRpcUrl('data:text/plain,rpc').valid).toBe(false);
    expect(validateConfigCustomRpcUrl('http://remote-rpc.example.com').valid).toBe(false);

    expect(
      getSolanaExplorerUrl('tx', '5xTestSignature', 'custom', 'https://rpc.arkhe.example'),
    ).toBe(
      'https://explorer.solana.com/tx/5xTestSignature?cluster=custom&customUrl=https%3A%2F%2Frpc.arkhe.example',
    );
  });
});
