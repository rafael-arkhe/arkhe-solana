import { PublicKey } from '@solana/web3.js';
import { hexToBytes } from './config';

export interface ParsedVoucherFields {
  authority: string;
  settlementId: string;
  expirySlot: string;
  signature: string;
}

export interface ValidatedVoucherData {
  authority: PublicKey;
  settlementId: Uint8Array;
  expirySlot: bigint;
  signature: Uint8Array;
  normalized: ParsedVoucherFields;
}

export type VoucherValidationResult =
  | { valid: true; data: ValidatedVoucherData }
  | { valid: false; error: string };

function normalizeHex(input: string): string {
  return input.trim().replace(/^0x/i, '').toLowerCase();
}

export function validateVoucherFields(fields: ParsedVoucherFields): VoucherValidationResult {
  const trimmedAuthority = fields.authority.trim();
  if (!trimmedAuthority) {
    return {
      valid: false,
      error: 'Informe a chave pública da autoridade do voucher.',
    };
  }

  let authority: PublicKey;
  try {
    authority = new PublicKey(trimmedAuthority);
  } catch {
    return {
      valid: false,
      error: 'Chave pública da autoridade do voucher inválida.',
    };
  }

  const normalizedSettlementId = normalizeHex(fields.settlementId);
  let settlementId: Uint8Array;
  try {
    settlementId = hexToBytes(normalizedSettlementId);
    if (settlementId.length !== 32) {
      return {
        valid: false,
        error:
          'O identificador de liquidação deve conter exatamente 32 bytes (64 caracteres hexadecimais).',
      };
    }
  } catch {
    return {
      valid: false,
      error: 'Identificador de liquidação inválido. Use 64 caracteres hexadecimais.',
    };
  }

  const trimmedSlot = fields.expirySlot.trim();
  if (!/^\d+$/.test(trimmedSlot)) {
    return {
      valid: false,
      error: 'Informe um slot de expiração numérico válido.',
    };
  }
  const expirySlot = BigInt(trimmedSlot);

  const normalizedSignature = normalizeHex(fields.signature);
  let signature: Uint8Array;
  try {
    signature = hexToBytes(normalizedSignature);
    if (signature.length !== 64) {
      return {
        valid: false,
        error:
          'A assinatura Ed25519 do voucher deve conter exatamente 64 bytes (128 caracteres hexadecimais).',
      };
    }
  } catch {
    return {
      valid: false,
      error: 'Assinatura Ed25519 do voucher inválida. Use 128 caracteres hexadecimais.',
    };
  }

  return {
    valid: true,
    data: {
      authority,
      settlementId,
      expirySlot,
      signature,
      normalized: {
        authority: authority.toBase58(),
        settlementId: normalizedSettlementId,
        expirySlot: expirySlot.toString(),
        signature: normalizedSignature,
      },
    },
  };
}

export function parseSignedVoucherJson(rawJson: string): VoucherValidationResult {
  const trimmed = rawJson.trim();
  if (!trimmed) {
    return {
      valid: false,
      error: 'Cole ou selecione um arquivo JSON de voucher válido.',
    };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return {
      valid: false,
      error: 'JSON do voucher inválido. Verifique a formatação e tente novamente.',
    };
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return {
      valid: false,
      error:
        'O voucher precisa ser um objeto JSON com authority, settlementId, expirySlot e signature.',
    };
  }

  const record = parsed as Record<string, unknown>;
  const rawAuthority = record.authority;
  const rawSettlementId = record.settlementId ?? record.settlement_id;
  const rawExpirySlot = record.expirySlot ?? record.expiry_slot;
  const rawSignature = record.signature;

  if (typeof rawAuthority !== 'string') {
    return {
      valid: false,
      error:
        'O campo "authority" do voucher é obrigatório e deve ser uma chave pública Solana em texto.',
    };
  }

  if (typeof rawSettlementId !== 'string') {
    return {
      valid: false,
      error:
        'O campo "settlementId" do voucher é obrigatório e deve conter 64 caracteres hexadecimais.',
    };
  }

  let expirySlotStr: string;
  if (typeof rawExpirySlot === 'number') {
    if (!Number.isSafeInteger(rawExpirySlot) || rawExpirySlot < 0) {
      return {
        valid: false,
        error: 'O campo "expirySlot" do voucher deve ser um número inteiro não negativo.',
      };
    }
    expirySlotStr = String(rawExpirySlot);
  } else if (typeof rawExpirySlot === 'string') {
    expirySlotStr = rawExpirySlot;
  } else {
    return {
      valid: false,
      error: 'O campo "expirySlot" do voucher é obrigatório e deve ser numérico.',
    };
  }

  if (typeof rawSignature !== 'string') {
    return {
      valid: false,
      error:
        'O campo "signature" do voucher é obrigatório e deve conter 128 caracteres hexadecimais.',
    };
  }

  return validateVoucherFields({
    authority: rawAuthority,
    settlementId: rawSettlementId,
    expirySlot: expirySlotStr,
    signature: rawSignature,
  });
}
