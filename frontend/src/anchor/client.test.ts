import {
  type Connection,
  Keypair,
  type ParsedTransactionWithMeta,
  PublicKey,
  SystemProgram,
} from '@solana/web3.js';
import { describe, expect, it, vi } from 'vitest';
import {
  DEFAULT_ARKHE_PROGRAM_ID,
  DEFAULT_DEVNET_RPC,
  getSolanaExplorerUrl,
  SPL_MEMO_PROGRAM_ID,
} from '../solana/config';
import { validateCustomRpcUrl } from '../solana/rpcPool';
import {
  ARKHE_MEMO_VERSION,
  assertSolanaTxPacketSize,
  buildAnchorRecordTx,
  buildPostMmrRootTx,
  buildSettleRoyaltyTx,
  classifySolanaError,
  computeAnchorDiscriminator,
  decodeMmrRootCheckpointData,
  deriveMmrRootPda,
  deriveRoyaltyReceiptPda,
  encodeArkheMemoPayload,
  encodeMmrRootCheckpointData,
  encodeSerializedInclusionProof,
  extractAnchoredMemoFromParsedTx,
  fetchAnchoredMemoBySignature,
  fetchAnchoredMemoRecords,
  formatSolanaError,
  MAX_METADATA_URI_BYTES,
  MAX_MMR_SINGLE_TX_HASHES,
  MAX_SPL_MEMO_BYTES,
  MMR_ROOT_CHECKPOINT_SIZE,
  parseArkheMemoPayload,
  SOLANA_TX_PACKET_LIMIT_BYTES,
  toSnakeCase,
} from './client';

const TEST_PROGRAM_ID = new PublicKey(DEFAULT_ARKHE_PROGRAM_ID);

describe('arkhe_verify SPL Memo & Anchor client', () => {
  it('converts camelCase IDL names to snake_case discriminators', () => {
    expect(toSnakeCase('initializeCheckpoint')).toBe('initialize_checkpoint');
    expect(toSnakeCase('proposeAuthority')).toBe('propose_authority');
    expect(toSnakeCase('acceptAuthority')).toBe('accept_authority');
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

  it('round-trips 635-byte MmrRootCheckpoint ring buffer encoding and builds postMmrRoot transaction', async () => {
    const authority = Keypair.generate().publicKey;
    const pendingAuthority = Keypair.generate().publicKey;
    const root1 = new Uint8Array(32).fill(0x77);
    const root2 = new Uint8Array(32).fill(0x88);
    const [pda, bump] = deriveMmrRootPda(TEST_PROGRAM_ID);

    const encoded = await encodeMmrRootCheckpointData({
      authority,
      pendingAuthority,
      root: root2,
      leafCount: 12n,
      updatedAtSlot: 99_001n,
      rootHistory: [root1, root2],
      rootHistoryIndex: 2,
      rootHistoryLen: 2,
      bump,
    });
    expect(encoded.length).toBe(MMR_ROOT_CHECKPOINT_SIZE);

    const decoded = decodeMmrRootCheckpointData(pda, encoded);
    expect(decoded.pda).toBe(pda.toBase58());
    expect(decoded.authority).toBe(authority.toBase58());
    expect(decoded.pendingAuthority).toBe(pendingAuthority.toBase58());
    expect(decoded.rootHex).toBe('88'.repeat(32));
    expect(decoded.leafCount).toBe(12n);
    expect(decoded.updatedAtSlot).toBe(99_001n);
    expect(decoded.rootHistoryLen).toBe(2);
    expect(decoded.rootHistoryIndex).toBe(2);
    expect(decoded.rootHistoryHex).toEqual(['77'.repeat(32), '88'.repeat(32)]);
    expect(decoded.bump).toBe(bump);

    const { transaction, checkpointPda } = await buildPostMmrRootTx({
      authority,
      root: root2,
      leafCount: 12n,
      programId: TEST_PROGRAM_ID,
    });
    expect(checkpointPda.equals(pda)).toBe(true);
    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(2);
    expect(ix.keys[0].pubkey.equals(pda)).toBe(true);
    expect(ix.keys[1].pubkey.equals(authority)).toBe(true);
    expect(ix.data.length).toBe(48); // 8 disc + 32 root + 8 u64
  });

  it('builds settleRoyalty transaction with checkpoint, receipt PDA, and inclusion proof within 1232-byte budget', async () => {
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);
    const settlementId = new Uint8Array(32).fill(0x66);
    const [expectedCheckpoint] = deriveMmrRootPda(TEST_PROGRAM_ID);
    const [expectedReceipt] = deriveRoyaltyReceiptPda(recordHash, settlementId, TEST_PROGRAM_ID);

    // Multi-peak 7-leaf proof (4 hashes: 2 internal + 2 bagged peaks)
    const inclusionProof = {
      expectedRoot: new Uint8Array(32).fill(0x99),
      leafIndex: 2n,
      totalLeaves: 7n,
      hashes: [
        new Uint8Array(32).fill(0x11),
        new Uint8Array(32).fill(0x22),
        new Uint8Array(32).fill(0x33),
        new Uint8Array(32).fill(0x44),
      ],
      directions: ['right', 'left', 'bag_peak_1', 'bag_peak_2'],
    };

    const encodedProof = encodeSerializedInclusionProof(inclusionProof);

    const { transaction, checkpointPda, receiptPda, proofBytes, serializedTxBytes } =
      await buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 150_000_000n,
        settlementId,
        inclusionProof,
        programId: TEST_PROGRAM_ID,
      });

    expect(checkpointPda.equals(expectedCheckpoint)).toBe(true);
    expect(receiptPda.equals(expectedReceipt)).toBe(true);
    expect(proofBytes).toEqual(encodedProof);
    expect(serializedTxBytes).toBeLessThanOrEqual(SOLANA_TX_PACKET_LIMIT_BYTES);

    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(5);
    expect(ix.keys[0].pubkey.equals(expectedCheckpoint)).toBe(true);
    expect(ix.keys[0].isWritable).toBe(false);
    expect(ix.keys[1].pubkey.equals(expectedReceipt)).toBe(true);
    expect(ix.keys[1].isWritable).toBe(true);
    expect(ix.keys[2].pubkey.equals(payer)).toBe(true);
    expect(ix.keys[2].isSigner).toBe(true);
    expect(ix.keys[3].pubkey.equals(recipient)).toBe(true);
    expect(ix.keys[3].isWritable).toBe(true);
    expect(ix.keys[4].pubkey.equals(SystemProgram.programId)).toBe(true);

    // 8 disc + 32 record_hash + 8 u64 amount + 32 settlement_id + 4 u32 vec len + proofBytes
    expect(ix.data.length).toBe(8 + 32 + 8 + 32 + 4 + encodedProof.byteLength);

    // Zero-amount must be rejected
    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 0n,
        settlementId,
        inclusionProof,
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/maior que zero/);

    // Empty proof must be rejected
    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 150_000_000n,
        settlementId,
        inclusionProof: new Uint8Array(0),
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/não pode estar vazia/);

    // Oversized proof exceeding Solana's 1,232-byte packet limit must be rejected
    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 150_000_000n,
        settlementId,
        inclusionProof: new Uint8Array(1000).fill(0xab),
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/excede o limite de pacote Solana/);
  });

  it('enforces the 1232-byte Solana packet guard via assertSolanaTxPacketSize', async () => {
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x55);
    const settlementId = new Uint8Array(32).fill(0x88);

    expect(MAX_MMR_SINGLE_TX_HASHES).toBe(30);

    const { transaction, serializedTxBytes } = await buildSettleRoyaltyTx({
      recordHash,
      payer,
      recipient,
      amountLamports: 250_000_000n,
      settlementId,
      inclusionProof: new Uint8Array(128).fill(0x11),
      programId: TEST_PROGRAM_ID,
    });
    const measuredBytes = assertSolanaTxPacketSize(transaction, {
      context: 'settleRoyalty',
      fallbackFeePayer: payer,
    });
    expect(measuredBytes).toBe(serializedTxBytes);
    expect(measuredBytes).toBeLessThanOrEqual(SOLANA_TX_PACKET_LIMIT_BYTES);

    await expect(
      buildSettleRoyaltyTx({
        recordHash,
        payer,
        recipient,
        amountLamports: 250_000_000n,
        settlementId,
        inclusionProof: new Uint8Array(950).fill(0x11),
        programId: TEST_PROGRAM_ID,
      }),
    ).rejects.toThrow(/1232 bytes/);
  });

  it('formats user rejection and RPC timeout errors clearly in pt-BR', () => {
    expect(formatSolanaError(new Error('User rejected the request'))).toContain(
      'Assinatura cancelada',
    );
    expect(formatSolanaError(new Error('Failed to fetch'))).toContain('Falha de comunicação');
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
});
