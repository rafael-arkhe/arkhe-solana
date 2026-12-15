import { PublicKey } from "@solana/web3.js";
import type { SignedSettlementVoucher } from "../anchor/client";
import { hexToBytes } from "./config";

export interface VoucherDraftFields {
    authority: string;
    settlementId: string;
    expirySlot: string;
    signature: string;
}

export interface ParsedVoucherJsonResult {
    ok: true;
    fields: VoucherDraftFields;
}

export interface ParsedVoucherJsonError {
    ok: false;
    error: string;
}

export type ParseVoucherJsonOutcome =
    | ParsedVoucherJsonResult
    | ParsedVoucherJsonError;

export type AuthorityCheckStatus =
    | "valid"
    | "mismatch"
    | "unverified"
    | "invalid"
    | "missing";
export type ExpiryCheckStatus =
    | "valid"
    | "expired"
    | "pending_telemetry"
    | "invalid"
    | "missing";

export interface VoucherValidationResult {
    isValid: boolean;
    authorityStatus: AuthorityCheckStatus;
    expiryStatus: ExpiryCheckStatus;
    remainingSlots: bigint | null;
    expirySlot: bigint | null;
    parsedVoucher: SignedSettlementVoucher | null;
    blockingError: string | null;
}

function readStringField(
    obj: Record<string, unknown>,
    keys: readonly string[],
): string | null {
    for (const key of keys) {
        const val = obj[key];
        if (typeof val === "string" && val.trim().length > 0) {
            return val.trim();
        }
    }
    return null;
}

function readSlotField(
    obj: Record<string, unknown>,
    keys: readonly string[],
): string | null {
    for (const key of keys) {
        const val = obj[key];
        if (typeof val === "number" && Number.isInteger(val) && val >= 0) {
            return String(val);
        }
        if (typeof val === "string" && /^\d+$/.test(val.trim())) {
            return val.trim();
        }
    }
    return null;
}

/**
 * Parses an imported or pasted JSON voucher payload into normalized string fields.
 * Supports both camelCase (`settlementId`, `expirySlot`) and snake_case (`settlement_id`, `expiry_slot`).
 */
export function parseSettlementVoucherJson(
    rawJson: string,
): ParseVoucherJsonOutcome {
    const trimmed = rawJson.trim();
    if (!trimmed) {
        return {
            ok: false,
            error: "O conteúdo do voucher está vazio. Importe um arquivo voucher.json ou cole o JSON.",
        };
    }

    let parsed: unknown;
    try {
        parsed = JSON.parse(trimmed);
    } catch {
        return {
            ok: false,
            error: "O JSON do voucher está malformado. Verifique a sintaxe e tente novamente.",
        };
    }

    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        return {
            ok: false,
            error: "O arquivo de voucher deve conter um objeto JSON com autoridade, identificador, slot de expiração e assinatura.",
        };
    }

    const record = parsed as Record<string, unknown>;
    const authority = readStringField(record, [
        "authority",
        "checkpointAuthority",
        "checkpoint_authority",
    ]);
    const settlementId = readStringField(record, [
        "settlementId",
        "settlement_id",
    ]);
    const expirySlot = readSlotField(record, ["expirySlot", "expiry_slot"]);
    const signature = readStringField(record, [
        "signature",
        "voucherSignature",
        "voucher_signature",
    ]);

    const missing: string[] = [];
    if (!authority) missing.push("authority");
    if (!settlementId) missing.push("settlementId");
    if (!expirySlot) missing.push("expirySlot");
    if (!signature) missing.push("signature");

    if (missing.length > 0) {
        return {
            ok: false,
            error: `O JSON do voucher está incompleto. Campos obrigatórios ausentes ou inválidos: ${missing.join(", ")}.`,
        };
    }

    return {
        ok: true,
        fields: {
            authority: authority!,
            settlementId: settlementId!,
            expirySlot: expirySlot!,
            signature: signature!,
        },
    };
}

/**
 * Validates voucher fields live against the active MMR checkpoint authority and current Solana slot.
 */
export function validateSettlementVoucher(params: {
    fields: VoucherDraftFields;
    checkpointAuthority: string | null;
    currentSlot: number | null;
}): VoucherValidationResult {
    const { fields, checkpointAuthority, currentSlot } = params;

    const trimmedAuthority = fields.authority.trim();
    const trimmedSettlementId = fields.settlementId.trim();
    const trimmedExpirySlot = fields.expirySlot.trim();
    const trimmedSignature = fields.signature.trim();

    // 1. Validate authority PublicKey and compare against mmrCheckpoint.authority
    let authorityKey: PublicKey | null = null;
    let authorityStatus: AuthorityCheckStatus = "missing";
    let authorityError: string | null = null;

    if (!trimmedAuthority) {
        authorityStatus = "missing";
        authorityError =
            "Anexe um voucher JSON válido ou preencha a autoridade emissora nos campos manuais.";
    } else {
        try {
            authorityKey = new PublicKey(trimmedAuthority);
            if (checkpointAuthority) {
                if (authorityKey.toBase58() === checkpointAuthority) {
                    authorityStatus = "valid";
                } else {
                    authorityStatus = "mismatch";
                    authorityError =
                        "A autoridade do voucher não corresponde ao checkpoint ativo. Verifique o emissor antes de continuar.";
                }
            } else {
                authorityStatus = "unverified";
            }
        } catch {
            authorityStatus = "invalid";
            authorityError =
                "A chave pública da autoridade do voucher é inválida.";
        }
    }

    // 2. Validate expirySlot and compare against telemetry.slot
    let expirySlot: bigint | null = null;
    let expiryStatus: ExpiryCheckStatus = "missing";
    let remainingSlots: bigint | null = null;
    let expiryError: string | null = null;

    if (!trimmedExpirySlot) {
        expiryStatus = "missing";
        expiryError = "Informe o slot de expiração do voucher.";
    } else if (!/^\d+$/.test(trimmedExpirySlot)) {
        expiryStatus = "invalid";
        expiryError =
            "O slot de expiração deve ser um número inteiro positivo.";
    } else {
        expirySlot = BigInt(trimmedExpirySlot);
        if (currentSlot !== null) {
            const currentSlotBig = BigInt(currentSlot);
            if (expirySlot < currentSlotBig) {
                expiryStatus = "expired";
                remainingSlots = 0n;
                expiryError = `Voucher expirado no slot ${expirySlot.toLocaleString("pt-BR")} (slot atual: ${currentSlot.toLocaleString("pt-BR")}). Solicite um novo voucher antes de assinar.`;
            } else {
                expiryStatus = "valid";
                remainingSlots = expirySlot - currentSlotBig;
            }
        } else {
            expiryStatus = "pending_telemetry";
        }
    }

    // 3. Validate settlementId (32 bytes / 64 hex)
    let settlementIdBytes: Uint8Array | null = null;
    let settlementIdError: string | null = null;
    if (!trimmedSettlementId) {
        settlementIdError =
            "Informe o identificador único da liquidação (64 caracteres hexadecimais).";
    } else {
        try {
            const bytes = hexToBytes(trimmedSettlementId);
            if (bytes.length !== 32) {
                settlementIdError =
                    "O identificador da liquidação deve conter exatamente 32 bytes (64 caracteres hexadecimais).";
            } else {
                settlementIdBytes = bytes;
            }
        } catch {
            settlementIdError =
                "Identificador da liquidação inválido. Use 64 caracteres hexadecimais.";
        }
    }

    // 4. Validate Ed25519 signature (64 bytes / 128 hex)
    let signatureBytes: Uint8Array | null = null;
    let signatureError: string | null = null;
    if (!trimmedSignature) {
        signatureError =
            "Informe a assinatura do voucher (128 caracteres hexadecimais).";
    } else {
        try {
            const bytes = hexToBytes(trimmedSignature);
            if (bytes.length !== 64) {
                signatureError =
                    "A assinatura do voucher deve conter exatamente 64 bytes (128 caracteres hexadecimais).";
            } else {
                signatureBytes = bytes;
            }
        } catch {
            signatureError =
                "Assinatura do voucher inválida. Use 128 caracteres hexadecimais.";
        }
    }

    const blockingError =
        authorityError ??
        expiryError ??
        settlementIdError ??
        signatureError ??
        null;

    const isValid =
        blockingError === null &&
        authorityKey !== null &&
        expirySlot !== null &&
        settlementIdBytes !== null &&
        signatureBytes !== null;

    return {
        isValid,
        authorityStatus,
        expiryStatus,
        remainingSlots,
        expirySlot,
        parsedVoucher: isValid
            ? {
                  authority: authorityKey!,
                  settlementId: settlementIdBytes!,
                  expirySlot: expirySlot!,
                  signature: signatureBytes!,
              }
            : null,
        blockingError,
    };
}
