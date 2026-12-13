import { describe, expect, it, vi } from 'vitest';
import {
  Keypair,
  PublicKey,
  SystemProgram,
  type Connection,
  type ParsedTransactionWithMeta,
} from '@solana/web3.js';
import {
  ARKHE_MEMO_VERSION,
  MAX_METADATA_URI_BYTES,
  MAX_SPL_MEMO_BYTES,
  buildAnchorRecordTx,
  buildPostMmrRootTx,
  buildSettleRoyaltyTx,
  computeAnchorDiscriminator,
  decodeMmrRootCheckpointData,
  deriveMmrRootPda,
  encodeArkheMemoPayload,
  encodeMmrRootCheckpointData,
  encodeSerializedInclusionProof,
  extractAnchoredMemoFromParsedTx,
  fetchAnchoredMemoBySignature,
  fetchAnchoredMemoRecords,
  formatSolanaError,
  parseArkheMemoPayload,
  parseInclusionProofInput,
  toSnakeCase,
} from './client';
import { DEFAULT_ARKHE_PROGRAM_ID, SPL_MEMO_PROGRAM_ID, bytesToHex } from '../solana/config';

const TEST_PROGRAM_ID = new PublicKey(DEFAULT_ARKHE_PROGRAM_ID);

describe('arkhe_verify SPL Memo & minimal Anchor client', () => {
  it('converts camelCase IDL names to snake_case discriminators', () => {
    expect(toSnakeCase('postMmrRoot')).toBe('post_mmr_root');
    expect(toSnakeCase('settleRoyalty')).toBe('settle_royalty');
  });

  it('derives deterministic 8-byte Anchor discriminators', async () => {
    const disc = await computeAnchorDiscriminator('global', 'settle_royalty');
    expect(disc).toBeInstanceOf(Uint8Array);
    expect(disc.length).toBe(8);
  });

  it('builds SPL Memo anchorRecord transaction without Work PDA rent', async () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x42);
    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';

    const { transaction, memoPayload, memoSerialized, memoBytes } = await buildAnchorRecordTx({
      authority,
      recordHash,
      metadataUri,
    });

    expect(transaction.instructions).toHaveLength(1);
    const ix = transaction.instructions[0];
    expect(ix.programId.equals(SPL_MEMO_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(1);
    expect(ix.keys[0].pubkey.equals(authority)).toBe(true);
    expect(ix.keys[0].isSigner).toBe(true);
    expect(memoBytes.byteLength).toBeLessThanOrEqual(MAX_SPL_MEMO_BYTES);
    expect(memoPayload).toEqual({
      v: ARKHE_MEMO_VERSION,
      record_hash: '42'.repeat(32),
      metadata_uri: metadataUri,
      authority: authority.toBase58(),
    });
    expect(parseArkheMemoPayload(memoSerialized)).toEqual(memoPayload);
  });

  it('enforces metadata_uri byte bounds and rejects invalid memo inputs', () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x11);
    const oversizedUri = `https://arkhe.example/${'a'.repeat(MAX_METADATA_URI_BYTES)}`;

    expect(() =>
      encodeArkheMemoPayload({ authority, recordHash, metadataUri: oversizedUri })
    ).toThrow(/excede o limite/);

    expect(() =>
      encodeArkheMemoPayload({ authority, recordHash: new Uint8Array(16).fill(1), metadataUri: 'ipfs://ok' })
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

    // Spoofed authority (not in signers) must be rejected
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

  it('round-trips MmrRootCheckpoint PDA encoding and builds postMmrRoot transaction', async () => {
    const authority = Keypair.generate().publicKey;
    const root = new Uint8Array(32).fill(0x77);
    const [pda, bump] = deriveMmrRootPda(TEST_PROGRAM_ID);

    const encoded = await encodeMmrRootCheckpointData({
      authority,
      root,
      leafCount: 12n,
      updatedAtSlot: 99_001n,
      bump,
    });
    expect(encoded.length).toBe(89);

    const decoded = decodeMmrRootCheckpointData(pda, encoded);
    expect(decoded.pda).toBe(pda.toBase58());
    expect(decoded.authority).toBe(authority.toBase58());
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
    expect(ix.keys).toHaveLength(3);
    expect(ix.data.length).toBe(48); // 8 disc + 32 root + 8 u64
  });

  it('builds minimal settleRoyalty transaction and rejects zero-amount transfers', async () => {
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);

    const { transaction } = await buildSettleRoyaltyTx({
      recordHash,
      payer,
      recipient,
      amountLamports: 150_000_000n,
      programId: TEST_PROGRAM_ID,
    });

    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(3);
    expect(ix.keys[0].pubkey.equals(payer)).toBe(true);
    expect(ix.keys[0].isSigner).toBe(true);
    expect(ix.keys[1].pubkey.equals(recipient)).toBe(true);
    expect(ix.keys[2].pubkey.equals(SystemProgram.programId)).toBe(true);
    expect(ix.data.length).toBe(48); // 8 disc + 32 record_hash + 8 u64

    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 0n,
        programId: TEST_PROGRAM_ID,
      })
    ).rejects.toThrow(/maior que zero/);
  });

  it('formats user rejection and RPC timeout errors clearly in pt-BR', () => {
    expect(formatSolanaError(new Error('User rejected the request'))).toContain('Assinatura cancelada');
    expect(formatSolanaError(new Error('Failed to fetch'))).toContain('Falha de comunicação');
  });

  it('encodes and parses valid AKG-MMR-v2 inclusion proofs in hex and JSON', () => {
    const root = new Uint8Array(32).fill(0x22);
    const encoded = encodeSerializedInclusionProof({
      expectedRoot: root,
      leafIndex: 0n,
      totalLeaves: 1n,
      hashes: [],
      directions: [],
    });
    expect(encoded.length).toBe(56);

    const parsedFromHex = parseInclusionProofInput(`0x${bytesToHex(encoded)}`);
    expect(parsedFromHex).toEqual(encoded);

    const parsedFromJson = parseInclusionProofInput(
      JSON.stringify({
        expected_root: bytesToHex(root),
        leaf_index: 0,
        total_leaves: 1,
        hashes: [],
        directions: [],
      })
    );
    expect(parsedFromJson).toEqual(encoded);
  });

  it('rejects empty, dummy, and malformed inclusion proof payloads', () => {
    expect(() => parseInclusionProofInput('')).toThrow();
    expect(() => parseInclusionProofInput('   ')).toThrow();
    expect(() => parseInclusionProofInput('0x00')).toThrow();
    expect(() => parseInclusionProofInput('not-valid-hex-or-json')).toThrow();
  });
});
