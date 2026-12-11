# ADR 0005: Verificação Fail-Closed

## Status
Aceito

## Contexto
A proposta de valor central do Arkhe é a proveniência criptográfica e a liquidação condicionada de royalties. Se o sistema não puder provar de forma definitiva a inclusão ou verificar o estado devido a falha de infraestrutura (por exemplo, indisponibilidade de nó RPC, partição de rede, indisponibilidade de banco de dados), ele não deve assumir um estado permissivo por padrão.

## Decisão
O Arkhe opera sob um paradigma estrito de **fail-closed** (falha fechada).

*   **Falhas de RPC:** Se uma chamada RPC (Solana, Ethereum, etc.) falhar, atingir timeout ou retornar um resultado ambíguo durante um processo de verificação, o processo DEVE retornar um erro. Ele NUNCA DEVE assumir um estado `Verified` ou bem-sucedido por omissão.
*   **Log de Auditoria:** Se a gravação de um log de auditoria falhar, a operação associada DEVE ser bloqueada.
*   **Circuit Breakers:** Utilizaremos `tower::limit` ou `failsafe-rs` para circuit breaking de RPC. Quando o circuito estiver aberto, as requisições devem falhar rapidamente com erro, preservando o invariante fail-closed.
*   **Falsificadores:** Todo componente e invariante, especialmente este comportamento fail-closed, DEVE possuir um teste automatizado correspondente (falsificador) que comprove que o sistema falha quando deveria.

## Consequências
*   Fortes garantias de segurança quanto à verificação de estado.
*   A disponibilidade do sistema pode ser temporariamente reduzida durante falhas de infraestrutura, mas a integridade é estritamente preservada.
*   Esforço significativo deve ser dedicado à escrita de testes falsificadores para todos os caminhos críticos.
