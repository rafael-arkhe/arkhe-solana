# Auditoria dos Vetores de Referência (Golden Vectors)

Os vetores de referência foram auditados e atualizados para refletir o tratamento correto de canonicalização CBOR, padrões C2PA e convenções específicas de MMR do Arkhe.

## Canonicalização GGUF
- `GGUF-CANON-001` está marcado como `READY`.
- A canonicalização GGUF foi atualizada para usar o modo canônico CBOR (CDE), garantindo ordenação lexicográfica por byte das chaves e larguras mínimas de inteiros.

## C2PA
- `C2PA-001` está marcado como `READY`.
- `C2PA-NEG-001` está marcado como `READY`.
- Os vetores C2PA foram atualizados para usar campos válidos de `claim-map-v2`, incluindo `instanceID`, `signature`, `created_assertions` e `claim_generator_info`. O campo `alg` agora especifica corretamente um algoritmo de hash (`sha256`), e um caso de teste negativo foi adicionado para verificar o tratamento de erros em declarações incorretas.

## BLAKE3
- `BLAKE3-001` e `BLAKE3-002` estão marcados como `READY`.
- Confirmado que os vetores de string vazia e `'abc'` correspondem aos vetores de teste oficiais do BLAKE3.

## MMR
- Os vetores MMR `MMR-001`, `MMR-003`, `MMR-004`, `MMR-005` e `MMR-007` estão marcados como `READY`.
- O `MMRProfile` foi congelado para definir comportamentos específicos para hashes de nós, bagging de picos e convenções de índice (`spec/mmr-profile-v1.md`). Com esse padrão congelado, podemos testar com segurança diversos comprimentos de MMR sem ambiguidade.
