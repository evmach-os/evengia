# Roteiro para estender a Ilha do Sinal

## Mapa dos arquivos

| Arquivo | O que tem |
| --- | --- |
| `cenas/ilha.scene.ron` | a ilha e todas as regras |
| `cenas/menu.scene.ron` | fundo do menu, sem regras |
| `prefabs/arvore`, `pedreira`, `capim`, `arbusto` | fontes de recurso; a etiqueta da **instância** liga à interação |
| `prefabs/cerca`, `fogueira`, `abrigo` | o que se constrói |
| `prefabs/barraca` | cenário da loja |
| `scripts/AtalhosDaNaufraga.cs` | teclas de fabricar, comer, beber e curar |
| `scripts/RelogioDaIlha.cs` | hora na tela (`ui/relogio.ui.ron`) e avisos de fome e sede |
| `testes/vencer.partida.ron`, `testes/perder.partida.ron` | do naufrágio ao resgate; e a morte por não fazer nada |
| `assets/` | pessoas (texturas em `assets/tex/`), bancada e baú; a origem de cada um está em `assets/procedencia.ron` |

O terreno é plano em `y = 0`, de -31 a 31 m entre os paredões. Acampamento no centro, poço a leste, mirante em
`(0, 0, -22)`. Para um personagem olhar na direção `d`, o giro em Y é `atan2(-d.x, -d.z)`; sem rotação, olha para -Z.

## Relógio

`aceleracao_tempo: 400` faz cada hora durar 9 s e o dia 216 s. O jogo abre às 7 h.

| Tempo de jogo | Acontece |
| --- | --- |
| 99 s | 1ª noite: 2 saqueadores |
| 207 s | amanhece; galhos e frutas caídos |
| 315 s e 351 s | 2ª noite: 2, e mais 1 às 22 h |
| 531 s e 549 s | 3ª noite: 2, e mais 2 às 20 h |
| 558 s | 21 h: a pira pode ser acesa, até as 5 h |

`ciclo.ao_anoitecer` soma `noite` e `ao_amanhecer` soma `dias`; os spawns disparam por `condicao` sobre elas. Perder a
terceira noite não encerra: a pira pode ser acesa em qualquer noite seguinte, com 3 saqueadores a cada uma.

## Economia

Caminho mínimo: lança (2 madeiras, 1 pedra, 1 corda), fogueira (3 e 2 pedras), abrigo (6 e 4 fibras) e pira (8, 1 corda e
1 óleo). São 19 madeiras, 3 pedras e 8 fibras; cada árvore dá 3, cada pedreira 2 e cada capim 3, uma vez só. O óleo custa
10 moedas: há 6 no baú e 4 em cada saqueador.

Necessidades por minuto: fome 14, sede 22, calor 80 (só à noite e a mais de 6 m de uma fogueira). Em zero, ferem.

## Receitas

**Novo recurso.** Faça o prefab, ponha instâncias com uma etiqueta nova, declare o item em `itens` e copie uma interação
de coleta (`colher_madeira`) trocando `tag`, `item` e `quantidade`.

**Nova arma.** Item em `itens`, arma em `armas` com `item: Some("...")`, o id na lista `armas` do combatente `naufraga`
(a primeira que ela tiver é a empunhada) e uma receita ou oferta na loja.

**Nova construção.** Prefab com a origem no chão e o centro em `(0, 0, 0)`, entrada em `construcoes` com `gasta`,
`alcance` e `espaco`. A tela de fabricação lista sozinha. Use `ao_construir` para ligar variáveis.

**Outra onda.** Um `spawn` com `modelo: Entidade(id: "molde_bandido")` e uma `condicao` que fique verdadeira na hora
certa. Condição de spawn dispara **uma vez**; para repetir, use o efeito `Spawnar`.

**Outro inimigo.** Um molde com etiqueta própria em `escondidas`, um `combatente` e um `inimigo` com essa etiqueta. Some a
etiqueta às condições que hoje contam só `bandido` (`descansar`, música).

**Oferta na loja.** Uma linha em `lojas[loja_iara].ofertas`. Compra exige estar a até 3 m da Iara.

**Noites mais longas.** Mude `aceleracao_tempo` e refaça a tabela do relógio e os limites da partida.

### Bicho novo

O modelo sai de `templates/ferramentas/gerar_animais.py`: copie uma entrada de `BICHOS`, mude medidas e cores e rode. Na cena,
três partes, todas pela etiqueta: a entidade com `personagem`, o combatente (vida e saque) e o inimigo. `foge: true` faz a presa
correr de quem ela vê. Sem isso, `visao` curta com `limite` curto dá um bicho que só defende o canto dele, como o javali.

## Salvar e renascer

`abrigo` grava o checkpoint `cp_abrigo` ao ficar pronto e a cada descanso (só sem saqueadores vivos). Morrer volta o mundo
inteiro a ele, menos o relógio. Sem abrigo, a primeira morte encerra; com abrigo, a terceira.

## Cenário

O bloco entre `==== cenário: início ====` e `==== cenário: fim ====` de cada cena, os modelos de
`assets/cenario/` e o chão pintado saem de código, na engine:

- `templates/ferramentas/kit_cenario.py`: as peças (uma função por peça) e a paleta `CORES`;
- `templates/ferramentas/chao_pintado.py`: manchas, trilhas e lajes do chão;
- `templates/ferramentas/vestir_cenas.py`: uma função por cena, que espalha as peças.

`python templates/ferramentas/vestir_cenas.py aventura-sobrevivencia` refaz tudo sem mexer em ids, posições nem colisões das
caixas do jogo. O bloco é reescrito: acrescente à mão fora dele. Para trocar a arte, basta mudar o
`caminho` do modelo e manter `fisica`.

## Limites e armadilhas

- Até 3.000 partículas ativas: hoje 776 (poço 392, pira 384), mais a fumaça da pira. Sem corpo articulado.
- `grade_clima: (taxa_evaporacao: 0.0)` é obrigatório: com o relógio acelerado 400 vezes o poço secaria em minutos.
- A pira fica num lugar fixo porque `Aquecer` recebe uma região com nome, e não `@alvo`.
- Colheita com `uma_vez: true` não volta. O que se renova são os galhos e as frutas do amanhecer.
- Interação mede a distância até a **origem** da entidade: some o raio do objeto ao `alcance`.
- Moldes precisam estar em `escondidas`; senão, o saqueador-modelo aparece andando na ilha.
- Prefab não volta com `Mostrar` se for de dentro de outro prefab: esconda só entidades de topo da cena.
- O `lod` do manifesto mantém a ilha inteira ativa: com o padrão de 30 m, as ondas parariam longe da jogadora.
