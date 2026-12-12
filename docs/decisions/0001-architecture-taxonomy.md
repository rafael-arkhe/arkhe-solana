# ADR 0001: Taxonomia de Arquitetura e Prioridades

## Status
Aceito

## Contexto
O Arkhe requer uma taxonomia tecnológica clara para evitar superengenharia e priorizar auditabilidade e segurança desde o início. A arquitetura deve alinhar-se a um modelo blockchain híbrido (Solana para liquidação, Ethereum para liquidez) e suportar nossos requisitos centrais de MVP na devnet.

## Decisão
Adotamos a seguinte taxonomia atualizada, que prioriza ferramentas e práticas recomendadas para 2026, com foco em segurança fail-closed e testes claros (falsifiers).

### Núcleo (Core)
*   **Domínio e Lógica de Negócio:** Crates Rust (`arkhe-core`, `arkhe-royalty-verify`). Separar lógica pura em crates independentes, testáveis sem I/O.
*   **API Gateway:** Axum 0.8 como gateway único. Usar `tower` para middlewares (`TraceLayer`, `CompressionLayer`, `TimeoutLayer`).
*   **Camada de Serviço:** Módulos `app/` do backend em Rust. Clean Architecture (separação entre `domain`, `app` e `infra`).
*   **Arquitetura Orientada a Eventos:** Eventos on-chain do `WormGraph` + Yellowstone gRPC (com Yellowstone Vixen para pipelines modulares).
*   **Tarefas em Segundo Plano:** `tokio::spawn` para tarefas leves; `apalis` ou `tokio-cron-scheduler` para tarefas duráveis (indexador, reconciliação, relatórios do EU AI Act).

### APIs
*   **REST:** API principal do backend (Axum) com `utoipa` para OpenAPI 3.1.
*   **GraphQL:** Não necessário (domínio orientado a recursos).
*   **gRPC:** Comunicação interna (indexador ↔ API) — postergado até que existam múltiplos serviços.
*   **WebSockets:** Painel em tempo real via `axum::extract::ws` — postergado.
*   **Versionamento de API:** `/v1/` adotado desde o início para evitar mudanças incompatíveis.

### Identidade
*   **Autenticação:** Baseada em carteira usando Sign-In With Solana (SIWS). Sem senhas.
*   **Autorização:** Carteira + papéis (RBAC: `creator`, `auditor`, `admin`).
*   **RBAC / ABAC:** RBAC simples agora. ABAC (via `oso` ou `casbin-rs`) posteriormente para conformidade.
*   **OAuth2 / OIDC:** SSO (Enter AI, escritórios) via `openidconnect-rs` — postergado.
*   **Identidade Serviço-a-Serviço:** mTLS (indexador ↔ API) via `rustls` — postergado.

### Dados
*   **PostgreSQL:** Esquema com `works`, `royalty_events`, `wormgraph_leaves`. SQLx para consultas verificadas em tempo de compilação. Dimensionamento do pool: ~2–4× núcleos de CPU.
*   **NoSQL:** Não necessário (PostgreSQL JSONB é suficiente).
*   **Redis:** Cache para provas MMR, limitação de taxa e sessões — postergado.
*   **Réplicas de Leitura e Particionamento de Dados:** Postergado. (Futuro: TimescaleDB para `wormgraph_events`).

### Mensageria
*   **Kafka:** Excessivo para o escopo atual.
*   **RabbitMQ:** Alternativa mais leve via `lapin` — postergado.
*   **Streaming de Eventos:** Yellowstone gRPC.
*   **Filas:** `apalis` ou `tokio::mpsc` para tarefas internas.
*   **Filas de Mensagens Mortas (Dead Letter Queues):** Para eventos de indexação com falha — postergado.

### Segurança
*   **Gerenciamento de Segredos:** Doppler, Infisical ou Vault. Sem `.env` em produção. Usar a crate `secrecy`.
*   **Criptografia:** TLS 1.3 (`rustls`); chaves HSM (`yubihsm-rs`).
*   **Limitação de Taxa (Rate Limiting):** `tower-governor` por IP e por carteira.
*   **WAF:** Cloudflare — postergado até haver tráfego público.
*   **Registro de Auditoria (Audit Logging):** Tabela `audit_log` + exportação para SIEM. **Fail-closed**: bloqueia a operação se o registro falhar.

### Confiabilidade
*   **Retentativas e Timeouts:** `tower::retry` + timeouts explícitos. Retentativas apenas para operações idempotentes.
*   **Circuit Breakers:** Para RPCs. **Fail-closed**: se o RPC falhar, retornar erro, nunca `Verified`.
*   **Idempotência:** Chave composta por `record_hash` + `tx_signature`.
*   **Verificações de Saúde (Health Checks):** `/health` e `/ready`.

### Observabilidade
*   **Logging Centralizado:** `tracing` + Loki/Grafana Cloud (OpenTelemetry).
*   **Métricas:** Prometheus (`metrics-rs`) + Grafana (`ro11y` para OTLP).
*   **Rastreamento Distribuído / Alertas:** Postergado.

### Infraestrutura e DevOps
*   **Infraestrutura:** Docker para desenvolvimento; Railway/Fly.io + Vercel para MVP. K8s/Terraform postergados.
*   **CI/CD:** GitHub Actions (`cargo test`, `clippy`, `anchor build`, `npm test`).
*   **Testes Automatizados:** Testes de invariantes + integração com `solana-test-validator`. **Falsifiers são obrigatórios**.
*   **Varredura de Segurança:** `cargo-audit`, `cargo-deny`, Dependabot no CI com `--locked`.

### Desempenho e Escalabilidade
*   **CDN:** Vercel Edge para frontend/WASM.
*   **Otimização de Banco de Dados:** Índices em `record_hash`, `work_id`. SQLx.
*   **Processamento Assíncrono:** Tokio + `apalis`.
*   **Estratégia de Failover:** RPC primário + fallback (Helius → QuickNode → Triton).

## Consequências
*   Comprometemo-nos com uma stack simples e altamente auditável, evitando superengenharia.
*   Todo componente adicionado deve possuir um falsifier claro. Se não houver um teste provando que ele falha quando deve falhar, ele não vai para produção.
