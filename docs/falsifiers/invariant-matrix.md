# Matriz de Invariantes

> **Nota sobre status das crates:** os 5 membros ativos compilados no workspace raiz (`Cargo.toml`) são `arkhe-core`, `arkhe-provenance-mcp`, `arkhe-attestation`, `arkhe-finance` e `arkhe-boot`. Na matriz abaixo, `arkhe-c2pa-bridge` é uma crate isolada (`standalone`), e as demais 5 crates (`arkhe-watermark-llm`, `arkhe-provenance-llm`, `arkhe-royalty-verify`, `arkhe-eu-ai-act` e `arkhe-light-shed-detect`) são componentes planejados (`planned`), ainda não implementados. Consulte [`docs/ROADMAP_COMPONENTS.md`](../ROADMAP_COMPONENTS.md) para o registro completo.

| ID | Declaração | Falsificador | Crate | Status |
| --- | --- | --- | --- | --- |
| INV-C2PA-01 | Manifesto C2PA verificado é ancorado no `WormGraph` | Manifesto válido não ancorado | `arkhe-c2pa-bridge` | `standalone` |
| INV-C2PA-02 | Manifesto com assinatura inválida retorna `Failed` | Assinatura inválida retorna `Nonexistent` | `arkhe-c2pa-bridge` | `standalone` |
| INV-C2PA-03 | `record_hash` compromete `c2pa.hash.data` | Divergência de hash | `arkhe-c2pa-bridge` | `standalone` |
| INV-WM-01 | Marca d'água ativa é detectável com a chave correta | Texto com marca d'água não detectado | `arkhe-watermark-llm` | `planned` |
| INV-WM-02 | Marca d'água NÃO é detectável com chave incorreta | Detecção com chave incorreta | `arkhe-watermark-llm` | `planned` |
| INV-WM-03 | Marca d'água não degrada a qualidade além do limiar | Qualidade degradada | `arkhe-watermark-llm` | `planned` |
| INV-PROV-01 | Toda inferência produz envelope com hashes | Inferência sem envelope | `arkhe-provenance-llm` | `planned` |
| INV-PROV-02 | Envelope é canônico (RFC 8785) | Dois envelopes idênticos com hashes diferentes | `arkhe-provenance-llm` | `planned` |
| INV-PROV-03 | Envelope é verificável por replay | Hash não reproduzível | `arkhe-provenance-llm` | `planned` |
| INV-ROYALTY-01 | Royalty só é pago se a obra estiver no `WormGraph` | Pagamento sem inclusão | `arkhe-royalty-verify` | `planned` |
| INV-ROYALTY-02 | Prova de inclusão é verificada on-chain ou off-chain | Prova inválida aceita | `arkhe-royalty-verify` | `planned` |
| INV-ROYALTY-03 | Pagamento é atômico | Pagamento parcial | `arkhe-royalty-verify` | `planned` |
| INV-AIACT-01 | Saída de IA possui marca legível por máquina | Saída sem marca declarada em conformidade | `arkhe-eu-ai-act` | `planned` |
| INV-AIACT-02 | Marca é detectável programaticamente | Marca não detectável | `arkhe-eu-ai-act` | `planned` |
| INV-AIACT-03 | Relatório de conformidade é ancorado no `WormGraph` | Relatório não ancorado | `arkhe-eu-ai-act` | `planned` |
| INV-LS-01 | Imagem com Glaze/Nightshade é classificada como `Protected` | Imagem protegida classificada como `Bypassed` | `arkhe-light-shed-detect` | `planned` |
| INV-LS-02 | Imagem com LightShed é classificada como `Bypassed` | Imagem contornada classificada como `Protected` | `arkhe-light-shed-detect` | `planned` |
| INV-LS-03 | Classificação é determinística | Classificação inconsistente | `arkhe-light-shed-detect` | `planned` |
