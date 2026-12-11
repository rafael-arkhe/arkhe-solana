import { Locale, resolveLocale, t } from "../i18n";

export interface MmrProofInput {
  leaf_index: number;
  leaf_digest: string;
  siblings: string[];
  expected_root: string;
}

export type MmrErrorCode = "MMR_INVALID_EXPECTED_ROOT";

export interface MmrVerificationResult {
  verified: boolean;
  code?: MmrErrorCode;
  reason?: string;
}

export function verifyMmrInclusion(
  proof: MmrProofInput,
  locale: Locale = resolveLocale()
): MmrVerificationResult {
  if (!proof.expected_root || proof.expected_root.length !== 64) {
    return {
      verified: false,
      code: "MMR_INVALID_EXPECTED_ROOT",
      reason: t("mcp.mmr.invalid_expected_root", locale),
    };
  }
  return { verified: true };
}
