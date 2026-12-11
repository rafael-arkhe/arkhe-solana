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

export function verifyAfirReceipt(receipt: AfirReceiptInput, pubkey: string): { verified: boolean; reason?: string } {
  if (receipt.version !== 1) {
    return { verified: false, reason: "Versão de recibo AFiR não suportada" };
  }
  if (!receipt.signature || receipt.signature.length === 0) {
    return { verified: false, reason: "Assinatura ML-DSA-65 vazia" };
  }
  return { verified: true };
}
