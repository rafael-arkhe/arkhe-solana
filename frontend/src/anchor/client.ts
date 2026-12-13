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
import { IDL } from './arkhe_verify';
import {
  SPL_MEMO_PROGRAM_ID,
  bytesToHex,
  getArkheProgramId,
  hexToBytes,
} from '../solana/config';

export const ARKHE_MEMO_VERSION = 'arkhe-memo-v1' as const;
export const MAX_METADATA_URI_BYTES = 512;
export const MAX_SPL_MEMO_BYTES = 800;
export const SOLANA_TX_PACKET_LIMIT_BYTES = 1232;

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
  root: Uint8Array;
  rootHex: string;
  leafCount: bigint;
  updatedAtSlot: bigint;
  bump: number;
}

export type AnchorInstructionName = 'anchorMemo' | 'postMmrRoot' | 'settleRoyalty';

const MMR_ROOT_SEED = new TextEncoder().encode('mmr_root');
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
 * - [40..72]: root ([u8; 32], 32 bytes)
 * - [72..80]: leaf_count (u64 LE)
 * - [80..88]: updated_at_slot (u64 LE)
 * - [88]: bump (u8)
 */
export function decodeMmrRootCheckpointData(
  pda: PublicKey,
  raw: Uint8Array
): MmrRootCheckpointAccount {
  if (raw.length < 89) {
    throw new Error('Dados da conta MmrRootCheckpoint truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const authority = new PublicKey(raw.slice(8, 40)).toBase58();
  const root = raw.slice(40, 72);
  const leafCount = view.getBigUint64(72, true);
  const updatedAtSlot = view.getBigUint64(80, true);
  const bump = raw[88];

  return {
    pda: pda.toBase58(),
    authority,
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
  root: Uint8Array;
  leafCount: bigint;
  updatedAtSlot: bigint;
  bump: number;
}): Promise<Uint8Array> {
  assertValid32ByteHash(checkpoint.root, 'Raiz MMR');
  const discriminator = await computeAnchorDiscriminator('account', IDL.accounts[0].name);
  return concatBytes([
    discriminator,
    checkpoint.authority.toBytes(),
    checkpoint.root,
    encodeU64LE(checkpoint.leafCount),
    encodeU64LE(checkpoint.updatedAtSlot),
    new Uint8Array([checkpoint.bump & 0xff]),
  ]);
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
  if (!info || info.data.length < 89) return null;

  const data = new Uint8Array(info.data);
  const discriminator = await computeAnchorDiscriminator('account', IDL.accounts[0].name);
  for (let i = 0; i < 8; i++) {
    if (data[i] !== discriminator[i]) {
      return null;
    }
  }
  return decodeMmrRootCheckpointData(checkpointPda, data);
}

function getIdlInstruction(name: 'postMmrRoot' | 'settleRoyalty') {
  const ix = IDL.instructions.find((item) => item.name === name);
  if (!ix) {
    throw new Error(`Instrução ${name} não encontrada no IDL arkhe_verify.`);
  }
  return ix;
}

/**
 * Builds an unsigned `postMmrRoot` transaction for the minimal `arkhe_verify` Anchor program.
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
      { pubkey: params.authority, isSigner: true, isWritable: true },
      { pubkey: SystemProgram.programId, isSigner: false, isWritable: false },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, checkpointPda, bump };
}

/**
 * Builds an unsigned `settleRoyalty` transaction for the minimal `arkhe_verify` Anchor program.
 * Transfers SOL from `payer` to `recipient` via System Program CPI and emits a
 * `RoyaltySettledEvent` bound to `recordHash`.
 */
export async function buildSettleRoyaltyTx(params: {
  recordHash: Uint8Array;
  payer: PublicKey;
  recipient: PublicKey;
  amountLamports: bigint;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction }> {
  assertValid32ByteHash(params.recordHash, 'Resumo BLAKE3 da obra');
  if (params.amountLamports <= 0n) {
    throw new Error('O valor do royalty deve ser maior que zero lamports.');
  }

  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('settleRoyalty');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));

  const data = concatBytes([
    discriminator,
    params.recordHash,
    encodeU64LE(params.amountLamports),
  ]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: params.payer, isSigner: true, isWritable: true },
      { pubkey: params.recipient, isSigner: false, isWritable: true },
      { pubkey: SystemProgram.programId, isSigner: false, isWritable: false },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction };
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

export interface SerializedInclusionProofInput {
  expectedRoot: Uint8Array;
  leafIndex: bigint;
  totalLeaves: bigint;
  hashes: Uint8Array[];
  directions: string[];
}

export const MIN_SERIALIZED_PROOF_BYTES = 32 + 8 + 8 + 4 + 4;
export const MAX_INCLUSION_PROOF_HASHES = 128;

function encodeU32LE(value: number): Uint8Array {
  const buf = new Uint8Array(4);
  new DataView(buf.buffer).setUint32(0, value, true);
  return buf;
}

function encodeBorshBytes(bytes: Uint8Array): Uint8Array {
  return concatBytes([encodeU32LE(bytes.length), bytes]);
}

function encodeBorshString(str: string): Uint8Array {
  return encodeBorshBytes(textEncoder.encode(str));
}

/**
 * Encodes an `AKG-MMR-v2` inclusion proof into the exact Borsh layout expected by
 * `arkhe_verify::verify_inclusion` (`SerializedInclusionProof`).
 */
export function encodeSerializedInclusionProof(proof: SerializedInclusionProofInput): Uint8Array {
  if (proof.expectedRoot.length !== 32) {
    throw new Error('A raiz esperada (expectedRoot) deve ter exatamente 32 bytes.');
  }
  if (proof.totalLeaves <= 0n) {
    throw new Error('totalLeaves deve ser maior que zero.');
  }
  if (proof.leafIndex < 0n || proof.leafIndex >= proof.totalLeaves) {
    throw new Error('leafIndex está fora dos limites de totalLeaves.');
  }
  if (
    proof.hashes.length > MAX_INCLUSION_PROOF_HASHES ||
    proof.directions.length > MAX_INCLUSION_PROOF_HASHES
  ) {
    throw new Error(`A prova excede o limite máximo de ${MAX_INCLUSION_PROOF_HASHES} hashes.`);
  }
  if (proof.hashes.length !== proof.directions.length) {
    throw new Error('A quantidade de hashes e direções da prova deve ser idêntica.');
  }
  for (const h of proof.hashes) {
    if (h.length !== 32) {
      throw new Error('Cada hash intermediário da prova deve ter exatamente 32 bytes.');
    }
  }

  return concatBytes([
    proof.expectedRoot,
    encodeU64LE(proof.leafIndex),
    encodeU64LE(proof.totalLeaves),
    encodeU32LE(proof.hashes.length),
    ...proof.hashes,
    encodeU32LE(proof.directions.length),
    ...proof.directions.map((dir) => encodeBorshString(dir)),
  ]);
}

/**
 * Parses a user-supplied serialized `AKG-MMR-v2` inclusion proof from either:
 * - A hex-encoded Borsh `SerializedInclusionProof` payload (>= 56 bytes), or
 * - A JSON object containing `expected_root` (or `expectedRoot`), `leaf_index` (`leafIndex`),
 *   `total_leaves` (`totalLeaves`), `hashes`, and `directions`.
 *
 * Rejects empty or malformed payloads before constructing a Solana transaction.
 */
export function parseInclusionProofInput(rawInput: string): Uint8Array {
  const trimmed = rawInput.trim();
  if (!trimmed) {
    throw new Error(
      'Informe uma prova de inclusão AKG-MMR-v2 válida (hexadecimal Borsh ou JSON) antes de enviar verifyInclusion.'
    );
  }

  if (trimmed.startsWith('{')) {
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(trimmed) as Record<string, unknown>;
    } catch {
      throw new Error('JSON de prova AKG-MMR-v2 inválido. Verifique a sintaxe do payload.');
    }

    const rootHex = parsed.expected_root ?? parsed.expectedRoot;
    const leafIdxRaw = parsed.leaf_index ?? parsed.leafIndex;
    const totalLeavesRaw = parsed.total_leaves ?? parsed.totalLeaves;
    const hashesRaw = parsed.hashes;
    const directionsRaw = parsed.directions;

    if (
      typeof rootHex !== 'string' ||
      (typeof leafIdxRaw !== 'number' && typeof leafIdxRaw !== 'string') ||
      (typeof totalLeavesRaw !== 'number' && typeof totalLeavesRaw !== 'string') ||
      !Array.isArray(hashesRaw) ||
      !Array.isArray(directionsRaw)
    ) {
      throw new Error(
        'JSON de prova AKG-MMR-v2 incompleto. Informe expected_root, leaf_index, total_leaves, hashes e directions.'
      );
    }

    const hashes = hashesRaw.map((entry) => {
      if (typeof entry !== 'string') {
        throw new Error('Todos os itens de hashes na prova JSON devem ser strings hexadecimais.');
      }
      return hexToBytes(entry);
    });
    const directions = directionsRaw.map((entry) => {
      if (typeof entry !== 'string') {
        throw new Error('Todos os itens de directions na prova JSON devem ser strings.');
      }
      return entry;
    });

    return encodeSerializedInclusionProof({
      expectedRoot: hexToBytes(rootHex),
      leafIndex: BigInt(leafIdxRaw),
      totalLeaves: BigInt(totalLeavesRaw),
      hashes,
      directions,
    });
  }

  const cleanedHex = trimmed.replace(/^0x/i, '');
  if (cleanedHex.length === 0 || cleanedHex.length % 2 !== 0 || !/^[0-9a-fA-F]+$/.test(cleanedHex)) {
    throw new Error(
      'Formato de prova inválido. Informe bytes hexadecimais Borsh válidos ou um objeto JSON AKG-MMR-v2.'
    );
  }

  const bytes = hexToBytes(cleanedHex);
  if (bytes.length < MIN_SERIALIZED_PROOF_BYTES) {
    throw new Error(
      `Prova serializada muito curta (${bytes.length} bytes). Uma prova AKG-MMR-v2 Borsh requer no mínimo ${MIN_SERIALIZED_PROOF_BYTES} bytes.`
    );
  }

  return bytes;
}

