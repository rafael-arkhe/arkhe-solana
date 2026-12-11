# Integração com Pay.sh

O Arkhe integra o Pay.sh para viabilizar pagamentos programáticos. Os agentes acionam o serviço `arkhe-royalty-verify`, que chama a API do Pay.sh e divide microtransações entre as carteiras de royalties correspondentes usando os cabeçalhos `x402`. Esses cabeçalhos viabilizam pagamentos HTTP máquina-a-máquina padronizados, permitindo distribuição contínua e automatizada de royalties com base na verificação on-chain de provas de inclusão.
