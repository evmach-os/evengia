# Criatura na lama — projeto Evengia

Entrega da Fase 2: "a criatura aprendendo a andar em terreno que vira lama com chuva". A cena
`cenas/criatura_lama.scene.ron` tem terreno gerado com solo de terra solta já úmida, uma nuvem
parada chovendo forte e duas criaturas de quatro patas: `criatura`, controlada pela política
treinada `politicas/criatura.onnx` (controlador `ia:politicas/criatura.onnx`), e
`criatura_manual`, com a marcha feita à mão (`marcha:auto:1.0`). Ver `README.md` para treinar de
novo e para rodar com a extensão de políticas.

O corpo da criatura precisa ser o mesmo do treino (o tamanho da observação e da ação da rede
depende dos sensores e músculos): mudar `def` exige treinar de novo.

**Estágio alpha**: o treino de locomoção foi adiado — a política atual anda pouco. Situação e
como retomar: `README.md` e `docs/IA-LOCOMOCAO.md` do repositório da engine.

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
`cargo run -p exemplos-verif --release --example verificar_projetos -- criatura`
(valida tudo e roda a cena sem janela, conferindo que a política controla a criatura e ela anda, e que a chuva faz lama).
