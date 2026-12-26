# Deformação e sujeira de objetos

Objetos amassam e quebram conforme o material, e guardam o que tocou
neles: carro e pessoa sujam na lama e limpam na água, fumaça deixa fuligem. Vale para tudo que é `Modelo`,
sem criar partículas para isso.

## 1. Deformação

- **Dado** (`world::ext::rigidos::superficies::Superficie`): grade de controle no espaço do modelo em repouso,
  com uns 240 nós de lado parecido (6 × 4 × 10 num carro), deslocamento por nó em 16 bits, 1/16384 m por
  unidade. Instância intacta não guarda nem custa nada. A grade faz o amassado largo; o vinco e o risco saem no
  shader, de `vinco` e `direcao` da célula de superfície.
- **Fora da grade:** rodas, partes soltas e vidro (grupo diferente de 0) não são deslocados por ela.
- **Tamanho:** uma chapa resiste com `limite × espessura / raio`. A cova tem metade do raio de fundo, então
  `raio = √(6·E / (π · limite · espessura))`. Cova menor que o intervalo da grade fica mais larga e mais rasa,
  com o mesmo volume. Abaixo de `limite × espessura × 0,001` J nada marca. Nenhum nó passa de
  `esmagamento_max` da medida do modelo.
- **Energia:** vem do impulso do contato acima do apoio (`contato.inicio` e o pico de `contato.mantido`), com
  velocidade de aproximação mínima: carro parado e pilha não amassam. Entre dois corpos ela se divide pelo
  inverso da resistência da peça (`limite × espessura`): quem cede primeiro leva mais.
- **Material** (`*.material.ron`, grupo `deformacao`): `limite` (Pa, 0 = nunca marca, que é o padrão),
  `ductilidade` (0 quebra, 1 amassa), `rigidez` (Pa), `espessura` (m), `esmagamento_max` (fração).
- **Colisor:** cascos `_col` refeitos em tarefa e aplicados em passo marcado (pedido + N; se a tarefa atrasar, o
  passo espera), só com mudança acima de 1 cm. O pedido pendente vai no snapshot.
- **Partes** (`ModeloDef.partes`): `no`, `resistencia` (J), `vidro`, `massa`. Ao romper, a parte sai do modelo e
  nasce como entidade própria (`apenas: "<nó>"`, etiqueta `parte_solta`), com o mesmo amassado e a mesma
  sujeira. O vidro trinca a 40% e se quebra a 100%.
- **Jogo:** condições `dano_de("id")`, `dano_de("id", "parte")` (0 a 1); eventos `modelo.deformou` (`pos`,
  `direcao`, `fundo`, `raio`, `energia`, `dano`), `modelo.trincou`, `modelo.quebrou`, `modelo.soltou` (`parte`,
  `entidade`) e `modelo.reparado`. `VeiculoDef.dano` (`potencia`, `alinhamento`) é opcional.

## 2. Sujeira e molhado

- **Dado:** só as células que têm superfície, com lado parecido (16 × 8 × 24 na caixa de um carro, umas 1.000 de
  verdade). A chave é (célula, grupo): grupo é o osso dominante, a roda ou a parte solta, então a mão junto do
  quadril não divide mancha com ele. O mapa (`MapaSuperficie`) é um por modelo, compartilhado.
- **Célula** (`CelulaSuperficie`, 16 bytes, pronta para a GPU): sete canais de 8 bits (`lama`, `poeira`,
  `molhado`, `fuligem`, `neve`, `arranhao`, `extra`), `vinco`, cor do extra e direção do último impacto ou
  raspão em octaedro.
- **Canal cheio, kg/m²:** lama 4, poeira 0,2, molhado 0,4, fuligem 0,05, neve 6, extra 0,4. `Superficie::trocar`
  recebe kg e devolve o que passou; o que não fecha uma unidade fica guardado, por canal, para a próxima troca.
- **Quem suja:** contato com partículas (líquido, lama, areia, neve, cinza), chão tocado por roda, pé e corpo,
  fumaça e fogo próximos, chuva, neve caindo, outro objeto sujo. Roda na lama respinga na lateral e atrás.
- **Quem limpa:** água corrente e mergulho tiram lama, poeira e fuligem (mais devagar); chuva lava o que está
  exposto; calor e tempo secam; atrito raspa.
- **Só visual, declarado:** a troca por contato (`superficies/contato.rs`) não tira nem devolve partículas: a
  poça não esvazia no carro, e a água que o lava não turva. Quem precisar da conta fechada usa
  `Superficie::trocar`, que recebe e devolve kg. Os comandos de pincel (`sujar`, `limpar`, `molhar`, `secar`) não movem massa do meio.
- **Rastro:** marca de pneu e de pé, chão molhado, pegada em piso limpo, com teto de memória e desbotamento.
- **Material** (grupo `superficie`): `suja` (`canal`, `cor`, `adere`), `lava`, `seca_em_s`, `segura`.
- **Jogo:** condições `sujeira("id", "lama")` e `molhado("id")` (0 a 1, média pesada pela área); eventos
  `superficie.sujou` e `superficie.limpou` ao cruzar cada quarto do canal (`canal`, `quanto`).

## Interface

| Quem | Usa |
| --- | --- |
| Render | `InstanciaModelo.superficie` (`SuperficieQuadro`): `mapa.celulas_dos_vertices` por parte de malha, `celulas`, `controle` e `revisao_*` para só reenviar o que mudou; `partes` diz o que está trincado. Nó que saiu já vem com matriz nula em `nos`. |
| Jogo e C# | `World`/`Engine`: `dano_de`, `sujeira`, `molhado`, `superficie_em`, `amassar`, `reparar`, `soltar_parte`, `sujar`, `limpar`, `molhar`, `secar`. |
| Editor e MCP | As mesmas, pela `Engine`; de um quadro, as entradas `comando_*` de `api::hibrido`. |
| `sim`, `mundo` | Nada a fazer: a troca lê `sim.impulsos`, a grade de partículas e o clima. |

O que existe: comandos, consultas, estado, snapshot, quadro, partes soltas, amassar por batida, colisor
deformado, troca por contato com partículas e chão, chuva, secar e dano no veículo. O que ainda falta: sujeira de
um objeto para outro, aderência por roda, desenho das camadas e rastros.

**Gravação.** `deformacao` e `superficie` dos materiais ficam fora do registro do snapshot, que mantém o formato
de antes; vão no bloco `mundo.marcas_dos_materiais`. Sem ele, valem os da biblioteca embutida, pelo nome.

## 3. Regras

- Determinístico, igual na CPU de qualquer máquina, em snapshot, replay e hash. LOD: longe, só atualiza.
- Trocas por contato todo passo; secar e lavar a cada 8, revezando por entidade. Orçamento: até 0,5 ms por passo com 50 objetos ativos e 0,3 ms de GPU por quadro em 1080p na 3080 Ti; memória
  por objeto sujo e amassado abaixo de 32 KB.
- Editor: pincel de sujar e amassar, ver grade, limpar. MCP e C#: os mesmos comandos e consultas. O chat também.
- Desligar por objeto (`ModeloDef.superficie: Desligada`) e por qualidade.

## 4. Donos

| Parte | Frente |
| --- | --- |
| Estado, física da deformação, trocas por contato, partes soltas, snapshot, `api` | `superficies` |
| Rapier, energia de contato, aderência por roda | `rigido` |
| Desenho: grade no vértice, camadas no material, vidro | `superficies`, com revisão da `render` |
| Rastros e decalques | `marcas`, pelos eventos da `superficies` |
| Regras, efeitos, C#, sons de batida e de raspagem, padrões dos materiais | `jogo` |
| Editor, MCP, exportação, documentação das ferramentas | `ferramentas` |

Prova: o carro da corrida bate, amassa, perde o para-choque, atravessa o atoleiro, fica enlameado, passa no
rio e sai limpo e molhado, seca ao sol; a personagem da oficina suja na lama, pega fuligem no forno e se lava.
