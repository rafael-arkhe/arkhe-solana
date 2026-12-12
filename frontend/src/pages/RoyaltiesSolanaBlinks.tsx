import { useMemo, useState } from 'react';
import { Check, Coins, Copy, RotateCcw, Save, Sparkles, Zap } from 'lucide-react';
import { useArkheWorkspace } from '../context/useArkheWorkspace';
import { INITIAL_WORKSPACE_STATE, type RoyaltySplit } from '../context/workspaceTypes';

export default function RoyaltiesSolanaBlinks() {
  const {
    works,
    royaltySplits,
    micropayments,
    updateRoyaltySplits,
    recordMicropayment,
  } = useArkheWorkspace();

  const [draftSplits, setDraftSplits] = useState<RoyaltySplit[]>(royaltySplits);
  const [selectedWorkId, setSelectedWorkId] = useState<string>(works[0]?.id ?? '');
  const [blinkAmount, setBlinkAmount] = useState<number>(1.5);
  const [copiedBlink, setCopiedBlink] = useState(false);
  const [savedNotice, setSavedNotice] = useState<string | null>(null);

  const totalPercentage = useMemo(
    () => draftSplits.reduce((sum, item) => sum + item.percentage, 0),
    [draftSplits],
  );
  const isValidTotal = Math.abs(totalPercentage - 100) < 0.01;

  const activeWork = works.find((w) => w.id === selectedWorkId) ?? works[0];
  const blinkUrl = activeWork
    ? `https://dial.to/?action=solana-action:https://arkhe.network/api/blinks/${activeWork.id}?amount=${blinkAmount.toFixed(2)}`
    : '';

  const handlePercentageChange = (id: string, value: number) => {
    const clamped = Math.max(0, Math.min(100, value));
    setDraftSplits((prev) =>
      prev.map((split) => (split.id === id ? { ...split, percentage: clamped } : split)),
    );
    setSavedNotice(null);
  };

  const handleSaveSplits = () => {
    if (!isValidTotal) return;
    updateRoyaltySplits(draftSplits);
    setSavedNotice('Divisão de royalties salva no estado local.');
    window.setTimeout(() => setSavedNotice(null), 3000);
  };

  const handleResetSplits = () => {
    setDraftSplits(INITIAL_WORKSPACE_STATE.royaltySplits);
    updateRoyaltySplits(INITIAL_WORKSPACE_STATE.royaltySplits);
    setSavedNotice('Divisão padrão restaurada (75% / 15% / 8% / 2%).');
    window.setTimeout(() => setSavedNotice(null), 3000);
  };

  const handleCopyBlink = async () => {
    if (!blinkUrl) return;
    try {
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(blinkUrl);
      }
      setCopiedBlink(true);
      window.setTimeout(() => setCopiedBlink(false), 1500);
    } catch {
      setCopiedBlink(true);
      window.setTimeout(() => setCopiedBlink(false), 1500);
    }
  };

  const handleSimulateBlink = () => {
    if (!activeWork) return;
    recordMicropayment(
      activeWork.id,
      'solana-blink-collector',
      blinkAmount,
      'Solana Blink → Token-2022',
    );
    setSavedNotice(
      `Blink simulado: +${blinkAmount.toFixed(2)} USDC distribuídos para "${activeWork.title}".`,
    );
    window.setTimeout(() => setSavedNotice(null), 3500);
  };

  return (
    <div className="space-y-6">
      <div>
        <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
          Royalties Token-2022 &amp; Solana Blinks
        </h1>
        <p className="text-sm text-on-surface-variant mt-0.5">
          Ajuste a divisão de royalties on-chain e gere links compartilháveis de Solana Blinks.
        </p>
      </div>

      {savedNotice && (
        <div className="p-3.5 rounded-xl bg-secondary/10 border border-secondary/40 text-xs font-code-sm text-secondary">
          {savedNotice}
        </div>
      )}

      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
        {/* Royalty Split Editor */}
        <section className="xl:col-span-7 rounded-xl bg-surface-container-low border border-outline-variant/60 p-6 space-y-5">
          <div className="flex flex-wrap items-center justify-between gap-2 pb-3 border-b border-outline-variant/50">
            <div className="flex items-center gap-2">
              <Coins className="w-5 h-5 text-secondary" />
              <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                Divisão de Royalties (Transfer Hook)
              </h2>
            </div>
            <span
              className={`px-2.5 py-1 rounded-full text-xs font-code-sm tabular-nums border ${
                isValidTotal
                  ? 'bg-secondary/10 border-secondary/30 text-secondary'
                  : 'bg-error-container/40 border-error/50 text-error'
              }`}
            >
              Total: {totalPercentage.toFixed(0)}%
            </span>
          </div>

          <div className="space-y-4">
            {draftSplits.map((split) => (
              <div
                key={split.id}
                className="p-4 rounded-lg bg-surface-container border border-outline-variant/50 space-y-2"
              >
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <p className="text-sm font-medium text-on-surface">{split.role}</p>
                    <p className="font-code-sm text-xs text-outline">{split.address}</p>
                  </div>
                  <span className="font-code-md text-sm font-semibold text-tertiary tabular-nums">
                    {split.percentage}%
                  </span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={100}
                  step={1}
                  aria-label={`Porcentagem para ${split.role}`}
                  value={split.percentage}
                  onChange={(e) => handlePercentageChange(split.id, parseInt(e.target.value, 10))}
                  className="w-full accent-primary-container"
                />
              </div>
            ))}
          </div>

          {!isValidTotal && (
            <p className="text-xs text-error">
              A soma das participações deve ser exatamente 100% para salvar a divisão.
            </p>
          )}

          <div className="flex flex-wrap items-center gap-3 pt-2">
            <button
              type="button"
              disabled={!isValidTotal}
              onClick={handleSaveSplits}
              className="h-9 px-4 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary disabled:opacity-40 transition-colors inline-flex items-center gap-2"
            >
              <Save className="w-4 h-4" />
              <span>Salvar Divisão</span>
            </button>
            <button
              type="button"
              onClick={handleResetSplits}
              className="h-9 px-3.5 rounded-lg bg-surface-container border border-outline-variant/60 text-xs font-medium text-on-surface-variant hover:text-on-surface hover:border-outline transition-colors inline-flex items-center gap-1.5"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              <span>Restaurar Padrão</span>
            </button>
          </div>
        </section>

        {/* Solana Blink Builder */}
        <section className="xl:col-span-5 rounded-xl bg-surface-container-low border border-outline-variant/60 p-6 space-y-4">
          <div className="flex items-center gap-2 pb-3 border-b border-outline-variant/50">
            <Sparkles className="w-5 h-5 text-tertiary" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Gerador de Blink de Royalty
            </h2>
          </div>

          <div className="space-y-1.5">
            <label htmlFor="blink-work" className="block text-xs font-medium text-on-surface-variant">
              Obra Vinculada
            </label>
            <select
              id="blink-work"
              value={activeWork?.id ?? ''}
              onChange={(e) => setSelectedWorkId(e.target.value)}
              className="w-full h-10 px-3 rounded-lg bg-surface-container-lowest border border-outline-variant/70 text-sm text-on-surface focus:outline-none focus:border-tertiary"
            >
              {works.map((work) => (
                <option key={work.id} value={work.id}>
                  {work.title}
                </option>
              ))}
            </select>
          </div>

          <div className="space-y-1.5">
            <div className="flex justify-between text-xs">
              <label htmlFor="blink-amount" className="font-medium text-on-surface-variant">
                Valor da Licença / Gorjeta (USDC)
              </label>
              <span className="font-code-sm text-secondary font-medium tabular-nums">
                {blinkAmount.toFixed(2)} USDC
              </span>
            </div>
            <input
              id="blink-amount"
              type="range"
              min={0.5}
              max={25}
              step={0.5}
              value={blinkAmount}
              onChange={(e) => setBlinkAmount(parseFloat(e.target.value))}
              className="w-full accent-secondary-container"
            />
          </div>

          <div className="space-y-1.5">
            <span className="block text-xs font-medium text-on-surface-variant">
              URL Solana Action / Blink
            </span>
            <div className="flex items-center justify-between gap-2 p-2.5 rounded-lg bg-surface-container-lowest border border-outline-variant/60">
              <code className="font-code-sm text-xs text-tertiary truncate">{blinkUrl}</code>
              <button
                type="button"
                onClick={handleCopyBlink}
                aria-label="Copiar URL do Blink"
                className="p-1.5 rounded text-on-surface-variant hover:text-tertiary hover:bg-surface-container shrink-0"
              >
                {copiedBlink ? (
                  <Check className="w-4 h-4 text-secondary" />
                ) : (
                  <Copy className="w-4 h-4" />
                )}
              </button>
            </div>
          </div>

          {/* Live distribution preview */}
          <div className="p-3.5 rounded-lg bg-surface-container border border-outline-variant/50 space-y-2 text-xs">
            <span className="block font-medium text-on-surface-variant">
              Prévia da Distribuição ({blinkAmount.toFixed(2)} USDC)
            </span>
            {draftSplits.map((split) => (
              <div key={split.id} className="flex justify-between font-code-sm">
                <span className="text-on-surface-variant">{split.role}</span>
                <span className="text-secondary tabular-nums">
                  +{((blinkAmount * split.percentage) / 100).toFixed(2)} USDC
                </span>
              </div>
            ))}
          </div>

          <button
            type="button"
            onClick={handleSimulateBlink}
            className="w-full h-10 px-4 rounded-lg bg-surface-container-high border border-tertiary/50 text-tertiary text-sm font-medium hover:bg-tertiary/10 transition-colors inline-flex items-center justify-center gap-2"
          >
            <Zap className="w-4 h-4" />
            <span>Simular Liquidação via Blink</span>
          </button>
        </section>
      </div>

      {/* Settlement History */}
      <section className="rounded-xl bg-surface-container-low border border-outline-variant/60 overflow-hidden">
        <div className="px-5 py-4 border-b border-outline-variant/60">
          <h2 className="font-headline-sm text-base font-semibold text-on-surface">
            Histórico de Liquidações ({micropayments.length})
          </h2>
        </div>
        <div className="overflow-x-auto">
          <table className="w-full text-left border-collapse text-xs font-code-sm">
            <thead>
              <tr className="bg-surface-container/60 border-b border-outline-variant/60 text-on-surface-variant">
                <th className="px-5 py-3">Origem / Agente</th>
                <th className="px-5 py-3">Obra</th>
                <th className="px-5 py-3">Protocolo</th>
                <th className="px-5 py-3">Valor</th>
                <th className="px-5 py-3 text-right">Status</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-outline-variant/40">
              {micropayments.map((tx) => (
                <tr key={tx.id} className="hover:bg-surface-container/40">
                  <td className="px-5 py-3 text-on-surface">{tx.agentName}</td>
                  <td className="px-5 py-3 text-on-surface-variant font-body-sm">{tx.workTitle}</td>
                  <td className="px-5 py-3 text-outline">{tx.protocol}</td>
                  <td className="px-5 py-3 text-secondary tabular-nums">
                    +{tx.amountUsdc.toFixed(2)} USDC
                  </td>
                  <td className="px-5 py-3 text-right">
                    <span className="px-2 py-0.5 rounded-full bg-secondary/10 border border-secondary/30 text-secondary">
                      {tx.status}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}
