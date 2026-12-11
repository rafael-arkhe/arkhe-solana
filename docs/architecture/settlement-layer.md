# Camada de Liquidação

O principal ambiente de execução de liquidação do Arkhe é a Solana, escolhida por sua finalidade sub-segundo e taxas de transação muito baixas (ideais para micro-royalties).

O Arkhe utiliza:
1. **Integração com Pay.sh:** Para processamento de gateway e repasses para múltiplos endereços. Esse serviço aciona chamadas de API para dividir microtransações de forma contínua.
2. **x402 e MPP:** Para viabilizar pagamentos HTTP padrão máquina-a-máquina.
3. **Framework Anchor:** O contrato `arkhe-verify` valida provas de inclusão contra o WormGraph para garantir liquidação atômica e segura de royalties.
