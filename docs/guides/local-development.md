# Desenvolvimento Local

Para executar o ambiente local:
`bash scripts/start-test-validator.sh`

Este script inicia o nó Solana local. Opcionalmente, você pode alternar o feature gate `sol_blake3` para espelhar exatamente o ambiente de produção. Por padrão, a feature `sol_blake3` fica inativa (espelhando a mainnet). Utilize a flag `--blake3` ou execute `solana-test-validator -r` com o feature gate explicitamente habilitado para testes.
