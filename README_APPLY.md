# Arkhe Fase A — arquitetura de testes de invariantes

Este pacote implementa a arquitetura de testes acordada para a Fase A:

- `mockall` é **apenas uma dependência de desenvolvimento** (`dev-dependency`);
- os tipos gerados pelo Mockall existem somente sob compilação de testes unitários `#[cfg(test)]`;
- os testes de integração externos definem **fakes locais manuais** e nunca exigem mocks exportados;
- os invariantes de persistência do PostgreSQL são verificados contra um servidor PostgreSQL real e efêmero via `postgresql_embedded`;
- resultados bem-sucedidos de proveniência são retidos se a medição somente-acréscimo (append-only) não conseguir confirmar a gravação;
- a Fase A registra valor faturável igual a zero e nenhuma escrita na Solana.

## Arquivos

- `crates/arkhe-provenance-mcp/src/metering.rs` — `UsageLedgerPort` + adaptador PostgreSQL.
- `crates/arkhe-provenance-mcp/src/preflight.rs` — `PreflightPort` + adaptador HTTP + validação estruturada de evidências.
- `crates/arkhe-provenance-mcp/src/tools/provenance.rs` — `ProvenanceService`, injeção de dependência (DI) e testes unitários inline com Mockall.
- `crates/arkhe-provenance-mcp/tests/integration_invariants.rs` — apenas fakes locais manuais.
- `crates/arkhe-provenance-mcp/tests/postgres_invariants.rs` — testes com PostgreSQL real efêmero.
- `database/migrations/003_phase_a_metering.sql` — registro imutável somente-acréscimo de uso.
- `.cargo/audit.toml` — sem exceção permanente de `RUSTSEC` por padrão.
- `docs/security/RUSTSEC-2023-0071.md` — política de remoção de dependência.

## Nota importante de integração

Esta é uma implementação de referência coerente para a arquitetura de invariantes. Se a branch local já contiver handlers MCP/RMCP mais ricos, mantenha esses handlers e encaminhe-os através de `ProvenanceService`; não substitua código de transporte funcional apenas para adotar estes testes.

## Portões obrigatórios

```bash
cargo check --locked --workspace
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo tree --locked -p arkhe-provenance-mcp -i rsa
cargo audit
```

Em seguida, execute o teste E2E do sistema somente após o wrapper HTTP real de preflight estruturado estar disponível:

MCP -> POST /internal/verify -> evidência estruturada v23 -> commit de UsageEvent -> resposta MCP.

## Fronteiras de segurança ainda não resolvidas por estes arquivos

Estes arquivos **não** resolvem a fronteira de SSRF/TOCTOU de URLs públicas, a identidade de tenant controlada pelo chamador, a preservação bruta de chaves JSON duplicadas, a verificação C2PA em produção ou a limitação de taxa (rate limiting) na borda pública. Esses pontos permanecem como portões independentes antes da exposição à internet.
