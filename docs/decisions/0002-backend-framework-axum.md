# ADR 0002: Framework de Backend - Axum e Clean Architecture

## Status
Aceito

## Contexto
O Arkhe requer um API gateway HTTP confiável, performático e com segurança de tipos para seu backend em Rust. O framework precisa suportar arquitetura modular, middlewares robustos e integração fácil com ferramentas padrão de especificação de API.

## Decisão
Utilizaremos **Axum 0.8** como nosso framework principal de API gateway.

*   **Framework:** O Axum é maduro, altamente performático e profundamente integrado ao ecossistema `tokio`.
*   **Arquitetura:** Adotamos padrões de **Clean Architecture**, separando logicamente nosso código nos módulos `domain`, `app` (camada de serviço) e `infra` (infraestrutura) para garantir alta testabilidade e isolamento de dependências.
*   **Middleware:** Aproveitaremos o ecossistema `tower` para middlewares como `TraceLayer`, `CompressionLayer` e `TimeoutLayer`.
*   **Padrão de API:** Exporemos uma API REST. Usaremos `utoipa` para gerar automaticamente documentação **OpenAPI 3.1** a partir das rotas do Axum.
*   **Versionamento:** Todos os endpoints da API serão versionados desde o início (por exemplo, `/v1/`) para evitar mudanças incompatíveis no futuro.

## Consequências
*   Forte segurança de tipos e desempenho provenientes do ecossistema Rust.
*   Geração facilitada de documentação padronizada de API (OpenAPI 3.1).
*   Separação de responsabilidades imposta pela Clean Architecture, permitindo testar lógica pura (`domain`) sem dependências de I/O.
