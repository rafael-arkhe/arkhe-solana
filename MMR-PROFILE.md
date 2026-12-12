# Perfil MMR do Arkhe v1

Este documento especifica a configuração exata de perfil para a Merkle Mountain Range (MMR) utilizada no projeto Arkhe.

## Configuração do Perfil

1. **Separação de Domínio**:
   O algoritmo de hashing utiliza estritamente **BLAKE3**. A separação de domínio é aplicada por meio dos seguintes prefixos de byte antes do hashing:
   - `0x00`: Nó folha (leaf node)
   - `0x01`: Nó interno (internal node)
   - `0x02`: Raiz (root)
   - `0x03`: Agregação de picos (bagging)

2. **Ordenação de Picos**:
   Os picos são ordenados com base em sua posição na estrutura da árvore (lógica padrão de mountain range).

3. **Direção do Bagging**:
   **Da direita para a esquerda (Right-to-Left)**. Ao agregar os picos para calcular a raiz final, a operação processa os picos do mais à direita (menor) para o mais à esquerda (maior).

4. **Inicialização do Acumulador (`acc init`)**:
   É imposto bagging incondicional. O processo de bagging sempre inclui o tamanho total da MMR (número de folhas) serializado como inteiro big-endian de 8 bytes como prefixo, mesmo quando há apenas um único pico.

5. **Representação de Árvore Vazia**:
   A raiz de uma MMR vazia (0 folhas) é explicitamente definida, garantindo validação determinística de estados vazios.

6. **Formato de Prova de Inclusão**:
   Especifica o formato portável para provar a inclusão de uma folha em uma raiz MMR específica, verificável offline em tempo O(log n).

7. **Formato de Prova de Consistência**:
   Especifica o formato para provas append-only, demonstrando que um novo estado MMR é uma extensão válida de um estado anterior.
