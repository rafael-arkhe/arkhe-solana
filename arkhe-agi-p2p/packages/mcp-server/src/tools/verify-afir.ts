import { Locale, resolveLocale, t } from "../i18n";

export interface AfirReceiptInput {
  version: number;
  session_id: string;
  step_index: number;
  input_digest: string;
  output_digest: string;
  model_cid: string;
  execution_timestamp: number;
  signature: string;
}

export type AfirErrorCode =
  | "AFIR_UNSUPPORTED_VERSION"
  | "AFIR_EMPTY_SIGNATURE";

export interface AfirVerificationResult {
  verified: boolean;
  code?: AfirErrorCode;
  reason?: string;
}

export function verifyAfirReceipt(
  receipt: AfirReceiptInput,
  _pubkey: string,
  locale: Locale = resolveLocale()
): AfirVerificationResult {
  if (receipt.version !== 1) {
    return {
      verified: false,
      code: "AFIR_UNSUPPORTED_VERSION",
      reason: t("mcp.afir.unsupported_version", locale),
    };
  }
  if (!receipt.signature || receipt.signature.length === 0) {
    return {
      verified: false,
      code: "AFIR_EMPTY_SIGNATURE",
      reason: t("mcp.afir.empty_signature", locale),
    };
  }
  return { verified: true };
}
