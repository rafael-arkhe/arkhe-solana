# Como auditar este código

1. Verifique se `mockall` aparece apenas em `[dev-dependencies]`.
2. Verifique se nenhum `MockUsageLedgerPort` ou `MockPreflightPort` é exportado pela API não de teste do crate.
3. Execute `cargo test --locked --workspace` e confirme que tanto os testes unitários inline quanto os testes de integração em `tests/` passam.
4. Execute `cargo clippy --locked --workspace --all-targets -- -D warnings`.
5. Execute o teste de invariantes do PostgreSQL e confirme que `UPDATE`, `DELETE` e `(tenant_id,idempotency_key)` duplicado falham todos.
6. Altere `UsageLedgerPort::append` para retornar um erro e confirme que um resultado bem-sucedido de preflight não é retornado ao chamador.
7. Altere a consulta de idempotência para retornar um registro existente e confirme que o preflight nunca é invocado.
8. Altere um byte dos bytes brutos da resposta de preflight e confirme que `evidence_hash` muda.
9. Verifique se a Fase A registra `billable_amount_usd = 0`, `onchain_write = false` e `solana_tx_count = 0`.
10. Execute `cargo tree --locked -p arkhe-provenance-mcp -i rsa` e remova qualquer caminho de dependência desnecessário em vez de adicionar uma exceção permanente de auditoria.
11. Execute `cargo audit` e exija que novos avisos de segurança falhem de forma fechada por padrão.
12. Trate isto apenas como validação de aplicação/persistência; a Fase A não é verificada de ponta a ponta (E2E) até que o serviço HTTP estruturado de preflight e o transporte MCP sejam exercitados em conjunto.
