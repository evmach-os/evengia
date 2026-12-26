# sim-core — orçamento de partículas

Meta de desempenho do núcleo de simulação e como medir. A medição oficial (critério de aceite)
é feita na Fase 10; aqui ficam a meta, as ferramentas e os números medidos até agora.

> **Versão 2 (dezembro de 2026): os números deste arquivo são da versão 1.** O solver mudou (ver
> "Mudanças da versão 2") e nada foi medido de novo ainda. A meta da versão 2
> é 1080p com 99% dos quadros em até 16,7 ms, a conferir na medição final.

## Meta

Passo fixo de 1/60 s com 8 subpassos (padrão de `SimConfig`), cena mista típica (granular +
líquido + sólidos), **nível ativo a 60 passos/s** (tempo real):

| Backend | Meta (nível ativo, tempo real) | Uso |
| --- | --- | --- |
| GPU (RTX 3080 Ti) | **100 000 partículas** a 60 passos/s | região ativa em volta do jogador / câmera |
| GPU (GTX 1660 SUPER) | 40 000 partículas a 60 passos/s | máquina mínima |
| CPU (referência, 14 núcleos) | 15 000 partículas a 60 passos/s | headless, servidores, comparação |

O que passa disso fica com o `sim-lod`: regiões fora do nível ativo dormem (`SLEEPING`, custo
quase zero), são agregadas ou simuladas em passo mais longo.

## Como medir

```
cargo run -p sim-core --release --features gpu --example bench -- \
    --sizes 10000,50000,100000,200000,500000 --steps 30 --liquid 0.3 --json bench.json
cargo run -p sim-core --release --features gpu --example perfil -- --gpu [--cena nome] [--so 16x3|8x1]
```

- `bench`: `--cpu-only` / `--gpu-only`, `--warmup N`, `--liquid F` (fração de água na cena).
  `BENCH_DETALHE=1` separa o tempo de codificação dos comandos do tempo total na GPU;
  `BENCH_MAXSUB=n` muda o teto de subpassos adaptativos da GPU.
- `perfil`: cenas de jogo (pilha de 20k, líquido de 20k, areia + água de 20k, cena mista, corpo
  sintético equivalente ao humano do `bodies` sobre 5k de solo, e esse corpo com terreno de
  partículas de 10 cm e chuva de gotas de 6 mm) com 16 subpassos × 3 iterações (o
  `recommended_sim_config` do `bodies`) e 8 × 1, ms por passo e por fase (`Sim::step_observed`),
  grades por passo; `--rep N` mede N janelas e mostra a mais rápida.
- O tempo é medido nos exemplos (a simulação não usa relógio); "partículas/s" =
  partículas × passos de 1/60 s simulados por segundo de relógio.
- Use `RAYON_NUM_THREADS` para fixar as threads e registre a condição da máquina: com outros
  processos ocupando a CPU, cada região paralela pode esperar o escalonador e os números variam
  até 2× entre execuções.

## Antes × depois da otimização para cenas de jogo (dezembro de 2026)

Condições: **antes** = 28 threads, máquina com ~10 compilações em paralelo; **depois** = **4
threads** (limite imposto durante a medição), máquina a 70–100% de CPU com outros agentes. Os
números de "depois" são pessimistas (7× menos threads); valor = melhor janela de várias
execuções. GPU: RTX 3080 Ti. `perfil`, passo de 1/60 s, subpassos fixos (sem adaptativo).

| Cena | Config | CPU antes (28 thr) | CPU depois (4 thr) | GPU antes | GPU depois |
| --- | --- | ---: | ---: | ---: | ---: |
| pilha 20k | 16×3 | 115,6 ms | 102,4 ms | 12,4 ms | 3,4 ms |
| pilha 20k | 8×1 | 44,3 ms | 55,4 ms | 5,4 ms | 1,9 ms |
| líquido 20k | 16×3 | 314,6 ms | 205,7 ms | 17,0 ms | 4,8 ms |
| líquido 20k | 8×1 | 81,5 ms | 134,4 ms | 4,9 ms | 2,9 ms |
| areia + água 20k | 16×3 | 240,6 ms | 154,2 ms | 18,2 ms | 5,5 ms |
| areia + água 20k | 8×1 | 70,8 ms | 87,7 ms | 5,6 ms | 3,1 ms |
| mista (419 partículas) | 16×3 | 17,8 ms | 9,6 ms | 29,3 ms | 8,4 ms |
| mista (419 partículas) | 8×1 | 4,8 ms | 6,4 ms (1 thr: 5,0) | 6,8 ms | 4,6 ms |
| **corpo + solo 5k** (6,6k) | **16×3** | **79,3 ms** | **27,7 ms (36 passos/s)** | 44,6 ms | 11,6 ms |
| corpo + solo 5k (6,6k) | 8×1 | 21,8 ms | 14,7 ms (68 passos/s) | 10,0 ms | 3,5 ms |
| corpo + terreno 10 cm + chuva (7,7k) | 16×3 | — | 70,4 ms | — | 10,5 ms |
| corpo + terreno 10 cm + chuva (7,7k) | 8×1 | — | 34,4 ms | — | 3,4 ms |

Numa medição intermediária com a máquina ociosa e 28 threads (já com o paralelismo e a margem
da grade, ainda sem a grade em níveis): pilha 43,9 / 23,1 ms, líquido 88,4 / 53,7 ms, areia +
água 91,5 / 50,9 ms, corpo 32,2 / 15,9 ms (16×3 / 8×1).

Cena real do `world` (`criatura_lama`: 3,4k partículas com raios de 6 mm a 10 cm, corpo de
1,6k partículas, 9,8k restrições, 16×3), só o `Sim::step`, **mesma condição (1 thread)**:
**739–1608 ms/passo antes → 97 ms/passo depois** (grade: 592 → 42 ms/passo); com 4 threads,
61 ms/passo. O `World::step` completo dessa cena gasta mais ~50 ms/passo fora do `sim-core`.

`bench` (areia + 30% água, 8 subpassos adaptativos, GPU com teto de 32 vagas):

| Partículas | GPU antes | GPU depois | passos/s depois | CPU depois (4 thr) |
| ---: | ---: | ---: | ---: | ---: |
| 10 648 | 15 ms | 5,1 ms | 197 | 54 ms |
| 50 653 | 15 ms | 6,9 ms | 145 | 207 ms |
| 103 823 | 23 ms | **14,4 ms** | **69** (meta: 60) | 420 ms |
| 205 379 | 49 ms | 29,5 ms | 34 | — |
| 512 000 | 153 ms | 72,8 ms | 13,7 | — |

A codificação dos comandos da GPU caiu de ~8 ms/passo para ~2,6 ms/passo (32 vagas).

### O que mudou

CPU (resultados bit-idênticos com qualquer número de threads; o hash continua igual entre
execuções, entre 1 e N threads e na retomada de snapshot):

1. **Grade em níveis por raio** (`solver/levels.rs`): partículas separadas em até 4 níveis por
   raio (fator 3), cada nível com a célula do próprio alcance e, por nível, o fator do kernel do
   PBF só se o nível tem líquido. Cada partícula consulta só o próprio nível e os de partículas
   maiores (27 células); os pares com menores entram por uma passada reversa em ordem de índice
   (listas simétricas, ordem fixa). Era o gargalo das cenas do `world` (corpo de 15 mm sobre
   terreno de 10 cm: a célula única de 32 cm tinha ~1000 partículas do corpo).
2. **Reconstrução da grade com margem**: as listas de vizinhos usam o raio do par +
   `NEIGHBOR_MARGIN × (r_i + r_j)` (0,25) e a grade só é refeita no 1º subpasso de cada passo e
   quando alguma partícula andou mais que `NEIGHBOR_MARGIN × r_i` desde a última construção
   (`SimMetrics::grid_builds` mostra quantas vezes por passo). A grade pública das consultas
   (`Sim::grid`) é montada uma vez no fim do passo, nas posições finais.
3. **Paralelismo dentro de cada cor** (distância, volume, ângulo, pino, músculo) sem mudar o
   resultado: cada restrição da cor escreve partículas distintas; partículas fixas nunca
   recebem escrita (podem estar em várias restrições da mesma cor). Shape matching por grupo em
   paralelo (cada partícula tem um grupo dono). Gathers (contatos, PBF, velocidades, calor),
   colisores e predição em paralelo acima de limiares (uma região paralela custa 35–120 µs aqui).
4. **Iterações mais baratas**: `SimConfig::collision_iterations` (padrão 1) — contatos e PBF só
   nas primeiras iterações; as iterações extras refinam só as restrições rígidas (compliance ≤
   `STIFF_COMPLIANCE` = 1e-6: juntas, ossos), salvo `soft_extra_iterations`. As restrições
   rígidas são coloridas primeiro, em cores próprias (Gauss-Seidel sobre elas antes das moles).
5. **Contatos com contagem defasada**: a escala de cada par usa a contagem da passada anterior
   (calculada junto com as correções); a contagem é refeita do zero só na 1ª passada de cada
   passo (o passo depende só do estado inicial dele).
6. Buffers por subpasso no `SolverCache` (sem alocação por subpasso), dados de partícula usados
   nos gathers juntos numa estrutura, tabela de baldes do tamanho da cena.

GPU:

1. Um bind group mínimo por kernel (ligações descobertas por reflexão `naga`), faixas por
   despacho num uniform com offset dinâmico e **despachos indiretos sem a validação do wgpu**
   (os kernels não usam `num_workgroups`); vagas de subpasso inativas têm zero workgroups.
2. Kernels fundidos: um kernel para todas as cores, quadro + forma de repouso do shape matching
   juntos, velocidade nova calculada dentro do gather, limpeza da grade feita pela ordenação.
3. **Partículas reordenadas por célula** (curva de Morton) no envio: ordem interna da GPU com
   tabela de permutação; os índices externos não mudam, e desempates, ordem dentro do balde e
   ruído usam o índice original.
4. Grade em níveis também na GPU (cada partícula varre todos os níveis, até 8 células de raio
   por nível, para a lista sair simétrica sem passada reversa com atomics).

## Mudanças da versão 2 (sem medição ainda)

Meta desta versão na CPU: cena pequena com corpo articulado (cerca de 5 mil partículas, 16 subpassos)
abaixo de 8 ms por passo (era 82 ms na `fase-3d`).

CPU:

1. **Duas taxas de subpasso**: só as ilhas que pedem (`Sim::definir_subpassos`) e as partículas soltas a
   até `FAST_HALO` delas rodam em todos os subpassos; o resto usa o da cena. Aproximação: nos
   subpassos parciais quem não participa é obstáculo parado, e o empurrão nele só volta no próximo
   subpasso completo.
2. **Sono por ilhas**: quem dorme não tem lista de vizinhos, contatos, restrições nem calor entre
   partículas (só a troca com o ambiente, a cada 16 passos).
3. **Grade em duas partes**: a das partículas paradas (fixas e dormindo) só é refeita quando elas
   mudam. A grade pública das consultas só é montada na primeira consulta depois do passo.
4. **Lotes de ilhas**: ilhas de restrições independentes rodam em paralelo, cada uma com as próprias
   cores.
5. Chave de topologia por palavras (não por bytes); classes, reologia, CFL e dados dos gathers em
   paralelo; passada reversa da grade em níveis em paralelo.
6. **Teto de cores** (`solver/coloring.rs`): as ligações carne-osso, o reforço interno dos ossos e o que
   toca uma partícula com mais de 64 restrições usam no máximo 16, 8 e 16 cores; o que sobra é
   resolvido numa passada só, por Jacobi com divisão de massa, em paralelo. Juntas, limites, pinos e
   volumes nunca saem do Gauss-Seidel. O humano do `bodies` tinha 197 cores.
7. Listas de vizinhos: 64 de superfície mais próxima na lista base e o resto numa lista de excedentes
   sem teto; o par vale para os dois lados sempre que um o lista. A correção reparte a massa de cada
   corpo entre os seus contatos. A contagem de contatos da
   escala de Jacobi é sempre fresca (uma passada a mais por subpasso que na versão 1).

GPU:

1. Um solver por mundo com buffers permanentes; cada buffer tem um espelho e só os blocos de 4 KiB que
   mudaram são enviados. Topologia, coloração e ordem das partículas só são refeitas quando mudam (a
   ordem, também a cada 256 passos).
2. A CPU escolhe os subpassos antes do envio: só são codificados os que o passo usa.
3. Leitura assíncrona com atraso fixo de um passo, sem segundo envio. O controle traz já somados os
   contatos e a densidade.
4. Busca entre níveis sem limite de células, restrita à caixa ocupada do nível.
5. O motor de cada mundo é escolhido ao abrir a cena, por custo medido, e vai no snapshot.

### Limitações conhecidas

- Partículas pequenas e rápidas (chuva) ainda forçam a grade móvel a ser refeita em quase todos os
  subpassos.
- Corpo e gotas na mesma faixa de raio dividem o nível, e a célula usa o kernel do líquido.

## Tolerância GPU × CPU

As duas implementações fazem as mesmas contas (mesmas fórmulas, mesmas cores, reduções em
árvore iguais no shape matching), mas a ordem das listas de vizinhos difere (ver abaixo), a GPU
arredonda funções transcendentais e pode fundir multiplicação+soma. Medido com o exemplo
`gpu_vs_cpu` (60 passos):

| Cena | Erro máximo de posição | Δ centro de massa |
| --- | --- | --- |
| corda, músculo, calor, gás quente, granular molhado 2D | < 2 mm | < 0,4 mm |
| corpo mole | ~2,5 mm | ~2 mm |
| bandeira (tremulação), blocos com impacto | ~3–4 cm | < 5 mm |
| pilha, líquido, cena mista, colisores (caóticas) | 0,2–1,4 m em partículas isoladas | < 1,2 cm |

A GPU é determinística na mesma máquina (duas execuções dão estado idêntico): só usa atomics
inteiros (contagens da grade e máximo/mínimo do CFL) e ordena cada balde pelo índice original.
As listas de vizinhos da GPU têm outra ordem que as da CPU (a GPU varre todos os níveis em
ordem; a CPU põe as vizinhas menores no fim, pela passada reversa), então as somas por vizinho
diferem no arredondamento.
