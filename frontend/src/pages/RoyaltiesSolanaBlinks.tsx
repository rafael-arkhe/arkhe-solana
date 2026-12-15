import { useWallet } from '@solana/wallet-adapter-react';
import { LAMPORTS_PER_SOL, PublicKey } from '@solana/web3.js';
import {
  Banknote,
  CheckCircle2,
  ClipboardPaste,
  FileJson,
  Loader2,
  Send,
  ShieldAlert,
  Upload,
} from 'lucide-react';
import {
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  useMemo,
  useRef,
  useState,
} from 'react';
import { buildSettleRoyaltyTx } from '../anchor/client';
import { ActivityFeedPanel } from '../components/ActivityFeedPanel';
import { FormField } from '../components/FormField';
import { getFormControlClassName } from '../components/formStyles';
import { StatusBanner } from '../components/StatusBanner';
import { ConnectWalletBanner } from '../components/WalletPromptBanner';
import { hexToBytes, truncateAddress } from '../solana/config';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { parseSignedVoucherJson, validateVoucherFields } from '../solana/voucherParser';

export default function RoyaltiesSolanaBlinks() {
  const { connected, publicKey } = useWallet();
  const { mode, works, mmrCheckpoint, executeAnchorTransaction, settleDemoRoyalty } =
    useSolanaWorkspace();
  const isDemo = mode === 'demo';

  const [recordHashInput, setRecordHashInput] = useState('');
  const [recipientInput, setRecipientInput] = useState('');
  const [amountSol, setAmountSol] = useState('0.05');
  const [voucherAuthorityInput, setVoucherAuthorityInput] = useState('');
  const [hasCustomAuthority, setHasCustomAuthority] = useState(false);
  const [settlementIdInput, setSettlementIdInput] = useState('');
  const [expirySlotInput, setExpirySlotInput] = useState('');
  const [voucherSignatureInput, setVoucherSignatureInput] = useState('');
  const [voucherJsonInput, setVoucherJsonInput] = useState('');
  const [showPasteBox, setShowPasteBox] = useState(false);
  const [showManualVoucherFields, setShowManualVoucherFields] = useState(false);
  const [isDraggingVoucher, setIsDraggingVoucher] = useState(false);
  const [importedVoucherSource, setImportedVoucherSource] = useState<string | null>(null);
  const [voucherImportError, setVoucherImportError] = useState<string | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [lastSig, setLastSig] = useState<string | null>(null);

  const fileInputRef = useRef<HTMLInputElement>(null);
  const pasteTextareaRef = useRef<HTMLTextAreaElement>(null);

  const effectiveVoucherAuthority = hasCustomAuthority
    ? voucherAuthorityInput
    : (mmrCheckpoint?.authority ?? '');

  const parsedSol = Number.parseFloat(amountSol);
  const lamportsPreview =
    Number.isFinite(parsedSol) && parsedSol > 0
      ? BigInt(Math.round(parsedSol * LAMPORTS_PER_SOL))
      : 0n;

  const formattedSolTotal =
    Number.isFinite(parsedSol) && parsedSol > 0
      ? parsedSol.toLocaleString('pt-BR', {
          minimumFractionDigits: 2,
          maximumFractionDigits: 6,
        })
      : '0,00';

  const voucherValidation = useMemo(
    () =>
      validateVoucherFields({
        authority: effectiveVoucherAuthority,
        settlementId: settlementIdInput,
        expirySlot: expirySlotInput,
        signature: voucherSignatureInput,
      }),
    [effectiveVoucherAuthority, settlementIdInput, expirySlotInput, voucherSignatureInput],
  );

  const applyVoucherJson = (rawJson: string, sourceLabel: string) => {
    setVoucherImportError(null);
    setFormError(null);
    const parsed = parseSignedVoucherJson(rawJson);
    if (!parsed.valid) {
      setVoucherImportError(parsed.error);
      setImportedVoucherSource(null);
      return false;
    }

    setVoucherAuthorityInput(parsed.data.normalized.authority);
    setHasCustomAuthority(true);
    setSettlementIdInput(parsed.data.normalized.settlementId);
    setExpirySlotInput(parsed.data.normalized.expirySlot);
    setVoucherSignatureInput(parsed.data.normalized.signature);
    setImportedVoucherSource(sourceLabel);
    setShowPasteBox(false);
    setVoucherJsonInput('');
    return true;
  };

  const handleVoucherFile = async (file: File) => {
    try {
      const text = await file.text();
      applyVoucherJson(text, file.name);
    } catch {
      setVoucherImportError('Não foi possível ler o arquivo de voucher selecionado.');
    }
  };

  const handleVoucherFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    await handleVoucherFile(file);
    event.target.value = '';
  };

  const handleVoucherDrop = async (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    setIsDraggingVoucher(false);
    const file = event.dataTransfer.files?.[0];
    if (file) {
      await handleVoucherFile(file);
      return;
    }
    const text = event.dataTransfer.getData('text/plain');
    if (text.trim()) {
      applyVoucherJson(text, 'JSON arrastado');
    }
  };

  const handleDropzonePaste = (event: ClipboardEvent<HTMLElement>) => {
    const pasted = event.clipboardData.getData('text/plain');
    if (!pasted.trim()) return;
    event.preventDefault();
    applyVoucherJson(pasted, 'JSON colado');
  };

  const handlePasteButtonClick = async () => {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.readText) {
      try {
        const text = await navigator.clipboard.readText();
        if (text.trim()) {
          const ok = applyVoucherJson(text, 'JSON colado');
          if (ok) return;
          setVoucherJsonInput(text);
          setShowPasteBox(true);
          return;
        }
      } catch {
        // Fallback to inline paste textarea when clipboard permissions are unavailable.
      }
    }
    setShowPasteBox((prev) => !prev);
    window.setTimeout(() => {
      pasteTextareaRef.current?.focus();
    }, 0);
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    setFormError(null);
    setLastSig(null);

    if (!isDemo && (!connected || !publicKey)) {
      setFormError('Conecte sua carteira Solana antes de enviar o pagamento de royalties.');
      return;
    }

    let recordHash: Uint8Array;
    try {
      recordHash = hexToBytes(recordHashInput);
      if (recordHash.length !== 32) {
        throw new Error(
          'O resumo BLAKE3 da obra deve conter exatamente 32 bytes (64 caracteres hexadecimais).',
        );
      }
    } catch (err) {
      setFormError(err instanceof Error ? err.message : 'Resumo BLAKE3 da obra inválido.');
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
      setFormError('Conecte sua carteira Solana antes de enviar o pagamento de royalties.');
      return;
    }

    if (!voucherValidation.valid) {
      setFormError(voucherValidation.error);
      return;
    }

    const { authority, settlementId, expirySlot, signature } = voucherValidation.data;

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
              authority,
              settlementId,
              expirySlot,
              signature,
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
          'A transferência de royalties não foi confirmada. Consulte o painel Atividade da Carteira ao lado.',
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
            Liquidação de Royalties
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Envie pagamentos de royalties em SOL vinculados a uma obra registrada com comprovação de
            autenticidade na rede Solana.
          </p>
        </div>

        <div className="bg-surface-container border border-secondary-fixed/25 rounded-xl p-4 flex items-start gap-3">
          <ShieldAlert
            className="w-4 h-4 text-secondary-fixed shrink-0 mt-0.5"
            aria-hidden="true"
          />
          <p className="text-xs text-on-surface-variant leading-relaxed">
            Ambiente de testes em <strong className="text-on-surface">Devnet / Localnet</strong>.
            Transferências em Mainnet com ativos reais permanecem fora de escopo até a conclusão das
            auditorias de segurança.
          </p>
        </div>

        {!isDemo && !connected && (
          <ConnectWalletBanner actionLabel="assinar e enviar pagamentos de royalties" />
        )}

        <form
          onSubmit={handleSubmit}
          className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-5"
        >
          <div className="flex items-center gap-2">
            <span className="flex h-6 w-6 items-center justify-center rounded-md bg-secondary-fixed/10 text-secondary-fixed">
              <Banknote className="w-4 h-4" aria-hidden="true" />
            </span>
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Dados do Pagamento
            </h2>
          </div>

          {works.length > 0 && (
            <div className="space-y-1.5">
              <span className="block text-xs text-on-surface-variant">
                Selecionar rapidamente uma obra registrada:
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
                    className={`px-2.5 py-1.5 rounded-lg border text-xs font-code-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low ${
                      recordHashInput.replace(/^0x/i, '').toLowerCase() === w.recordHashHex
                        ? 'bg-surface-container-high border-primary text-primary'
                        : 'bg-surface-container border-outline-interactive text-on-surface hover:border-outline'
                    }`}
                  >
                    0x{w.recordHashHex.slice(0, 8)}...
                  </button>
                ))}
              </div>
            </div>
          )}

          <FormField
            id="royalty-record-hash"
            label="Resumo BLAKE3 da Obra (64 caracteres hexadecimais)"
          >
            <input
              id="royalty-record-hash"
              type="text"
              value={recordHashInput}
              onChange={(e) => setRecordHashInput(e.target.value)}
              placeholder="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
              className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
            />
          </FormField>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
            <FormField
              id="royalty-recipient"
              label="Destinatário do Royalty (Chave Pública Solana)"
              className="sm:col-span-2"
            >
              <input
                id="royalty-recipient"
                type="text"
                value={recipientInput}
                onChange={(e) => setRecipientInput(e.target.value)}
                placeholder="Endereço da carteira criadora..."
                className={getFormControlClassName('primary', 'w-full px-3.5 py-2.5 font-code-sm')}
              />
            </FormField>

            <FormField id="royalty-amount" label="Valor (SOL)">
              <input
                id="royalty-amount"
                type="number"
                min="0.000001"
                step="0.001"
                value={amountSol}
                onChange={(e) => setAmountSol(e.target.value)}
                className={getFormControlClassName(
                  'primary',
                  'w-full px-3.5 py-2.5 font-code-sm tabular-nums',
                )}
              />
            </FormField>
          </div>

          {!isDemo && (
            <div className="space-y-3 pt-4 border-t border-outline-variant/60">
              <h3 className="text-xs font-semibold tracking-wide text-on-surface">
                Voucher Assinado
              </h3>

              {/* JSON Voucher Dropzone & Paste Importer */}
              <section
                data-testid="voucher-dropzone"
                aria-label="Importar voucher assinado em JSON"
                onDragOver={(e) => {
                  e.preventDefault();
                  setIsDraggingVoucher(true);
                }}
                onDragLeave={() => setIsDraggingVoucher(false)}
                onDrop={(e) => void handleVoucherDrop(e)}
                onPaste={handleDropzonePaste}
                className={`flex flex-col items-center justify-center rounded-xl border border-dashed px-4 py-6 text-center transition-colors ${
                  isDraggingVoucher
                    ? 'border-primary bg-primary/10'
                    : 'border-outline-interactive bg-surface-container/60 hover:border-primary/70'
                }`}
              >
                <input
                  ref={fileInputRef}
                  id="voucher-json-file"
                  type="file"
                  accept=".json,application/json"
                  onChange={(e) => void handleVoucherFileChange(e)}
                  className="sr-only"
                  aria-label="Selecionar arquivo JSON do voucher"
                />
                <div className="mb-2.5 flex h-9 w-9 items-center justify-center rounded-lg border border-outline-variant bg-surface-container-low text-on-surface-variant">
                  <Upload className="w-4 h-4" aria-hidden="true" />
                </div>
                <p className="text-xs font-medium text-on-surface">
                  Solte o arquivo <span className="font-code-sm text-primary">voucher.json</span>{' '}
                  aqui ou cole o JSON
                </p>
                <div className="mt-3.5 flex flex-wrap items-center justify-center gap-2.5">
                  <button
                    type="button"
                    onClick={() => fileInputRef.current?.click()}
                    className="rounded-md border border-outline-interactive bg-surface-container-low px-3 py-1.5 text-xs font-medium text-on-surface transition-colors hover:border-outline hover:bg-surface-container-high inline-flex items-center gap-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    <FileJson className="w-3.5 h-3.5 text-tertiary" aria-hidden="true" />
                    <span>Selecionar arquivo</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => void handlePasteButtonClick()}
                    className="rounded-md border border-outline-interactive bg-surface-container-low px-3 py-1.5 text-xs font-medium text-on-surface transition-colors hover:border-outline hover:bg-surface-container-high inline-flex items-center gap-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary"
                  >
                    <ClipboardPaste className="w-3.5 h-3.5 text-primary" aria-hidden="true" />
                    <span>Colar JSON</span>
                  </button>
                </div>
              </section>

              {showPasteBox && (
                <div className="rounded-xl border border-outline-variant bg-surface-container p-4 space-y-3">
                  <FormField
                    id="voucher-json-paste"
                    label="Cole o payload JSON do voucher assinado"
                  >
                    <textarea
                      ref={pasteTextareaRef}
                      id="voucher-json-paste"
                      rows={4}
                      value={voucherJsonInput}
                      onChange={(e) => setVoucherJsonInput(e.target.value)}
                      onPaste={(e) => {
                        const pasted = e.clipboardData.getData('text/plain');
                        if (pasted.trim()) {
                          e.preventDefault();
                          setVoucherJsonInput(pasted);
                          applyVoucherJson(pasted, 'JSON colado');
                        }
                      }}
                      placeholder='{"authority":"...","settlementId":"...","expirySlot":295000000,"signature":"..."}'
                      className={getFormControlClassName(
                        'primary',
                        'w-full px-3 py-2 font-code-sm',
                      )}
                    />
                  </FormField>
                  <div className="flex items-center justify-end gap-2">
                    <button
                      type="button"
                      onClick={() => {
                        setShowPasteBox(false);
                        setVoucherJsonInput('');
                      }}
                      className="px-3 py-1.5 rounded-md border border-outline-variant text-xs font-medium text-on-surface-variant hover:text-on-surface transition-colors"
                    >
                      Cancelar
                    </button>
                    <button
                      type="button"
                      onClick={() => applyVoucherJson(voucherJsonInput, 'JSON colado')}
                      className="px-3 py-1.5 rounded-md bg-[#7c3aed] hover:bg-[#6d28d9] text-white text-xs font-medium transition-colors"
                    >
                      Validar e Importar
                    </button>
                  </div>
                </div>
              )}

              {voucherImportError && (
                <StatusBanner variant="error">
                  <span>{voucherImportError}</span>
                </StatusBanner>
              )}

              {/* Compact Verified Voucher / Auto-filled Authority Summary Card */}
              <div
                data-testid="voucher-summary-card"
                className="rounded-lg border border-outline-variant/80 bg-surface-container/60 px-3.5 py-2.5 space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 text-xs min-w-0">
                    {voucherValidation.valid ? (
                      <>
                        <CheckCircle2
                          className="w-4 h-4 shrink-0 text-secondary-fixed"
                          aria-hidden="true"
                        />
                        <span className="font-medium text-on-surface">
                          Voucher verificado
                          {importedVoucherSource ? ` (${importedVoucherSource})` : ''}
                        </span>
                      </>
                    ) : mmrCheckpoint?.authority ? (
                      <>
                        <CheckCircle2
                          className="w-4 h-4 shrink-0 text-secondary-fixed"
                          aria-hidden="true"
                        />
                        <span className="text-on-surface-variant">
                          Autoridade do checkpoint preenchida automaticamente
                        </span>
                        <code className="font-code-sm text-outline">
                          {truncateAddress(mmrCheckpoint.authority, 4, 4)}
                        </code>
                      </>
                    ) : (
                      <span className="text-on-surface-variant">
                        Importe um voucher JSON para habilitar a transferência.
                      </span>
                    )}
                  </div>

                  <button
                    type="button"
                    aria-expanded={showManualVoucherFields}
                    aria-controls="voucher-manual-fields"
                    onClick={() => setShowManualVoucherFields((prev) => !prev)}
                    className="text-xs font-medium text-on-surface-variant underline decoration-outline underline-offset-4 transition-colors hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary rounded shrink-0"
                  >
                    Editar campos manuais
                  </button>
                </div>

                {voucherValidation.valid && (
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-1 pt-1 border-t border-outline-variant/50 text-[11px] text-on-surface-variant">
                    <div>
                      <span>Autoridade: </span>
                      <code className="font-code-sm text-on-surface">
                        {truncateAddress(voucherValidation.data.normalized.authority, 6, 4)}
                      </code>
                    </div>
                    <div>
                      <span>Expira no slot: </span>
                      <code className="font-code-sm text-on-surface tabular-nums">
                        {voucherValidation.data.expirySlot.toLocaleString('pt-BR')}
                      </code>
                    </div>
                    <div>
                      <span>ID da liquidação: </span>
                      <code className="font-code-sm text-tertiary">
                        0x{voucherValidation.data.normalized.settlementId.slice(0, 12)}...
                      </code>
                    </div>
                    <div>
                      <span>Assinatura: </span>
                      <code className="font-code-sm text-secondary-fixed">
                        Ed25519 válida (64 bytes)
                      </code>
                    </div>
                  </div>
                )}
              </div>

              {/* Collapsed Manual Voucher Fields Disclosure */}
              {showManualVoucherFields && (
                <div
                  id="voucher-manual-fields"
                  className="space-y-3 rounded-xl border border-outline-variant bg-surface-container/50 p-4"
                >
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                    <FormField
                      id="voucher-authority"
                      label="Autoridade do Checkpoint (Chave Pública Solana)"
                      className="sm:col-span-2"
                    >
                      <input
                        id="voucher-authority"
                        type="text"
                        value={effectiveVoucherAuthority}
                        onChange={(e) => {
                          setHasCustomAuthority(true);
                          setVoucherAuthorityInput(e.target.value);
                          setVoucherImportError(null);
                        }}
                        placeholder="Endereço público da autoridade do checkpoint..."
                        className={getFormControlClassName(
                          'primary',
                          'w-full px-3.5 py-2.5 font-code-sm',
                        )}
                      />
                    </FormField>

                    <FormField id="voucher-expiry-slot" label="Slot de Expiração">
                      <input
                        id="voucher-expiry-slot"
                        type="text"
                        inputMode="numeric"
                        value={expirySlotInput}
                        onChange={(e) => {
                          setExpirySlotInput(e.target.value);
                          setVoucherImportError(null);
                        }}
                        placeholder="295000000"
                        className={getFormControlClassName(
                          'primary',
                          'w-full px-3.5 py-2.5 font-code-sm tabular-nums',
                        )}
                      />
                    </FormField>
                  </div>

                  <FormField
                    id="voucher-settlement-id"
                    label="ID da Liquidação (64 caracteres hexadecimais — uso único)"
                  >
                    <input
                      id="voucher-settlement-id"
                      type="text"
                      value={settlementIdInput}
                      onChange={(e) => {
                        setSettlementIdInput(e.target.value);
                        setVoucherImportError(null);
                      }}
                      placeholder="0123456789abcdef..."
                      className={getFormControlClassName(
                        'primary',
                        'w-full px-3.5 py-2.5 font-code-sm',
                      )}
                    />
                  </FormField>

                  <FormField
                    id="voucher-signature"
                    label="Assinatura Ed25519 do Voucher (128 caracteres hexadecimais)"
                  >
                    <input
                      id="voucher-signature"
                      type="text"
                      value={voucherSignatureInput}
                      onChange={(e) => {
                        setVoucherSignatureInput(e.target.value);
                        setVoucherImportError(null);
                      }}
                      placeholder="Assinatura Ed25519 de 64 bytes em hexadecimal..."
                      className={getFormControlClassName(
                        'primary',
                        'w-full px-3.5 py-2.5 font-code-sm',
                      )}
                    />
                  </FormField>
                </div>
              )}
            </div>
          )}

          {formError && (
            <StatusBanner variant="error">
              <span>{formError}</span>
            </StatusBanner>
          )}

          {lastSig && (
            <StatusBanner variant="success">
              <span>
                {isDemo
                  ? 'Royalty simulado localmente em Modo Demo! Referência: '
                  : 'Royalty liquidado na rede! Assinatura: '}
                <code className="font-code-sm break-all">{lastSig}</code>
              </span>
            </StatusBanner>
          )}

          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 border-t border-outline-variant/60 pt-4">
            <div className="text-sm text-on-surface-variant">
              <span>Total da transferência: </span>
              <span className="font-code-sm font-semibold tabular-nums text-on-surface">
                {formattedSolTotal} SOL
              </span>
            </div>
            <button
              type="submit"
              disabled={(!isDemo && (!connected || !voucherValidation.valid)) || isSubmitting}
              className="px-5 py-2.5 rounded-lg bg-[#7c3aed] hover:bg-[#6d28d9] disabled:opacity-50 disabled:cursor-not-allowed text-white text-xs font-semibold transition-colors inline-flex items-center justify-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-tertiary focus-visible:ring-offset-2 focus-visible:ring-offset-surface-container-low"
            >
              {isSubmitting ? (
                <>
                  <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
                  <span>Aguardando assinatura...</span>
                </>
              ) : (
                <>
                  <Send className="w-4 h-4" aria-hidden="true" />
                  <span>
                    {isDemo
                      ? 'Simular Transferência Local (Demo)'
                      : 'Assinar e Transferir Royalties'}
                  </span>
                </>
              )}
            </button>
          </div>
        </form>
      </section>

      {/* Right Column (35%): Wallet Activity */}
      <ActivityFeedPanel />
    </div>
  );
}
