# Posto Avançado — modelo de ação em primeira pessoa

Projeto Evengia autônomo: rifle, pistola, escopeta e granada contra patrulhas que veem, ouvem, usam
cobertura e avisam o grupo; três ondas; um chefe de três fases. **Antes de mudar o jogo, leia
[`ROTEIRO.md`](ROTEIRO.md)**: mapa dos arquivos, receitas e limites.

- Regras são dados em `cenas/*.scene.ron`; C# em `scripts/` só para o que a regra não faz.
- RON padrão, sem extensões. Campo desconhecido é erro. Variante que embrulha estrutura leva
  parênteses duplos: `Modelo((...))`. Ids sem acento e sem `/`.
- Metros e segundos; Y para cima; sem rotação, um personagem olha para -Z.
- Textos e comentários em português do Brasil.
- Caminhos relativos a esta pasta. Não mexa em `.evengia/`.
- O `.mcp.json` registra o servidor `evengia` (`evengia-mcp --projeto .`).
- Ao terminar: `evengia validar`. Mudou número, mapa ou regra? As partidas de `testes/` precisam
  continuar vencendo e perdendo.
