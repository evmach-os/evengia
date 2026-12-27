# Vale das Eras — projeto Evengia

Critério de pronto da v1.0: "um mundo acelerado por 100 anos simulados, aberto em três pontos
da linha do tempo". A cena `cenas/vale_das_eras.scene.ron` é um vale de 128 × 128 m com terreno
gerado, lago, árvores, uma vila (prefabs `casa` e `acampamento`), aldeões (espécie `aldeao`),
cervos e lebres, e chuva levada pelo vento. O terreiro da vila é de `terra_batida`, material e regras deste
projeto. A roupa dos aldeões (`aparencia`) é só desenho: o corpo simulado é o mesmo com ou sem ela.

Para acelerar: no editor (linha do tempo → eras), pela ferramenta MCP de eras, pelo `evengia eras`
ou pela API (`Engine::fast_forward(anos, Some("nome"))`). Cada era gravada vai para
`.evengia/eras/` (snapshot completo + `timeline.ron`) e pode ser reaberta.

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
`cargo run -p exemplos-verif --release --example verificar_projetos -- eras`
(valida tudo e roda a cena sem janela, conferindo que o mundo avança 100 anos, grava as eras dos anos 0, 50 e 100 e reabre cada uma).
