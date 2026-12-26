# Segurança

## Como avisar de uma falha

**Não abra uma issue pública.** Use o aviso privado do GitHub: [Security › Report a vulnerability](https://github.com/evmach-os/evengia/security/advisories/new).
Diga a versão, os passos para repetir e o que a falha permite. Nunca envie chaves de API, tokens ou dados de outras pessoas.

Só a versão mais recente da Evengia recebe correções.

## O que mais interessa

- **Scripts C# de um projeto executam código com as suas permissões.** Abra só projetos de quem você confia: isso é do projeto, não uma falha.
- Outro computador ou uma página da web controlando o editor, o jogo aberto ou o servidor MCP sem autorização.
- Ferramenta do servidor MCP gravando fora da pasta do projeto, ou agindo sem a permissão pedida.
- Arquivo de cena, modelo ou save que, só por ser aberto, executa código ou grava fora do projeto.
- Exportação levando para o jogo caminhos, chaves ou arquivos que são só do autor.
