# Estratégia de Mitigação para `sol_blake3`

O componente `arkhe-royalty-verify` depende fortemente da função de hash BLAKE3 para paridade de desempenho com o `WormGraph`. Como `sol_blake3` ainda não está ativa na mainnet da Solana, o Arkhe incorpora um mecanismo de fallback utilizando `SHA-256`.

**Para Testes Locais:**
Inicie o validador de testes com o feature gate explicitamente habilitado:
`solana-test-validator -r` (ou desabilite-o para simular o estado atual da mainnet). O fallback para `SHA-256` permite que o desenvolvimento e os testes continuem até que a feature `sol_blake3` seja ativada na mainnet, momento em que a base de código poderá transitar facilmente para seu uso nativo.
