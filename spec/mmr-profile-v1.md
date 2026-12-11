# Perfil MMR Arkhe v1

Este documento define o padrão para geração e verificação de Merkle Mountain Range (MMR) no ecossistema Arkhe.

## Parâmetros do Perfil

| Parâmetro | Valor | Justificativa |
| :--- | :--- | :--- |
| **Separação de Domínio** | `LeafHash = BLAKE3(0x00 \|\| leaf)`<br>`NodeHash = BLAKE3(0x01 \|\| left \|\| right)` | Alinhado à RFC 6962; convenção forte e amplamente utilizada. |
| **Ordem de Empacotamento (Bagging)** | **Direita para a esquerda** | Convenção comum (por exemplo, Grin, `ckb-merkle-mountain-range`). |
| **Prefixo de Tamanho** | **Incluir o tamanho total da MMR no hash de bagging:** `H(size \|\| peak_i \|\| acc)` | Evita ataques de confusão entre tamanhos distintos, como visto na convenção Grin. O tamanho é serializado como um inteiro sem sinal big-endian de 8 bytes e o separador de domínio é `0x02`. Assim, o hash é `BLAKE3(0x02 \|\| size_u64_be \|\| peak_i \|\| acc)`. |
| **Convenção de Índice** | **Folha 0 é a mais à esquerda** | Alinha-se à intuição append-only (adicionar à direita). |

## ProfileRef

O perfil é identificado de forma única pelo seguinte identificador e digest (que podem ser derivados do conteúdo ou tratados como referência estável):

- **ProfileRef**: `arkhe:mmr-profile:v1`
- **Digest (SHA-256 dos parâmetros)**: 8f63b7e6fcf46e14f041a2498c2c39eb330ce0d04c3c69dd2a14b957b05a3ae2

## Regras de Hashing e Bagging

1. **Nós folha:** `BLAKE3(0x00 || leaf_data)`
2. **Nós internos:** `BLAKE3(0x01 || left_hash || right_hash)`
3. **Bagging:** Seja `peaks` a lista de hashes de picos ordenados da esquerda para a direita (da maior para a menor altura).
   - Se `peaks` estiver vazia, a raiz é `BLAKE3("")`.
   - Caso contrário, `acc = peaks[-1]`.
   - Para `i` de `len(peaks) - 2` até `0`:
     `acc = BLAKE3(0x02 || size_u64_be || peaks[i] || acc)`
   - O `acc` final é o hash raiz.
