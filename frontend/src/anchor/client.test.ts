import { describe, expect, it } from 'vitest';
import { Keypair, PublicKey, SystemProgram } from '@solana/web3.js';
import {
  buildAnchorRecordTx,
  buildSettleRoyaltyTx,
  buildVerifyInclusionTx,
  computeAnchorDiscriminator,
  decodeWorkAccountData,
  deriveWorkPda,
  encodeWorkAccountData,
  formatSolanaError,
  toSnakeCase,
} from './client';

const TEST_PROGRAM_ID = new PublicKey('ArkheVerify11111111111111111111111111111111');

describe('arkhe_verify Anchor client', () => {
  it('converts camelCase IDL names to snake_case discriminators', () => {
    expect(toSnakeCase('anchorRecord')).toBe('anchor_record');
    expect(toSnakeCase('verifyInclusion')).toBe('verify_inclusion');
    expect(toSnakeCase('settleRoyalty')).toBe('settle_royalty');
  });

  it('derives deterministic 8-byte Anchor discriminators', async () => {
    const disc = await computeAnchorDiscriminator('global', 'anchor_record');
    expect(disc).toBeInstanceOf(Uint8Array);
    expect(disc.length).toBe(8);
  });

  it('round-trips Work account Borsh encoding and decoding', async () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0xab);
    const [pda, bump] = deriveWorkPda(recordHash, TEST_PROGRAM_ID);
    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';

    const encoded = await encodeWorkAccountData({
      authority,
      recordHash,
      metadataUri,
      bump,
    });
    const decoded = decodeWorkAccountData(pda, encoded);

    expect(decoded.pda).toBe(pda.toBase58());
    expect(decoded.authority).toBe(authority.toBase58());
    expect(decoded.recordHashHex).toBe('ab'.repeat(32));
    expect(decoded.metadataUri).toBe(metadataUri);
    expect(decoded.bump).toBe(bump);
  });

  it('builds anchorRecord transaction with expected accounts and PDA', async () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x42);
    const { transaction, workPda } = await buildAnchorRecordTx({
      authority,
      recordHash,
      metadataUri: 'https://arkhe.example/meta.json',
      programId: TEST_PROGRAM_ID,
    });

    expect(transaction.instructions).toHaveLength(1);
    const ix = transaction.instructions[0];
    expect(ix.programId.equals(TEST_PROGRAM_ID)).toBe(true);
    expect(ix.keys).toHaveLength(3);
    expect(ix.keys[0].pubkey.equals(workPda)).toBe(true);
    expect(ix.keys[0].isWritable).toBe(true);
    expect(ix.keys[1].pubkey.equals(authority)).toBe(true);
    expect(ix.keys[1].isSigner).toBe(true);
    expect(ix.keys[2].pubkey.equals(SystemProgram.programId)).toBe(true);
  });

  it('builds verifyInclusion transaction with expected accounts', async () => {
    const authority = Keypair.generate().publicKey;
    const recordHash = new Uint8Array(32).fill(0x11);
    const proof = new Uint8Array([1, 2, 3, 4]);
    const { transaction, workPda } = await buildVerifyInclusionTx({
      authority,
      recordHash,
      proof,
      programId: TEST_PROGRAM_ID,
    });

    const ix = transaction.instructions[0];
    expect(ix.keys).toHaveLength(2);
    expect(ix.keys[0].pubkey.equals(workPda)).toBe(true);
    expect(ix.keys[1].pubkey.equals(authority)).toBe(true);
    expect(ix.keys[1].isSigner).toBe(true);
  });

  it('builds settleRoyalty transaction with u64 lamports payload', async () => {
    const workPda = Keypair.generate().publicKey;
    const payer = Keypair.generate().publicKey;
    const recipient = Keypair.generate().publicKey;
    const { transaction } = await buildSettleRoyaltyTx({
      workPda,
      payer,
      recipient,
      amountLamports: 150_000_000n,
      programId: TEST_PROGRAM_ID,
    });

    const ix = transaction.instructions[0];
    expect(ix.keys).toHaveLength(4);
    expect(ix.keys[0].pubkey.equals(workPda)).toBe(true);
    expect(ix.keys[1].pubkey.equals(payer)).toBe(true);
    expect(ix.keys[2].pubkey.equals(recipient)).toBe(true);
    expect(ix.keys[3].pubkey.equals(SystemProgram.programId)).toBe(true);
    // 8-byte discriminator + 8-byte u64
    expect(ix.data.length).toBe(16);
  });

  it('formats user rejection and RPC timeout errors clearly in pt-BR', () => {
    expect(formatSolanaError(new Error('User rejected the request'))).toContain('Assinatura cancelada');
    expect(formatSolanaError(new Error('Failed to fetch'))).toContain('Falha de comunicação');
  });
});
