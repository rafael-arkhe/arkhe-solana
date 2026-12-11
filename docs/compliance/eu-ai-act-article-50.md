# EU AI Act - Artigo 50(2)

Idioma: Português (canônico) | [English](../en/compliance/eu-ai-act-article-50.md)

O Artigo 50 do EU AI Act exige que saídas de IA sejam marcadas em formato legível por máquina para indicar origem artificial.

O Arkhe utiliza uma abordagem em camada dupla:
1. Marcas d'água invisíveis e robustas (por exemplo, SynthID-Text), que incorporam as informações de origem diretamente nos dados do conteúdo.
2. Metadados seguros (manifestos C2PA), que fornecem asserções de proveniência verificáveis e evidentes contra adulteração.

O crate `arkhe-eu-ai-act` combina essas técnicas para validar se uma saída atende aos requisitos e gera um Relatório de Conformidade auditável ancorado on-chain, comprovando a aderência a essas regulamentações.
