# Documentação do Arkhe (Solana)

Índice canônico da documentação do repositório `arkhe-solana` em português brasileiro (`pt-BR`).

## Documentos da Raiz

- [README](../README.md) — Visão geral, estrutura do workspace e primeiros passos
- [Arquitetura](../ARCHITECTURE.md) — Arquitetura híbrida (Solana, camada de proveniência e ponte)
- [Guia de Contribuição](../CONTRIBUTING.md) — Fluxo de Pull Requests, formatação, testes e licença AGPLv3
- [Critérios de Maturidade](../MATURITY-CRITERIA.md) — Classificação `THEOREM`, `LEMMA`, `INSPECTED` e `CONJECTURE`
- [Perfil MMR v1](../MMR-PROFILE.md) — Configuração da Merkle Mountain Range (veja também [`spec/mmr-profile-v1.md`](../spec/mmr-profile-v1.md))

## Guias

- [Guia Rápido (Quickstart)](guides/quickstart.md)
- [Desenvolvimento Local](guides/local-development.md)
- [Integração com Pay.sh](guides/pay-sh-integration.md)
- [Primeiros Passos](getting-started.md)

## Arquitetura

- [Visão Geral da Arquitetura](architecture/overview.md)
- [Camada de Proveniência](architecture/provenance-layer.md)
- [Camada de Liquidação](architecture/settlement-layer.md)
- [Estratégia de Mitigação para `sol_blake3`](architecture/sol-blake3-mitigation.md)
- [Extensões de Arquivo](architecture/file-extensions.md)
- [Princípios Fail-Closed](fail-closed-principles.md)

## Decisões de Arquitetura (ADRs)

- [ADR 0001 — Taxonomia de Arquitetura e Prioridades](decisions/0001-architecture-taxonomy.md)
- [ADR 0002 — Framework de Backend: Axum e Clean Architecture](decisions/0002-backend-framework-axum.md)
- [ADR 0003 — Banco de Dados: PostgreSQL e SQLx](decisions/0003-database-postgresql-sqlx.md)
- [ADR 0004 — Identidade e Autorização: SIWS e RBAC](decisions/0004-identity-siws.md)
- [ADR 0005 — Verificação Fail-Closed](decisions/0005-fail-closed-verification.md)
- [ADR-018 — Implementação do Journal Durável](decisions/ADR-018.md)

## Conformidade Regulatória

- [Índice de Conformidade](compliance/README.md)
- [Alinhamento com a Convenção de Berna](compliance/berne-convention.md)
- [C2PA como ISO 22144](compliance/c2pa-iso-22144.md)
- [EU AI Act — Artigo 50(2)](compliance/eu-ai-act-article-50.md)

## Auditoria, Segurança e Referência

- [Auditoria dos Vetores de Referência (Golden Vectors)](AUDIT.md)
- [Matriz de Invariantes (Falsifiers)](falsifiers/invariant-matrix.md)
- [Aviso de Segurança RUSTSEC-2023-0071](security/RUSTSEC-2023-0071.md)
- [Glossário Técnico Unificado](glossary.md)
- [Migração a partir do Git](migration-from-git.md)
- [Papéis e Responsabilidades](roles-and-responsibilities.md)
