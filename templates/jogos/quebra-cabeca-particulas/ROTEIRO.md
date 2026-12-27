# Roteiro para estender A Represa

## Mapa dos arquivos

| Arquivo | O que tem |
| --- | --- |
| `cenas/menu.scene.ron` | fundo do menu, sem regras |
| `cenas/fase1.scene.ron` | sala 1 (água no tanque), sala 2 (areia na balança), sala 3 (gelo e fornalha) |
| `cenas/fase2.scene.ron` | sala 4 (ponte de lava), sala 5 (calha e fogo), câmara final |
| `scripts/Cronometro.cs` | escreve `tempo_restante` para `ui/cronometro.ui.ron` |
| `scripts/DicasDaSala.cs` | dicas depois de 60 s e 120 s na mesma sala |
| `testes/vencer*.partida.ron`, `testes/perder*.partida.ron` | uma vitória e uma derrota por fase |
| `assets/` | `explorador.glb` e `morador.glb`, com as texturas em `assets/tex/` (origem em `assets/procedencia.ron`) |

As salas ficam em linha e a jogadora avança para -Z. O piso tem o topo em `y = 0`; o abismo começa em `y = -4`.

## Como uma sala funciona

1. **Checkpoint** na entrada: grava o mundo inteiro e a variável `sala`.
2. **Alavancas**: `Interacao` com `uma_vez: true` que move uma peça com `Deslizar`. As peças são `Modelo` com
   `fisica: Some((tipo: Cinematico))`.
3. **Sensor**: mede as partículas num volume; `ao_ativar` abre o portão. `trava: true` mantém a sala resolvida.
4. **Objetivo**: `concluir: Some("sensor('...')")`.
5. **Altar** (etiqueta `altar`): marca `reiniciando` e mata a jogadora; o renascimento devolve o mundo do checkpoint, com
   água, areia e portas como estavam. A derrota "queimado" ignora mortes com `reiniciando`.

O relógio (`time()`) não volta com o altar: é o custo de errar. Derrotas: `queda`, `queimado` e `tempo` (`limite_s`).

## Contas

Massa de uma partícula = densidade x 4/3 x pi x raio³. O gerador `bloco` cria `piso(tamanho / (2 x raio))` por eixo.

| Material | Raio, m | Massa, kg |
| --- | --- | --- |
| água | 0,10 | 4,19 |
| gelo | 0,10 | 3,84 |
| lava | 0,10 | 10,89 |
| areia | 0,08 | 3,43 |

| Sensor | Existe | Ativa com | Folga |
| --- | --- | --- | --- |
| `sensor_tanque` | 1206 kg | 625 kg por 3 s | chegam 725: o resto fica raso no reservatório. Com o ralo aberto, uns 570 |
| `balanca` | A 343, B 515, C 686 kg | 880 a 1120 kg por 2 s | A + C = 1029; A + B = 858; B + C = 1201 |
| `sensor_gelo` | 864 kg | 650 kg de água | 25% |
| `sensor_fosso` | 2 x 1340 kg | 150 kg (só aviso: a água chegou à lava) | |
| `sensor_ponte` | 5227 kg de lava | 3800 kg de pedra | as duas cisternas dão 4600; uma só para em 2400 |
| `sensor_fogo` | fonte de 16 L/s (3,8 gotas/s) | 200 kg (48 gotas) por 1,5 s | cerca de 13 s de fonte |

Calor: `Aquecer` soma graus. O gelo começa a -10 °C e precisa de 10 + 334000 / 2100 = 169 graus: duas lenhas de 100. A
lava começa a 1200 °C e precisa perder 0,62 MJ por kg para virar pedra: 200 x 1100 J mais 0,4 MJ do endurecimento. Quem
leva esse calor é a água, que ferve com 2,6 MJ por kg (`trocas_calor`). A ponte pede 2,4 GJ, uns 900 kg de água fervida.
Mudou o tamanho da lava ou da água? Meça de novo com `jogar_partida ... --valor "material_in('pedra', 'leito_lava')"`.

## Receitas

**Mudar a solução da balança.** Troque a altura de um `areia_*` (cada camada de 0,16 m são 25 grãos, 86 kg), refaça as
somas, ajuste `minimo` e `maximo`, os rótulos `abrir_silo_*` e a fala da placa. Só uma soma pode cair na faixa.

**Criar uma sala na fase 1.** Afaste a saída: copie o grupo `parede_3_*` e `portao_3` para o novo z, estenda o `piso_2`,
acrescente `cp_sala4`, um altar, o sensor, o objetivo (com `depende_de` da sala anterior) e a dica em `DicasDaSala.cs`.
Mova o gatilho `saida`. Aumente `sim.bounds` se passar de `z = -42`. Estenda `testes/vencer.partida.ron`.

**Criar uma fase.** Copie `fase2.scene.ron` como `fase3.scene.ron`, ponha
`proxima: Some("cenas/fase3.scene.ron")` na saída da vitória da fase 2 e escreva as duas partidas dela.

**Uma fonte que liga e desliga.** Entidade `Fonte(Nascente(...))` em `escondidas`; `Mostrar` liga e `Esconder` desliga.

**Água, areia ou vapor de uma vez.** Efeito `EmitirParticulas` (até 2000 por efeito; a quantidade também é limitada pelo
que cabe na esfera de `raio` com passo `2 x tamanho`).

## Cenário

O bloco entre `==== cenário: início ====` e `==== cenário: fim ====` de cada cena, os modelos de
`assets/cenario/` e o chão pintado saem de código, na engine:

- `templates/ferramentas/kit_cenario.py`: as peças (uma função por peça) e a paleta `CORES`;
- `templates/ferramentas/chao_pintado.py`: manchas, trilhas e lajes do chão;
- `templates/ferramentas/vestir_cenas.py`: uma função por cena, que espalha as peças.

`python templates/ferramentas/vestir_cenas.py quebra-cabeca-particulas` refaz tudo sem mexer em ids, posições nem colisões das
caixas do jogo. O bloco é reescrito: acrescente à mão fora dele. Para trocar a arte, basta mudar o
`caminho` do modelo e manter `fisica`.

## Limites e armadilhas

- Até 6.000 partículas ativas por fase: hoje 963 na fase 1 e 1.360 na fase 2, mais as da fonte.
- Gelo que vai derreter **não** pode ter `rigido` nem `ligado`: a ligação continua depois de virar água. Prenda-o com
  paredes.
- Paredes de tanque com pelo menos 0,2 m; comportas sobram 0,2 m de cada lado da abertura.
- `Remover` tira só as partículas da entidade; as de `EmitirParticulas` e das fontes ficam. Para limpar, deixe-as cair no
  abismo: o que sai de `sim.bounds` some.
- A região de `Aquecer` pega **todas** as partículas dentro dela. `leito_lava` termina abaixo da água para não congelá-la.
- `grade_clima` desliga a evaporação e a troca de calor da superfície com o ar; sem isso a lava endurece sozinha.
- A lenha do fogo só acende quando a jogadora chega (gatilho `acende_fogo`) porque queima até virar cinza.
- Degraus de até 0,35 m; mais que isso pede pulo, e o passo `Andar` das partidas não pula.
- O `lod` do manifesto mantém a fase inteira ativa. Não reduza o raio: partículas reduzidas mudam as massas.
