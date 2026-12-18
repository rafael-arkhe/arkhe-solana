import {
  type Connection,
  type ParsedInstruction,
  type ParsedTransactionWithMeta,
  type PartiallyDecodedInstruction,
  PublicKey,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from '@solana/web3.js';
import { Buffer } from 'buffer';
import { bytesToHex, getArkheProgramId, hexToBytes, SPL_MEMO_PROGRAM_ID } from '../solana/config';
import { IDL } from './arkhe_verify';

export const ARKHE_MEMO_VERSION = 'arkhe-memo-v1' as const;
export const MAX_METADATA_URI_BYTES = 512;
export const MAX_SPL_MEMO_BYTES = 800;
export const SOLANA_TX_PACKET_LIMIT_BYTES = 1232;
export const MMR_ROOT_HISTORY_LEN = 16;
export const MMR_ROOT_CHECKPOINT_SIZE = 667;
export const MAX_MMR_SINGLE_TX_HASHES = 30;

export interface SerializedInclusionProof {
  expectedRoot: Uint8Array;
  leafIndex: bigint;
  totalLeaves: bigint;
  hashes: Uint8Array[];
  directions: string[];
}

export interface ArkheMemoPayload {
  v: typeof ARKHE_MEMO_VERSION;
  record_hash: string;
  metadata_uri: string;
  authority: string;
}

export interface AnchoredMemoRecord {
  signature: string;
  slot: number;
  blockTime: number | null;
  version: typeof ARKHE_MEMO_VERSION;
  authority: string;
  recordHash: Uint8Array;
  recordHashHex: string;
  metadataUri: string;
}

export interface MmrRootCheckpointAccount {
  pda: string;
  authority: string;
  pendingAuthority: string;
  root: Uint8Array;
  rootHex: string;
  leafCount: bigint;
  updatedAtSlot: bigint;
  rootHistory: Uint8Array[];
  rootHistoryHex: string[];
  rootHistoryIndex: number;
  rootHistoryLen: number;
  slhDsaRootCommitment: Uint8Array;
  slhDsaRootCommitmentHex: string;
  bump: number;
}

export type AnchorInstructionName = 'anchorMemo' | 'postMmrRoot' | 'settleRoyalty';

const MMR_ROOT_SEED = new TextEncoder().encode('mmr_root');
const RECEIPT_SEED = new TextEncoder().encode('receipt');
const REFERENCE_TX_FEE_PAYER = new PublicKey(new Uint8Array(32).fill(0xff));
const REFERENCE_TX_FALLBACK_FEE_PAYER = new PublicKey(new Uint8Array(32).fill(0xfe));
const REFERENCE_TX_BLOCKHASH = '11111111111111111111111111111111';
const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder('utf-8', { fatal: true });

function compactU16ByteLength(value: number): number {
  if (value < 0x80) return 1;
  if (value < 0x4000) return 2;
  return 3;
}

function selectReferenceFeePayer(transaction: Transaction): PublicKey {
  const collides = transaction.instructions.some(
    (ix) =>
      ix.programId.equals(REFERENCE_TX_FEE_PAYER) ||
      ix.keys.some((key) => key.pubkey.equals(REFERENCE_TX_FEE_PAYER)),
  );
  return collides ? REFERENCE_TX_FALLBACK_FEE_PAYER : REFERENCE_TX_FEE_PAYER;
}

/**
 * Computes the exact serialized wire byte length of a legacy Solana transaction,
 * applying deterministic reference `feePayer` and `recentBlockhash` when unset,
 * and throws a pt-BR error if it exceeds `SOLANA_TX_PACKET_LIMIT_BYTES` (1232 bytes).
 */
export function assertSolanaTxPacketSize(
  transaction: Transaction,
  options: {
    context: string;
    fallbackFeePayer?: PublicKey;
    splitGuidance?: string;
  },
): number {
  const probeTx = new Transaction({
    feePayer:
      transaction.feePayer ?? options.fallbackFeePayer ?? selectReferenceFeePayer(transaction),
    recentBlockhash: transaction.recentBlockhash ?? REFERENCE_TX_BLOCKHASH,
  });
  probeTx.add(...transaction.instructions);

  const message = probeTx.compileMessage();
  const sigCount = message.header.numRequiredSignatures;
  let serializedBytes = compactU16ByteLength(sigCount) + sigCount * 64;
  serializedBytes += 3; // Message header
  serializedBytes +=
    compactU16ByteLength(message.accountKeys.length) + message.accountKeys.length * 32;
  serializedBytes += 32; // recentBlockhash
  serializedBytes += compactU16ByteLength(message.instructions.length);

  for (let i = 0; i < message.instructions.length; i++) {
    const compiledIx = message.instructions[i];
    const rawDataLen = probeTx.instructions[i]?.data.length ?? 0;
    serializedBytes += 1; // programIdIndex
    serializedBytes +=
      compactU16ByteLength(compiledIx.accounts.length) + compiledIx.accounts.length;
    serializedBytes += compactU16ByteLength(rawDataLen) + rawDataLen;
  }

  if (serializedBytes > SOLANA_TX_PACKET_LIMIT_BYTES) {
    const guidance = options.splitGuidance ? ` ${options.splitGuidance}` : '';
    throw new Error(
      `A transação ${options.context} serializada tem ${serializedBytes} bytes e excede o limite de pacote Solana de ${SOLANA_TX_PACKET_LIMIT_BYTES} bytes.${guidance}`,
    );
  }

  return serializedBytes;
}

/**
 * Converts camelCase IDL instruction names (e.g. `settleRoyalty`) to Anchor's
 * canonical snake_case discriminator preimage (`global:settle_royalty`).
 */
export function toSnakeCase(name: string): string {
  return name.replace(/([A-Z])/g, '_$1').toLowerCase();
}

/**
 * Computes the standard 8-byte Anchor discriminator `sha256(namespace:name)[0..8]`.
 */
export async function computeAnchorDiscriminator(
  namespace: 'global' | 'account',
  name: string,
): Promise<Uint8Array> {
  const preimage = textEncoder.encode(`${namespace}:${name}`);
  const digest = await crypto.subtle.digest('SHA-256', preimage);
  return new Uint8Array(digest.slice(0, 8));
}

function concatBytes(parts: Uint8Array[]): Uint8Array {
  const total = parts.reduce((acc, p) => acc + p.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

function encodeU32LE(value: number): Uint8Array {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) {
    throw new Error('Valor u32 inválido.');
  }
  const buf = new Uint8Array(4);
  new DataView(buf.buffer).setUint32(0, value, true);
  return buf;
}

function encodeU64LE(value: bigint): Uint8Array {
  if (value < 0n) {
    throw new Error('Valor u64 não pode ser negativo.');
  }
  const buf = new Uint8Array(8);
  new DataView(buf.buffer).setBigUint64(0, value, true);
  return buf;
}

function isAllZero(bytes: Uint8Array): boolean {
  for (let i = 0; i < bytes.length; i++) {
    if (bytes[i] !== 0) return false;
  }
  return true;
}

function assertValid32ByteHash(bytes: Uint8Array, label: string): void {
  if (bytes.length !== 32) {
    throw new Error(`${label} deve ter exatamente 32 bytes (64 caracteres hexadecimais).`);
  }
  if (isAllZero(bytes)) {
    throw new Error(`${label} não pode ser composto apenas por zeros.`);
  }
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i++) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      return true;
    }
  }
  return false;
}

/**
 * Encodes and validates a canonical versioned SPL Memo payload for rent-free
 * provenance anchoring on Solana.
 */
export function encodeArkheMemoPayload(params: {
  authority: PublicKey;
  recordHash: Uint8Array;
  metadataUri: string;
}): { payload: ArkheMemoPayload; serialized: string; bytes: Uint8Array } {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');

  const trimmedUri = params.metadataUri.trim();
  if (!trimmedUri) {
    throw new Error('Informe uma URI de metadados C2PA válida.');
  }
  if (hasControlChars(trimmedUri)) {
    throw new Error('A URI de metadados não pode conter caracteres de controle.');
  }

  const uriBytes = textEncoder.encode(trimmedUri);
  if (uriBytes.byteLength > MAX_METADATA_URI_BYTES) {
    throw new Error(
      `A URI de metadados excede o limite máximo de ${MAX_METADATA_URI_BYTES} bytes UTF-8 (${uriBytes.byteLength} bytes).`,
    );
  }

  const payload: ArkheMemoPayload = {
    v: ARKHE_MEMO_VERSION,
    record_hash: bytesToHex(params.recordHash).toLowerCase(),
    metadata_uri: trimmedUri,
    authority: params.authority.toBase58(),
  };

  // Canonical fixed key order matching ArkheMemoPayload
  const serialized = JSON.stringify(payload);
  const bytes = textEncoder.encode(serialized);

  // Validate strict UTF-8 round-trip and single-transaction size budget (< 1,232 bytes)
  textDecoder.decode(bytes);
  if (bytes.byteLength > MAX_SPL_MEMO_BYTES) {
    throw new Error(
      `Payload SPL Memo excede o limite seguro de ${MAX_SPL_MEMO_BYTES} bytes (${bytes.byteLength} bytes; limite de pacote Solana: ${SOLANA_TX_PACKET_LIMIT_BYTES} bytes).`,
    );
  }

  return { payload, serialized, bytes };
}

/**
 * Parses and validates a raw SPL Memo string as a versioned `arkhe-memo-v1` payload.
 * Returns `null` if the memo does not match the canonical Arkhe schema.
 */
export function parseArkheMemoPayload(rawMemo: string): ArkheMemoPayload | null {
  const trimmed = rawMemo.trim();
  if (!trimmed || trimmed.length > MAX_SPL_MEMO_BYTES * 2) return null;

  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return null;
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return null;
  }

  const candidate = parsed as Record<string, unknown>;
  if (candidate.v !== ARKHE_MEMO_VERSION) return null;
  if (
    typeof candidate.record_hash !== 'string' ||
    !/^[0-9a-fA-F]{64}$/.test(candidate.record_hash)
  ) {
    return null;
  }
  if (typeof candidate.metadata_uri !== 'string') return null;
  const trimmedUri = candidate.metadata_uri.trim();
  if (
    !trimmedUri ||
    hasControlChars(trimmedUri) ||
    textEncoder.encode(trimmedUri).byteLength > MAX_METADATA_URI_BYTES
  ) {
    return null;
  }
  if (typeof candidate.authority !== 'string') return null;
  try {
    new PublicKey(candidate.authority);
  } catch {
    return null;
  }

  const recordHashBytes = hexToBytes(candidate.record_hash);
  if (recordHashBytes.length !== 32 || isAllZero(recordHashBytes)) {
    return null;
  }

  return {
    v: ARKHE_MEMO_VERSION,
    record_hash: candidate.record_hash.toLowerCase(),
    metadata_uri: trimmedUri,
    authority: candidate.authority,
  };
}

/**
 * Builds an unsigned SPL Memo v2 transaction for rent-free provenance anchoring.
 * Encodes `record_hash`, `metadata_uri`, and `authority` into a versioned canonical
 * UTF-8 payload and requires `authority` as a signer on the SPL Memo instruction.
 */
export async function buildAnchorRecordTx(params: {
  authority: PublicKey;
  recordHash: Uint8Array;
  metadataUri: string;
}): Promise<{
  transaction: Transaction;
  memoPayload: ArkheMemoPayload;
  memoSerialized: string;
  memoBytes: Uint8Array;
}> {
  const { payload, serialized, bytes } = encodeArkheMemoPayload(params);

  const instruction = new TransactionInstruction({
    programId: SPL_MEMO_PROGRAM_ID,
    keys: [{ pubkey: params.authority, isSigner: true, isWritable: false }],
    data: Buffer.from(bytes),
  });

  const transaction = new Transaction().add(instruction);
  return {
    transaction,
    memoPayload: payload,
    memoSerialized: serialized,
    memoBytes: bytes,
  };
}

function isParsedInstruction(
  ix: ParsedInstruction | PartiallyDecodedInstruction,
): ix is ParsedInstruction {
  return 'parsed' in ix;
}

function extractMemoStringsFromParsedTx(tx: ParsedTransactionWithMeta): string[] {
  const candidates: string[] = [];
  const memoProgramBase58 = SPL_MEMO_PROGRAM_ID.toBase58();

  for (const ix of tx.transaction.message.instructions) {
    const progId = ix.programId.toBase58();
    if (progId !== memoProgramBase58 && (!isParsedInstruction(ix) || ix.program !== 'spl-memo')) {
      continue;
    }

    if (isParsedInstruction(ix) && typeof ix.parsed === 'string') {
      candidates.push(ix.parsed);
    }
  }

  // Fallback to program log lines emitted by SPL Memo when RPC returns unparsed instruction
  if (candidates.length === 0 && tx.meta?.logMessages) {
    for (const line of tx.meta.logMessages) {
      const match = line.match(/^Program log: Memo \(len \d+\): "(.*)"$/);
      if (match?.[1]) {
        candidates.push(match[1].replace(/\\"/g, '"'));
      }
    }
  }

  return candidates;
}

/**
 * Extracts and validates an `AnchoredMemoRecord` from a confirmed parsed Solana transaction.
 * Ensures the declared `authority` actually signed the transaction.
 */
export function extractAnchoredMemoFromParsedTx(
  signature: string,
  tx: ParsedTransactionWithMeta | null,
): AnchoredMemoRecord | null {
  if (!tx || tx.meta?.err) return null;

  const signers = new Set(
    tx.transaction.message.accountKeys.filter((k) => k.signer).map((k) => k.pubkey.toBase58()),
  );

  for (const rawMemo of extractMemoStringsFromParsedTx(tx)) {
    const payload = parseArkheMemoPayload(rawMemo);
    if (!payload) continue;
    if (!signers.has(payload.authority)) continue;

    const recordHash = hexToBytes(payload.record_hash);
    return {
      signature,
      slot: tx.slot,
      blockTime: tx.blockTime ?? null,
      version: payload.v,
      authority: payload.authority,
      recordHash,
      recordHashHex: payload.record_hash,
      metadataUri: payload.metadata_uri,
    };
  }

  return null;
}

/**
 * Looks up a single anchored SPL Memo record by its Solana transaction signature.
 */
export async function fetchAnchoredMemoBySignature(
  connection: Connection,
  signature: string,
): Promise<AnchoredMemoRecord | null> {
  const trimmed = signature.trim();
  if (!trimmed) return null;

  const tx = await connection.getParsedTransaction(trimmed, {
    commitment: 'confirmed',
    maxSupportedTransactionVersion: 0,
  });
  return extractAnchoredMemoFromParsedTx(trimmed, tx);
}

/**
 * Queries recent anchored SPL Memo records for a creator wallet via RPC signature history.
 * Scoped to a single wallet address (global cross-wallet indexing is out of scope).
 */
export async function fetchAnchoredMemoRecords(
  connection: Connection,
  authority: PublicKey | null | undefined,
  limit = 25,
): Promise<AnchoredMemoRecord[]> {
  if (!authority) return [];

  const sigInfos = await connection.getSignaturesForAddress(authority, { limit }, 'confirmed');
  const validSignatures = sigInfos.filter((s) => s.err === null).map((s) => s.signature);
  if (validSignatures.length === 0) return [];

  const parsedTxs = await connection.getParsedTransactions(validSignatures, {
    commitment: 'confirmed',
    maxSupportedTransactionVersion: 0,
  });

  const expectedAuthority = authority.toBase58();
  const records: AnchoredMemoRecord[] = [];
  for (let i = 0; i < validSignatures.length; i++) {
    const record = extractAnchoredMemoFromParsedTx(validSignatures[i], parsedTxs[i] ?? null);
    if (record && record.authority === expectedAuthority) {
      records.push(record);
    }
  }

  return records;
}

/**
 * Derives the deterministic singleton `MmrRootCheckpoint` PDA: seeds = [b"mmr_root"].
 */
export function deriveMmrRootPda(programId: PublicKey = getArkheProgramId()): [PublicKey, number] {
  return PublicKey.findProgramAddressSync([MMR_ROOT_SEED], programId);
}

/**
 * Derives the deterministic `RoyaltyReceipt` replay-protection PDA:
 * seeds = [b"receipt", record_hash, settlement_id].
 */
export function deriveRoyaltyReceiptPda(
  recordHash: Uint8Array,
  settlementId: Uint8Array,
  programId: PublicKey = getArkheProgramId(),
): [PublicKey, number] {
  assertValid32ByteHash(recordHash, 'Resumo BLAKE3 da obra');
  assertValid32ByteHash(settlementId, 'Identificador de liquidação');
  return PublicKey.findProgramAddressSync([RECEIPT_SEED, recordHash, settlementId], programId);
}

/**
 * Serializes an `AKG-MMR-v2` inclusion proof into the Borsh binary layout
 * expected by `arkhe_verify::SerializedInclusionProof`.
 */
export function encodeSerializedInclusionProof(proof: SerializedInclusionProof): Uint8Array {
  assertValid32ByteHash(proof.expectedRoot, 'Raiz MMR esperada');
  if (proof.totalLeaves <= 0n) {
    throw new Error('A contagem total de folhas MMR deve ser maior que zero.');
  }
  if (proof.leafIndex < 0n || proof.leafIndex >= proof.totalLeaves) {
    throw new Error('Índice de folha MMR fora dos limites.');
  }
  if (proof.hashes.length !== proof.directions.length) {
    throw new Error('Quantidade de hashes e direções da prova MMR deve coincidir.');
  }
  for (const hash of proof.hashes) {
    if (hash.length !== 32) {
      throw new Error('Cada hash da prova MMR deve conter exatamente 32 bytes.');
    }
  }

  const parts: Uint8Array[] = [
    proof.expectedRoot,
    encodeU64LE(proof.leafIndex),
    encodeU64LE(proof.totalLeaves),
    encodeU32LE(proof.hashes.length),
    ...proof.hashes,
    encodeU32LE(proof.directions.length),
    ...proof.directions.map((dir) => {
      const encoded = textEncoder.encode(dir);
      return concatBytes([encodeU32LE(encoded.length), encoded]);
    }),
  ];
  return concatBytes(parts);
}

/**
 * Decodes an on-chain Anchor `MmrRootCheckpoint` account buffer (667 bytes):
 * - [0..8]: 8-byte Anchor account discriminator
 * - [8..40]: authority (Pubkey, 32 bytes)
 * - [40..72]: pending_authority (Pubkey, 32 bytes)
 * - [72..104]: root ([u8; 32], 32 bytes)
 * - [104..112]: leaf_count (u64 LE)
 * - [112..120]: updated_at_slot (u64 LE)
 * - [120..632]: root_history ([[u8; 32]; 16], 512 bytes)
 * - [632]: root_history_index (u8)
 * - [633]: root_history_len (u8)
 * - [634..666]: slh_dsa_root_commitment ([u8; 32], 32 bytes)
 * - [666]: bump (u8)
 */
export function decodeMmrRootCheckpointData(
  pda: PublicKey,
  raw: Uint8Array,
): MmrRootCheckpointAccount {
  if (raw.length < MMR_ROOT_CHECKPOINT_SIZE) {
    throw new Error('Dados da conta MmrRootCheckpoint truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const authority = new PublicKey(raw.slice(8, 40)).toBase58();
  const pendingAuthority = new PublicKey(raw.slice(40, 72)).toBase58();
  const root = raw.slice(72, 104);
  const leafCount = view.getBigUint64(104, true);
  const updatedAtSlot = view.getBigUint64(112, true);
  const rootHistoryIndex = raw[632];
  const rootHistoryLen = Math.min(raw[633], MMR_ROOT_HISTORY_LEN);
  const slhDsaRootCommitment = raw.slice(634, 666);
  const bump = raw[666];

  const rootHistory: Uint8Array[] = [];
  const rootHistoryHex: string[] = [];
  for (let i = 0; i < rootHistoryLen; i++) {
    const start = 120 + i * 32;
    const entry = raw.slice(start, start + 32);
    rootHistory.push(entry);
    rootHistoryHex.push(bytesToHex(entry));
  }

  return {
    pda: pda.toBase58(),
    authority,
    pendingAuthority,
    root,
    rootHex: bytesToHex(root),
    leafCount,
    updatedAtSlot,
    rootHistory,
    rootHistoryHex,
    rootHistoryIndex,
    rootHistoryLen,
    slhDsaRootCommitment,
    slhDsaRootCommitmentHex: bytesToHex(slhDsaRootCommitment),
    bump,
  };
}

/**
 * Encodes an `MmrRootCheckpoint` account payload (useful for testing and local verification).
 */
export async function encodeMmrRootCheckpointData(checkpoint: {
  authority: PublicKey;
  pendingAuthority?: PublicKey;
  root: Uint8Array;
  leafCount: bigint;
  updatedAtSlot: bigint;
  rootHistory?: Uint8Array[];
  rootHistoryIndex?: number;
  rootHistoryLen?: number;
  slhDsaRootCommitment?: Uint8Array;
  bump: number;
}): Promise<Uint8Array> {
  assertValid32ByteHash(checkpoint.root, 'Raiz MMR');
  const discriminator = await computeAnchorDiscriminator('account', IDL.accounts[0].name);
  const pending = checkpoint.pendingAuthority ?? PublicKey.default;
  const historyInput = checkpoint.rootHistory ?? [checkpoint.root];
  const historyLen =
    checkpoint.rootHistoryLen ?? Math.min(historyInput.length, MMR_ROOT_HISTORY_LEN);
  const historyIndex = checkpoint.rootHistoryIndex ?? historyLen % MMR_ROOT_HISTORY_LEN;
  const slhCommitment = checkpoint.slhDsaRootCommitment ?? new Uint8Array(32);
  if (slhCommitment.length !== 32) {
    throw new Error('Compromisso SLH-DSA deve ter exatamente 32 bytes.');
  }

  const historyBuf = new Uint8Array(MMR_ROOT_HISTORY_LEN * 32);
  for (let i = 0; i < Math.min(historyInput.length, MMR_ROOT_HISTORY_LEN); i++) {
    if (historyInput[i].length !== 32) {
      throw new Error('Cada entrada do buffer circular MMR deve ter 32 bytes.');
    }
    historyBuf.set(historyInput[i], i * 32);
  }

  return concatBytes([
    discriminator,
    checkpoint.authority.toBytes(),
    pending.toBytes(),
    checkpoint.root,
    encodeU64LE(checkpoint.leafCount),
    encodeU64LE(checkpoint.updatedAtSlot),
    historyBuf,
    new Uint8Array([historyIndex & 0xff, historyLen & 0xff]),
    slhCommitment,
    new Uint8Array([checkpoint.bump & 0xff]),
  ]);
}

/**
 * Fetches the on-chain `MmrRootCheckpoint` PDA from `arkhe_verify`.
 * Returns `null` if no checkpoint has been initialized on the active cluster yet.
 */
export async function fetchMmrRootCheckpoint(
  connection: Connection,
  programId: PublicKey = getArkheProgramId(),
): Promise<MmrRootCheckpointAccount | null> {
  const [checkpointPda] = deriveMmrRootPda(programId);
  const info = await connection.getAccountInfo(checkpointPda, 'confirmed');
  if (!info || info.data.length < MMR_ROOT_CHECKPOINT_SIZE) return null;

  const data = new Uint8Array(info.data);
  const discriminator = await computeAnchorDiscriminator('account', IDL.accounts[0].name);
  for (let i = 0; i < 8; i++) {
    if (data[i] !== discriminator[i]) {
      return null;
    }
  }
  return decodeMmrRootCheckpointData(checkpointPda, data);
}

function getIdlInstruction(
  name:
    | 'initializeCheckpoint'
    | 'proposeAuthority'
    | 'acceptAuthority'
    | 'postMmrRoot'
    | 'settleRoyalty',
) {
  const ix = IDL.instructions.find((item) => item.name === name);
  if (!ix) {
    throw new Error(`Instrução ${name} não encontrada no IDL arkhe_verify.`);
  }
  return ix;
}

/**
 * Builds an unsigned `postMmrRoot` transaction for `arkhe_verify`.
 */
export async function buildPostMmrRootTx(params: {
  authority: PublicKey;
  root: Uint8Array;
  leafCount: bigint;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  bump: number;
}> {
  assertValid32ByteHash(params.root, 'Raiz MMR');
  if (params.leafCount <= 0n) {
    throw new Error('A contagem de folhas MMR deve ser maior que zero.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('postMmrRoot');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda, bump] = deriveMmrRootPda(programId);

  const data = concatBytes([discriminator, params.root, encodeU64LE(params.leafCount)]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: true },
      { pubkey: params.authority, isSigner: true, isWritable: false },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, checkpointPda, bump };
}

/**
 * Builds an unsigned `settleRoyalty` transaction for `arkhe_verify`.
 * Passes `checkpoint`, `receipt`, `settlement_id`, and the serialized `AKG-MMR-v2`
 * inclusion proof, and enforces Solana's 1,232-byte transaction packet limit.
 */
export async function buildSettleRoyaltyTx(params: {
  recordHash: Uint8Array;
  payer: PublicKey;
  recipient: PublicKey;
  amountLamports: bigint;
  settlementId: Uint8Array;
  inclusionProof: Uint8Array | SerializedInclusionProof;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  receiptPda: PublicKey;
  receiptBump: number;
  proofBytes: Uint8Array;
  serializedTxBytes: number;
}> {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  assertValid32ByteHash(params.settlementId, 'Identificador de liquidação');
  if (params.amountLamports <= 0n) {
    throw new Error('O valor do royalty deve ser maior que zero lamports.');
  }

  const proofBytes =
    params.inclusionProof instanceof Uint8Array
      ? params.inclusionProof
      : encodeSerializedInclusionProof(params.inclusionProof);
  if (proofBytes.byteLength === 0) {
    throw new Error('A prova de inclusão AKG-MMR-v2 não pode estar vazia.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('settleRoyalty');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda] = deriveMmrRootPda(programId);
  const [receiptPda, receiptBump] = deriveRoyaltyReceiptPda(
    params.recordHash,
    params.settlementId,
    programId,
  );

  const data = concatBytes([
    discriminator,
    params.recordHash,
    encodeU64LE(params.amountLamports),
    params.settlementId,
    encodeU32LE(proofBytes.byteLength),
    proofBytes,
  ]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: false },
      { pubkey: receiptPda, isSigner: false, isWritable: true },
      { pubkey: params.payer, isSigner: true, isWritable: true },
      { pubkey: params.recipient, isSigner: false, isWritable: true },
      {
        pubkey: SystemProgram.programId,
        isSigner: false,
        isWritable: false,
      },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  const serializedTxBytes = assertSolanaTxPacketSize(transaction, {
    context: 'settleRoyalty',
    fallbackFeePayer: params.payer,
  });

  return {
    transaction,
    checkpointPda,
    receiptPda,
    receiptBump,
    proofBytes,
    serializedTxBytes,
  };
}

export type SolanaErrorCategory =
  | 'rate_limited'
  | 'insufficient_funds'
  | 'rpc_unreachable'
  | 'user_rejected'
  | 'program_missing'
  | 'unknown';

export type SolanaErrorRecoveryAction =
  | 'failover_rpc'
  | 'open_faucet'
  | 'open_rpc_wizard'
  | 'retry'
  | 'none';

export interface ClassifiedSolanaError {
  category: SolanaErrorCategory;
  message: string;
  rawMessage: string;
  recoveryAction: SolanaErrorRecoveryAction;
  onboardingStep?: 1 | 2 | 3;
}

/**
 * Classifies Solana wallet and RPC errors into structured categories with pt-BR recovery guidance.
 */
export function classifySolanaError(error: unknown): ClassifiedSolanaError {
  const raw = error instanceof Error ? error.message : String(error ?? 'Erro desconhecido');
  const lower = raw.toLowerCase();

  if (
    lower.includes('user rejected') ||
    lower.includes('rejected the request') ||
    lower.includes('user declined') ||
    lower.includes('assinatura cancelada')
  ) {
    return {
      category: 'user_rejected',
      message: 'Assinatura cancelada pelo usuário na carteira. Nenhuma transação foi enviada.',
      rawMessage: raw,
      recoveryAction: 'none',
    };
  }

  if (
    lower.includes('429') ||
    lower.includes('too many requests') ||
    lower.includes('rate limit') ||
    lower.includes('rate-limit') ||
    lower.includes('rate_limited') ||
    lower.includes('limite de requisições')
  ) {
    return {
      category: 'rate_limited',
      message:
        'Limite de requisições (HTTP 429) atingido no RPC Solana. Alterne para outro endpoint saudável ou configure um RPC personalizado.',
      rawMessage: raw,
      recoveryAction: 'failover_rpc',
      onboardingStep: 1,
    };
  }

  if (
    lower.includes('insufficient funds') ||
    lower.includes('attempt to debit an account') ||
    lower.includes('insufficient lamports') ||
    lower.includes('saldo insuficiente')
  ) {
    return {
      category: 'insufficient_funds',
      message:
        'Saldo insuficiente em SOL para pagar as taxas de transação na rede selecionada. Solicite um airdrop na Devnet ou use o faucet oficial.',
      rawMessage: raw,
      recoveryAction: 'open_faucet',
      onboardingStep: 3,
    };
  }

  if (
    lower.includes('timeout') ||
    lower.includes('timed out') ||
    lower.includes('failed to fetch') ||
    lower.includes('network') ||
    lower.includes('econnrefused') ||
    lower.includes('enotfound') ||
    lower.includes('502') ||
    lower.includes('503') ||
    lower.includes('504') ||
    lower.includes('rpc indisponível') ||
    lower.includes('falha de comunicação')
  ) {
    return {
      category: 'rpc_unreachable',
      message:
        'Falha de comunicação ou tempo limite no RPC Solana. Verifique a rede, alterne para um endpoint de fallback ou configure um RPC personalizado.',
      rawMessage: raw,
      recoveryAction: 'failover_rpc',
      onboardingStep: 1,
    };
  }

  if (lower.includes('program that does not exist') || lower.includes('executable')) {
    return {
      category: 'program_missing',
      message:
        'Programa arkhe_verify não implantado neste cluster/Program ID. Configure VITE_ARKHE_PROGRAM_ID ou utilize o Localnet.',
      rawMessage: raw,
      recoveryAction: 'open_rpc_wizard',
      onboardingStep: 1,
    };
  }

  return {
    category: 'unknown',
    message: raw,
    rawMessage: raw,
    recoveryAction: 'retry',
  };
}

/**
 * Normalizes Solana wallet and RPC errors into actionable pt-BR messages.
 */
export function formatSolanaError(error: unknown): string {
  return classifySolanaError(error).message;
}
