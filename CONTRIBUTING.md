# Contribuindo com o Arkhe

Valorizamos suas contribuições e queremos tornar o processo de colaboração o mais simples e transparente possível.

## Política de Idioma (`pt-BR`)

Todo novo texto de interface, documentação (`README.md`, `docs/**`), comentários públicos e guias operacionais deve ser escrito em **português do Brasil (`pt-BR`)**, seguindo o glossário canônico em [`rafael-arkhe/arkhe/docs/GLOSSARIO-PT-BR.md`](https://github.com/rafael-arkhe/arkhe/blob/main/docs/GLOSSARIO-PT-BR.md):

- Documentos `.html` devem declarar `<html lang="pt-BR">`.
- Termos e arquivos em português europeu (`pt-PT`, como `ficheiro`, `registo`, `artefacto`) são bloqueados fora do baseline `.github/ptbr-hygiene-expected.txt`.
- Termos técnicos preservados em inglês (`SHA-256`, `WASM`, `MMR`, `trust root`, nomes de crates Rust e identificadores de API) permanecem no original conforme o glossário.

## Pull Requests

1. Faça fork do repositório e crie sua branch a partir da branch principal.
2. Se adicionou código testável, inclua os testes correspondentes.
3. Garanta que a suíte de testes passe executando `cargo test`.
4. Garanta que o código esteja formatado executando `cargo fmt`.
5. Execute o verificador de higiene linguística `pt-BR`: `python3 tools/scripts/check_ptbr_hygiene.py`.
6. Envie seu pull request!

## Licença das Contribuições (GNU Affero General Public License v3)

Ao enviar alterações de código, suas contribuições ficam cobertas pela mesma licença AGPLv3 aplicável ao projeto. Entre em contato com os mantenedores caso tenha alguma dúvida.
