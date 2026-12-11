# ADR 0003: Banco de Dados - PostgreSQL e SQLx

## Status
Aceito

## Contexto
O Arkhe precisa de um armazenamento de dados robusto e transacional para gerenciar entidades relacionais como `works`, `royalty_events`, `wormgraph_leaves` e logs de auditoria. Precisamos de tipagem forte e verificação em tempo de compilação para evitar erros SQL em tempo de execução.

## Decisão
Utilizaremos o **PostgreSQL** como nosso banco de dados principal e o **SQLx** como nossa camada de conectividade de banco de dados em Rust.

*   **PostgreSQL:** Fornece fortes garantias ACID e trata dados semiestruturados via JSONB, eliminando a necessidade de um banco NoSQL separado.
*   **SQLx:** Usaremos o SQLx para consultas SQL verificadas em tempo de compilação. Isso se alinha ao nosso foco em segurança e auditabilidade.
*   **Pool de Conexões:** Configuraremos o tamanho do pool de conexões adequadamente (por exemplo, `max_connections` ≈ 2-4× núcleos de CPU) para desempenho ideal.
*   **Otimização:** Campos críticos como `record_hash` e `work_id` devem ser indexados desde o início.

## Consequências
*   A verificação de consultas SQL em tempo de compilação reduz bugs em produção.
*   Contamos com uma única tecnologia de banco de dados comprovada, mantendo as operações simples para o MVP.
*   Réplicas de leitura, particionamento (por exemplo, TimescaleDB) e cache (Redis) ficam adiados até que requisitos específicos de escala ou latência os exijam.
