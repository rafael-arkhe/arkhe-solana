import { createReactI18n } from '@arkhe/i18n-pt-br/react';
import type { AnchorInstructionName } from '../anchor/client';

export const SOLANA_APP_CATALOG = {
  // Royalties page (/royalties)
  'royalties.title': 'Liquidação de Royalties',
  'royalties.subtitle':
    'Siga as etapas para selecionar a obra, validar o voucher assinado e confirmar a transferência em SOL.',
  'royalties.devnetNoticePrefix': 'Ambiente de testes em',
  'royalties.devnetNoticeHighlight': 'Devnet / Localnet',
  'royalties.devnetNoticeSuffix':
    '. Transferências em Mainnet com ativos reais permanecem fora de escopo até a conclusão das auditorias de segurança.',
  'royalties.walletActionLabel': 'assinar e concluir transferências de royalties',
  'royalties.stepperAriaLabel': 'Etapas da liquidação de royalties',
  'royalties.step1Title': '1. Obra e Valor',
  'royalties.step2Title': '2. Voucher',
  'royalties.step3Title': '3. Revisar e Assinar',
  'royalties.stepStatusInProgress': 'Em andamento',
  'royalties.stepStatusPending': 'Pendente',
  'royalties.stepStatusValidated': 'Validado',
  'royalties.stepStatusDemo': 'Simulado',
  'royalties.step1Heading': 'Selecionar Obra e Valor',
  'royalties.quickSelectLabel': 'Selecionar rapidamente uma obra registrada:',
  'royalties.recordHashLabel': 'Identificador da Obra (hash BLAKE3 de 64 caracteres)',
  'royalties.recipientLabel': 'Destinatário do Royalty (Carteira Solana)',
  'royalties.recipientPlaceholder': 'Endereço da carteira criadora...',
  'royalties.amountLabel': 'Valor (SOL)',
  'royalties.continueToVoucher': 'Continuar para Voucher',
  'royalties.step2Heading': 'Anexar e Validar Voucher',
  'royalties.dropzonePromptPrefix': 'Arraste o arquivo',
  'royalties.dropzonePromptFilename': 'voucher.json',
  'royalties.dropzonePromptSuffix': 'ou cole o conteúdo aqui',
  'royalties.loadJsonButton': 'Carregar JSON',
  'royalties.pasteButton': 'Colar',
  'royalties.pasteLabel': 'Colar conteúdo JSON do voucher',
  'royalties.pastePlaceholder':
    '{"authority":"...","settlementId":"...","expirySlot":295000000,"signature":"..."}',
  'royalties.applyPastedJson': 'Validar JSON colado',
  'royalties.demoVoucherNotice':
    'No Modo Demo Offline, o voucher é simulado localmente. Você pode avançar direto para a revisão ou importar um JSON para testar a validação.',
  'royalties.authorityValid': 'Autoridade compatível com o checkpoint ativo',
  'royalties.authorityMismatch':
    'A autoridade do voucher não corresponde ao checkpoint ativo. Verifique o emissor antes de continuar.',
  'royalties.authorityUnverified':
    'Checkpoint ativo indisponível no momento; confira a autoridade informada manualmente.',
  'royalties.authorityPending': 'Aguardando dados do voucher para conferir a autoridade.',
  'royalties.expiryValidWithSlots': 'Validade confirmada · expira em {slots} slots',
  'royalties.expiryExpired':
    'Voucher expirado no slot {expirySlot} (slot atual: {currentSlot}). Solicite um novo voucher antes de assinar.',
  'royalties.expiryPendingTelemetry':
    'Slot de expiração informado: {expirySlot} (aguardando telemetria de slot da rede).',
  'royalties.expiryPending': 'Aguardando slot de expiração do voucher.',
  'royalties.manualFieldsToggle': 'Ajustar campos manuais',
  'royalties.manualAuthorityLabel': 'Autoridade emissora do voucher (Chave Pública Solana)',
  'royalties.manualAuthorityPlaceholder': 'Chave pública da autoridade do checkpoint...',
  'royalties.manualExpirySlotLabel': 'Slot de expiração',
  'royalties.manualSettlementIdLabel': 'Identificador único da liquidação (64 caracteres hex)',
  'royalties.manualSignatureLabel': 'Assinatura do voucher (128 caracteres hex)',
  'royalties.backButton': 'Voltar',
  'royalties.continueToReview': 'Continuar para Revisão',
  'royalties.step3Heading': 'Revisar e Assinar Transferência',
  'royalties.reviewWorkLabel': 'Obra selecionada',
  'royalties.reviewRecipientLabel': 'Destinatário',
  'royalties.reviewAmountLabel': 'Valor da transferência',
  'royalties.reviewFeeLabel': 'Taxa de rede estimada',
  'royalties.reviewRentLabel': 'Depósito de rent (recibo PDA)',
  'royalties.reviewTotalLabel': 'Total estimado',
  'royalties.reviewBalanceLabel': 'Saldo da carteira',
  'royalties.reviewPreviewLoading': 'Calculando taxas e simulando...',
  'royalties.reviewInsufficientBalance':
    'Saldo insuficiente em SOL ({balance} SOL disponível; total estimado de {total} SOL incluindo taxa de rede e depósito de rent).',
  'royalties.reviewSimulationFailed': 'A simulação pré-assinatura falhou: {reason}',
  'royalties.reviewRetrySimulation': 'Tentar simulação novamente',
  'royalties.reviewVoucherLabel': 'Status do voucher',
  'royalties.reviewVoucherDemo': 'Simulação local (Demo Offline)',
  'royalties.technicalDetailsToggle': 'Detalhes técnicos',
  'royalties.technicalInstructionLabel': 'Instrução',
  'royalties.technicalProgramLabel': 'Programa',
  'royalties.technicalLamportsLabel': 'Montante codificado',
  'royalties.technicalRecordHashLabel': 'Resumo BLAKE3 completo',
  'royalties.technicalAuthorityLabel': 'Autoridade do voucher',
  'royalties.technicalSettlementIdLabel': 'ID da liquidação',
  'royalties.technicalExpirySlotLabel': 'Slot de expiração',
  'royalties.submitLive': 'Confirmar e Assinar Transferência',
  'royalties.submitDemo': 'Simular Liquidação Local (Demo)',
  'royalties.submitting': 'Aguardando assinatura...',
  'royalties.successDemo': 'Royalty simulado localmente em Modo Demo! Referência: ',
  'royalties.successLive': 'Royalty liquidado com sucesso! Assinatura: ',
  'royalties.viewOnExplorer': 'Ver no Solana Explorer',
  'royalties.copySignatureButton': 'Copiar assinatura',
  'royalties.signatureCopied': 'Assinatura copiada!',
  'royalties.signatureCopiedAnnouncement':
    'Assinatura da transação copiada para a área de transferência.',
  'royalties.copySignatureError':
    'Não foi possível copiar a assinatura para a área de transferência.',
  'royalties.errorWalletRequired': 'Conecte sua carteira Solana antes de assinar a transferência.',
  'royalties.errorRecordHashLength':
    'O resumo BLAKE3 da obra deve conter exatamente 32 bytes (64 caracteres hexadecimais).',
  'royalties.errorRecordHashInvalid': 'Resumo BLAKE3 da obra inválido.',
  'royalties.errorRecipientInvalid': 'Endereço Solana do destinatário inválido.',
  'royalties.errorAmountInvalid': 'Informe um valor em SOL maior que zero.',
  'royalties.errorTxUnconfirmed':
    'A transferência não foi confirmada. Consulte o painel Atividade da Carteira ao lado.',
  'royalties.deepLinkHydratedTitle': 'Dados pré-preenchidos via link compartilhado (Blink)',
  'royalties.deepLinkHydratedDescription':
    'Confira atentamente o destinatário, o valor em SOL e a rede antes de confirmar manualmente na carteira. Nenhuma transação é assinada automaticamente.',
  'royalties.deepLinkMemoLabel': 'Referência:',
  'royalties.deepLinkClusterLabel': 'Rede informada:',
  'royalties.deepLinkInvalidTitle': 'Parâmetros inválidos no link de liquidação',

  // Creator dashboard toolbar (/dashboard)
  'dashboard.searchLabel': 'Buscar obras',
  'dashboard.searchPlaceholder': 'Buscar por título, URI, hash BLAKE3 ou assinatura...',
  'dashboard.sortLabel': 'Ordenar obras',
  'dashboard.sortSlotDesc': 'Slot (mais recente)',
  'dashboard.sortSlotAsc': 'Slot (mais antigo)',
  'dashboard.sortBlockTimeDesc': 'Data/hora (mais recente)',
  'dashboard.sortBlockTimeAsc': 'Data/hora (mais antigo)',
  'dashboard.exportCsv': 'Exportar CSV',
  'dashboard.exportJson': 'Exportar JSON',
  'dashboard.exportCsvSuccess': 'Exportação CSV concluída com {count} obra(s).',
  'dashboard.exportJsonSuccess': 'Exportação JSON concluída com {count} obra(s).',
  'dashboard.filteredEmptyTitle': 'Nenhuma obra corresponde aos filtros aplicados',
  'dashboard.filteredEmptyDescription':
    'Ajuste o termo de busca ou limpe os filtros para visualizar todas as obras ancoradas.',
  'dashboard.resetFilters': 'Limpar filtros',
  'dashboard.copyBlinkButton': 'Copiar link de liquidação / Blink',
  'dashboard.blinkCopiedButton': 'Link Blink copiado',
  'dashboard.copyBlinkAnnouncement':
    'Link de liquidação / Blink de {title} copiado para a área de transferência.',
  'dashboard.copyBlinkClipboardError':
    'Não foi possível copiar o link de liquidação / Blink para a área de transferência.',
  'dashboard.settleRoyaltyAction': 'Liquidar Obra',
  'dashboard.invalidDeepLinkTitle': 'Parâmetros inválidos na URL de liquidação',

  // Activity feed panel
  'activity.title': 'Atividade da Carteira',
  'activity.ariaLabel': 'Histórico de atividade da carteira',
  'activity.emptyLive':
    'Nenhuma operação enviada nesta sessão. Suas confirmações de registro e royalties aparecerão aqui.',
  'activity.emptyDemo':
    'Nenhuma operação local registrada nesta sessão. Suas simulações de registro e royalties aparecerão aqui.',
  'activity.statusSimulated': 'Simulado',
  'activity.statusConfirmed': 'Confirmado',
  'activity.statusPending': 'Pendente',
  'activity.statusError': 'Falhou',
  'activity.filterStatusGroupLabel': 'Filtrar atividades por status',
  'activity.filterStatusAll': 'Todas',
  'activity.filterInstructionLabel': 'Filtrar por operação',
  'activity.filterInstructionAll': 'Todas as operações',
  'activity.exportCsv': 'CSV',
  'activity.exportJson': 'JSON',
  'activity.exportCsvAriaLabel': 'Exportar atividades em CSV',
  'activity.exportJsonAriaLabel': 'Exportar atividades em JSON',
  'activity.exportCsvSuccess': 'Exportação CSV concluída com {count} atividade(s).',
  'activity.exportJsonSuccess': 'Exportação JSON concluída com {count} atividade(s).',
  'activity.filteredEmpty': 'Nenhuma atividade corresponde aos filtros selecionados.',
  'activity.resetFilters': 'Limpar filtros',
  'activity.refreshAccounts': 'Atualizar Contas',
  'activity.retryButton': 'Tentar novamente',
  'activity.technicalDetailsLabel': 'Detalhes técnicos',
  'activity.demoHealthText': 'Modo Demo Offline · RPC pausado',
  'activity.instructionLabel': 'Instrução:',
  'activity.lamportsLabel': 'Valor:',

  // Work registration page (/registration)
  'registration.title': 'Registrar Obra e Comprovar Autoria',
  'registration.subtitle':
    'Calcule a impressão digital criptográfica BLAKE3 localmente no navegador e registre a autoria da sua obra na conta PDA Work via anchor_record com pré-autorização Ed25519 ARKHE-ANCHOR-V1.',
  'registration.liveIssuerMissingTitle': 'Emissor ARKHE-ANCHOR-V1 não configurado neste ambiente',
  'registration.liveIssuerMissingDescription':
    'A ancoragem on-chain (anchor_record) exige uma pré-autorização Ed25519 ARKHE-ANCHOR-V1 assinada por checkpoint.authority (configure VITE_ARKHE_ANCHOR_ISSUER_URL ou importe/cole uma pré-autorização abaixo). Enquanto nenhuma pré-autorização válida for informada, o envio Live permanece desabilitado — ou alterne para o Modo Demo Offline para testar localmente.',
  'registration.switchToDemoCta': 'Alternar para Demo Offline',
  'registration.walletActionLabel': 'assinar e registrar obras na Solana',
  'registration.step1Heading': '1. Cálculo Local da Impressão Digital (BLAKE3)',
  'registration.step2Heading': '2. Metadados da Obra e Assinatura',
  'registration.dropzoneEmpty': 'Clique ou arraste um arquivo (imagem, áudio, modelo ou documento)',
  'registration.dropzoneSelected': 'Selecionado: {fileName}',
  'registration.dropzoneDescription':
    'O arquivo não sai do seu dispositivo — apenas a impressão digital BLAKE3 de 32 bytes é registrada.',
  'registration.textInputLabel':
    'Ou calcule o resumo diretamente a partir de texto ou manifesto C2PA JSON:',
  'registration.hashButton': 'Calcular BLAKE3',
  'registration.hashingButton': 'Calculando...',
  'registration.hashComputed': 'BLAKE3 calculado ({backend})',
  'registration.submitLive': 'Assinar e Registrar Obra',
  'registration.submitLiveUnavailable': 'Ancoragem Live indisponível (sem emissor)',
  'registration.submitDemo': 'Registrar Obra Localmente (Demo)',
  'registration.submitting': 'Aguardando assinatura...',
  'registration.recentHeading': 'Obras Registradas Recentemente ({count})',
  'registration.summaryLive': 'Registro da obra 0x{hash}... · {uri}',
  'registration.errorTxUnconfirmed':
    'O registro da obra não foi confirmado. Consulte o painel Atividade da Carteira ao lado para detalhes ou tentar novamente.',
  'registration.successDemo': 'Obra registrada localmente em Modo Demo! Referência: ',
  'registration.successLive': 'Obra registrada com sucesso! Assinatura: ',
  'registration.localRecordBadge': 'Registro local (Demo)',
  'registration.localSimulationBadge': 'Simulação local',

  // WormGraph page (/wormgraph)
  'wormgraph.title': 'Explorador de Proveniência e Verificação',
  'wormgraph.subtitle':
    'Consulte obras registradas por assinatura ou resumo BLAKE3 e valide provas de inclusão localmente no navegador, sem taxas de transação.',
  'wormgraph.checkpointHeading': 'Checkpoint de Raiz MMR Ativo',
  'wormgraph.checkpointEmpty':
    'Nenhum checkpoint publicado nesta rede ainda. Você ainda pode informar uma raiz MMR hexadecimal abaixo para verificação determinística local.',
  'wormgraph.checkpointLocal': 'Checkpoint Local',
  'wormgraph.checkpointRefresh': 'Atualizar',
  'wormgraph.lookupHeading': 'Consultar Obra Registrada',
  'wormgraph.lookupLabel': 'Assinatura da transação ou resumo BLAKE3',
  'wormgraph.lookupPlaceholder': 'Assinatura da transação ou hash BLAKE3 (carteira conectada)...',
  'wormgraph.lookupButton': 'Buscar Obra',
  'wormgraph.lookupSearching': 'Consultando...',
  'wormgraph.verifyHeading': 'Verificação Local de Inclusão',
  'wormgraph.verifyHashLabel': 'Resumo BLAKE3 da Obra (folha hexadecimal de 64 caracteres)',
  'wormgraph.verifyRootLabel': 'Raiz MMR Esperada (Checkpoint Ativo ou Hex de 64 caracteres)',
  'wormgraph.verifyUseCheckpointRoot': 'Usar raiz do checkpoint ativo',
  'wormgraph.verifyProofLabel': 'Prova de Inclusão (JSON obrigatório)',
  'wormgraph.proofDropzoneEmpty': 'Clique ou arraste um arquivo de prova .json (AKG-MMR-v2)',
  'wormgraph.proofDropzoneSelected': 'Arquivo de prova carregado: {fileName}',
  'wormgraph.proofDropzoneDescription':
    'Importe o arquivo .json da prova AKG-MMR-v2 ou cole o conteúdo manualmente abaixo.',
  'wormgraph.verifyLoadDemoProof': 'Carregar prova local (Demo)',
  'wormgraph.verifyDemoProofReady':
    'Prova AKG-MMR-v2 local carregada automaticamente para esta obra no Modo Demo Offline.',
  'wormgraph.demoRecordBadge': 'Simulado localmente (Demo)',
  'wormgraph.verifyProofLoadFileButton': 'Carregar arquivo .json',
  'wormgraph.verifyProofFileLoadedStatus':
    'Arquivo de prova {fileName} carregado. Pronto para verificação local.',
  'wormgraph.verifyProofFileReadError':
    'Não foi possível ler o arquivo de prova .json selecionado.',
  'wormgraph.verifyProofFileEmptyError': 'O arquivo de prova .json selecionado está vazio.',
  'wormgraph.loadDemoProofButton': 'Carregar prova de exemplo',
  'wormgraph.loadingDemoProofButton': 'Gerando prova de exemplo...',
  'wormgraph.demoSampleLoadedStatus':
    'Prova de exemplo AKG-MMR-v2 carregada localmente. Pronta para verificação.',
  'wormgraph.loadDemoProofError': 'Não foi possível gerar a prova de exemplo no Modo Demo Offline.',
  'wormgraph.demoSampleNoWorksError':
    'Nenhuma obra disponível no Modo Demo Offline para gerar a prova de exemplo.',
  'wormgraph.copyReceiptButton': 'Copiar recibo JSON',
  'wormgraph.receiptCopiedButton': 'Recibo copiado!',
  'wormgraph.downloadReceiptButton': 'Baixar recibo .json',
  'wormgraph.copyReceiptError': 'Não foi possível copiar o recibo para a área de transferência.',
  'wormgraph.verifyButton': 'Verificar Inclusão',
  'wormgraph.verifyingButton': 'Verificando...',
  'wormgraph.localSimulationBadge': 'Simulação local (Demo)',
  'wormgraph.demoProofError': 'Falha ao gerar a prova AKG-MMR-v2 local para a obra selecionada.',
} as const;

export const solanaI18n = createReactI18n(SOLANA_APP_CATALOG);

export function useSolanaCopy() {
  return solanaI18n.useTranslations();
}

const INSTRUCTION_PLAIN_LABELS: Record<AnchorInstructionName, string> = {
  anchorMemo: 'Registro de Obra',
  anchorRecord: 'Ancoragem de Obra (PDA)',
  initializeCheckpoint: 'Inicialização de Checkpoint',
  proposeAuthority: 'Proposta de Autoridade',
  acceptAuthority: 'Aceite de Autoridade',
  postMmrRoot: 'Atualização de Checkpoint',
  setSlhDsaCommitment: 'Compromisso SLH-DSA',
  verifyMmrInclusion: 'Verificação MMR On-Chain',
  settleRoyalty: 'Liquidação de Royalty',
  settleRoyaltyWithMmrProof: 'Liquidação de Royalty com Prova MMR',
};

export const ANCHOR_INSTRUCTION_NAMES = Object.keys(
  INSTRUCTION_PLAIN_LABELS,
) as ReadonlyArray<AnchorInstructionName>;

export function getInstructionPlainLabel(instruction: AnchorInstructionName): string {
  return INSTRUCTION_PLAIN_LABELS[instruction] ?? 'Operação Solana';
}
