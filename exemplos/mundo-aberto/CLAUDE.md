# Mundo aberto (16 km²) — projeto Evengia

Mundo de 4 × 4 km gerado pelo gerador de mundo da engine (relevo por regiões de 500 m, rios,
lagos, estradas, vilas e cidades com prefabs, vegetação e rochas) e salvo como cena autoral
(`cenas/mundo.scene.ron`, editável no compositor: as entidades geradas têm as etiquetas `gerado`,
`regiao:r_x_z` e `hash:` para regenerar uma região preservando edições à mão). Por cima, à mão:
o viajante (jogador, foco dos níveis de detalhe), aldeões nas praças (personagens
híbridos) e a rotina deles pela hora do dia (`inimigos` só com patrulha e `ciclo`), com o relógio do mundo a 600×, e um objetivo de viagem (levar a carta até
o assentamento mais distante; vitória ao chegar, derrota depois de 30 min de jogo).

A cena é gerada por `cargo run -p exemplos-verif --release --example gerar_mundo_aberto` (no
repositório da engine); também dá para gerar outra com `evengia mundo`. Os prefabs usados pelo
gerador estão em `prefabs/`.

A mata (`mata`) é uma entidade só, por semente e densidade; quem entra na cena com uma etiqueta de `evitar`
(`estrada`, `rio`, `prefab:casa`...) abre espaço nela sozinho.

## Servidor MCP

O `.mcp.json` registra o servidor `evengia` (comando `evengia-mcp --projeto .`, transporte stdio).
Ele conversa com o editor aberto ou abre a engine sem janela. Use as ferramentas do servidor para
ler e mudar a cena, rodar a simulação, tirar screenshots e validar; toda mudança feita pelo MCP
entra no desfazer do editor com o autor `claude`.

## Regras para editar este projeto

- Cenas são texto RON (`*.scene.ron`): edite e valide. Ids de entidade são únicos e sem `/`.
- Unidades SI (metros, quilogramas, segundos, °C); Y para cima; ângulos em graus só em câmeras.
- Todos os caminhos são relativos a esta pasta; nada fora dela. Não mexa em `.evengia/`
  (caches, snapshots, eras e regiões em disco são reconstruídos pela engine).
- Sorteios da simulação vêm do `seed` da cena: mudar o seed muda o resultado, de forma
  reproduzível.
- Os níveis de detalhe (tamanho das regiões, raios ativo/reduzido/disco, orçamento de trocas por
  passo) ficam em `configuracoes.lod` do `projeto.evengia.ron`. Cada casa tem uns 22 mil
  partículas: aumentar o raio ativo põe casas na física completa e o passo fica bem mais caro.

## Validação

```
evengia validar
```

ou, no repositório da engine,
`cargo run -p exemplos-verif --release --example verificar_projetos -- mundo-aberto`
(valida tudo e roda a cena sem janela, conferindo que as construções perto do viajante ficam de pé, os níveis de detalhe, o streaming de regiões num trecho da viagem, a população agregada e a rotina dos aldeões).
