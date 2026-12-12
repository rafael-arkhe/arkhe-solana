# Princípios Fail-Closed

O Arkhe opera estritamente sob o paradigma **fail-closed**: qualquer falha de infraestrutura, timeout de RPC, erro de gravação de log de auditoria ou prova criptográfica ambígua deve resultar em rejeição explícita com erro, nunca em aceitação implícita (`Verified`).

Para a decisão normativa completa e os requisitos de falsifiers, consulte [ADR 0005 — Verificação Fail-Closed](decisions/0005-fail-closed-verification.md) e a [Matriz de Invariantes](falsifiers/invariant-matrix.md).
