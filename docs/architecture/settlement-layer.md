# Camada de Liquidação

O principal ambiente de execução de liquidação do Arkhe é a Solana, escolhida por sua finalidade em menos de um segundo e taxas de transação muito baixas (ideal para microrroyalties).

O Arkhe utiliza:
1. **Integração com Pay.sh:** Para processamento de gateway e pagamentos a múltiplos endereços. Esse serviço aciona chamadas de API para dividir microtransações de forma transparente.
2. **x402 e MPP:** Para viabilizar pagamentos HTTP máquina-a-máquina padronizados.
3. **Framework Anchor:** O contrato `arkhe-verify` valida provas de inclusão contra o `WormGraph` para garantir liquidação atômica e segura de royalties.
