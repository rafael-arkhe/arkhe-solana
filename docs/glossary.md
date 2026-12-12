# Glossário Técnico Unificado — Ecossistema Arkhe

Este glossário define a terminologia canônica adotada na documentação em português brasileiro (`pt-BR`) dos repositórios Arkhe (`arkhe-solana`, `arkhe-chain`, `arkhe`, `arkhe-os` e `quadratic-agi`), estabelecendo quais termos devem ser traduzidos e quais identificadores, protocolos e padrões devem permanecer em sua forma original.

## Termos Traduzidos para `pt-BR`

| Termo Original (EN) | Termo Canônico (`pt-BR`) | Observações de Uso |
| :--- | :--- | :--- |
| Settlement Layer | Camada de liquidação | Camada responsável pela execução e liquidação financeira on-chain (Solana). |
| Provenance Layer | Camada de proveniência | Camada off-chain agnóstica de blockchain para metadados e provas de origem. |
| Inclusion Proof | Prova de inclusão | Prova criptográfica verificável em O(log n) de que uma folha pertence a uma raiz MMR. |
| Consistency Proof | Prova de consistência | Prova append-only de que um novo estado MMR estende validamente um estado anterior. |
| Admission | Admissão | Processo de validação e aceitação de transações, blocos ou artefatos no protocolo. |
| Attestation | Atestação / Atestado | Declaração assinada criptograficamente sobre estado, identidade ou conformidade. |
| Domain Separation | Separação de domínio | Uso de prefixos de byte ou strings de contexto para isolar cálculos de hash/assinatura. |
| Compliance Report | Relatório de conformidade | Artefato auditável que comprova aderência a requisitos regulatórios (ex.: EU AI Act). |
| Watermark | Marca d'água | Sinalização embutida no conteúdo (ex.: SynthID-Text) para indicar origem artificial. |
| Durable Journal | Journal durável | Registro persistente e recuperável após reinicializações (ex.: SQLite em modo WAL). |
| Maturity Criteria | Critérios de maturidade | Classificação de estágio de validação (`THEOREM`, `LEMMA`, `INSPECTED`, `CONJECTURE`). |
| Tamper-evident | Com evidência de adulteração | Propriedade pela qual qualquer modificação não autorizada é detectável criptograficamente. |
| Consensus | Consenso | Protocolo de acordo entre validadores sobre ordem e finalização de blocos/estados. |
| Finality | Finalidade / Finalização | Garantia de irreversibilidade de um bloco ou liquidação confirmada. |
| Synchronization | Sincronização | Processo de atualização de estado entre nós da rede. |

## Termos Mantidos no Original (Não Traduzir)

| Termo / Identificador | Categoria | Justificativa |
| :--- | :--- | :--- |
| `WormGraph` | Componente / Protocolo | Nome próprio da estrutura de registro imutável do ecossistema Arkhe. |
| `RecordHash` | Tipo / Campo de protocolo | Identificador canônico de hash de registro ancorado on-chain. |
| `ChainError` | Enum / Código de erro | Nome exato do tipo de erro em Rust e suas variantes (`RoundRegression`, `BadSignatureLength`, etc.). |
| `BLAKE3` | Algoritmo criptográfico | Nome próprio de função de hash criptográfico padronizada. |
| `SHA-256` | Algoritmo criptográfico | Nome próprio de função de hash criptográfico padronizada. |
| `ML-DSA-65` | Algoritmo criptográfico | Padrão pós-quântico de assinatura digital (NIST FIPS 204). |
| `C2PA` | Padrão internacional | Coalition for Content Provenance and Authenticity (ISO 22144). |
| `EU AI Act` | Regulamentação | Nome oficial do regulamento europeu de inteligência artificial. |
| `MMR` / `MMRProfile` | Estrutura / Tipo | Merkle Mountain Range e seu identificador de perfil (`arkhe:mmr-profile:v1`). |
| `SIWS` / `RBAC` / `ABAC` | Padrões de segurança | Sign-In With Solana e modelos de controle de acesso consolidados. |
| `fail-closed` | Paradigma de segurança | Termo técnico consagrado indicando recusa segura diante de falha ou ambiguidade. |
| `falsifier` | Termo de verificação | Teste automatizado que comprova que o sistema rejeita violações de invariantes. |
| `AKG:VERDICT:v1`, `AKG:CHAIN:PRECOMMIT:v4` | Domínios criptográficos | Strings literais de separação de domínio; qualquer alteração invalida hashes e assinaturas. |
| `MUST`, `MUST NOT`, `SHOULD`, `MAY` | Palavras normativas RFC 2119 | Preservam equivalência normativa exata em especificações RFC (com nota explicativa no cabeçalho). |
| Nomes de crates, comandos shell e endpoints | Identificadores de código | Ex.: `arkhe-verify`, `arkhe-eu-ai-act`, `arkhe-c2pa-bridge`, `sol_blake3`, `cargo test`, `anchor build`. |
