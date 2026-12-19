import type { RpcPoolState } from './config';
import type { RpcTelemetry } from './useLiveSolanaTelemetry';

export type ChainRecoveryMode = 'nominal' | 'safe-hold' | 'recovering';

export type ChainOodReasonCode =
  | 'none'
  | 'latency_ood'
  | 'liquidity_ood'
  | 'rpc_unreachable'
  | 'rate_limited'
  | 'failover_recovering'
  | 'slot_stall';

export type ChainRecoveryBadgeLabel = 'NOMINAL' | 'HOLD SEGURO (OOD)' | 'RECUPERANDO';

export interface ChainRecoveryUiState {
  mode: ChainRecoveryMode;
  badgeLabel: ChainRecoveryBadgeLabel;
  reasonCode: ChainOodReasonCode;
  oodReason: string | null;
  resumeCriterion: string | null;
  recommendedAction: string;
  timestamp: number;
  mutationsBlocked: boolean;
}

export interface ExplicitChainShiftInput {
  mode: Exclude<ChainRecoveryMode, 'nominal'>;
  reasonCode?: ChainOodReasonCode;
  oodReason: string;
  resumeCriterion?: string;
  recommendedAction?: string;
  timestamp?: number;
}

export interface ChainRecoveryDerivationInput {
  telemetry: Pick<RpcTelemetry, 'status' | 'slot' | 'latencyMs' | 'lastUpdated' | 'error'>;
  rpcPool?: RpcPoolState;
  explicitShift?: ExplicitChainShiftInput | null;
  isRecovering?: boolean;
  latencyOodThresholdMs?: number;
  now?: number;
}

export const OOD_LATENCY_THRESHOLD_MS = 2_500;

function inferErrorReasonCode(message: string | null | undefined): ChainOodReasonCode {
  if (!message) return 'rpc_unreachable';
  if (/liquid(ity|ez)|slippage|pool.*dry|profundidade/i.test(message)) {
    return 'liquidity_ood';
  }
  if (/429|rate[\s-]?limit|too many requests/i.test(message)) {
    return 'rate_limited';
  }
  if (/slot.*stall|slot.*congelado|blockheight|fork/i.test(message)) {
    return 'slot_stall';
  }
  if (/lat[eê]ncia|timeout|slow|ood/i.test(message)) {
    return 'latency_ood';
  }
  return 'rpc_unreachable';
}

export function deriveChainRecoveryUiState({
  telemetry,
  rpcPool,
  explicitShift = null,
  isRecovering = false,
  latencyOodThresholdMs = OOD_LATENCY_THRESHOLD_MS,
  now = Date.now(),
}: ChainRecoveryDerivationInput): ChainRecoveryUiState {
  if (explicitShift) {
    const isHold = explicitShift.mode === 'safe-hold';
    return {
      mode: explicitShift.mode,
      badgeLabel: isHold ? 'HOLD SEGURO (OOD)' : 'RECUPERANDO',
      reasonCode: explicitShift.reasonCode ?? (isHold ? 'liquidity_ood' : 'failover_recovering'),
      oodReason: explicitShift.oodReason,
      resumeCriterion:
        explicitShift.resumeCriterion ??
        (isHold
          ? 'Restabelecer liquidez e latência dentro da janela nominal com confirmação de slot saudável.'
          : 'Confirmar novo slot com latência nominal no endpoint ativo para retornar a NOMINAL.'),
      recommendedAction:
        explicitShift.recommendedAction ??
        (isHold
          ? 'Ações mutáveis on-chain bloqueadas em HOLD seguro. Aguarde estabilização ou inicie a recuperação do RPC.'
          : 'Recuperação autônoma em andamento; aguarde a confirmação do slot antes de enviar novas transações.'),
      timestamp: explicitShift.timestamp ?? now,
      mutationsBlocked: isHold,
    };
  }

  const activeEndpoint = rpcPool?.endpoints.find((ep) => ep.url === rpcPool.activeEndpoint);

  if (
    isRecovering ||
    activeEndpoint?.status === 'probing' ||
    (telemetry.status === 'connecting' && rpcPool?.lastFailoverAt !== null && rpcPool !== undefined)
  ) {
    return {
      mode: 'recovering',
      badgeLabel: 'RECUPERANDO',
      reasonCode: 'failover_recovering',
      oodReason:
        rpcPool?.lastFailoverReason ??
        'Sondando endpoint RPC alternativo após desvio fora de distribuição (OOD).',
      resumeCriterion: `Confirmar resposta de getSlot com latência inferior a ${latencyOodThresholdMs.toLocaleString('pt-BR')} ms no endpoint ativo.`,
      recommendedAction:
        'Recuperação autônoma em execução; acompanhe a retomada antes de reenviar operações on-chain.',
      timestamp: rpcPool?.lastFailoverAt ?? telemetry.lastUpdated ?? now,
      mutationsBlocked: false,
    };
  }

  const allEndpointsUnhealthy =
    Boolean(rpcPool && rpcPool.endpoints.length > 0) &&
    rpcPool!.endpoints.every((ep) => ep.status === 'unreachable' || ep.status === 'degraded');

  if (
    telemetry.status === 'error' ||
    activeEndpoint?.status === 'unreachable' ||
    allEndpointsUnhealthy
  ) {
    const rawReason =
      telemetry.error ??
      activeEndpoint?.lastError ??
      'Desvio fora de distribuição (OOD) ou perda de conectividade detectada no RPC Solana.';
    const reasonCode = inferErrorReasonCode(rawReason);

    return {
      mode: 'safe-hold',
      badgeLabel: 'HOLD SEGURO (OOD)',
      reasonCode,
      oodReason: rawReason,
      resumeCriterion: `Confirmar slot saudável com latência inferior a ${latencyOodThresholdMs.toLocaleString('pt-BR')} ms após failover ou normalização do RPC.`,
      recommendedAction:
        'Ações mutáveis on-chain bloqueadas em HOLD seguro. Inicie a recuperação automática, configure um RPC personalizado ou use o Modo Demo Offline.',
      timestamp: telemetry.lastUpdated ?? activeEndpoint?.lastCheckedAt ?? now,
      mutationsBlocked: true,
    };
  }

  const isLatencyOod = telemetry.latencyMs !== null && telemetry.latencyMs >= latencyOodThresholdMs;

  if (isLatencyOod || activeEndpoint?.status === 'degraded') {
    const oodReason = isLatencyOod
      ? `Latência RPC fora de distribuição (OOD): ${telemetry.latencyMs!.toLocaleString('pt-BR')} ms (limite nominal: ${latencyOodThresholdMs.toLocaleString('pt-BR')} ms).`
      : (activeEndpoint?.lastError ??
        'Endpoint RPC em condição degradada fora da distribuição nominal.');

    return {
      mode: 'safe-hold',
      badgeLabel: 'HOLD SEGURO (OOD)',
      reasonCode: isLatencyOod ? 'latency_ood' : inferErrorReasonCode(activeEndpoint?.lastError),
      oodReason,
      resumeCriterion: `Latência RPC abaixo de ${latencyOodThresholdMs.toLocaleString('pt-BR')} ms com endpoint em estado saudável.`,
      recommendedAction:
        'Ações mutáveis on-chain bloqueadas em HOLD seguro. Acione a recuperação de endpoint ou aguarde a normalização da rede.',
      timestamp: telemetry.lastUpdated ?? activeEndpoint?.lastCheckedAt ?? now,
      mutationsBlocked: true,
    };
  }

  return {
    mode: 'nominal',
    badgeLabel: 'NOMINAL',
    reasonCode: 'none',
    oodReason: null,
    resumeCriterion: null,
    recommendedAction: 'Rede Solana operando dentro da janela nominal; ações on-chain liberadas.',
    timestamp: telemetry.lastUpdated ?? now,
    mutationsBlocked: false,
  };
}

export function isOnChainMutationBlocked(state: ChainRecoveryUiState | null | undefined): boolean {
  return state?.mode === 'safe-hold';
}

export function formatSafeHoldBlockMessage(state: ChainRecoveryUiState): string {
  const cause = state.oodReason ?? 'condição fora de distribuição (OOD) detectada na rede Solana';
  const criterion =
    state.resumeCriterion ?? 'normalização da latência/liquidez e confirmação de slot saudável';
  return `Ação on-chain bloqueada em HOLD SEGURO (OOD). Causa: ${cause} Critério de retomada: ${criterion}`;
}

export function formatRecoveryTimestampPtBr(timestamp: number): string {
  return new Date(timestamp).toLocaleTimeString('pt-BR', {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}
