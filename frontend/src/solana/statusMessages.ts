import type { SolanaErrorCategory } from '../anchor/client';

/**
 * Typed pt-BR catalog for route loading states, wallet prompts, RPC error banners,
 * and Solana/Anchor transaction status messages.
 */
export const SOLANA_STATUS_MESSAGES = {
  routing: {
    defaultLoadingLabel: 'Carregando seção...',
    loadingPrefix: 'Carregando',
    routeLabels: {
      architecture: 'Arquitetura',
      wormgraph: 'WormGraph',
      royalties: 'Royalties',
      registration: 'Registrar Obra',
      benchmark: 'Benchmark',
    },
  },
  walletPrompt: {
    disconnectedTitle: 'Carteira Solana desconectada',
    connectCta: 'Conectar Carteira',
    exploreDemoCta: 'Explorar Demo Offline',
    descriptionPrefix: 'Conecte Phantom, Solflare ou outra carteira compatível para',
    descriptionSuffix: ', ou explore o ambiente local sem RPC.',
  },
  rpcError: {
    failoverReason: 'Failover iniciado pelo banner de erro RPC',
    failoverNoHealthyFallback:
      'Nenhum fallback saudável respondeu. Configure um RPC personalizado ou use Demo Offline.',
    titles: {
      insufficientFunds: 'Saldo insuficiente em SOL na carteira',
      rateLimited: 'Erro de conexão com o RPC Solana (HTTP 429)',
      default: 'Erro de conexão com o RPC Solana',
    },
    actions: {
      retry: 'Tentar novamente',
      switchingRpc: 'Alternando RPC...',
      switchHealthyRpc: 'Alternar RPC saudável',
      useCustomRpc: 'Usar RPC Personalizado',
      getDevnetSol: 'Obter Devnet SOL',
      configureRpc: 'Configurar RPC',
      exploreDemo: 'Explorar Demo Offline',
    },
  },
  executor: {
    walletRequiredForSimulation: 'Conecte uma carteira Solana para simular esta transação.',
    walletRequiredForSigning: 'Conecte uma carteira Solana para assinar esta transação.',
    onChainFailurePrefix: 'Transação falhou on-chain:',
  },
  errors: {
    unknownFallback: 'Erro desconhecido',
    userRejected: 'Assinatura cancelada pelo usuário na carteira. Nenhuma transação foi enviada.',
    rateLimited:
      'Limite de requisições (HTTP 429) atingido no RPC Solana. Alterne para outro endpoint saudável, configure um RPC Personalizado no topo ou utilize o faucet oficial em https://faucet.solana.com/.',
    insufficientFunds:
      'Saldo insuficiente em SOL para pagar as taxas de transação na rede selecionada. Use "Solicitar 1 SOL" na barra superior ou acesse https://faucet.solana.com/ para financiar sua carteira Devnet.',
    rpcUnreachable:
      'Falha de comunicação ou tempo limite no RPC Solana. Verifique a rede, alterne para um endpoint de fallback ou configure um RPC personalizado.',
    programMissing:
      'Programa arkhe_verify não implantado neste cluster/Program ID. Configure VITE_ARKHE_PROGRAM_ID ou utilize o Localnet.',
  },
} as const;

export type SolanaStatusMessages = typeof SOLANA_STATUS_MESSAGES;

export function formatRouteLoadingLabel(label: string): string {
  return `${SOLANA_STATUS_MESSAGES.routing.loadingPrefix} ${label}...`;
}

export function formatWalletPromptDescription(actionLabel: string): string {
  return `${SOLANA_STATUS_MESSAGES.walletPrompt.descriptionPrefix} ${actionLabel}${SOLANA_STATUS_MESSAGES.walletPrompt.descriptionSuffix}`;
}

export function formatRpcFailoverSwitched(endpoint: string): string {
  return `RPC alternado para ${endpoint}.`;
}

export function formatTransactionFailedOnChain(detail: string): string {
  return `${SOLANA_STATUS_MESSAGES.executor.onChainFailurePrefix} ${detail}`;
}

export function getRpcErrorBannerTitle(category: SolanaErrorCategory): string {
  if (category === 'insufficient_funds') {
    return SOLANA_STATUS_MESSAGES.rpcError.titles.insufficientFunds;
  }
  if (category === 'rate_limited') {
    return SOLANA_STATUS_MESSAGES.rpcError.titles.rateLimited;
  }
  return SOLANA_STATUS_MESSAGES.rpcError.titles.default;
}
