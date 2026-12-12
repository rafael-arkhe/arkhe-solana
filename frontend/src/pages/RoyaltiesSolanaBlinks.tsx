import PrototypeBanner from '../ui/components/PrototypeBanner';

const ROYALTIES_DATA = {
  splits: [
    {
      role: 'Criador (Proprietário)',
      address: '0xAlice.sol',
      icon: 'account_circle',
      percentage: 75.0,
      barClass: 'bg-primary-container',
    },
    {
      role: 'Provedor de Dataset',
      address: '0xBob.sol',
      icon: 'database',
      percentage: 15.0,
      barClass: 'bg-secondary',
    },
    {
      role: 'Ajuste Fino do Modelo',
      address: '0xCharlie.sol',
      icon: 'model_training',
      percentage: 8.0,
      barClass: 'bg-tertiary',
    },
    {
      role: 'Taxa do Protocolo Arkhe',
      address: 'arkhe.sol',
      icon: 'toll',
      percentage: 2.0,
      barClass: 'bg-outline',
    },
  ],
  history: [
    {
      id: 'tx1',
      wallet: '7jRk...39Lp',
      obra: 'Neural Latent Topography #042',
      amount: '0,024',
      signature: '5k1L...98Qw',
      status: 'LIQUIDADO',
    },
    {
      id: 'tx2',
      wallet: '9mAq...11Nz',
      obra: 'Quantum Entropy Soundscapes',
      amount: '0,150',
      signature: '3vNp...44Rt',
      status: 'LIQUIDADO',
    },
    {
      id: 'tx3',
      wallet: '2bCv...88Xy',
      obra: 'Neural Latent Topography #042',
      amount: '0,024',
      signature: '8xPq...11Wz',
      status: 'PENDENTE',
    },
  ],
};

export default function RoyaltiesSolanaBlinks() {
  return (
    <div className="space-y-6">
      <PrototypeBanner
        title="Royalties Token-2022 e Solana Blinks"
        description="Prévia somente leitura da divisão programável de royalties e histórico x402. A liquidação on-chain está fora do escopo do modo local."
      />

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
        {/* Royalty Splits */}
        <section className="lg:col-span-5 rounded-xl bg-surface-container border border-outline-variant/40 p-6 space-y-4">
          <div>
            <h2 className="font-headline-md text-lg font-semibold text-on-surface flex items-center gap-2">
              <span className="material-symbols-outlined text-[20px] text-primary">
                pie_chart
              </span>
              <span>Divisão de Royalties (Transfer Hook)</span>
            </h2>
            <p className="text-body-sm text-on-surface-variant mt-1">
              Distribuição ilustrativa configurada para micropagamentos HTTP x402.
            </p>
          </div>

          <div className="space-y-3.5">
            {ROYALTIES_DATA.splits.map((split) => (
              <div
                key={split.role}
                className="rounded-lg bg-surface-container-lowest border border-outline-variant/40 p-3.5"
              >
                <div className="flex items-center justify-between gap-2 mb-2">
                  <div className="flex items-center gap-2.5">
                    <span className="material-symbols-outlined text-[18px] text-tertiary">
                      {split.icon}
                    </span>
                    <div>
                      <div className="text-sm font-medium text-on-surface">
                        {split.role}
                      </div>
                      <div className="font-code-sm text-xs text-outline">
                        {split.address}
                      </div>
                    </div>
                  </div>
                  <span className="font-code-md text-sm font-semibold text-secondary tabular-nums">
                    {split.percentage.toFixed(1).replace('.', ',')}%
                  </span>
                </div>
                <div className="h-1.5 w-full rounded-full bg-surface-container-high overflow-hidden">
                  <div
                    className={`h-full rounded-full ${split.barClass}`}
                    style={{ width: `${split.percentage}%` }}
                  />
                </div>
              </div>
            ))}
          </div>
        </section>

        {/* Settlement History */}
        <section className="lg:col-span-7 rounded-xl bg-surface-container border border-outline-variant/40 p-6">
          <div className="mb-4">
            <h2 className="font-headline-md text-lg font-semibold text-on-surface flex items-center gap-2">
              <span className="material-symbols-outlined text-[20px] text-secondary">
                payments
              </span>
              <span>Histórico de Liquidações (Demonstração)</span>
            </h2>
            <p className="text-body-sm text-on-surface-variant mt-1">
              Registros ilustrativos de liquidação em USDC via Token-2022.
            </p>
          </div>

          <div className="overflow-x-auto">
            <table className="w-full text-left border-collapse">
              <thead>
                <tr className="border-b border-outline-variant/40 font-code-sm text-xs text-on-surface-variant">
                  <th className="py-2.5 pr-3">Carteira</th>
                  <th className="py-2.5 px-3">Obra</th>
                  <th className="py-2.5 px-3">Valor USDC</th>
                  <th className="py-2.5 px-3">Assinatura</th>
                  <th className="py-2.5 pl-3 text-right">Status</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-outline-variant/25 font-code-sm text-xs">
                {ROYALTIES_DATA.history.map((tx) => (
                  <tr
                    key={tx.id}
                    className="hover:bg-surface-container-high/40 transition-colors"
                  >
                    <td className="py-3 pr-3 text-outline whitespace-nowrap">
                      {tx.wallet}
                    </td>
                    <td className="py-3 px-3 text-on-surface">{tx.obra}</td>
                    <td className="py-3 px-3 font-semibold text-secondary whitespace-nowrap tabular-nums">
                      +{tx.amount} USDC
                    </td>
                    <td className="py-3 px-3 text-primary whitespace-nowrap">
                      {tx.signature}
                    </td>
                    <td className="py-3 pl-3 text-right whitespace-nowrap">
                      <span
                        className={`px-2 py-0.5 rounded-full text-[11px] font-medium ${
                          tx.status === 'LIQUIDADO'
                            ? 'bg-secondary/10 text-secondary border border-secondary/30'
                            : 'bg-surface-container-highest text-outline border border-outline-variant/40'
                        }`}
                      >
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
    </div>
  );
}
