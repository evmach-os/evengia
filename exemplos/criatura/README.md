# Criatura na lama (entrega da Fase 2)

"A criatura aprendendo a andar em terreno que vira lama com chuva." Uma nuvem parada chove forte
sobre um canteiro de terra solta já úmida; acima de 40% de umidade a terra vira lama (regra
`terra_vira_lama` da biblioteca de transições) e duas criaturas de quatro patas andam por cima:

| Entidade | Controlador | O que é |
| --- | --- | --- |
| `criatura` | `ia:politicas/criatura.onnx` | política treinada por neuroevolução (rede de 32 neurônios que modula o padrão de marcha das quatro pernas a partir dos sensores do corpo) |
| `criatura_manual` | `marcha:auto:1.0` | o controlador de marcha feito à mão, para comparar |

Arquivos: `cenas/criatura_lama.scene.ron` (a cena), `politicas/criatura.onnx` (a política, com a
configuração do agente nos metadados ONNX `evengia.corpo`).

> **Corpo simulado, não personagem de jogo.** As duas criaturas são corpos de partículas com ossos,
> ligamentos e músculos: andam porque os músculos puxam, sem animação tocada. Isso é caro (16 subpassos)
> e o andar é irregular. Para um jogo, use personagem híbrido, como em `fase-3d` e nos modelos de
> `templates/jogos/`.

> **Estágio alpha.** O treino de locomoção foi adiado: a política atual anda pouco (0,6 m em
> 15 s na verificação da versão 1, contra 0,1 m da marcha feita à mão; na versão 2, a medir na fase 11). A cena roda com o controlador
> disponível (`politicas/criatura.onnx`); para retomar o treino, veja abaixo e
> [docs/IA-LOCOMOCAO.md](../../docs/IA-LOCOMOCAO.md).

## Rodar

A política só anda se a extensão de políticas do crate `agents` (`agents::politicas::PolicyExtension`)
estiver no mundo: ela descobre as entidades com controlador `ia:<arquivo.onnx>`, lê os sensores a
cada passo, roda a rede (CPU, ou GPU em lote com muitos corpos) e escreve as excitações dos
músculos. Sem ela, o corpo fica no controle externo (em pé, pelo equilíbrio, esperando
excitações).

- **Sem janela, com a política** (valida o projeto, roda 15 s simulados e compara as duas criaturas):

  ```
  cargo run -p exemplos-verif --release --example verificar_projetos -- criatura
  ```

- **Editor / runtime / `evengia`**: `evengia-editor --projeto exemplos/criatura`,
  `evengia-runtime --projeto exemplos/criatura`, `evengia rodar --projeto exemplos/criatura`,
  `evengia servidor` e o `evengia-mcp` em modo headless instalam a `PolicyExtension`: a criatura
  da política anda (o log mostra `políticas ONNX: 'politicas/criatura.onnx' → criatura`).

## Retomar o treino

A política vem do exemplo `fase2_criatura` do crate `agents` (neuroevolução nativa, mundos em
paralelo, um por núcleo):

```
cargo run -p agents --release --example fase2_criatura -- 40 cpg 6 20
```

Argumentos: gerações (40), modo de ação (`cpg` = modulação do padrão de marcha; `musculos` =
excitação direta de cada músculo), segundos por episódio de treino (6) e segundos da avaliação
final (20). `--retomar` continua de um checkpoint; `--so-avaliar` só avalia a política gravada.

A saída vai para `<pasta de build do cargo>/politicas/` (com `CARGO_TARGET_DIR=target/a-ai`,
`target/a-ai/politicas/`): `criatura.onnx`, o checkpoint do treino em JSON e o replay da melhor
criatura (`criatura_melhor.evreplay`). Copie o `criatura.onnx` novo para `politicas/` deste
projeto e rode a verificação de novo.

O treino usa o mesmo corpo desta cena (`Critter`, 0,5 m, 10 kg, quatro pernas, seed 3, carne com
espaçamento 0,08 m). Mudar o corpo na cena exige treinar de novo: o tamanho da observação e da ação
da rede depende dos sensores e músculos do corpo.

Também dá para treinar em Python pelo ambiente Gym `evengia_gym` (crate `agents-py`); ver docs/IA.md.
