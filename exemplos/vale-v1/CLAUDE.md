# Vale do critério v1.0 — projeto Evengia

Cena do critério de pronto da v1.0: "uma cena 3D com terreno, árvores, rio, chuva, vento e fogo
interagindo sem nada programado caso a caso". A cena `cenas/vale.scene.ron` não tem seção de
jogo: só terreno (mapa de alturas com o canal do rio e dois terraços), materiais (capim seco,
árvores, terra solta), e fontes e condições de clima — nascente, nuvem de tempestade parada na
metade leste, vento predominante de oeste com rajadas, rajada regional e um ponto de ignição no
capim aos 3 s. As árvores têm a etiqueta `no_chao` (a altura da transformação é a folga sobre o
chão, por isso `y = 0`) e umidade de tecido vivo (`"umidade": 0.6`). O fogo, a fumaça levada pelo vento, a chuva que apaga e encharca, o rio que corre
e a lama saem da simulação e das regras de transição da biblioteca de materiais.

Para ver de perto: câmera `cam_fogo` (fixa olhando o carvalho do norte), `cam_orbita` (órbita) e
`cam_vale` (vista geral). No editor, as visualizações de depuração de temperatura, umidade e
vento mostram o que está acontecendo.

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

## Validação

```
evengia validar
```

ou, no repositório da engine,
`cargo run -p exemplos-verif --release --example verificar_projetos -- vale-v1`
(valida tudo e roda a cena sem janela, conferindo que o fogo acende e avança com o vento, a fumaça vai para leste, a chuva molha a metade leste, o rio corre e a terra vira lama).
