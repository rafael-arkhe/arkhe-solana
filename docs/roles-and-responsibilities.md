# Papéis e Responsabilidades

O controle de acesso do Arkhe adota um modelo RBAC simples associado a carteiras autenticadas via Sign-In With Solana (SIWS), conforme definido no [ADR 0004 — Identidade e Autorização](decisions/0004-identity-siws.md):

- **`creator`**: Registra obras, manifestos C2PA e metadados de proveniência para liquidação de royalties.
- **`auditor`**: Consulta provas de inclusão no `WormGraph`, relatórios de conformidade do EU AI Act e trilhas de auditoria.
- **`admin`**: Gerencia parâmetros operacionais e governança do ambiente, sujeito aos controles fail-closed e ao registro obrigatório em `audit_log`.
