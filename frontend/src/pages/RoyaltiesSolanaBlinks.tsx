import { useState, type FormEvent } from 'react';
import { useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, PublicKey } from '@solana/web3.js';
import {
  Banknote,
  Coins,
  Loader2,
  AlertCircle,
  CheckCircle2,
  Send,
  ShieldAlert,
} from 'lucide-react';
import { buildSettleRoyaltyTx } from '../anchor/client';
import { hexToBytes, truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';

export default function RoyaltiesSolanaBlinks() {
  const { connected, publicKey } = useWallet();
  const { mode, works, executeAnchorTransaction, settleDemoRoyalty } = useSolanaWorkspace();
  const isDemo = mode === 'demo';

  const [recordHashInput, setRecordHashInput] = useState('');
  const [recipientInput, setRecipientInput] = useState('');
  const [amountSol, setAmountSol] = useState('0.05');
  const [voucherAuthorityInput, setVoucherAuthorityInput] = useState('');
  const [settlementIdInput, setSettlementIdInput] = useState('');
  const [expirySlotInput, setExpirySlotInput] = useState('');
  const [voucherSignatureInput, setVoucherSignatureInput] = useState('');
  const [formError, setFormError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [lastSig, setLastSig] = useState<string | null>(null);

  const parsedSol = Number.parseFloat(amountSol);
  const lamportsPreview =
    Number.isFinite(parsedSol) && parsedSol > 0
      ? BigInt(Math.round(parsedSol * LAMPORTS_PER_SOL))
      : 0n;

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    setFormError(null);
    setLastSig(null);

    if (!isDemo && (!connected || !publicKey)) {
      setFormError('Conecte sua carteira Solana antes de assinar settleRoyalty.');
      return;
    }

    let recordHash: Uint8Array;
    try {
      recordHash = hexToBytes(recordHashInput);
      if (recordHash.length !== 32) {
        throw new Error(
          'O resumo BLAKE3 da obra deve conter exatamente 32 bytes (64 caracteres hexadecimais).'
        );
      }
    } catch (err) {
      setFormError(
        err instanceof Error ? err.message : 'Resumo BLAKE3 da obra inválido.'
      );
      return;
    }

    let recipient: PublicKey;
    try {
      recipient = new PublicKey(recipientInput.trim());
    } catch {
      setFormError('Endereço Solana do destinatário inválido.');
      return;
    }

    if (lamportsPreview <= 0n) {
      setFormError('Informe um valor em SOL maior que zero.');
      return;
    }

    if (isDemo) {
      const demoRes = settleDemoRoyalty({
        summary: `Liquidação local de ${amountSol} SOL para ${truncateAddress(recipient.toBase58(), 6, 4)}`,
        recordHashHex: recordHashInput.replace(/^0x/i, '').toLowerCase(),
      });
      setLastSig(demoRes.signature);
      return;
    }

    if (!publicKey) {
      setFormError('Conecte sua carteira Solana antes de assinar settleRoyalty.');
      return;
    }

    let voucherAuthority: PublicKey;
    try {
      voucherAuthority = new PublicKey(voucherAuthorityInput.trim());
    } catch {
      setFormError('Chave pública da autoridade do voucher inválida.');
      return;
    }

    let settlementId: Uint8Array;
    try {
      settlementId = hexToBytes(settlementIdInput);
      if (settlementId.length !== 32) {
        throw new Error(
          'O identificador de liquidação deve conter exatamente 32 bytes (64 caracteres hexadecimais).'
        );
      }
    } catch (err) {
      setFormError(
        err instanceof Error ? err.message : 'Identificador de liquidação inválido.'
      );
      return;
    }

    let expirySlot: bigint;
    try {
      const trimmedSlot = expirySlotInput.trim();
      if (!/^\d+$/.test(trimmedSlot)) {
        throw new Error('Informe um slot de expiração numérico válido.');
      }
      expirySlot = BigInt(trimmedSlot);
    } catch (err) {
      setFormError(
        err instanceof Error ? err.message : 'Slot de expiração inválido.'
      );
      return;
    }

    let voucherSignature: Uint8Array;
    try {
      voucherSignature = hexToBytes(voucherSignatureInput);
      if (voucherSignature.length !== 64) {
        throw new Error(
          'A assinatura Ed25519 do voucher deve conter exatamente 64 bytes (128 caracteres hexadecimais).'
        );
      }
    } catch (err) {
      setFormError(
        err instanceof Error ? err.message : 'Assinatura Ed25519 do voucher inválida.'
      );
      return;
    }

    setIsSubmitting(true);
    try {
      const result = await executeAnchorTransaction({
        instruction: 'settleRoyalty',
        summary: `Liquidação de ${amountSol} SOL para ${truncateAddress(recipient.toBase58(), 6, 4)}`,
        buildTransaction: async () => {
          const { transaction } = await buildSettleRoyaltyTx({
            recordHash,
            payer: publicKey,
            recipient,
            amountLamports: lamportsPreview,
            voucher: {
              authority: voucherAuthority,
              settlementId,
              expirySlot,
              signature: voucherSignature,
            },
          });
          return transaction;
        },
        onConfirmed: (sig) => {
          setLastSig(sig);
        },
      });
      if (!result) {
        setFormError(
          'A instrução settleRoyalty não foi confirmada. Consulte o painel Atividade Anchor & RPC ao lado.'
        );
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  return (
    <div className="flex flex-col lg:flex-row gap-5 items-start">
      {/* Left Column (65%): Royalty Settlement Form */}
      <section className="w-full lg:w-[65%] flex flex-col gap-4 min-w-0">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6">
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Liquidação de Royalties (settleRoyalty)
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Execute transferências SOL validadas via CPI do System Program no programa mínimo{' '}
            <code className="font-code-sm text-tertiary">arkhe_verify</code>, emitindo o evento
            on-chain <code className="font-code-sm text-primary">RoyaltySettledEvent</code>{' '}
            vinculado ao resumo BLAKE3 da obra.
          </p>
        </div>

        <div className="bg-surface-container border border-tertiary/30 rounded-xl p-4 flex items-start gap-3">
          <ShieldAlert className="w-4 h-4 text-tertiary shrink-0 mt-0.5" />
          <p className="text-xs text-on-surface-variant leading-relaxed">
            Ambiente de testes em <strong className="text-on-surface">Devnet / Localnet</strong>.
            Transferências em Mainnet com ativos reais permanecem fora de escopo até a conclusão das
            auditorias de segurança.
          </p>
        </div>

        {!isDemo && !connected && (
          <ConnectWalletBanner actionLabel="assinar e executar liquidações settleRoyalty" />
        )}

        <form
          onSubmit={handleSubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4"
        >
          <div className="flex items-center gap-2">
            <Banknote className="w-4 h-4 text-secondary-fixed" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Parâmetros da Instrução settleRoyalty
            </h2>
          </div>

          {works.length > 0 && (
            <div className="space-y-1.5">
              <span className="block text-xs text-on-surface-variant">
                Selecionar rapidamente uma obra ancorada via SPL Memo:
              </span>
              <div className="flex flex-wrap gap-2">
                {works.map((w) => (
                  <button
                    key={w.signature}
                    type="button"
                    onClick={() => {
                      setRecordHashInput(w.recordHashHex);
                      if (!recipientInput) {
                        setRecipientInput(w.authority);
                      }
                    }}
                    className={`px-2.5 py-1.5 rounded-lg border text-xs font-code-sm transition-colors ${
                      recordHashInput.replace(/^0x/i, '').toLowerCase() === w.recordHashHex
                        ? 'bg-surface-container-high border-primary text-primary'
                        : 'bg-surface-container border-outline-variant text-on-surface hover:border-outline'
                    }`}
                  >
                    0x{w.recordHashHex.slice(0, 8)}...
                  </button>
                ))}
              </div>
            </div>
          )}

          <div className="space-y-1.5">
            <label
              htmlFor="royalty-record-hash"
              className="block text-xs font-medium text-on-surface-variant"
            >
              Resumo BLAKE3 da Obra (64 caracteres hexadecimais)
            </label>
            <input
              id="royalty-record-hash"
              type="text"
              value={recordHashInput}
              onChange={(e) => setRecordHashInput(e.target.value)}
              placeholder="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
              className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
            />
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <div className="sm:col-span-2 space-y-1.5">
              <label
                htmlFor="royalty-recipient"
                className="block text-xs font-medium text-on-surface-variant"
              >
                Destinatário do Royalty (Chave Pública Solana)
              </label>
              <input
                id="royalty-recipient"
                type="text"
                value={recipientInput}
                onChange={(e) => setRecipientInput(e.target.value)}
                placeholder="Endereço da carteira criadora..."
                className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
              />
            </div>

            <div className="space-y-1.5">
              <label
                htmlFor="royalty-amount"
                className="block text-xs font-medium text-on-surface-variant"
              >
                Valor (SOL)
              </label>
              <input
                id="royalty-amount"
                type="number"
                min="0.000001"
                step="0.001"
                value={amountSol}
                onChange={(e) => setAmountSol(e.target.value)}
                className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface tabular-nums focus:outline-none focus:border-primary"
              />
            </div>
          </div>

          {!isDemo && (
            <div className="space-y-3 pt-2 border-t border-outline-variant/60">
              <p className="text-xs font-medium text-on-surface">
                Voucher Ed25519 Assinado pela Autoridade Arkhe
              </p>
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                <div className="sm:col-span-2 space-y-1.5">
                  <label
                    htmlFor="voucher-authority"
                    className="block text-xs font-medium text-on-surface-variant"
                  >
                    Autoridade do Checkpoint (Chave Pública Solana)
                  </label>
                  <input
                    id="voucher-authority"
                    type="text"
                    value={voucherAuthorityInput}
                    onChange={(e) => setVoucherAuthorityInput(e.target.value)}
                    placeholder="Chave pública configurada em MmrRootCheckpoint..."
                    className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
                  />
                </div>
                <div className="space-y-1.5">
                  <label
                    htmlFor="voucher-expiry-slot"
                    className="block text-xs font-medium text-on-surface-variant"
                  >
                    Slot de Expiração
                  </label>
                  <input
                    id="voucher-expiry-slot"
                    type="text"
                    inputMode="numeric"
                    value={expirySlotInput}
                    onChange={(e) => setExpirySlotInput(e.target.value)}
                    placeholder="295000000"
                    className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface tabular-nums placeholder:text-outline focus:outline-none focus:border-primary"
                  />
                </div>
              </div>
              <div className="space-y-1.5">
                <label
                  htmlFor="voucher-settlement-id"
                  className="block text-xs font-medium text-on-surface-variant"
                >
                  ID da Liquidação (64 caracteres hexadecimais — uso único)
                </label>
                <input
                  id="voucher-settlement-id"
                  type="text"
                  value={settlementIdInput}
                  onChange={(e) => setSettlementIdInput(e.target.value)}
                  placeholder="0123456789abcdef..."
                  className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
                />
              </div>
              <div className="space-y-1.5">
                <label
                  htmlFor="voucher-signature"
                  className="block text-xs font-medium text-on-surface-variant"
                >
                  Assinatura Ed25519 do Voucher (128 caracteres hexadecimais)
                </label>
                <input
                  id="voucher-signature"
                  type="text"
                  value={voucherSignatureInput}
                  onChange={(e) => setVoucherSignatureInput(e.target.value)}
                  placeholder="Assinatura Ed25519 de 64 bytes em hexadecimal..."
                  className="w-full bg-surface-container border border-outline-variant rounded-lg px-3.5 py-2.5 text-sm font-code-sm text-on-surface placeholder:text-outline focus:outline-none focus:border-primary"
                />
              </div>
            </div>
          )}

          <div className="p-3.5 rounded-lg bg-surface-container border border-outline-variant/60 flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="inline-flex items-center gap-1.5 text-on-surface-variant">
              <Coins className="w-4 h-4 text-secondary-fixed" />
              <span>Montante codificado (u64 lamports):</span>
            </span>
            <code className="font-code-sm tabular-nums text-secondary-fixed">
              {lamportsPreview.toLocaleString('en-US')} lamports
            </code>
          </div>

          {formError && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-error-container/25 border border-error/40 text-xs text-error">
              <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
              <span>{formError}</span>
            </div>
          )}

          {lastSig && (
            <div className="flex items-start gap-2 p-3 rounded-lg bg-secondary-fixed/10 border border-secondary-fixed/30 text-xs text-secondary-fixed">
              <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" />
              <span>
                {isDemo
                  ? 'Royalty simulado localmente em Modo Demo! Referência: '
                  : 'Royalty liquidado on-chain! Assinatura: '}
                <code className="font-code-sm break-all">{lastSig}</code>
              </span>
            </div>
          )}

          <div className="flex justify-end">
            <button
              type="submit"
              disabled={(!isDemo && !connected) || isSubmitting}
              className="px-4 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors inline-flex items-center gap-2"
            >
              {isSubmitting ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" />
                  <span>Aguardando assinatura...</span>
                </>
              ) : (
                <>
                  <Send className="w-4 h-4" />
                  <span>
                    {isDemo
                      ? 'Simular Liquidação Local (Demo)'
                      : 'Assinar e Liquidar (settleRoyalty)'}
                  </span>
                </>
              )}
            </button>
          </div>
        </form>
      </section>

      {/* Right Column (35%): Anchor & RPC Activity */}
      <ActivityFeedPanel />
    </div>
  );
}
