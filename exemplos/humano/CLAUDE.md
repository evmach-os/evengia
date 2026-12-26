# Humano anda — projeto Evengia

Critério de pronto da v1.0: "um humano importado do MPFB com músculos do OpenSim, andando por
controlador treinado". O corpo do `humano` junta `assets/humano.mhm` (personagem do MPFB: altura,
massa, proporções e carne) e `assets/humano_corpo.osim` (esqueleto e 14 músculos de Thelen do
OpenSim) pela definição `{"osim": ..., "mhm": ...}`; o controlador é a política treinada
`politicas/humano.onnx` (`ia:politicas/humano.onnx`). O `humano_mpfb` ao lado é o mesmo
personagem gerado só pelo `.mhm`, em pé pelo equilíbrio. Ver `README.md` para treinar.

**Estágio alpha; critério pendente**: o treino de locomoção foi adiado — a política atual dá
alguns passos e cai. Situação e como retomar: `docs/IA-LOCOMOCAO.md` do repositório da engine.

Blender, MPFB e OpenSim não são necessários para abrir: os arquivos importados já estão em
`assets/` (a engine importa e guarda o resultado no cache).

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
`cargo run -p exemplos-verif --release --example verificar_projetos -- humano`
(valida tudo e roda a cena sem janela, conferindo que o corpo tem os músculos do OpenSim e medindo quanto anda pela política antes de tombar; hoje essa conferência falha, 0,7 m de 1 m: locomoção em alpha).
