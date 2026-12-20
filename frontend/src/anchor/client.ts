import {
  ComputeBudgetProgram,
  type Connection,
  Ed25519Program,
  type ParsedInstruction,
  type ParsedTransactionWithMeta,
  type PartiallyDecodedInstruction,
  PublicKey,
  SYSVAR_INSTRUCTIONS_PUBKEY,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from '@solana/web3.js';
import { Buffer } from 'buffer';
import { bytesToHex, getArkheProgramId, hexToBytes, SPL_MEMO_PROGRAM_ID } from '../solana/config';
import { SOLANA_STATUS_MESSAGES } from '../solana/statusMessages';
import type { ArkheVerify } from './arkhe_verify';

let cachedIdlPromise: Promise<ArkheVerify> | null = null;

function loadAnchorIdl(): Promise<ArkheVerify> {
  if (!cachedIdlPromise) {
    cachedIdlPromise = import('./arkhe_verify').then((mod) => mod.IDL);
  }
  return cachedIdlPromise;
}

export const ARKHE_MEMO_VERSION = 'arkhe-memo-v1' as const;
export const ROYALTY_VOUCHER_DOMAIN_V2 = 'ARKHE-ROYALTY-V2' as const;
export const ROYALTY_SETTLEMENT_MODE_DIRECT = 0x00 as const;
export const ROYALTY_SETTLEMENT_MODE_MMR = 0x01 as const;
export type RoyaltySettlementMode =
  | typeof ROYALTY_SETTLEMENT_MODE_DIRECT
  | typeof ROYALTY_SETTLEMENT_MODE_MMR;
export const ROYALTY_VOUCHER_MESSAGE_BYTES = 161;
export const ANCHOR_AUTH_DOMAIN = 'ARKHE-ANCHOR-V1' as const;
export const ANCHOR_AUTH_MESSAGE_BYTES = 120;
export const MAX_METADATA_URI_BYTES = 512;
export const MAX_WORK_METADATA_URI_BYTES = 200;
export const MAX_SPL_MEMO_BYTES = 800;
export const SOLANA_TX_PACKET_LIMIT_BYTES = 1232;
export const MAX_SOLANA_PACKET_BYTES = SOLANA_TX_PACKET_LIMIT_BYTES;
export const REPLICATION_ANCHOR_RECEIPT_DOMAIN = 'ARKHE-REP-V1' as const;
export const REPLICATION_ANCHOR_RECEIPT_BYTE_LEN = 118;
export const MAX_MMR_PROOF_DEPTH = 32;
export const MAX_MMR_PEAKS = 32;
export const MAX_VERIFY_MMR_SINGLE_TX_HASHES = 30;
export const MAX_SETTLE_MMR_SINGLE_TX_HASHES = 13;
export const MMR_ROOT_HISTORY_LEN = 16;
export const MMR_ROOT_CHECKPOINT_BYTE_LEN = 747;
export const MMR_ROOT_CHECKPOINT_SIZE = MMR_ROOT_CHECKPOINT_BYTE_LEN;
export const ROYALTY_RECEIPT_BYTE_LEN = 153;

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
  pendingAuthority?: string | null;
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
  emergencyRotationEpoch: bigint;
  emergencyVerifierProgram: string | null;
  pendingVerifierProgram: string | null;
  verifierActivationSlot: bigint;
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

export interface SignedSettlementVoucher {
  authority: PublicKey;
  settlementId: Uint8Array;
  expirySlot: bigint;
  signature: Uint8Array;
}

export interface SignedAnchorAuthorization {
  authority: PublicKey;
  expirySlot: bigint;
  signature: Uint8Array;
}

export interface ParseAnchorAuthorizationOptions {
  expectedCheckpointAuthority?: string | null;
  currentSlot?: number | null;
}

export type AnchorAuthorizationParseResult =
  | {
      ok: true;
      authorization: SignedAnchorAuthorization;
      domain: typeof ANCHOR_AUTH_DOMAIN;
    }
  | {
      ok: false;
      error: string;
    };

export interface MmrInclusionProofArgs {
  leafIndex: bigint;
  totalLeaves: bigint;
  siblings: Uint8Array[];
  leftPeaks: Uint8Array[];
  rightPeaks: Uint8Array[];
}

export interface ReplicationAnchorReceipt {
  /** Hash BLAKE3/SHA-256 de 32 bytes do manifesto de replicação. */
  manifestHash: Uint8Array;
  /** Raiz de 32 bytes do conjunto independente de replicadores. */
  replicatorSetRoot: Uint8Array;
  /** Hash de 32 bytes do veredito auditável de replicação. */
  verdictHash: Uint8Array;
  /** Época de replicação (u64 sem sinal). */
  epoch: bigint;
  /** Contagem de quórum de replicadores independentes (u16 sem sinal). */
  quorumCount: number;
}

export interface ReplicationAnchorEnvelope {
  receipt: ReplicationAnchorReceipt;
  encodedReceipt: Uint8Array;
  transaction: Transaction;
  serializedBytes: number;
  maxPacketBytes: number;
  manifestHashHex: string;
  replicatorSetRootHex: string;
  verdictHashHex: string;
}

export interface BuildReplicationAnchorTransactionParams {
  authority: PublicKey;
  receipt: ReplicationAnchorReceipt;
  programId?: PublicKey;
  recentBlockhash?: string;
  additionalInstructions?: TransactionInstruction[];
}

export interface ReplicationAnchorSerializer {
  encodeReplicationAnchorReceipt(receipt: ReplicationAnchorReceipt): Uint8Array;
  buildReplicationAnchorTransaction(
    params: BuildReplicationAnchorTransactionParams,
  ): ReplicationAnchorEnvelope;
}

export class ReplicationEnvelopeExceededError extends Error {
  readonly serializedBytes: number;
  readonly maxPacketBytes: number;

  constructor(serializedBytes: number, maxPacketBytes: number = MAX_SOLANA_PACKET_BYTES) {
    super(
      `A transação de ancoragem de replicação serializada tem ${serializedBytes} bytes e excede o limite de pacote Solana de ${maxPacketBytes} bytes.`,
    );
    this.name = 'ReplicationEnvelopeExceededError';
    this.serializedBytes = serializedBytes;
    this.maxPacketBytes = maxPacketBytes;
  }
}

export type AnchorInstructionName =
  | 'anchorMemo'
  | 'anchorRecord'
  | 'initializeCheckpoint'
  | 'proposeAuthority'
  | 'acceptAuthority'
  | 'postMmrRoot'
  | 'setSlhDsaCommitment'
  | 'verifyMmrInclusion'
  | 'settleRoyalty'
  | 'settleRoyaltyWithMmrProof';

const MMR_ROOT_SEED = new TextEncoder().encode('mmr_root');
const WORK_SEED = new TextEncoder().encode('work');
const RECEIPT_SEED = new TextEncoder().encode('receipt');
const ROYALTY_VOUCHER_DOMAIN_V2_BYTES = new TextEncoder().encode(ROYALTY_VOUCHER_DOMAIN_V2);
const ANCHOR_AUTH_DOMAIN_BYTES = new Uint8Array([
  ...new TextEncoder().encode(ANCHOR_AUTH_DOMAIN),
  0x00,
]);
const REPLICATION_ANCHOR_RECEIPT_DOMAIN_BYTES = new TextEncoder().encode(
  REPLICATION_ANCHOR_RECEIPT_DOMAIN,
);
const MAX_U64 = 0xffff_ffff_ffff_ffffn;
const MAX_U16 = 0xffff;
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

function measureSolanaTxPacketSize(transaction: Transaction, fallbackFeePayer?: PublicKey): number {
  const probeTx = new Transaction({
    feePayer: transaction.feePayer ?? fallbackFeePayer ?? selectReferenceFeePayer(transaction),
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

  return serializedBytes;
}

/**
 * Computes the exact serialized wire byte length of a legacy Solana transaction,
 * applying deterministic reference `feePayer` and `recentBlockhash` when unset,
 * and throws a pt-BR error if it exceeds `MAX_SOLANA_PACKET_BYTES` (1232 bytes).
 */
export function assertSolanaTxPacketSize(
  transaction: Transaction,
  options: {
    context: string;
    fallbackFeePayer?: PublicKey;
    splitGuidance?: string;
  },
): number {
  const serializedBytes = measureSolanaTxPacketSize(transaction, options.fallbackFeePayer);

  if (serializedBytes > MAX_SOLANA_PACKET_BYTES) {
    const guidance = options.splitGuidance ? ` ${options.splitGuidance}` : '';
    throw new Error(
      `A transação ${options.context} serializada tem ${serializedBytes} bytes e excede o limite de pacote Solana de ${MAX_SOLANA_PACKET_BYTES} bytes.${guidance}`,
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

function encodeU16LE(value: number): Uint8Array {
  if (!Number.isInteger(value) || value < 0 || value > MAX_U16) {
    throw new Error(`Valor u16 inválido: esperado inteiro entre 0 e ${MAX_U16}.`);
  }
  const buf = new Uint8Array(2);
  new DataView(buf.buffer).setUint16(0, value, true);
  return buf;
}

function encodeU64LE(value: bigint): Uint8Array {
  if (value < 0n || value > MAX_U64) {
    throw new Error('Valor u64 não pode ser negativo nem exceder 64 bits sem sinal.');
  }
  const buf = new Uint8Array(8);
  new DataView(buf.buffer).setBigUint64(0, value, true);
  return buf;
}

/**
 * Validates and encodes a compact independent replication anchor receipt (118 bytes):
 * - [0..12]: domain prefix `ARKHE-REP-V1` (12 bytes)
 * - [12..44]: `manifestHash` (32 bytes)
 * - [44..76]: `replicatorSetRoot` (32 bytes)
 * - [76..108]: `verdictHash` (32 bytes)
 * - [108..116]: `epoch` (u64 little-endian, 8 bytes)
 * - [116..118]: `quorumCount` (u16 little-endian, 2 bytes)
 */
export function encodeReplicationAnchorReceipt(receipt: ReplicationAnchorReceipt): Uint8Array {
  assertValid32ByteHash(receipt.manifestHash, 'Hash do manifesto de replicação');
  assertValid32ByteHash(receipt.replicatorSetRoot, 'Raiz do conjunto de replicadores');
  assertValid32ByteHash(receipt.verdictHash, 'Hash do veredito de replicação');
  if (receipt.epoch < 0n || receipt.epoch > MAX_U64) {
    throw new Error('A época de replicação deve ser um inteiro u64 válido (0..2^64-1).');
  }
  if (
    !Number.isInteger(receipt.quorumCount) ||
    receipt.quorumCount < 1 ||
    receipt.quorumCount > MAX_U16
  ) {
    throw new Error(`A contagem de quórum deve ser um inteiro u16 entre 1 e ${MAX_U16}.`);
  }

  return concatBytes([
    REPLICATION_ANCHOR_RECEIPT_DOMAIN_BYTES,
    receipt.manifestHash,
    receipt.replicatorSetRoot,
    receipt.verdictHash,
    encodeU64LE(receipt.epoch),
    encodeU16LE(receipt.quorumCount),
  ]);
}

/**
 * Builds an unsigned Solana transaction carrying a compact `ReplicationAnchorReceipt`,
 * explicitly validating that the complete serialized transaction stays `<= 1232` bytes
 * (`MAX_SOLANA_PACKET_BYTES`) before submission.
 */
export function buildReplicationAnchorTransaction(
  params: BuildReplicationAnchorTransactionParams,
): ReplicationAnchorEnvelope {
  const encodedReceipt = encodeReplicationAnchorReceipt(params.receipt);
  const programId = params.programId ?? SPL_MEMO_PROGRAM_ID;
  const instructionData = programId.equals(SPL_MEMO_PROGRAM_ID)
    ? Buffer.from(
        textEncoder.encode(
          `${REPLICATION_ANCHOR_RECEIPT_DOMAIN}:${Buffer.from(encodedReceipt).toString('base64')}`,
        ),
      )
    : Buffer.from(encodedReceipt);

  const anchorIx = new TransactionInstruction({
    programId,
    keys: [{ pubkey: params.authority, isSigner: true, isWritable: false }],
    data: instructionData,
  });

  const transaction = new Transaction({
    feePayer: params.authority,
    recentBlockhash: params.recentBlockhash ?? REFERENCE_TX_BLOCKHASH,
  });
  transaction.add(anchorIx, ...(params.additionalInstructions ?? []));

  const serializedBytes = measureSolanaTxPacketSize(transaction, params.authority);
  if (serializedBytes > MAX_SOLANA_PACKET_BYTES) {
    throw new ReplicationEnvelopeExceededError(serializedBytes, MAX_SOLANA_PACKET_BYTES);
  }

  return {
    receipt: params.receipt,
    encodedReceipt,
    transaction,
    serializedBytes,
    maxPacketBytes: MAX_SOLANA_PACKET_BYTES,
    manifestHashHex: bytesToHex(params.receipt.manifestHash),
    replicatorSetRootHex: bytesToHex(params.receipt.replicatorSetRoot),
    verdictHashHex: bytesToHex(params.receipt.verdictHash),
  };
}

function encodeHashVec(hashes: Uint8Array[], label: string): Uint8Array {
  const parts: Uint8Array[] = [encodeU32LE(hashes.length)];
  for (let i = 0; i < hashes.length; i++) {
    if (hashes[i].length !== 32) {
      throw new Error(`${label}[${i}] deve ter exatamente 32 bytes.`);
    }
    parts.push(hashes[i]);
  }
  return concatBytes(parts);
}

/**
 * Validates and Borsh-encodes `MmrInclusionProofArgs` matching `programs/arkhe-verify/src/lib.rs`,
 * enforcing the instruction-specific combined hash cap (`MAX_VERIFY_MMR_SINGLE_TX_HASHES = 30` or
 * `MAX_SETTLE_MMR_SINGLE_TX_HASHES = 13`).
 */
export function encodeMmrInclusionProofArgs(
  proof: MmrInclusionProofArgs,
  maxHashes: number = MAX_VERIFY_MMR_SINGLE_TX_HASHES,
): Uint8Array {
  if (proof.totalLeaves <= 0n) {
    throw new Error('A contagem total de folhas MMR deve ser maior que zero.');
  }
  if (proof.leafIndex < 0n || proof.leafIndex >= proof.totalLeaves) {
    throw new Error('O índice de folha MMR está fora dos limites do checkpoint.');
  }
  if (proof.siblings.length > MAX_MMR_PROOF_DEPTH) {
    throw new Error(
      `Profundidade da prova MMR excede o limite on-chain de ${MAX_MMR_PROOF_DEPTH} níveis.`,
    );
  }
  if (proof.leftPeaks.length + proof.rightPeaks.length > MAX_MMR_PEAKS) {
    throw new Error(
      `Número de picos auxiliares da prova MMR excede o limite on-chain de ${MAX_MMR_PEAKS}.`,
    );
  }
  const totalHashes = proof.siblings.length + proof.leftPeaks.length + proof.rightPeaks.length;
  if (totalHashes > maxHashes) {
    const splitNote =
      maxHashes === MAX_SETTLE_MMR_SINGLE_TX_HASHES
        ? ' Divida a operação em 2 transações separadas: execute verifyMmrInclusion primeiro e settleRoyalty em seguida.'
        : '';
    throw new Error(
      `A prova MMR possui ${totalHashes} hashes, excedendo o limite combinado de ${maxHashes} hashes por transação Solana (${SOLANA_TX_PACKET_LIMIT_BYTES} bytes).${splitNote}`,
    );
  }

  return concatBytes([
    encodeU64LE(proof.leafIndex),
    encodeU64LE(proof.totalLeaves),
    encodeHashVec(proof.siblings, 'siblings'),
    encodeHashVec(proof.leftPeaks, 'leftPeaks'),
    encodeHashVec(proof.rightPeaks, 'rightPeaks'),
  ]);
}

function decodeHashVec(
  bytes: Uint8Array,
  view: DataView,
  offset: number,
  label: string,
): { hashes: Uint8Array[]; nextOffset: number } {
  if (offset + 4 > bytes.length) {
    throw new Error(`Prova MMR truncada ao ler o tamanho de ${label}.`);
  }
  const count = view.getUint32(offset, true);
  const start = offset + 4;
  const maxEntries = label === 'siblings' ? MAX_MMR_PROOF_DEPTH : MAX_MMR_PEAKS;
  if (count > maxEntries) {
    throw new Error(`A lista ${label} da prova MMR excede o limite on-chain (${maxEntries}).`);
  }
  const byteLen = count * 32;
  if (start + byteLen > bytes.length) {
    throw new Error(`Prova MMR truncada ao ler os hashes de ${label}.`);
  }
  const hashes: Uint8Array[] = [];
  for (let i = 0; i < count; i++) {
    const itemStart = start + i * 32;
    hashes.push(bytes.slice(itemStart, itemStart + 32));
  }
  return { hashes, nextOffset: start + byteLen };
}

/**
 * Decodes and validates a Borsh-serialized `MmrInclusionProofArgs` hexadecimal string
 * matching `encodeMmrInclusionProofArgs` and `programs/arkhe-verify/src/lib.rs`.
 */
export function decodeMmrInclusionProofHex(
  proofHex: string,
  maxHashes: number = MAX_SETTLE_MMR_SINGLE_TX_HASHES,
): MmrInclusionProofArgs {
  const bytes = hexToBytes(proofHex);
  if (bytes.length < 28) {
    throw new Error(
      'A prova de inclusão AKG-MMR-v2 em hexadecimal está truncada (mínimo de 28 bytes Borsh).',
    );
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const leafIndex = view.getBigUint64(0, true);
  const totalLeaves = view.getBigUint64(8, true);

  const siblingsRes = decodeHashVec(bytes, view, 16, 'siblings');
  const leftPeaksRes = decodeHashVec(bytes, view, siblingsRes.nextOffset, 'leftPeaks');
  const rightPeaksRes = decodeHashVec(bytes, view, leftPeaksRes.nextOffset, 'rightPeaks');

  if (rightPeaksRes.nextOffset !== bytes.length) {
    throw new Error(
      'A prova de inclusão AKG-MMR-v2 contém bytes extras não esperados após a estrutura Borsh.',
    );
  }

  const proof: MmrInclusionProofArgs = {
    leafIndex,
    totalLeaves,
    siblings: siblingsRes.hashes,
    leftPeaks: leftPeaksRes.hashes,
    rightPeaks: rightPeaksRes.hashes,
  };
  encodeMmrInclusionProofArgs(proof, maxHashes);
  return proof;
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
 * Encodes a 32-bit unsigned little-endian integer (Borsh string length prefix).
 */
function encodeU32LE(value: number): Uint8Array {
  const buf = new ArrayBuffer(4);
  const view = new DataView(buf);
  view.setUint32(0, value, true);
  return new Uint8Array(buf);
}

function decodeBase64Strict(raw: string): Uint8Array | null {
  const compact = raw.replace(/\s+/g, '');
  if (!compact || !/^[A-Za-z0-9+/=_-]+$/.test(compact)) {
    return null;
  }
  const standard = compact.replace(/-/g, '+').replace(/_/g, '/');
  const padding = standard.length % 4;
  if (padding === 1) return null;
  const padded = padding === 0 ? standard : standard + '='.repeat(4 - padding);
  try {
    const decoded = Buffer.from(padded, 'base64');
    if (decoded.length === 0) return null;
    return new Uint8Array(decoded);
  } catch {
    return null;
  }
}

function readAuthStringField(obj: Record<string, unknown>, keys: readonly string[]): string | null {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === 'string' && val.trim().length > 0) {
      return val.trim();
    }
  }
  return null;
}

function readAuthExpiryField(obj: Record<string, unknown>): bigint | null {
  const keys = ['expirySlot', 'expiry_slot', 'expiry'] as const;
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === 'bigint') {
      return val >= 0n ? val : null;
    }
    if (typeof val === 'number') {
      return Number.isSafeInteger(val) && val >= 0 ? BigInt(val) : null;
    }
    if (typeof val === 'string' && /^\d+$/.test(val.trim())) {
      return BigInt(val.trim());
    }
  }
  return null;
}

function decodeAuthSignature(raw: unknown): Uint8Array | null {
  if (typeof raw === 'string') {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    if (/^(0x)?[0-9a-fA-F]{128}$/.test(trimmed)) {
      return hexToBytes(trimmed);
    }
    const decoded = decodeBase64Strict(trimmed);
    if (decoded && decoded.length === 64) {
      return decoded;
    }
    return null;
  }
  if (Array.isArray(raw) && raw.length === 64) {
    const out = new Uint8Array(64);
    for (let i = 0; i < 64; i++) {
      const item = raw[i];
      if (typeof item !== 'number' || !Number.isInteger(item) || item < 0 || item > 255) {
        return null;
      }
      out[i] = item;
    }
    return out;
  }
  return null;
}

/**
 * Parses and validates an Ed25519 `ARKHE-ANCHOR-V1` pre-authorization payload
 * provided as JSON or base64-encoded JSON (`authority`, `signature`, `expiry` / `expirySlot`),
 * compatible with `buildAnchorRecordTx`.
 */
export function parseAnchorAuthorization(
  rawInput: string,
  options?: ParseAnchorAuthorizationOptions,
): AnchorAuthorizationParseResult {
  const trimmed = rawInput.trim();
  if (!trimmed) {
    return {
      ok: false,
      error:
        'Informe ou importe a pré-autorização Ed25519 ARKHE-ANCHOR-V1 (JSON ou base64) antes de ancorar.',
    };
  }

  let jsonText = trimmed;
  if (!trimmed.startsWith('{')) {
    const decodedBytes = decodeBase64Strict(trimmed);
    if (!decodedBytes) {
      return {
        ok: false,
        error:
          'Formato de pré-autorização ARKHE-ANCHOR-V1 inválido. Cole um objeto JSON ou uma string base64 válida.',
      };
    }
    try {
      jsonText = textDecoder.decode(decodedBytes).trim();
    } catch {
      return {
        ok: false,
        error: 'O conteúdo base64 da pré-autorização ARKHE-ANCHOR-V1 não contém UTF-8 válido.',
      };
    }
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    return {
      ok: false,
      error:
        'A pré-autorização ARKHE-ANCHOR-V1 está malformada. Verifique o JSON ou o payload base64.',
    };
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return {
      ok: false,
      error:
        'A pré-autorização ARKHE-ANCHOR-V1 deve ser um objeto JSON contendo authority, signature e expiry.',
    };
  }

  const record = parsed as Record<string, unknown>;
  if (record.domain !== undefined && record.domain !== ANCHOR_AUTH_DOMAIN) {
    return {
      ok: false,
      error: `Domínio de pré-autorização inválido. Esperado "${ANCHOR_AUTH_DOMAIN}".`,
    };
  }

  const authorityRaw = readAuthStringField(record, [
    'authority',
    'checkpointAuthority',
    'checkpoint_authority',
  ]);
  if (!authorityRaw) {
    return {
      ok: false,
      error: 'Campo obrigatório "authority" ausente na pré-autorização ARKHE-ANCHOR-V1.',
    };
  }

  let authority: PublicKey;
  try {
    authority = new PublicKey(authorityRaw);
  } catch {
    return {
      ok: false,
      error: 'A chave pública "authority" da pré-autorização ARKHE-ANCHOR-V1 é inválida.',
    };
  }

  if (
    options?.expectedCheckpointAuthority &&
    authority.toBase58() !== options.expectedCheckpointAuthority
  ) {
    return {
      ok: false,
      error:
        'A autoridade da pré-autorização ARKHE-ANCHOR-V1 não corresponde ao checkpoint.authority ativo.',
    };
  }

  const expirySlot = readAuthExpiryField(record);
  if (expirySlot === null) {
    return {
      ok: false,
      error:
        'Campo obrigatório "expiry" (ou "expirySlot") ausente ou inválido na pré-autorização ARKHE-ANCHOR-V1.',
    };
  }

  if (
    options?.currentSlot !== null &&
    options?.currentSlot !== undefined &&
    expirySlot < BigInt(options.currentSlot)
  ) {
    return {
      ok: false,
      error: `Pré-autorização ARKHE-ANCHOR-V1 expirada no slot ${expirySlot.toLocaleString('pt-BR')} (slot atual: ${options.currentSlot.toLocaleString('pt-BR')}).`,
    };
  }

  const signatureRaw = record.signature ?? record.anchorSignature ?? record.anchor_signature;
  const signature = decodeAuthSignature(signatureRaw);
  if (!signature) {
    return {
      ok: false,
      error:
        'A assinatura Ed25519 "signature" da pré-autorização ARKHE-ANCHOR-V1 deve ter exatamente 64 bytes (128 caracteres hexadecimais ou base64).',
    };
  }

  return {
    ok: true,
    domain: ANCHOR_AUTH_DOMAIN,
    authorization: {
      authority,
      expirySlot,
      signature,
    },
  };
}

/**
 * Builds the canonical 120-byte message signed by `checkpoint.authority` to pre-authorize
 * an `anchorRecord` call binding `(recordHash, authority, expirySlot)`.
 */
export function buildAnchorAuthorizationMessage(params: {
  programId?: PublicKey;
  recordHash: Uint8Array;
  authority: PublicKey;
  expirySlot: bigint;
}): Uint8Array {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  if (params.expirySlot < 0n) {
    throw new Error('O slot de expiração da autorização de ancoragem não pode ser negativo.');
  }

  const programId = params.programId ?? getArkheProgramId();
  return concatBytes([
    ANCHOR_AUTH_DOMAIN_BYTES,
    programId.toBytes(),
    params.recordHash,
    params.authority.toBytes(),
    encodeU64LE(params.expirySlot),
  ]);
}

/**
 * Builds an unsigned two-instruction `anchorRecord` transaction for `arkhe_verify`:
 * 1. Native Solana `Ed25519SigVerify` precompile instruction verifying the `ARKHE-ANCHOR-V1`
 *    pre-authorization signed by `checkpoint.authority` binding `(recordHash, authority, expirySlot)`.
 * 2. `arkhe_verify::anchor_record` instruction initializing the deterministic global `Work` PDA
 *    (`[b"work", record_hash]`) with `metadataUri` (<= 200 UTF-8 bytes) and `expirySlot`.
 */
export async function buildAnchorRecordTx(params: {
  authority: PublicKey;
  recordHash: Uint8Array;
  metadataUri: string;
  authorization: SignedAnchorAuthorization;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  workPda: PublicKey;
  bump: number;
  authorizationMessage: Uint8Array;
  memoPayload: ArkheMemoPayload;
  memoSerialized: string;
  memoBytes: Uint8Array;
}> {
  const { payload, serialized, bytes } = encodeArkheMemoPayload(params);
  const uriBytes = textEncoder.encode(payload.metadata_uri);
  if (uriBytes.byteLength > MAX_WORK_METADATA_URI_BYTES) {
    throw new Error(
      `A URI de metadados C2PA excede o limite máximo de ${MAX_WORK_METADATA_URI_BYTES} bytes UTF-8.`,
    );
  }
  if (params.authorization.signature.length !== 64) {
    throw new Error(
      'A assinatura Ed25519 da autorização de ancoragem deve ter exatamente 64 bytes.',
    );
  }
  if (params.authorization.expirySlot < 0n) {
    throw new Error('O slot de expiração da autorização de ancoragem não pode ser negativo.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = await getIdlInstruction('anchorRecord');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda] = deriveMmrRootPda(programId);
  const [workPda, bump] = deriveWorkPda(params.recordHash, programId);

  const authorizationMessage = buildAnchorAuthorizationMessage({
    programId,
    recordHash: params.recordHash,
    authority: params.authority,
    expirySlot: params.authorization.expirySlot,
  });

  const ed25519Ix = Ed25519Program.createInstructionWithPublicKey({
    publicKey: params.authorization.authority.toBytes(),
    message: authorizationMessage,
    signature: params.authorization.signature,
  });

  const data = concatBytes([
    discriminator,
    params.recordHash,
    encodeU32LE(uriBytes.byteLength),
    uriBytes,
    encodeU64LE(params.authorization.expirySlot),
  ]);

  const anchorIx = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: false },
      { pubkey: workPda, isSigner: false, isWritable: true },
      { pubkey: params.authority, isSigner: true, isWritable: true },
      {
        pubkey: SYSVAR_INSTRUCTIONS_PUBKEY,
        isSigner: false,
        isWritable: false,
      },
      {
        pubkey: SystemProgram.programId,
        isSigner: false,
        isWritable: false,
      },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(ed25519Ix, anchorIx);
  return {
    transaction,
    checkpointPda,
    workPda,
    bump,
    authorizationMessage,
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
 * Derives the deterministic `Work` provenance PDA: seeds = [b"work", record_hash].
 */
export function deriveWorkPda(
  recordHash: Uint8Array,
  programId: PublicKey = getArkheProgramId(),
): [PublicKey, number] {
  assertValid32ByteHash(recordHash, 'Resumo BLAKE3 da obra');
  return PublicKey.findProgramAddressSync([WORK_SEED, recordHash], programId);
}

/**
 * Decodes an on-chain Anchor `Work` account buffer:
 * - [0..8]: 8-byte Anchor account discriminator
 * - [8..40]: authority (Pubkey, 32 bytes)
 * - [40..72]: record_hash ([u8; 32], 32 bytes)
 * - [72..76]: metadata_uri byte length (u32 LE)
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
  if (uriLen > MAX_WORK_METADATA_URI_BYTES || raw.length < 76 + uriLen + 9) {
    throw new Error('Dados da conta Work truncados ou URI inválida.');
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
 * Derives the single-use `RoyaltyReceipt` PDA: seeds = [b"receipt", settlement_id].
 */
export function deriveRoyaltyReceiptPda(
  settlementId: Uint8Array,
  programId: PublicKey = getArkheProgramId(),
): [PublicKey, number] {
  assertValid32ByteHash(settlementId, 'Identificador de liquidação');
  return PublicKey.findProgramAddressSync([RECEIPT_SEED, settlementId], programId);
}

/**
 * Builds the canonical 161-byte v2 message signed by `checkpoint.authority` for an
 * Ed25519 royalty settlement voucher with explicit `settlementMode` (`0x00` direct, `0x01` MMR).
 */
export function buildSettlementVoucherMessage(params: {
  programId?: PublicKey;
  recordHash: Uint8Array;
  recipient: PublicKey;
  amountLamports: bigint;
  settlementId: Uint8Array;
  expirySlot: bigint;
  settlementMode: RoyaltySettlementMode;
}): Uint8Array {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  assertValid32ByteHash(params.settlementId, 'Identificador de liquidação');
  if (params.amountLamports <= 0n) {
    throw new Error('O valor do royalty deve ser maior que zero lamports.');
  }
  if (params.expirySlot < 0n) {
    throw new Error('O slot de expiração do voucher não pode ser negativo.');
  }
  if (
    params.settlementMode !== ROYALTY_SETTLEMENT_MODE_DIRECT &&
    params.settlementMode !== ROYALTY_SETTLEMENT_MODE_MMR
  ) {
    throw new Error('Modo de liquidação de voucher inválido.');
  }

  const programId = params.programId ?? getArkheProgramId();
  return concatBytes([
    ROYALTY_VOUCHER_DOMAIN_V2_BYTES,
    programId.toBytes(),
    params.recordHash,
    params.recipient.toBytes(),
    encodeU64LE(params.amountLamports),
    params.settlementId,
    encodeU64LE(params.expirySlot),
    new Uint8Array([params.settlementMode]),
  ]);
}

/**
 * Decodes an on-chain Anchor `MmrRootCheckpoint` account buffer (747 bytes):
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
 * - [667..675]: emergency_rotation_epoch (u64 LE)
 * - [675..707]: emergency_verifier_program (Pubkey, 32 bytes; zeroed = fail-closed disabled)
 * - [707..739]: pending_verifier_program (Pubkey, 32 bytes)
 * - [739..747]: verifier_activation_slot (u64 LE)
 */
export function decodeMmrRootCheckpointData(
  pda: PublicKey,
  raw: Uint8Array,
): MmrRootCheckpointAccount {
  if (raw.length < MMR_ROOT_CHECKPOINT_BYTE_LEN) {
    throw new Error('Dados da conta MmrRootCheckpoint truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const authority = new PublicKey(raw.slice(8, 40)).toBase58();
  const pendingAuthorityBytes = raw.slice(40, 72);
  const pendingAuthority = isAllZero(pendingAuthorityBytes)
    ? null
    : new PublicKey(pendingAuthorityBytes).toBase58();
  const root = raw.slice(72, 104);
  const leafCount = view.getBigUint64(104, true);
  const updatedAtSlot = view.getBigUint64(112, true);
  const rootHistoryIndex = raw[632];
  const rootHistoryLen = Math.min(raw[633], MMR_ROOT_HISTORY_LEN);
  const slhDsaRootCommitment = raw.slice(634, 666);
  const bump = raw[666];
  const emergencyRotationEpoch = view.getBigUint64(667, true);
  const emergencyVerifierProgramBytes = raw.slice(675, 707);
  const emergencyVerifierProgram = isAllZero(emergencyVerifierProgramBytes)
    ? null
    : new PublicKey(emergencyVerifierProgramBytes).toBase58();
  const pendingVerifierProgramBytes = raw.slice(707, 739);
  const pendingVerifierProgram = isAllZero(pendingVerifierProgramBytes)
    ? null
    : new PublicKey(pendingVerifierProgramBytes).toBase58();
  const verifierActivationSlot = view.getBigUint64(739, true);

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
    emergencyRotationEpoch,
    emergencyVerifierProgram,
    pendingVerifierProgram,
    verifierActivationSlot,
  };
}

/**
 * Encodes an `MmrRootCheckpoint` account payload (747 bytes, useful for testing and local verification).
 */
export async function encodeMmrRootCheckpointData(checkpoint: {
  authority: PublicKey;
  pendingAuthority?: PublicKey | null;
  root: Uint8Array;
  leafCount: bigint;
  updatedAtSlot: bigint;
  rootHistory?: Uint8Array[];
  rootHistoryIndex?: number;
  rootHistoryLen?: number;
  slhDsaRootCommitment?: Uint8Array | null;
  bump: number;
  emergencyRotationEpoch?: bigint;
  emergencyVerifierProgram?: PublicKey | null;
  pendingVerifierProgram?: PublicKey | null;
  verifierActivationSlot?: bigint;
}): Promise<Uint8Array> {
  assertValid32ByteHash(checkpoint.root, 'Raiz MMR');
  const idl = await loadAnchorIdl();
  const discriminator = await computeAnchorDiscriminator('account', idl.accounts[0].name);
  const pendingAuthorityBytes = checkpoint.pendingAuthority
    ? checkpoint.pendingAuthority.toBytes()
    : new Uint8Array(32);
  const historyInput = checkpoint.rootHistory ?? [checkpoint.root];
  const historyLen =
    checkpoint.rootHistoryLen ?? Math.min(historyInput.length, MMR_ROOT_HISTORY_LEN);
  const historyIndex = checkpoint.rootHistoryIndex ?? historyLen % MMR_ROOT_HISTORY_LEN;
  const historyBuf = new Uint8Array(MMR_ROOT_HISTORY_LEN * 32);
  for (let i = 0; i < Math.min(historyInput.length, MMR_ROOT_HISTORY_LEN); i++) {
    if (historyInput[i].length !== 32) {
      throw new Error('Cada entrada do buffer circular MMR deve ter 32 bytes.');
    }
    historyBuf.set(historyInput[i], i * 32);
  }
  const slhDsaRootCommitmentBytes = checkpoint.slhDsaRootCommitment ?? new Uint8Array(32);
  if (slhDsaRootCommitmentBytes.length !== 32) {
    throw new Error('O compromisso SLH-DSA deve ter exatamente 32 bytes.');
  }
  const emergencyRotationEpoch = checkpoint.emergencyRotationEpoch ?? 0n;
  const emergencyVerifierProgramBytes = checkpoint.emergencyVerifierProgram
    ? checkpoint.emergencyVerifierProgram.toBytes()
    : new Uint8Array(32);
  const pendingVerifierProgramBytes = checkpoint.pendingVerifierProgram
    ? checkpoint.pendingVerifierProgram.toBytes()
    : new Uint8Array(32);
  const verifierActivationSlot = checkpoint.verifierActivationSlot ?? 0n;
  return concatBytes([
    discriminator,
    checkpoint.authority.toBytes(),
    pendingAuthorityBytes,
    checkpoint.root,
    encodeU64LE(checkpoint.leafCount),
    encodeU64LE(checkpoint.updatedAtSlot),
    historyBuf,
    new Uint8Array([historyIndex & 0xff, historyLen & 0xff]),
    slhDsaRootCommitmentBytes,
    new Uint8Array([checkpoint.bump & 0xff]),
    encodeU64LE(emergencyRotationEpoch),
    emergencyVerifierProgramBytes,
    pendingVerifierProgramBytes,
    encodeU64LE(verifierActivationSlot),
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
  if (!info || info.data.length < MMR_ROOT_CHECKPOINT_BYTE_LEN) return null;

  const data = new Uint8Array(info.data);
  const idl = await loadAnchorIdl();
  const discriminator = await computeAnchorDiscriminator('account', idl.accounts[0].name);
  for (let i = 0; i < 8; i++) {
    if (data[i] !== discriminator[i]) {
      return null;
    }
  }
  return decodeMmrRootCheckpointData(checkpointPda, data);
}

async function getIdlInstruction(
  name:
    | 'initializeCheckpoint'
    | 'proposeAuthority'
    | 'acceptAuthority'
    | 'postMmrRoot'
    | 'setSlhDsaCommitment'
    | 'verifyMmrInclusion'
    | 'anchorRecord'
    | 'settleRoyalty'
    | 'settleRoyaltyWithMmrProof',
) {
  const idl = await loadAnchorIdl();
  const ix = idl.instructions.find((item) => item.name === name);
  if (!ix) {
    throw new Error(`Instrução ${name} não encontrada no IDL arkhe_verify.`);
  }
  return ix;
}

/**
 * Builds an unsigned `postMmrRoot` transaction for the `arkhe_verify` Anchor program.
 * Requires the `MmrRootCheckpoint` PDA to have been initialized via `initializeCheckpoint`.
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
  const idlIx = await getIdlInstruction('postMmrRoot');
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
 * Builds an unsigned two-instruction `settleRoyalty` transaction for `arkhe_verify`:
 * 1. Native Solana `Ed25519SigVerify` precompile instruction verifying the voucher
 *    signed by `checkpoint.authority`.
 * 2. `arkhe_verify::settle_royalty` instruction reading `checkpoint` and
 *    `instructions_sysvar`, initializing the single-use `RoyaltyReceipt` PDA, and
 *    transferring SOL from `payer` to `recipient` via System Program CPI.
 */
export async function buildSettleRoyaltyTx(params: {
  recordHash: Uint8Array;
  payer: PublicKey;
  recipient: PublicKey;
  amountLamports: bigint;
  voucher: SignedSettlementVoucher;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  workPda: PublicKey;
  receiptPda: PublicKey;
  receiptBump: number;
  voucherMessage: Uint8Array;
}> {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  if (params.amountLamports <= 0n) {
    throw new Error('O valor do royalty deve ser maior que zero lamports.');
  }
  assertValid32ByteHash(params.voucher.settlementId, 'Identificador de liquidação');
  if (params.voucher.signature.length !== 64) {
    throw new Error('A assinatura Ed25519 do voucher deve ter exatamente 64 bytes.');
  }
  if (params.voucher.expirySlot < 0n) {
    throw new Error('O slot de expiração do voucher não pode ser negativo.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = await getIdlInstruction('settleRoyalty');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda] = deriveMmrRootPda(programId);
  const [workPda] = deriveWorkPda(params.recordHash, programId);
  const [receiptPda, receiptBump] = deriveRoyaltyReceiptPda(params.voucher.settlementId, programId);

  const voucherMessage = buildSettlementVoucherMessage({
    programId,
    recordHash: params.recordHash,
    recipient: params.recipient,
    amountLamports: params.amountLamports,
    settlementId: params.voucher.settlementId,
    expirySlot: params.voucher.expirySlot,
    settlementMode: ROYALTY_SETTLEMENT_MODE_DIRECT,
  });

  const ed25519Ix = Ed25519Program.createInstructionWithPublicKey({
    publicKey: params.voucher.authority.toBytes(),
    message: voucherMessage,
    signature: params.voucher.signature,
  });

  const data = concatBytes([
    discriminator,
    params.recordHash,
    encodeU64LE(params.amountLamports),
    params.voucher.settlementId,
    encodeU64LE(params.voucher.expirySlot),
  ]);

  const settleIx = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: false },
      { pubkey: workPda, isSigner: false, isWritable: false },
      { pubkey: receiptPda, isSigner: false, isWritable: true },
      { pubkey: params.payer, isSigner: true, isWritable: true },
      { pubkey: params.recipient, isSigner: false, isWritable: true },
      {
        pubkey: SYSVAR_INSTRUCTIONS_PUBKEY,
        isSigner: false,
        isWritable: false,
      },
      {
        pubkey: SystemProgram.programId,
        isSigner: false,
        isWritable: false,
      },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(ed25519Ix, settleIx);
  return {
    transaction,
    checkpointPda,
    workPda,
    receiptPda,
    receiptBump,
    voucherMessage,
  };
}

/**
 * Builds an unsigned `verifyMmrInclusion` transaction for `arkhe_verify`, verifying an
 * `AKG-MMR-v2` inclusion proof against the on-chain `MmrRootCheckpoint` PDA.
 */
export async function buildVerifyMmrInclusionTx(params: {
  leaf: Uint8Array;
  proof: MmrInclusionProofArgs;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  bump: number;
}> {
  assertValid32ByteHash(params.leaf, 'Folha BLAKE3 MMR');
  const encodedProof = encodeMmrInclusionProofArgs(params.proof, MAX_VERIFY_MMR_SINGLE_TX_HASHES);

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = await getIdlInstruction('verifyMmrInclusion');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda, bump] = deriveMmrRootPda(programId);

  const data = concatBytes([discriminator, params.leaf, encodedProof]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [{ pubkey: checkpointPda, isSigner: false, isWritable: false }],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  assertSolanaTxPacketSize(transaction, {
    context: 'verifyMmrInclusion',
  });
  return { transaction, checkpointPda, bump };
}

/**
 * Builds an unsigned two-instruction `settleRoyaltyWithMmrProof` transaction for `arkhe_verify`:
 * 1. Native Solana `Ed25519SigVerify` precompile instruction verifying the voucher signed by
 *    `checkpoint.authority`.
 * 2. `arkhe_verify::settle_royalty_with_mmr_proof` instruction verifying the `AKG-MMR-v2`
 *    inclusion proof against `checkpoint.root` and atomically settling SOL royalties.
 */
export async function buildSettleRoyaltyWithMmrProofTx(params: {
  recordHash: Uint8Array;
  payer: PublicKey;
  recipient: PublicKey;
  amountLamports: bigint;
  voucher: SignedSettlementVoucher;
  proof: MmrInclusionProofArgs;
  programId?: PublicKey;
}): Promise<{
  transaction: Transaction;
  checkpointPda: PublicKey;
  workPda: PublicKey;
  receiptPda: PublicKey;
  receiptBump: number;
  voucherMessage: Uint8Array;
}> {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  if (params.amountLamports <= 0n) {
    throw new Error('O valor do royalty deve ser maior que zero lamports.');
  }
  assertValid32ByteHash(params.voucher.settlementId, 'Identificador de liquidação');
  if (params.voucher.signature.length !== 64) {
    throw new Error('A assinatura Ed25519 do voucher deve ter exatamente 64 bytes.');
  }
  if (params.voucher.expirySlot < 0n) {
    throw new Error('O slot de expiração do voucher não pode ser negativo.');
  }
  const encodedProof = encodeMmrInclusionProofArgs(params.proof, MAX_SETTLE_MMR_SINGLE_TX_HASHES);

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = await getIdlInstruction('settleRoyaltyWithMmrProof');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [checkpointPda] = deriveMmrRootPda(programId);
  const [workPda] = deriveWorkPda(params.recordHash, programId);
  const [receiptPda, receiptBump] = deriveRoyaltyReceiptPda(params.voucher.settlementId, programId);

  const voucherMessage = buildSettlementVoucherMessage({
    programId,
    recordHash: params.recordHash,
    recipient: params.recipient,
    amountLamports: params.amountLamports,
    settlementId: params.voucher.settlementId,
    expirySlot: params.voucher.expirySlot,
    settlementMode: ROYALTY_SETTLEMENT_MODE_MMR,
  });

  const ed25519Ix = Ed25519Program.createInstructionWithPublicKey({
    publicKey: params.voucher.authority.toBytes(),
    message: voucherMessage,
    signature: params.voucher.signature,
  });

  const data = concatBytes([
    discriminator,
    params.recordHash,
    encodeU64LE(params.amountLamports),
    params.voucher.settlementId,
    encodeU64LE(params.voucher.expirySlot),
    encodedProof,
  ]);

  const settleIx = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: checkpointPda, isSigner: false, isWritable: false },
      { pubkey: workPda, isSigner: false, isWritable: false },
      { pubkey: receiptPda, isSigner: false, isWritable: true },
      { pubkey: params.payer, isSigner: true, isWritable: true },
      { pubkey: params.recipient, isSigner: false, isWritable: true },
      {
        pubkey: SYSVAR_INSTRUCTIONS_PUBKEY,
        isSigner: false,
        isWritable: false,
      },
      {
        pubkey: SystemProgram.programId,
        isSigner: false,
        isWritable: false,
      },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(ed25519Ix, settleIx);
  assertSolanaTxPacketSize(transaction, {
    context: 'settleRoyaltyWithMmrProof',
    fallbackFeePayer: params.payer,
    splitGuidance:
      'Divida a operação em 2 transações separadas: execute verifyMmrInclusion primeiro e settleRoyalty em seguida.',
  });
  return {
    transaction,
    checkpointPda,
    workPda,
    receiptPda,
    receiptBump,
    voucherMessage,
  };
}

export interface RecentPrioritizationFeeSample {
  slot: number;
  prioritizationFee: number;
}

export interface FeeTelemetryProvider {
  getRecentPrioritizationFees(config?: {
    lockedWritableAccounts?: PublicKey[];
  }): Promise<readonly RecentPrioritizationFeeSample[]>;
}

export type DeterministicJitterProvider = (attempt: number, baseDelayMs: number) => number;

export type FeeEnvelopeDecisionKind = 'SEND' | 'BACKOFF' | 'HOLD_OOD_FEE_CAP';

export interface CongestionPolicy {
  /** Percentil alvo (1..100) calculado sobre as amostras de `getRecentPrioritizationFees`. */
  percentile: number;
  /** Teto máximo estrito em micro-lamports por Compute Unit (CU). Acima disso, degrada para `HOLD_OOD_FEE_CAP`. */
  maxMicroLamportsPerCu: number;
  /** Limiar preventivo (micro-lamports/CU) que aciona `BACKOFF` antes do teto OOD. Padrão: 80% do teto. */
  backoffThresholdMicroLamportsPerCu?: number;
  /** Atraso base do backoff exponencial em milissegundos. */
  baseBackoffMs: number;
  /** Limite superior do backoff exponencial em milissegundos. */
  maxBackoffMs: number;
  /** Número máximo de tentativas consecutivas em `BACKOFF` antes de escalar para `HOLD_OOD_FEE_CAP`. */
  maxBackoffAttempts: number;
  /** Fator de jitter em [0, 1] aplicado sobre o atraso exponencial. Padrão: 0.25. */
  jitterFactor?: number;
  /** Provedor determinístico de jitter injetável que retorna fração em [0, 1]. */
  jitterProvider?: DeterministicJitterProvider;
}

export interface FeeEnvelopeDecision {
  decision: FeeEnvelopeDecisionKind;
  observedPercentileMicroLamportsPerCu: number;
  recommendedMicroLamportsPerCu: number;
  maxMicroLamportsPerCu: number;
  backoffMs: number;
  attempt: number;
  sampleCount: number;
  allowSend: boolean;
  recoveredFromHold: boolean;
  reason: string;
}

export interface AdaptiveCongestionController {
  readonly policy: Readonly<CongestionPolicy>;
  evaluate(lockedWritableAccounts?: PublicKey[]): Promise<FeeEnvelopeDecision>;
  getLastDecision(): FeeEnvelopeDecision | null;
  reset(): void;
}

export const DEFAULT_CONGESTION_POLICY: Readonly<CongestionPolicy> = Object.freeze({
  percentile: 75,
  maxMicroLamportsPerCu: 50_000,
  backoffThresholdMicroLamportsPerCu: 40_000,
  baseBackoffMs: 500,
  maxBackoffMs: 16_000,
  maxBackoffAttempts: 3,
  jitterFactor: 0.25,
});

function validateCongestionPolicy(policy: CongestionPolicy): void {
  if (!Number.isFinite(policy.percentile) || policy.percentile <= 0 || policy.percentile > 100) {
    throw new Error('O percentil da política de congestionamento deve estar entre 1 e 100.');
  }
  if (!Number.isFinite(policy.maxMicroLamportsPerCu) || policy.maxMicroLamportsPerCu <= 0) {
    throw new Error('O teto maxMicroLamportsPerCu deve ser maior que zero.');
  }
  if (
    policy.backoffThresholdMicroLamportsPerCu !== undefined &&
    (!Number.isFinite(policy.backoffThresholdMicroLamportsPerCu) ||
      policy.backoffThresholdMicroLamportsPerCu < 0 ||
      policy.backoffThresholdMicroLamportsPerCu > policy.maxMicroLamportsPerCu)
  ) {
    throw new Error(
      'O limiar backoffThresholdMicroLamportsPerCu deve estar entre 0 e maxMicroLamportsPerCu.',
    );
  }
  if (!Number.isFinite(policy.baseBackoffMs) || policy.baseBackoffMs <= 0) {
    throw new Error('O atraso baseBackoffMs deve ser maior que zero.');
  }
  if (!Number.isFinite(policy.maxBackoffMs) || policy.maxBackoffMs < policy.baseBackoffMs) {
    throw new Error('O atraso maxBackoffMs deve ser maior ou igual a baseBackoffMs.');
  }
  if (!Number.isInteger(policy.maxBackoffAttempts) || policy.maxBackoffAttempts < 1) {
    throw new Error('maxBackoffAttempts deve ser um inteiro maior ou igual a 1.');
  }
  if (
    policy.jitterFactor !== undefined &&
    (!Number.isFinite(policy.jitterFactor) || policy.jitterFactor < 0 || policy.jitterFactor > 1)
  ) {
    throw new Error('jitterFactor deve estar entre 0 e 1.');
  }
}

/**
 * Computes a deterministic jitter fraction in [0, 1] without calling Math.random().
 */
export function computeDeterministicJitter(attempt: number, baseDelayMs: number): number {
  const safeAttempt = Math.max(1, Math.trunc(attempt));
  const safeDelay = Math.max(1, Math.trunc(baseDelayMs));
  let state = (safeAttempt * 2654435761) ^ (safeDelay * 2246822519);
  state = Math.imul(state ^ (state >>> 16), 2246822507);
  state = Math.imul(state ^ (state >>> 13), 3266489909);
  const unsigned = (state ^ (state >>> 16)) >>> 0;
  return unsigned / 0xffffffff;
}

/**
 * Computes the nearest-rank percentile (1..100) of prioritization fees from RPC telemetry samples.
 * Returns `null` if non-empty samples contain only corrupted/invalid fee values (fail-closed).
 */
export function computeFeePercentile(
  samples: readonly RecentPrioritizationFeeSample[],
  percentile: number,
): { value: number; validCount: number } | null {
  if (samples.length === 0) {
    return { value: 0, validCount: 0 };
  }

  const validFees: number[] = [];
  for (const sample of samples) {
    if (
      sample &&
      typeof sample.prioritizationFee === 'number' &&
      Number.isFinite(sample.prioritizationFee) &&
      sample.prioritizationFee >= 0
    ) {
      validFees.push(sample.prioritizationFee);
    }
  }

  if (validFees.length === 0) {
    return null;
  }

  validFees.sort((a, b) => a - b);
  const clampedP = Math.min(100, Math.max(1, percentile));
  const rankIndex = Math.min(
    validFees.length - 1,
    Math.max(0, Math.ceil((clampedP / 100) * validFees.length) - 1),
  );
  return {
    value: Math.round(validFees[rankIndex]),
    validCount: validFees.length,
  };
}

/**
 * Computes exponential backoff with injectable deterministic jitter, strictly capped at `maxBackoffMs`.
 */
export function computeExponentialBackoffMs(policy: CongestionPolicy, attempt: number): number {
  const safeAttempt = Math.max(1, Math.trunc(attempt));
  const expDelay = Math.min(policy.maxBackoffMs, policy.baseBackoffMs * 2 ** (safeAttempt - 1));
  const jitterFactor = policy.jitterFactor ?? DEFAULT_CONGESTION_POLICY.jitterFactor ?? 0.25;
  const jitterProvider = policy.jitterProvider ?? computeDeterministicJitter;
  const rawJitter = jitterProvider(safeAttempt, expDelay);
  const clampedJitter = Number.isFinite(rawJitter) ? Math.min(1, Math.max(0, rawJitter)) : 0;
  const delayWithJitter = Math.round(expDelay * (1 + clampedJitter * jitterFactor));
  return Math.min(policy.maxBackoffMs, Math.max(policy.baseBackoffMs, delayWithJitter));
}

/**
 * Creates an adaptive OOD congestion controller backed by `getRecentPrioritizationFees`.
 * Enforces a strict fee cap (`maxMicroLamportsPerCu`), exponential backoff with injectable
 * deterministic jitter, fail-closed `HOLD_OOD_FEE_CAP` degradation (never force-sends),
 * and automatic recovery when congestion normalizes.
 */
export function createAdaptiveCongestionController(
  provider: FeeTelemetryProvider,
  policyOverrides?: Partial<CongestionPolicy>,
): AdaptiveCongestionController {
  const mergedMax =
    policyOverrides?.maxMicroLamportsPerCu ?? DEFAULT_CONGESTION_POLICY.maxMicroLamportsPerCu;
  const mergedBackoffThreshold =
    policyOverrides?.backoffThresholdMicroLamportsPerCu ?? Math.floor(mergedMax * 0.8);

  const resolvedPolicy: CongestionPolicy = Object.freeze({
    percentile: policyOverrides?.percentile ?? DEFAULT_CONGESTION_POLICY.percentile,
    maxMicroLamportsPerCu: mergedMax,
    backoffThresholdMicroLamportsPerCu: mergedBackoffThreshold,
    baseBackoffMs: policyOverrides?.baseBackoffMs ?? DEFAULT_CONGESTION_POLICY.baseBackoffMs,
    maxBackoffMs: policyOverrides?.maxBackoffMs ?? DEFAULT_CONGESTION_POLICY.maxBackoffMs,
    maxBackoffAttempts:
      policyOverrides?.maxBackoffAttempts ?? DEFAULT_CONGESTION_POLICY.maxBackoffAttempts,
    jitterFactor: policyOverrides?.jitterFactor ?? DEFAULT_CONGESTION_POLICY.jitterFactor,
    jitterProvider: policyOverrides?.jitterProvider,
  });

  validateCongestionPolicy(resolvedPolicy);

  let consecutiveAttempts = 0;
  let wasDegraded = false;
  let lastDecision: FeeEnvelopeDecision | null = null;

  const evaluate = async (lockedWritableAccounts?: PublicKey[]): Promise<FeeEnvelopeDecision> => {
    let samples: readonly RecentPrioritizationFeeSample[];
    try {
      samples = await provider.getRecentPrioritizationFees(
        lockedWritableAccounts ? { lockedWritableAccounts } : undefined,
      );
    } catch (err) {
      consecutiveAttempts += 1;
      wasDegraded = true;
      const backoffMs = computeExponentialBackoffMs(resolvedPolicy, consecutiveAttempts);
      const detail = err instanceof Error ? err.message : String(err ?? 'erro desconhecido');
      const decision: FeeEnvelopeDecision = {
        decision: 'HOLD_OOD_FEE_CAP',
        observedPercentileMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu + 1,
        recommendedMicroLamportsPerCu: 0,
        maxMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu,
        backoffMs,
        attempt: consecutiveAttempts,
        sampleCount: 0,
        allowSend: false,
        recoveredFromHold: false,
        reason: `HOLD_OOD_FEE_CAP: falha ao consultar telemetria de taxas (${detail}). Envio bloqueado sem envio forçado; próxima reavaliação em ${backoffMs} ms.`,
      };
      lastDecision = decision;
      return decision;
    }

    const percentileResult = computeFeePercentile(samples, resolvedPolicy.percentile);
    if (percentileResult === null) {
      consecutiveAttempts += 1;
      wasDegraded = true;
      const backoffMs = computeExponentialBackoffMs(resolvedPolicy, consecutiveAttempts);
      const decision: FeeEnvelopeDecision = {
        decision: 'HOLD_OOD_FEE_CAP',
        observedPercentileMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu + 1,
        recommendedMicroLamportsPerCu: 0,
        maxMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu,
        backoffMs,
        attempt: consecutiveAttempts,
        sampleCount: 0,
        allowSend: false,
        recoveredFromHold: false,
        reason: `HOLD_OOD_FEE_CAP: amostras de taxa de priorização inválidas. Envio bloqueado sem envio forçado; próxima reavaliação em ${backoffMs} ms.`,
      };
      lastDecision = decision;
      return decision;
    }

    const observed = percentileResult.value;
    const backoffThreshold =
      resolvedPolicy.backoffThresholdMicroLamportsPerCu ??
      Math.floor(resolvedPolicy.maxMicroLamportsPerCu * 0.8);

    // OOD fee spike above strict cap -> fail-closed HOLD_OOD_FEE_CAP (never force-sends)
    if (observed > resolvedPolicy.maxMicroLamportsPerCu) {
      consecutiveAttempts += 1;
      wasDegraded = true;
      const backoffMs = computeExponentialBackoffMs(resolvedPolicy, consecutiveAttempts);
      const decision: FeeEnvelopeDecision = {
        decision: 'HOLD_OOD_FEE_CAP',
        observedPercentileMicroLamportsPerCu: observed,
        recommendedMicroLamportsPerCu: 0,
        maxMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu,
        backoffMs,
        attempt: consecutiveAttempts,
        sampleCount: percentileResult.validCount,
        allowSend: false,
        recoveredFromHold: false,
        reason: `HOLD_OOD_FEE_CAP: pico de taxa p${resolvedPolicy.percentile} (${observed.toLocaleString('pt-BR')} µLamports/CU) excede o teto seguro (${resolvedPolicy.maxMicroLamportsPerCu.toLocaleString('pt-BR')} µLamports/CU). Envio pausado sem envio forçado; backoff de ${backoffMs} ms.`,
      };
      lastDecision = decision;
      return decision;
    }

    // Elevated congestion approaching cap -> BACKOFF (or escalate to HOLD_OOD_FEE_CAP after maxBackoffAttempts)
    if (observed > backoffThreshold) {
      consecutiveAttempts += 1;
      wasDegraded = true;
      const backoffMs = computeExponentialBackoffMs(resolvedPolicy, consecutiveAttempts);
      if (consecutiveAttempts > resolvedPolicy.maxBackoffAttempts) {
        const decision: FeeEnvelopeDecision = {
          decision: 'HOLD_OOD_FEE_CAP',
          observedPercentileMicroLamportsPerCu: observed,
          recommendedMicroLamportsPerCu: 0,
          maxMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu,
          backoffMs,
          attempt: consecutiveAttempts,
          sampleCount: percentileResult.validCount,
          allowSend: false,
          recoveredFromHold: false,
          reason: `HOLD_OOD_FEE_CAP: congestionamento persistente após ${resolvedPolicy.maxBackoffAttempts} tentativas em backoff (${observed.toLocaleString('pt-BR')} µLamports/CU). Envio pausado sem envio forçado; reavaliação em ${backoffMs} ms.`,
        };
        lastDecision = decision;
        return decision;
      }

      const decision: FeeEnvelopeDecision = {
        decision: 'BACKOFF',
        observedPercentileMicroLamportsPerCu: observed,
        recommendedMicroLamportsPerCu: Math.min(observed, resolvedPolicy.maxMicroLamportsPerCu),
        maxMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu,
        backoffMs,
        attempt: consecutiveAttempts,
        sampleCount: percentileResult.validCount,
        allowSend: false,
        recoveredFromHold: false,
        reason: `BACKOFF: taxa p${resolvedPolicy.percentile} elevada (${observed.toLocaleString('pt-BR')} µLamports/CU; teto ${resolvedPolicy.maxMicroLamportsPerCu.toLocaleString('pt-BR')}). Aguardando ${backoffMs} ms (tentativa ${consecutiveAttempts}/${resolvedPolicy.maxBackoffAttempts}).`,
      };
      lastDecision = decision;
      return decision;
    }

    // Congestion normalized within safe envelope -> SEND (with automatic recovery flag)
    const recoveredFromHold = wasDegraded;
    consecutiveAttempts = 0;
    wasDegraded = false;
    const recommended = Math.min(observed, resolvedPolicy.maxMicroLamportsPerCu);
    const decision: FeeEnvelopeDecision = {
      decision: 'SEND',
      observedPercentileMicroLamportsPerCu: observed,
      recommendedMicroLamportsPerCu: recommended,
      maxMicroLamportsPerCu: resolvedPolicy.maxMicroLamportsPerCu,
      backoffMs: 0,
      attempt: 0,
      sampleCount: percentileResult.validCount,
      allowSend: true,
      recoveredFromHold,
      reason: recoveredFromHold
        ? `SEND: congestionamento normalizado (${recommended.toLocaleString('pt-BR')} µLamports/CU dentro do teto de ${resolvedPolicy.maxMicroLamportsPerCu.toLocaleString('pt-BR')}). Envio liberado automaticamente.`
        : `SEND: taxa adaptativa p${resolvedPolicy.percentile} em ${recommended.toLocaleString('pt-BR')} µLamports/CU dentro do envelope seguro.`,
    };
    lastDecision = decision;
    return decision;
  };

  return {
    policy: resolvedPolicy,
    evaluate,
    getLastDecision: () => lastDecision,
    reset: () => {
      consecutiveAttempts = 0;
      wasDegraded = false;
      lastDecision = null;
    },
  };
}

/**
 * Applies the adaptive priority fee from a `SEND` decision to a Solana transaction.
 * Fails closed by throwing when `decision` is `HOLD_OOD_FEE_CAP` or `BACKOFF` (never force-sends).
 */
export function applyAdaptivePriorityFee(
  transaction: Transaction,
  decision: FeeEnvelopeDecision,
  computeUnitLimit?: number,
): Transaction {
  if (!decision.allowSend || decision.decision !== 'SEND') {
    throw new Error(
      `${decision.decision}: envio bloqueado pela política de congestionamento OOD. ${decision.reason}`,
    );
  }
  if (
    !Number.isFinite(decision.recommendedMicroLamportsPerCu) ||
    decision.recommendedMicroLamportsPerCu < 0 ||
    decision.recommendedMicroLamportsPerCu > decision.maxMicroLamportsPerCu
  ) {
    throw new Error(
      `HOLD_OOD_FEE_CAP: taxa recomendada (${decision.recommendedMicroLamportsPerCu}) excede o teto seguro (${decision.maxMicroLamportsPerCu}).`,
    );
  }

  const budgetIxs: TransactionInstruction[] = [];
  if (computeUnitLimit !== undefined) {
    if (!Number.isInteger(computeUnitLimit) || computeUnitLimit <= 0) {
      throw new Error('computeUnitLimit deve ser um inteiro positivo.');
    }
    const limitData = new Uint8Array(5);
    limitData[0] = 2; // ComputeBudgetInstruction::SetComputeUnitLimit
    new DataView(limitData.buffer).setUint32(1, computeUnitLimit, true);
    budgetIxs.push(
      new TransactionInstruction({
        programId: ComputeBudgetProgram.programId,
        keys: [],
        data: Buffer.from(limitData),
      }),
    );
  }
  if (decision.recommendedMicroLamportsPerCu > 0) {
    const priceData = new Uint8Array(9);
    priceData[0] = 3; // ComputeBudgetInstruction::SetComputeUnitPrice
    new DataView(priceData.buffer).setBigUint64(
      1,
      BigInt(Math.trunc(decision.recommendedMicroLamportsPerCu)),
      true,
    );
    budgetIxs.push(
      new TransactionInstruction({
        programId: ComputeBudgetProgram.programId,
        keys: [],
        data: Buffer.from(priceData),
      }),
    );
  }

  const nextTx = new Transaction({
    feePayer: transaction.feePayer,
    recentBlockhash: transaction.recentBlockhash,
  });
  nextTx.add(...budgetIxs, ...transaction.instructions);
  assertSolanaTxPacketSize(nextTx, {
    context: 'adaptivePriorityFee',
    fallbackFeePayer: transaction.feePayer,
  });
  return nextTx;
}

export type SolanaErrorCategory =
  | 'ood_congestion'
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
  | 'backoff_adaptive'
  | 'hold_ood_fee_cap'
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
  const raw =
    error instanceof Error
      ? error.message
      : String(error ?? SOLANA_STATUS_MESSAGES.errors.unknownFallback);
  const lower = raw.toLowerCase();

  if (
    lower.includes('hold_ood_fee_cap') ||
    lower.includes('teto seguro') ||
    lower.includes('congestionamento ood')
  ) {
    return {
      category: 'ood_congestion',
      message:
        'HOLD_OOD_FEE_CAP: pico de taxa acima do teto seguro na Solana. Envio pausado automaticamente sem envio forçado até a normalização do congestionamento.',
      rawMessage: raw,
      recoveryAction: 'hold_ood_fee_cap',
    };
  }

  if (
    lower.includes('user rejected') ||
    lower.includes('rejected the request') ||
    lower.includes('user declined') ||
    lower.includes('assinatura cancelada')
  ) {
    return {
      category: 'user_rejected',
      message: SOLANA_STATUS_MESSAGES.errors.userRejected,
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
    lower.includes('airdrop limit') ||
    lower.includes('limite de requisições')
  ) {
    return {
      category: 'rate_limited',
      message: SOLANA_STATUS_MESSAGES.errors.rateLimited,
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
      message: SOLANA_STATUS_MESSAGES.errors.insufficientFunds,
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
      message: SOLANA_STATUS_MESSAGES.errors.rpcUnreachable,
      rawMessage: raw,
      recoveryAction: 'failover_rpc',
      onboardingStep: 1,
    };
  }

  if (lower.includes('program that does not exist') || lower.includes('executable')) {
    return {
      category: 'program_missing',
      message: SOLANA_STATUS_MESSAGES.errors.programMissing,
      rawMessage: raw,
      recoveryAction: 'open_rpc_wizard',
      onboardingStep: 1,
    };
  }

  return {
    category: 'unknown',
    message: raw,
    rawMessage: raw,
    recoveryAction: 'backoff_adaptive',
  };
}

/**
 * Normalizes Solana wallet and RPC errors into actionable pt-BR messages.
 */
export function formatSolanaError(error: unknown): string {
  return classifySolanaError(error).message;
}
