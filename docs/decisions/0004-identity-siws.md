# ADR 0004: Identidade e Autorização - SIWS e RBAC

## Status
Aceito

## Contexto
O Arkhe interage intensamente com primitivas de blockchain (Solana) e usuários Web3. A autenticação tradicional baseada em senhas introduz atrito desnecessário e vetores adicionais de segurança. Precisamos de uma forma segura e padronizada para que usuários (criadores, auditores, administradores) autentiquem-se e autorizem ações.

## Decisão
Adotaremos **Sign-In With Solana (SIWS)** como nosso mecanismo principal de autenticação e implementaremos um **Controle de Acesso Baseado em Papéis (RBAC)** simples para autorização.

*   **Autenticação:** SIWS é o padrão para dApps. Ele permite que usuários se autentiquem assinando uma mensagem padronizada com sua carteira Solana. Senhas não serão utilizadas.
*   **Autorização:** Será implementado um modelo RBAC simples, atribuindo papéis como `creator`, `auditor` e `admin` às carteiras autenticadas.
*   **Limitação de Taxa (Rate Limiting):** A autenticação e o acesso à API serão protegidos por limitação de taxa baseada em IP e carteira usando `tower-governor`.

## Consequências
*   Autenticação sem atrito para usuários nativos de Web3.
*   Eliminação do gerenciamento de senhas e de vulnerabilidades correlatas.
*   Autorização mais complexa (ABAC para conformidade) e SSO tradicional (OAuth2/OIDC) ficam explicitamente postergados para fases posteriores.
