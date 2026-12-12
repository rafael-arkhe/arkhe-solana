# ADR 0003: Banco de Dados - PostgreSQL e SQLx

## Status
Aceito

## Contexto
O Arkhe precisa de um armazenamento transacional robusto para gerenciar entidades relacionais como `works`, `royalty_events`, `wormgraph_leaves` e logs de auditoria. Precisamos de tipagem forte e verificação em tempo de compilação para prevenir erros SQL em tempo de execução.

## Decisão
Utilizaremos **PostgreSQL** como nosso banco de dados principal e **SQLx** como nossa camada de conectividade em Rust.

*   **PostgreSQL:** Oferece fortes garantias ACID e lida com dados não estruturados via JSONB, eliminando a necessidade de um banco de dados NoSQL separado.
*   **SQLx:** Usaremos SQLx para consultas SQL verificadas em tempo de compilação, alinhado ao nosso foco em segurança e auditabilidade.
*   **Pool de Conexões:** Configuraremos o tamanho do pool de conexões adequadamente (por exemplo, `max_connections` ≈ 2–4× núcleos de CPU) para desempenho ideal.
*   **Otimização:** Campos críticos como `record_hash` e `work_id` devem ser indexados desde o início.

## Consequências
*   A verificação em tempo de compilação de consultas SQL reduz bugs em produção.
*   Apoiamo-nos em uma única tecnologia de banco de dados comprovada, mantendo as operações simples para o MVP.
*   Réplicas de leitura, particionamento (por exemplo, TimescaleDB) e cache (Redis) ficam postergados até que requisitos específicos de escala ou latência os exijam.
