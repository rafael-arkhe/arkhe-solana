import {
  Server,
  Cpu,
  Shield,
  Database,
  Code2,
  ArrowRight,
  RefreshCw,
} from 'lucide-react';
import { IDL, formatIdlType } from '../anchor/arkhe_verify';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';
import { RpcErrorBanner } from '../components/WalletPromptBanner';
import { WorkspaceLink } from '../components/WorkspaceLink';

export default function FullstackArchitecture() {
  const { mode, networkOption, programId, telemetry, refreshTelemetry } = useSolanaWorkspace();
  const isDemo = mode === 'demo';

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
        <div>
          <h1 className="font-headline-md text-2xl font-semibold text-on-surface tracking-tight">
            Arquitetura do Protocolo Arkhe
          </h1>
          <p className="text-xs sm:text-sm text-on-surface-variant mt-1">
            Telemetria real do RPC Solana, especificação do programa Anchor{' '}
            <code className="font-code-sm text-primary">{IDL.name}</code> e camadas de proveniência
            C2PA / BLAKE3.
          </p>
        </div>
        <button
          type="button"
          onClick={() => void refreshTelemetry()}
          disabled={isDemo}
          className="px-3.5 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-outline text-on-surface text-xs font-medium transition-colors inline-flex items-center gap-1.5 self-start sm:self-center disabled:opacity-50 disabled:cursor-not-allowed"
        >
          <RefreshCw className="w-3.5 h-3.5 text-tertiary" />
          <span>{isDemo ? 'RPC Pausado (Demo)' : 'Atualizar Telemetria'}</span>
        </button>
      </div>

      {!isDemo && telemetry.status === 'error' && telemetry.error && (
        <RpcErrorBanner message={telemetry.error} onRetry={() => void refreshTelemetry()} />
      )}

      {/* Live RPC Telemetry Cards */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-4">
          <div className="flex items-center gap-2 text-xs text-on-surface-variant">
            <Server className="w-4 h-4 text-primary" />
            <span>Cluster Ativo</span>
          </div>
          <p className="font-headline-sm text-lg font-semibold text-on-surface mt-2">
            {networkOption.label}
          </p>
          <p className="font-code-sm text-[11px] text-outline truncate mt-1">
            {networkOption.endpoint}
          </p>
        </div>

        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-4">
          <div className="flex items-center gap-2 text-xs text-on-surface-variant">
            <Database className="w-4 h-4 text-tertiary" />
            <span>Slot Atual (getSlot)</span>
          </div>
          <p className="font-code-lg text-lg font-semibold tabular-nums text-on-surface mt-2">
            {isDemo
              ? 'Pausado'
              : telemetry.slot !== null
                ? telemetry.slot.toLocaleString('pt-BR')
                : '—'}
          </p>
          <p className="text-[11px] text-outline mt-1">
            {isDemo ? 'Modo Demo Offline ativo' : 'Compromisso: confirmed'}
          </p>
        </div>

        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-4">
          <div className="flex items-center gap-2 text-xs text-on-surface-variant">
            <Cpu className="w-4 h-4 text-secondary-fixed" />
            <span>Latência RPC (RTT)</span>
          </div>
          <p className="font-code-lg text-lg font-semibold tabular-nums text-secondary-fixed mt-2">
            {isDemo ? 'Pausado' : telemetry.latencyMs !== null ? `${telemetry.latencyMs} ms` : '—'}
          </p>
          <p className="text-[11px] text-outline mt-1">
            {isDemo ? 'Nenhuma chamada RPC ativa' : 'Medição ao vivo via Web3.js'}
          </p>
        </div>

        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-4">
          <div className="flex items-center gap-2 text-xs text-on-surface-variant">
            <Shield className="w-4 h-4 text-primary" />
            <span>Programa Anchor</span>
          </div>
          <p className="font-code-sm text-xs text-on-surface break-all mt-2">{programId}</p>
          <p className="text-[11px] text-outline mt-1">IDL v{IDL.version}</p>
        </div>
      </div>

      {/* Anchor IDL Inspector */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Code2 className="w-4 h-4 text-primary" />
              <h2 className="font-headline-sm text-base font-semibold text-on-surface">
                Instruções do Programa ({IDL.instructions.length})
              </h2>
            </div>
            <span className="font-code-sm text-xs text-on-surface-variant">{IDL.name}</span>
          </div>

          <div className="space-y-3">
            {IDL.instructions.map((ix) => (
              <div
                key={ix.name}
                className="p-4 rounded-xl bg-surface-container border border-outline-variant/70 space-y-2"
              >
                <div className="flex items-center justify-between gap-2">
                  <code className="font-code-md text-sm font-semibold text-tertiary">
                    {ix.name}
                  </code>
                  <span className="text-[11px] text-on-surface-variant">
                    {ix.accounts.length} contas · {ix.args.length} args
                  </span>
                </div>
                <div className="text-xs text-on-surface-variant">
                  <span className="text-outline">Contas: </span>
                  {ix.accounts.map((a) => (
                    <code
                      key={a.name}
                      className="font-code-sm text-[11px] text-on-surface mr-2"
                    >
                      {a.name}
                      {a.isSigner ? '(signer)' : ''}
                      {a.isMut ? '(mut)' : ''}
                    </code>
                  ))}
                </div>
                <div className="text-xs text-on-surface-variant">
                  <span className="text-outline">Args: </span>
                  {ix.args.map((arg) => (
                    <code
                      key={arg.name}
                      className="font-code-sm text-[11px] text-primary mr-2"
                    >
                      {arg.name}: {formatIdlType(arg.type)}
                    </code>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </div>

        {/* Account Layout & Quick Links */}
        <div className="bg-surface-container-low border border-outline-variant rounded-xl p-5 sm:p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Database className="w-4 h-4 text-secondary-fixed" />
            <h2 className="font-headline-sm text-base font-semibold text-on-surface">
              Estrutura da Conta PDA ({IDL.accounts[0].name})
            </h2>
          </div>

          <div className="p-4 rounded-xl bg-surface-container border border-outline-variant/70 space-y-2">
            <p className="text-xs text-on-surface-variant">
              Seed determinística:{' '}
              <code className="font-code-sm text-tertiary">[b&quot;mmr_root&quot;]</code>
            </p>
            <div className="divide-y divide-outline-variant/40 pt-2">
              {IDL.accounts[0].type.fields.map((field) => (
                <div
                  key={field.name}
                  className="py-2 flex items-center justify-between text-xs font-code-sm"
                >
                  <span className="text-on-surface">{field.name}</span>
                  <span className="text-primary">{formatIdlType(field.type)}</span>
                </div>
              ))}
            </div>
          </div>

          <div className="pt-2 space-y-2">
            <p className="text-xs font-medium text-on-surface-variant">
              Fluxos interativos disponíveis:
            </p>
            <div className="flex flex-wrap gap-2">
              <WorkspaceLink
                to="/registration"
                className="px-3 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-primary text-xs text-on-surface inline-flex items-center gap-1.5 transition-colors"
              >
                <span>Registrar Obra</span>
                <ArrowRight className="w-3.5 h-3.5 text-primary" />
              </WorkspaceLink>
              <WorkspaceLink
                to="/wormgraph"
                className="px-3 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-tertiary text-xs text-on-surface inline-flex items-center gap-1.5 transition-colors"
              >
                <span>Explorar WormGraph</span>
                <ArrowRight className="w-3.5 h-3.5 text-tertiary" />
              </WorkspaceLink>
              <WorkspaceLink
                to="/benchmark"
                className="px-3 py-2 rounded-lg bg-surface-container border border-outline-variant hover:border-secondary-fixed text-xs text-on-surface inline-flex items-center gap-1.5 transition-colors"
              >
                <span>Benchmark BLAKE3</span>
                <ArrowRight className="w-3.5 h-3.5 text-secondary-fixed" />
              </WorkspaceLink>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
