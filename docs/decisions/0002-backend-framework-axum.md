# ADR 0002: Framework de Backend - Axum e Clean Architecture

## Status
Aceito

## Contexto
O Arkhe exige um API gateway HTTP confiável, performático e com segurança de tipos para seu backend em Rust. O framework deve suportar arquitetura modular, middlewares robustos e integrar-se facilmente a ferramentas padrão de especificação de API.

## Decisão
Utilizaremos o **Axum 0.8** como nosso framework principal de API gateway.

*   **Framework:** O Axum é maduro, altamente performático e profundamente integrado ao ecossistema `tokio`.
*   **Arquitetura:** Adotamos padrões de **Clean Architecture**, separando logicamente o código nos módulos `domain`, `app` (camada de serviço) e `infra` (infraestrutura) para garantir alta testabilidade e isolamento de dependências.
*   **Middleware:** Utilizaremos o ecossistema `tower` para middlewares como `TraceLayer`, `CompressionLayer` e `TimeoutLayer`.
*   **Padrão de API:** Exporemos uma API REST. Usaremos `utoipa` para gerar automaticamente documentação **OpenAPI 3.1** a partir das nossas rotas Axum.
*   **Versionamento:** Todos os endpoints da API serão versionados desde o início (por exemplo, `/v1/`) para evitar quebras futuras de compatibilidade.

## Consequências
*   Forte segurança de tipos e alto desempenho do ecossistema Rust.
*   Geração facilitada de documentação padronizada de API (OpenAPI 3.1).
*   Separação de responsabilidades reforçada pela Clean Architecture, permitindo testar a lógica pura (`domain`) sem dependências de I/O.
