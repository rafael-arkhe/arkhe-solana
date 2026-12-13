import { Buffer } from 'buffer';
import {
  Connection,
  PublicKey,
  SystemProgram,
  Transaction,
  TransactionInstruction,
  type ParsedInstruction,
  type ParsedTransactionWithMeta,
  type PartiallyDecodedInstruction,
} from '@solana/web3.js';
import { IDL, type ArkheIdlInstructionName } from './arkhe_verify';
import {
  SPL_MEMO_PROGRAM_ID,
  bytesToHex,
  getArkheProgramId,
  hexToBytes,
} from '../solana/config';

export const ARKHE_MEMO_VERSION = 'arkhe-memo-v1' as const;
export const MAX_METADATA_URI_BYTES = 512;
export const MAX_WORK_METADATA_URI_BYTES = 200;
export const MAX_SPL_MEMO_BYTES = 800;
export const SOLANA_TX_PACKET_LIMIT_BYTES = 1232;
export const BPF_LOADER_UPGRADEABLE_PROGRAM_ID = new PublicKey(
  'BPFLoaderUpgradeab1e11111111111111111111111'
);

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
  bump: number;
}

export interface WorkAccount {
  pda: string;
  authority: string;
  recordHash: Uint8Array;
  recordHashHex: string;
  metadataUri: string;
  anchoredAtSlot: bigint;
  bump: number;
}

export interface RoyaltyReceiptAccount {
  pda: string;
  recordHash: Uint8Array;
  recordHashHex: string;
  settlementId: Uint8Array;
  settlementIdHex: string;
  payer: string;
  recipient: string;
  amount: bigint;
  settledAtSlot: bigint;
  bump: number;
}

export type AnchorInstructionName =
  | 'anchorMemo'
  | 'anchorRecord'
  | 'initializeCheckpoint'
  | 'proposeAuthority'
  | 'acceptAuthority'
  | 'postMmrRoot'
  | 'settleRoyalty';

const MMR_ROOT_SEED = new TextEncoder().encode('mmr_root');
const WORK_SEED = new TextEncoder().encode('work');
const RECEIPT_SEED = new TextEncoder().encode('receipt');
const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder('utf-8', { fatal: true });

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
  name: string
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
  if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) {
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

function encodeBorshString(value: string): Uint8Array {
  const encoded = textEncoder.encode(value);
  return concatBytes([encodeU32LE(encoded.byteLength), encoded]);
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

function generateSettlementId(): Uint8Array {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  if (isAllZero(bytes)) {
    bytes[0] = 1;
  }
  return bytes;
}

/**
 * Encodes and validates a canonical versioned SPL Memo payload for legacy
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
      `A URI de metadados excede o limite máximo de ${MAX_METADATA_URI_BYTES} bytes UTF-8 (${uriBytes.byteLength} bytes).`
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
      `Payload SPL Memo excede o limite seguro de ${MAX_SPL_MEMO_BYTES} bytes (${bytes.byteLength} bytes; limite de pacote Solana: ${SOLANA_TX_PACKET_LIMIT_BYTES} bytes).`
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
  if (typeof candidate.record_hash !== 'string' || !/^[0-9a-fA-F]{64}$/.test(candidate.record_hash)) {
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
 * Derives the deterministic `Work` PDA: seeds = `[b"work", record_hash]`.
 */
export function deriveWorkPda(
  recordHash: Uint8Array,
  programId: PublicKey = getArkheProgramId()
): [PublicKey, number] {
  assertValid32ByteHash(recordHash, 'Resumo BLAKE3 da obra');
  return PublicKey.findProgramAddressSync([WORK_SEED, recordHash], programId);
}

/**
 * Derives the deterministic `RoyaltyReceipt` PDA: seeds = `[b"receipt", record_hash, settlement_id]`.
 */
export function deriveRoyaltyReceiptPda(
  recordHash: Uint8Array,
  settlementId: Uint8Array,
  programId: PublicKey = getArkheProgramId()
): [PublicKey, number] {
  assertValid32ByteHash(recordHash, 'Resumo BLAKE3 da obra');
  assertValid32ByteHash(settlementId, 'Identificador de liquidação');
  return PublicKey.findProgramAddressSync([RECEIPT_SEED, recordHash, settlementId], programId);
}

/**
 * Derives the BPF Upgradeable Loader `ProgramData` PDA for `arkhe_verify`.
 */
export function deriveProgramDataPda(
  programId: PublicKey = getArkheProgramId()
): [PublicKey, number] {
  return PublicKey.findProgramAddressSync(
    [programId.toBytes()],
    BPF_LOADER_UPGRADEABLE_PROGRAM_ID
  );
}

/**
 * Builds an unsigned `anchorRecord` transaction for `arkhe_verify` that initializes
 * a deterministic `Work` PDA (`[b"work", record_hash]`) bound to `authority`.
 */
export async function buildAnchorRecordTx(params: {
  authority: PublicKey;
  recordHash: Uint8Array;
  metadataUri: string;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  workPda: PublicKey;
  bump: number;
}> {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');

  const trimmedUri = params.metadataUri.trim();
  if (!trimmedUri) {
    throw new Error('Informe uma URI de metadados C2PA válida.');
  }
  if (hasControlChars(trimmedUri)) {
    throw new Error('A URI de metadados não pode conter caracteres de controle.');
  }
  const uriBytes = textEncoder.encode(trimmedUri);
  if (uriBytes.byteLength > MAX_WORK_METADATA_URI_BYTES) {
    throw new Error(
      `A URI de metadados excede o limite máximo de ${MAX_WORK_METADATA_URI_BYTES} bytes UTF-8 (${uriBytes.byteLength} bytes).`
    );
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('anchorRecord');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [workPda, bump] = deriveWorkPda(params.recordHash, programId);

  const data = concatBytes([discriminator, params.recordHash, encodeBorshString(trimmedUri)]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: workPda, isSigner: false, isWritable: true },
      { pubkey: params.authority, isSigner: true, isWritable: true },
      { pubkey: SystemProgram.programId, isSigner: false, isWritable: false },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, workPda, bump };
}

function isParsedInstruction(
  ix: ParsedInstruction | PartiallyDecodedInstruction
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
      if (match && match[1]) {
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
  tx: ParsedTransactionWithMeta | null
): AnchoredMemoRecord | null {
  if (!tx || tx.meta?.err) return null;

  const signers = new Set(
    tx.transaction.message.accountKeys
      .filter((k) => k.signer)
      .map((k) => k.pubkey.toBase58())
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
  signature: string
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
  limit = 25
): Promise<AnchoredMemoRecord[]> {
  if (!authority) return [];

  const sigInfos = await connection.getSignaturesForAddress(
    authority,
    { limit },
    'confirmed'
  );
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
export function deriveMmrRootPda(
  programId: PublicKey = getArkheProgramId()
): [PublicKey, number] {
  return PublicKey.findProgramAddressSync([MMR_ROOT_SEED], programId);
}

/**
 * Decodes an on-chain Anchor `MmrRootCheckpoint` account buffer:
 * - [0..8]: 8-byte Anchor account discriminator
 * - [8..40]: authority (Pubkey, 32 bytes)
 * - [40..72]: pending_authority (Pubkey, 32 bytes)
 * - [72..104]: root ([u8; 32], 32 bytes)
 * - [104..112]: leaf_count (u64 LE)
 * - [112..120]: updated_at_slot (u64 LE)
 * - [120]: bump (u8)
 */
export function decodeMmrRootCheckpointData(
  pda: PublicKey,
  raw: Uint8Array
): MmrRootCheckpointAccount {
  if (raw.length < 121) {
    throw new Error('Dados da conta MmrRootCheckpoint truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const authority = new PublicKey(raw.slice(8, 40)).toBase58();
  const pendingAuthority = new PublicKey(raw.slice(40, 72)).toBase58();
  const root = raw.slice(72, 104);
  const leafCount = view.getBigUint64(104, true);
  const updatedAtSlot = view.getBigUint64(112, true);
  const bump = raw[120];

  return {
    pda: pda.toBase58(),
    authority,
    pendingAuthority,
    root,
    rootHex: bytesToHex(root),
    leafCount,
    updatedAtSlot,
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
  bump: number;
}): Promise<Uint8Array> {
  if (checkpoint.root.length !== 32) {
    throw new Error('Raiz MMR deve ter exatamente 32 bytes (64 caracteres hexadecimais).');
  }
  const discriminator = await computeAnchorDiscriminator('account', 'MmrRootCheckpoint');
  const pendingAuthority = checkpoint.pendingAuthority ?? PublicKey.default;
  return concatBytes([
    discriminator,
    checkpoint.authority.toBytes(),
    pendingAuthority.toBytes(),
    checkpoint.root,
    encodeU64LE(checkpoint.leafCount),
    encodeU64LE(checkpoint.updatedAtSlot),
    new Uint8Array([checkpoint.bump & 0xff]),
  ]);
}

/**
 * Decodes an on-chain Anchor `Work` account buffer:
 * - [0..8]: 8-byte Anchor account discriminator
 * - [8..40]: authority (Pubkey, 32 bytes)
 * - [40..72]: record_hash ([u8; 32], 32 bytes)
 * - [72..76]: metadata_uri length (u32 LE)
 * - [76..76+len]: metadata_uri UTF-8 bytes
 * - [76+len..84+len]: anchored_at_slot (u64 LE)
 * - [84+len]: bump (u8)
 */
export function decodeWorkAccountData(pda: PublicKey, raw: Uint8Array): WorkAccount {
  if (raw.length < 85) {
    throw new Error('Dados da conta Work truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const authority = new PublicKey(raw.slice(8, 40)).toBase58();
  const recordHash = raw.slice(40, 72);
  const uriLen = view.getUint32(72, true);
  if (raw.length < 76 + uriLen + 9) {
    throw new Error('Dados da conta Work truncados ou inválidos.');
  }
  const metadataUri = textDecoder.decode(raw.slice(76, 76 + uriLen));
  const anchoredAtSlot = view.getBigUint64(76 + uriLen, true);
  const bump = raw[76 + uriLen + 8];

  return {
    pda: pda.toBase58(),
    authority,
    recordHash,
    recordHashHex: bytesToHex(recordHash),
    metadataUri,
    anchoredAtSlot,
    bump,
  };
}

/**
 * Decodes an on-chain Anchor `RoyaltyReceipt` account buffer (153 bytes).
 */
export function decodeRoyaltyReceiptData(pda: PublicKey, raw: Uint8Array): RoyaltyReceiptAccount {
  if (raw.length < 153) {
    throw new Error('Dados da conta RoyaltyReceipt truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const recordHash = raw.slice(8, 40);
  const settlementId = raw.slice(40, 72);
  const payer = new PublicKey(raw.slice(72, 104)).toBase58();
  const recipient = new PublicKey(raw.slice(104, 136)).toBase58();
  const amount = view.getBigUint64(136, true);
  const settledAtSlot = view.getBigUint64(144, true);
  const bump = raw[152];

  return {
    pda: pda.toBase58(),
    recordHash,
    recordHashHex: bytesToHex(recordHash),
    settlementId,
    settlementIdHex: bytesToHex(settlementId),
    payer,
    recipient,
    amount,
    settledAtSlot,
    bump,
  };
}

/**
 * Fetches the on-chain `MmrRootCheckpoint` PDA from `arkhe_verify`.
 * Returns `null` if no checkpoint has been initialized on the active cluster yet.
 */
export async function fetchMmrRootCheckpoint(
  connection: Connection,
  programId: PublicKey = getArkheProgramId()
): Promise<MmrRootCheckpointAccount | null> {
  const [checkpointPda] = deriveMmrRootPda(programId);
  const info = await connection.getAccountInfo(checkpointPda, 'confirmed');
  if (!info || info.data.length < 121) return null;

  const data = new Uint8Array(info.data);
  const discriminator = await computeAnchorDiscriminator('account', 'MmrRootCheckpoint');
  for (let i = 0; i < 8; i++) {
    if (data[i] !== discriminator[i]) {
      return null;
    }
  }
  return decodeMmrRootCheckpointData(checkpointPda, data);
}

function getIdlInstruction(name: ArkheIdlInstructionName) {
  const ix = IDL.instructions.find((item) => item.name === name);
  if (!ix) {
    throw new Error(`Instrução ${name} não encontrada no IDL arkhe_verify.`);
  }
  return ix;
}

/**
 * Builds an unsigned `initializeCheckpoint` transaction for `arkhe_verify`.
 * Requires `authority` to match the program's BPF Upgradeable Loader `upgrade_authority_address`.
 */
export async function buildInitializeCheckpointTx(params: {
  authority: PublicKey;
  programId?: PublicKey;
  programData?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  programDataPda: PublicKey;
  bump: number;
}> {
  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('initializeCheckpoint');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda, bump] = deriveMmrRootPda(programId);
  const programDataPda = params.programData ?? deriveProgramDataPda(programId)[0];

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: true },
      { pubkey: params.authority, isSigner: true, isWritable: true },
      { pubkey: programId, isSigner: false, isWritable: false },
      { pubkey: programDataPda, isSigner: false, isWritable: false },
      { pubkey: SystemProgram.programId, isSigner: false, isWritable: false },
    ],
    data: Buffer.from(discriminator),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, checkpointPda, programDataPda, bump };
}

/**
 * Builds an unsigned `proposeAuthority` transaction for two-step checkpoint authority rotation.
 */
export async function buildProposeAuthorityTx(params: {
  authority: PublicKey;
  newAuthority: PublicKey;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction; checkpointPda: PublicKey; bump: number }> {
  if (params.newAuthority.equals(PublicKey.default)) {
    throw new Error('Nova autoridade pendente inválida para rotação do checkpoint MMR.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('proposeAuthority');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda, bump] = deriveMmrRootPda(programId);

  const data = concatBytes([discriminator, params.newAuthority.toBytes()]);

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
 * Builds an unsigned `acceptAuthority` transaction for the incoming checkpoint authority.
 */
export async function buildAcceptAuthorityTx(params: {
  newAuthority: PublicKey;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction; checkpointPda: PublicKey; bump: number }> {
  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('acceptAuthority');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda, bump] = deriveMmrRootPda(programId);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: true },
      { pubkey: params.newAuthority, isSigner: true, isWritable: false },
    ],
    data: Buffer.from(discriminator),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, checkpointPda, bump };
}

/**
 * Builds an unsigned `postMmrRoot` transaction for the `arkhe_verify` Anchor program.
 * Requires the `MmrRootCheckpoint` PDA to be initialized beforehand via `initializeCheckpoint`.
 */
export async function buildPostMmrRootTx(params: {
  authority: PublicKey;
  root: Uint8Array;
  leafCount: bigint;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction; checkpointPda: PublicKey; bump: number }> {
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
 * Verifies the anchored `Work` PDA, enforces `recipient == work.authority`, creates a
 * deterministic `RoyaltyReceipt` PDA to prevent replay, transfers SOL via System Program CPI,
 * and emits `RoyaltySettledEvent`.
 */
export async function buildSettleRoyaltyTx(params: {
  recordHash: Uint8Array;
  settlementId?: Uint8Array;
  payer: PublicKey;
  recipient: PublicKey;
  amountLamports: bigint;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  workPda: PublicKey;
  receiptPda: PublicKey;
  receiptBump: number;
  settlementId: Uint8Array;
}> {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  const settlementId = params.settlementId ?? generateSettlementId();
  assertValid32ByteHash(settlementId, 'Identificador de liquidação');

  if (params.amountLamports <= 0n) {
    throw new Error('O valor do royalty deve ser maior que zero lamports.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('settleRoyalty');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [workPda] = deriveWorkPda(params.recordHash, programId);
  const [receiptPda, receiptBump] = deriveRoyaltyReceiptPda(
    params.recordHash,
    settlementId,
    programId
  );

  const data = concatBytes([
    discriminator,
    params.recordHash,
    settlementId,
    encodeU64LE(params.amountLamports),
  ]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: workPda, isSigner: false, isWritable: false },
      { pubkey: receiptPda, isSigner: false, isWritable: true },
      { pubkey: params.payer, isSigner: true, isWritable: true },
      { pubkey: params.recipient, isSigner: false, isWritable: true },
      { pubkey: SystemProgram.programId, isSigner: false, isWritable: false },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, workPda, receiptPda, receiptBump, settlementId };
}

/**
 * Normalizes Solana wallet and RPC errors into actionable pt-BR messages.
 */
export function formatSolanaError(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error ?? 'Erro desconhecido');
  const lower = raw.toLowerCase();

  if (lower.includes('user rejected') || lower.includes('rejected the request')) {
    return 'Assinatura cancelada pelo usuário na carteira. Nenhuma transação foi enviada.';
  }
  if (lower.includes('timeout') || lower.includes('failed to fetch') || lower.includes('network')) {
    return 'Falha de comunicação ou tempo limite no RPC Solana. Verifique a rede e tente novamente.';
  }
  if (lower.includes('insufficient funds') || lower.includes('attempt to debit an account')) {
    return 'Saldo insuficiente em SOL para pagar as taxas de transação na rede selecionada.';
  }
  if (lower.includes('program that does not exist') || lower.includes('executable')) {
    return 'Programa arkhe_verify não implantado neste cluster/Program ID. Configure VITE_ARKHE_PROGRAM_ID ou utilize o Localnet.';
  }
  return raw;
}
