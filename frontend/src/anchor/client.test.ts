import { describe, expect, it, vi } from 'vitest';
import {
  Keypair,
  PublicKey,
  SystemProgram,
  type Connection,
  type ParsedTransactionWithMeta,
} from '@solana/web3.js';
import {
  MAX_METADATA_URI_BYTES,
  MAX_WORK_METADATA_URI_BYTES,
  buildAcceptAuthorityTx,
  buildAnchorRecordTx,
  buildInitializeCheckpointTx,
  buildPostMmrRootTx,
  buildProposeAuthorityTx,
  buildSettleRoyaltyTx,
  computeAnchorDiscriminator,
  decodeMmrRootCheckpointData,
  deriveMmrRootPda,
  deriveProgramDataPda,
  deriveRoyaltyReceiptPda,
  deriveWorkPda,
  encodeArkheMemoPayload,
  encodeMmrRootCheckpointData,
  extractAnchoredMemoFromParsedTx,
  fetchAnchoredMemoBySignature,
  fetchAnchoredMemoRecords,
  formatSolanaError,
  toSnakeCase,
} from './client';
import { DEFAULT_ARKHE_PROGRAM_ID, SPL_MEMO_PROGRAM_ID } from '../solana/config';

const TEST_PROGRAM_ID = new PublicKey(DEFAULT_ARKHE_PROGRAM_ID);

describe('arkhe_verify Anchor client & historical SPL Memo reader', () => {
  it('converts camelCase IDL names to snake_case discriminators', () => {
    expect(toSnakeCase('initializeCheckpoint')).toBe('initialize_checkpoint');
    expect(toSnakeCase('proposeAuthority')).toBe('propose_authority');
    expect(toSnakeCase('acceptAuthority')).toBe('accept_authority');
    expect(toSnakeCase('postMmrRoot')).toBe('post_mmr_root');
    expect(toSnakeCase('anchorRecord')).toBe('anchor_record');
    expect(toSnakeCase('settleRoyalty')).toBe('settle_royalty');
  });

  it('derives deterministic 8-byte Anchor discriminators', async () => {
    const disc = await computeAnchorDiscriminator('global', 'settle_royalty');
    expect(disc).toBeInstanceOf(Uint8Array);
    expect(disc.length).toBe(8);
  });

  it('builds anchorRecord transaction targeting deterministic Work PDA', async () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x42);
    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';
    const [expectedWorkPda, expectedBump] = deriveWorkPda(recordHash, TEST_PROGRAM_ID);

    const { transaction, workPda, bump } = await buildAnchorRecordTx({
      authority,
      recordHash,
      metadataUri,
      programId: TEST_PROGRAM_ID,
    });

    expect(workPda.equals(expectedWorkPda)).toBe(true);
    expect(bump).toBe(expectedBump);
    expect(transaction.instructions).toHaveLength(1);

    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(3);
    expect(ix.keys[0].pubkey.equals(expectedWorkPda)).toBe(true);
    expect(ix.keys[0].isWritable).toBe(true);
    expect(ix.keys[0].isSigner).toBe(false);
    expect(ix.keys[1].pubkey.equals(authority)).toBe(true);
    expect(ix.keys[1].isSigner).toBe(true);
    expect(ix.keys[1].isWritable).toBe(true);
    expect(ix.keys[2].pubkey.equals(SystemProgram.programId)).toBe(true);

    const expectedDisc = await computeAnchorDiscriminator('global', 'anchor_record');
    expect(new Uint8Array(ix.data.subarray(0, 8))).toEqual(expectedDisc);
    expect(ix.data.length).toBe(8 + 32 + 4 + new TextEncoder().encode(metadataUri).byteLength);

    await expect(
      buildAnchorRecordTx({
        authority,
        recordHash,
        metadataUri: `https://arkhe.example/${'a'.repeat(MAX_WORK_METADATA_URI_BYTES)}`,
        programId: TEST_PROGRAM_ID,
      })
    ).rejects.toThrow(/excede o limite/);
  });

  it('enforces metadata_uri byte bounds and rejects invalid memo inputs', () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x11);
    const oversizedUri = `https://arkhe.example/${'a'.repeat(MAX_METADATA_URI_BYTES)}`;

    expect(() =>
      encodeArkheMemoPayload({ authority, recordHash, metadataUri: oversizedUri })
    ).toThrow(/excede o limite/);

    expect(() =>
      encodeArkheMemoPayload({
        authority,
        recordHash: new Uint8Array(16).fill(1),
        metadataUri: 'ipfs://ok',
      })
    ).toThrow(/32 bytes/);

    expect(() =>
      encodeArkheMemoPayload({ authority, recordHash, metadataUri: 'ipfs://bad\u0000uri' })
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

    expect(extractAnchoredMemoFromParsedTx('sig-spoof', makeParsedTx(spoofedMemo, creator))).toBeNull();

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

  it('builds initializeCheckpoint, proposeAuthority, and acceptAuthority transactions', async () => {
    const authority = Keypair.generate().publicKey;
    const newAuthority = Keypair.generate().publicKey;
    const [expectedCheckpoint] = deriveMmrRootPda(TEST_PROGRAM_ID);
    const [expectedProgramData] = deriveProgramDataPda(TEST_PROGRAM_ID);

    const init = await buildInitializeCheckpointTx({
      authority,
      programId: TEST_PROGRAM_ID,
    });
    expect(init.checkpointPda.equals(expectedCheckpoint)).toBe(true);
    expect(init.programDataPda.equals(expectedProgramData)).toBe(true);
    const initIx = init.transaction.instructions[0];
    expect(initIx.keys).toHaveLength(5);
    expect(initIx.keys[2].pubkey.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(initIx.keys[3].pubkey.equals(expectedProgramData)).toBe(true);
    expect(initIx.keys[4].pubkey.equals(SystemProgram.programId)).toBe(true);
    expect(initIx.data.length).toBe(8);

    const propose = await buildProposeAuthorityTx({
      authority,
      newAuthority,
      programId: TEST_PROGRAM_ID,
    });
    const proposeIx = propose.transaction.instructions[0];
    expect(proposeIx.keys).toHaveLength(2);
    expect(proposeIx.data.length).toBe(40); // 8 disc + 32 pubkey

    const accept = await buildAcceptAuthorityTx({
      newAuthority,
      programId: TEST_PROGRAM_ID,
    });
    const acceptIx = accept.transaction.instructions[0];
    expect(acceptIx.keys).toHaveLength(2);
    expect(acceptIx.keys[1].pubkey.equals(newAuthority)).toBe(true);
    expect(acceptIx.keys[1].isSigner).toBe(true);
    expect(acceptIx.data.length).toBe(8);
  });

  it('round-trips MmrRootCheckpoint PDA encoding (with pendingAuthority) and builds postMmrRoot transaction', async () => {
    const authority = Keypair.generate().publicKey;
    const pendingAuthority = Keypair.generate().publicKey;
    const root = new Uint8Array(32).fill(0x77);
    const [pda, bump] = deriveMmrRootPda(TEST_PROGRAM_ID);

    const encoded = await encodeMmrRootCheckpointData({
      authority,
      pendingAuthority,
      root,
      leafCount: 12n,
      updatedAtSlot: 99_001n,
      bump,
    });
    expect(encoded.length).toBe(121);

    const decoded = decodeMmrRootCheckpointData(pda, encoded);
    expect(decoded.pda).toBe(pda.toBase58());
    expect(decoded.authority).toBe(authority.toBase58());
    expect(decoded.pendingAuthority).toBe(pendingAuthority.toBase58());
    expect(decoded.rootHex).toBe('77'.repeat(32));
    expect(decoded.leafCount).toBe(12n);
    expect(decoded.updatedAtSlot).toBe(99_001n);
    expect(decoded.bump).toBe(bump);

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

  it('builds guarded settleRoyalty transaction with Work and RoyaltyReceipt PDAs and rejects invalid inputs', async () => {
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);
    const settlementId = new Uint8Array(32).fill(0x99);
    const [expectedWorkPda] = deriveWorkPda(recordHash, TEST_PROGRAM_ID);
    const [expectedReceiptPda] = deriveRoyaltyReceiptPda(recordHash, settlementId, TEST_PROGRAM_ID);

    const { transaction, workPda, receiptPda } = await buildSettleRoyaltyTx({
      recordHash,
      settlementId,
      payer,
      recipient,
      amountLamports: 150_000_000n,
      programId: TEST_PROGRAM_ID,
    });

    expect(workPda.equals(expectedWorkPda)).toBe(true);
    expect(receiptPda.equals(expectedReceiptPda)).toBe(true);

    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(5);
    expect(ix.keys[0].pubkey.equals(expectedWorkPda)).toBe(true);
    expect(ix.keys[0].isWritable).toBe(false);
    expect(ix.keys[1].pubkey.equals(expectedReceiptPda)).toBe(true);
    expect(ix.keys[1].isWritable).toBe(true);
    expect(ix.keys[2].pubkey.equals(payer)).toBe(true);
    expect(ix.keys[2].isSigner).toBe(true);
    expect(ix.keys[3].pubkey.equals(recipient)).toBe(true);
    expect(ix.keys[3].isWritable).toBe(true);
    expect(ix.keys[4].pubkey.equals(SystemProgram.programId)).toBe(true);
    expect(ix.data.length).toBe(80); // 8 disc + 32 record_hash + 32 settlement_id + 8 u64

    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        settlementId,
        payer,
        recipient,
        amountLamports: 0n,
        programId: TEST_PROGRAM_ID,
      })
    ).rejects.toThrow(/maior que zero/);

    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        settlementId: new Uint8Array(32),
        payer,
        recipient,
        amountLamports: 100_000n,
        programId: TEST_PROGRAM_ID,
      })
    ).rejects.toThrow(/zeros/);
  });

  it('formats user rejection and RPC timeout errors clearly in pt-BR', () => {
    expect(formatSolanaError(new Error('User rejected the request'))).toContain('Assinatura cancelada');
    expect(formatSolanaError(new Error('Failed to fetch'))).toContain('Falha de comunicação');
  });
});
