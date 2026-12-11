# Critérios de Maturidade

Este documento define os 4 níveis de maturidade utilizados para classificar o estado de funcionalidades e implementações no projeto Arkhe.

## Níveis de Maturidade

1. **THEOREM**: Validado em CI. A funcionalidade está implementada, testada e totalmente integrada ao pipeline de Integração Contínua. Os testes automatizados executam com sucesso e de forma consistente.
2. **LEMMA**: Validado localmente. A funcionalidade está implementada e passa nos testes locais via `cargo test`, mas ainda não está totalmente integrada ou passando no pipeline de CI.
3. **INSPECTED**: Fonte primária verificada manualmente. Foi realizada inspeção de código sem execução. A implementação existe e parece correta na revisão, mas ainda carece de validação por testes automatizados.
4. **CONJECTURE**: Inferido ou teórico. A funcionalidade possui especificação escrita ou design, mas ainda não foi implementada nem verificada em código.
