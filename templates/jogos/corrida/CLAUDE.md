# Volta Rápida: modelo de jogo de corrida (Evengia)

Corrida 3D contra três rivais em duas pistas. A primeira se vence no pódio; a segunda, com um atoleiro
de lama em partículas, só em primeiro. **Antes de mudar qualquer coisa, leia `ROTEIRO.md`**: mapa dos
arquivos, receitas e armadilhas.

- Traçado, largada, pontos de volta, medidas dos carros e rivais ficam em `ferramentas/pistas.py`. Rode
  `python ferramentas/gerar_pistas.py` depois de mudar; nunca edite à mão entre `// <gerado:...>` e
  `// </gerado:...>` nas cenas.
- Regras (sons, vitória, derrota, música) ficam na seção `game` de cada `cenas/pista*.scene.ron`.
- Carro: frente em **-Z**, origem no chão, direita em +X.
- Ids sem acento e sem `/`. RON padrão: `Modelo((...))`, `Camera((...))`, `Some((...))`.
- Textos e comentários em português do Brasil. Unidades SI; ângulos em graus só em câmeras e no volante.
- Tudo é gerado por código ou feito de formas da engine: não baixe assets.
- Valide com `evengia validate`, e rode as partidas de `testes/` depois de mexer em pista ou carro.
