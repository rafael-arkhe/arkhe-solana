import { Buffer } from 'buffer';
import {
  Connection,
  PublicKey,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from '@solana/web3.js';
import { IDL } from './arkhe_verify';
import { bytesToHex, getArkheProgramId, hexToBytes } from '../solana/config';

export interface SerializedInclusionProofInput {
  expectedRoot: Uint8Array;
  leafIndex: bigint;
  totalLeaves: bigint;
  hashes: Uint8Array[];
  directions: string[];
}

export const MIN_SERIALIZED_PROOF_BYTES = 32 + 8 + 8 + 4 + 4;
export const MAX_INCLUSION_PROOF_HASHES = 128;

export interface WorkAccount {
  pda: string;
  authority: string;
  recordHash: Uint8Array;
  recordHashHex: string;
  metadataUri: string;
  bump: number;
}

export type AnchorInstructionName = 'anchorRecord' | 'verifyInclusion' | 'settleRoyalty';

const WORK_SEED = new TextEncoder().encode('work');
const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

/**
 * Converts camelCase IDL instruction names (e.g. `anchorRecord`) to Anchor's
 * canonical snake_case discriminator preimage (`global:anchor_record`).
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

/**
 * Derives the deterministic `Work` PDA: seeds = [b"work", record_hash].
 */
export function deriveWorkPda(
  recordHash: Uint8Array,
  programId: PublicKey = getArkheProgramId()
): [PublicKey, number] {
  return PublicKey.findProgramAddressSync([WORK_SEED, recordHash], programId);
}

/**
 * Decodes an on-chain Anchor `Work` account buffer according to the `IDL.accounts[0]` layout:
 * - [0..8]: 8-byte Anchor account discriminator
 * - [8..40]: authority (Pubkey, 32 bytes)
 * - recordHash: Vec<u8> (u32 LE len + bytes)
 * - metadataUri: String (u32 LE len + utf8 bytes)
 * - bump: u8
 */
export function decodeWorkAccountData(pda: PublicKey, raw: Uint8Array): WorkAccount {
  if (raw.length < 8 + 32 + 4 + 4 + 1) {
    throw new Error('Dados da conta Work truncados ou inválidos.');
  }
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  let offset = 8; // skip 8-byte Anchor discriminator

  const authority = new PublicKey(raw.slice(offset, offset + 32)).toBase58();
  offset += 32;

  const hashLen = view.getUint32(offset, true);
  offset += 4;
  if (offset + hashLen > raw.length) {
    throw new Error('Comprimento de recordHash inválido na conta Work.');
  }
  const recordHash = raw.slice(offset, offset + hashLen);
  offset += hashLen;

  if (offset + 4 > raw.length) {
    throw new Error('Comprimento de metadataUri ausente na conta Work.');
  }
  const uriLen = view.getUint32(offset, true);
  offset += 4;
  if (offset + uriLen + 1 > raw.length) {
    throw new Error('Comprimento de metadataUri inválido na conta Work.');
  }
  const metadataUri = textDecoder.decode(raw.slice(offset, offset + uriLen));
  offset += uriLen;

  const bump = raw[offset];

  return {
    pda: pda.toBase58(),
    authority,
    recordHash,
    recordHashHex: bytesToHex(recordHash),
    metadataUri,
    bump,
  };
}

/**
 * Encodes a `Work` account payload (useful for testing and local verification).
 */
export async function encodeWorkAccountData(work: {
  authority: PublicKey;
  recordHash: Uint8Array;
  metadataUri: string;
  bump: number;
}): Promise<Uint8Array> {
  const discriminator = await computeAnchorDiscriminator('account', IDL.accounts[0].name);
  return concatBytes([
    discriminator,
    work.authority.toBytes(),
    encodeBorshBytes(work.recordHash),
    encodeBorshString(work.metadataUri),
    new Uint8Array([work.bump & 0xff]),
  ]);
}

function getIdlInstruction(name: AnchorInstructionName) {
  const ix = IDL.instructions.find((item) => item.name === name);
  if (!ix) {
    throw new Error(`Instrução ${name} não encontrada no IDL arkhe_verify.`);
  }
  return ix;
}

/**
 * Builds an unsigned `anchorRecord` transaction for the `arkhe_verify` Anchor program.
 */
export async function buildAnchorRecordTx(params: {
  authority: PublicKey;
  recordHash: Uint8Array;
  metadataUri: string;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction; workPda: PublicKey; bump: number }> {
  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('anchorRecord');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [workPda, bump] = deriveWorkPda(params.recordHash, programId);

  const data = concatBytes([
    discriminator,
    encodeBorshBytes(params.recordHash),
    encodeBorshString(params.metadataUri),
  ]);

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

/**
 * Builds an unsigned `verifyInclusion` transaction for the `arkhe_verify` Anchor program.
 */
export async function buildVerifyInclusionTx(params: {
  authority: PublicKey;
  recordHash: Uint8Array;
  proof: Uint8Array;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction; workPda: PublicKey; bump: number }> {
  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('verifyInclusion');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));
  const [workPda, bump] = deriveWorkPda(params.recordHash, programId);

  const data = concatBytes([
    discriminator,
    encodeBorshBytes(params.recordHash),
    encodeBorshBytes(params.proof),
  ]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: workPda, isSigner: false, isWritable: true },
      { pubkey: params.authority, isSigner: true, isWritable: false },
    ],
    data: Buffer.from(data),
  });

  const transaction = new Transaction().add(instruction);
  return { transaction, workPda, bump };
}

/**
 * Builds an unsigned `settleRoyalty` transaction for the `arkhe_verify` Anchor program.
 */
export async function buildSettleRoyaltyTx(params: {
  workPda: PublicKey;
  payer: PublicKey;
  recipient: PublicKey;
  amountLamports: bigint;
  programId?: PublicKey;
}): Promise<{ transaction: Transaction }> {
  const programId = params.programId ?? getArkheProgramId();
  const idlIx = getIdlInstruction('settleRoyalty');
  const discriminator = await computeAnchorDiscriminator('global', toSnakeCase(idlIx.name));

  const data = concatBytes([discriminator, encodeU64LE(params.amountLamports)]);

  const instruction = new TransactionInstruction({
    programId,
    keys: [
      { pubkey: params.workPda, isSigner: false, isWritable: true },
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
 * Queries on-chain `Work` PDA accounts owned by `arkhe_verify`.
 * Optionally filters by `authority` public key at byte offset 8.
 */
export async function fetchWorkAccounts(
  connection: Connection,
  authority?: PublicKey | null,
  programId: PublicKey = getArkheProgramId()
): Promise<WorkAccount[]> {
  const discriminator = await computeAnchorDiscriminator('account', IDL.accounts[0].name);
  const filters: Array<{ memcmp: { offset: number; bytes: string } }> = [];

  // Filter by authority at offset 8 if a wallet is connected
  if (authority) {
    filters.push({
      memcmp: {
        offset: 8,
        bytes: authority.toBase58(),
      },
    });
  }

  const rawAccounts = await connection.getProgramAccounts(programId, {
    commitment: 'confirmed',
    filters,
  });

  const works: WorkAccount[] = [];
  for (const { pubkey, account } of rawAccounts) {
    const data = new Uint8Array(account.data);
    if (data.length < 8) continue;
    let matchesDiscriminator = true;
    for (let i = 0; i < 8; i++) {
      if (data[i] !== discriminator[i]) {
        matchesDiscriminator = false;
        break;
      }
    }
    if (!matchesDiscriminator) continue;
    try {
      works.push(decodeWorkAccountData(pubkey, data));
    } catch {
      // Ignore malformed accounts that don't match Work struct
    }
  }

  return works;
}

/**
 * Fetches and decodes a single `Work` account by its PDA address.
 */
export async function fetchWorkByPda(
  connection: Connection,
  workPda: PublicKey
): Promise<WorkAccount | null> {
  const info = await connection.getAccountInfo(workPda, 'confirmed');
  if (!info) return null;
  return decodeWorkAccountData(workPda, new Uint8Array(info.data));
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
