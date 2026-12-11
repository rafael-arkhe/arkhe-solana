# Critérios de Maturidade

Este documento define os 4 níveis de maturidade utilizados para classificar o estado de funcionalidades e implementações no projeto Arkhe.

## Níveis de Maturidade

1. **THEOREM**: Validado em CI. A funcionalidade está implementada, testada e totalmente integrada ao pipeline de Integração Contínua. Os testes automatizados executam com sucesso e de forma consistente.
2. **LEMMA**: Validado localmente. A funcionalidade está implementada e passa nos testes locais via `cargo test`, mas ainda não está totalmente integrada ou passando no pipeline de CI.
3. **INSPECTED**: Fonte primária verificada manualmente. A inspeção de código foi realizada sem execução. A implementação existe e parece correta na revisão, mas carece de validação por testes automatizados.
4. **CONJECTURE**: Inferida ou teórica. A funcionalidade possui uma especificação ou design escrito, mas ainda não está implementada nem verificada em código.
