import { describe, expect, it } from "vitest";
import { PublicKey } from "@solana/web3.js";
import {
    parseSettlementVoucherJson,
    validateSettlementVoucher,
} from "./settlementVoucher";

const VALID_AUTHORITY = new PublicKey(new Uint8Array(32).fill(5)).toBase58();
const OTHER_AUTHORITY = new PublicKey(new Uint8Array(32).fill(9)).toBase58();
const VALID_SETTLEMENT_ID = "ab".repeat(32);
const VALID_SIGNATURE = "cd".repeat(64);

describe("settlementVoucher parser and live validator", () => {
    it("parses valid camelCase and snake_case JSON vouchers", () => {
        const camel = parseSettlementVoucherJson(
            JSON.stringify({
                authority: VALID_AUTHORITY,
                settlementId: VALID_SETTLEMENT_ID,
                expirySlot: 532876629,
                signature: VALID_SIGNATURE,
            }),
        );
        expect(camel.ok).toBe(true);
        if (camel.ok) {
            expect(camel.fields.authority).toBe(VALID_AUTHORITY);
            expect(camel.fields.expirySlot).toBe("532876629");
        }

        const snake = parseSettlementVoucherJson(
            JSON.stringify({
                checkpoint_authority: VALID_AUTHORITY,
                settlement_id: VALID_SETTLEMENT_ID,
                expiry_slot: "532876700",
                voucher_signature: VALID_SIGNATURE,
            }),
        );
        expect(snake.ok).toBe(true);
        if (snake.ok) {
            expect(snake.fields.authority).toBe(VALID_AUTHORITY);
            expect(snake.fields.expirySlot).toBe("532876700");
        }
    });

    it("rejects empty, malformed, or incomplete JSON vouchers with plain-language warnings", () => {
        const empty = parseSettlementVoucherJson("   ");
        expect(empty.ok).toBe(false);

        const malformed = parseSettlementVoucherJson("{not-valid-json");
        expect(malformed.ok).toBe(false);
        if (!malformed.ok) {
            expect(malformed.error).toMatch(/malformado/i);
        }

        const missing = parseSettlementVoucherJson(
            JSON.stringify({ authority: VALID_AUTHORITY }),
        );
        expect(missing.ok).toBe(false);
        if (!missing.ok) {
            expect(missing.error).toMatch(/incompleto/i);
        }
    });

    it("validates matching authority and computes remaining slots against telemetry.slot", () => {
        const result = validateSettlementVoucher({
            fields: {
                authority: VALID_AUTHORITY,
                settlementId: VALID_SETTLEMENT_ID,
                expirySlot: "532876629",
                signature: VALID_SIGNATURE,
            },
            checkpointAuthority: VALID_AUTHORITY,
            currentSlot: 532876487,
        });

        expect(result.isValid).toBe(true);
        expect(result.authorityStatus).toBe("valid");
        expect(result.expiryStatus).toBe("valid");
        expect(result.remainingSlots).toBe(142n);
        expect(result.parsedVoucher?.authority.toBase58()).toBe(
            VALID_AUTHORITY,
        );
        expect(result.blockingError).toBeNull();
    });

    it("blocks when voucher authority does not match mmrCheckpoint.authority", () => {
        const result = validateSettlementVoucher({
            fields: {
                authority: OTHER_AUTHORITY,
                settlementId: VALID_SETTLEMENT_ID,
                expirySlot: "532876629",
                signature: VALID_SIGNATURE,
            },
            checkpointAuthority: VALID_AUTHORITY,
            currentSlot: 532876487,
        });

        expect(result.isValid).toBe(false);
        expect(result.authorityStatus).toBe("mismatch");
        expect(result.blockingError).toMatch(
            /não corresponde ao checkpoint ativo/i,
        );
    });

    it("blocks when expirySlot is lower than current telemetry.slot", () => {
        const result = validateSettlementVoucher({
            fields: {
                authority: VALID_AUTHORITY,
                settlementId: VALID_SETTLEMENT_ID,
                expirySlot: "532876400",
                signature: VALID_SIGNATURE,
            },
            checkpointAuthority: VALID_AUTHORITY,
            currentSlot: 532876487,
        });

        expect(result.isValid).toBe(false);
        expect(result.expiryStatus).toBe("expired");
        expect(result.blockingError).toMatch(/expirado/i);
    });
});
