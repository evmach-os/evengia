# Locomoção de corpos articulados — estágio alpha (experimental)

Estado da locomoção dos corpos do `bodies` (criatura de quatro patas, humanoide, NPCs com corpo)
e da IA que refina a marcha. Os controladores de marcha estão em **estágio alpha**: a criatura
anda em chão firme; a lama da Fase 2 e o humano da v1.0 continuam **pendentes**. Números medidos
em dezembro de 2026 (16 subpassos × 3 iterações, 4 fios, máquina compartilhada).

## 1. Diagnóstico físico (chão rígido plano)

Exemplo `cargo run -p bodies --release --example diagnostico_locomocao -- [teste]`
(`capacidade`, `carga`, `pe`, `atrito`, `rastreamento`, `empurrao`, `marcha`, `varredura`).

| Medida | Antes | Depois |
| --- | --- | --- |
| Atrito pé-chão: bloco de pele sozinho | escorrega a 36° (μ 0,73) | 40° (μ 0,84, o do material) |
| Atrito de um pé leve carregando o corpo pelas juntas (criatura em pé, gravidade inclinada) | escorrega a 1–2° (μ 0,02–0,03) | 12° (μ 0,21); 16–17° com 16×5 ou 24×3 |
| Vibração do pé com antagonistas co-contraídos (pré-tensão 0,05 / 0,01 / 0) | 0,10 / 0,012 / 0 m/s | a marcha usa pré-tensão 0 |
| Folga das âncoras das juntas sob carga | 1,2–2,9 mm (não cedem) | — |
| Capacidade dos músculos da criatura (ativação 1): quadril 10,2/8,2 N·m, joelho 3,5/12,2 N·m; peso pede 1–2 N·m | suficiente | — |
| Força na ativação de postura (modelo λ): quadril 3,3/2,6, joelho 1,1/3,1 N·m — o extensor de um joelho dobrado fica fraco | colapso no apoio | postura e força separadas |
| Marcha antiga (CPG por ângulo, joelho sem levantar) | +0,13 m em 10 s, pé de apoio escorregando | — |

Mudanças de modelo (cada uma com o porquê no código):

1. **`sim-core`: `SimConfig::contact_order`** (`Auto` = contatos depois do shape matching e dos
   músculos quando há músculos; CPU e GPU). Com os contatos antes, as projeções das juntas, do
   shape matching e dos músculos arrastavam de volta o pé que o atrito segurou. Cenas sem
   músculos ficam idênticas.
2. **`bodies::MuscleDriver`: postura e força separadas.** Com `2n` excitações (força de cada
   músculo + comando de postura λ), a contração máxima de cada trecho vira `c₀·λ/a`: o
   comprimento-alvo é o da postura e o teto de força é o da ativação. Com `n` valores, nada muda
   (ações externas, IA no modo músculos).
3. **`bodies::GaitController` reescrito**: CPG + cinemática inversa das pernas; apoio pela
   trajetória nominal do pé no corpo (ancorada) com nivelamento do tronco; balanço por trajetória
   do pé; força 0,6 nas pernas apoiadas; trote a 1,5 Hz para 4 patas; reflexo de tombo lateral;
   manutenção de rumo; rampa de velocidade; curva pela diferença de passada; canal `residual`
   para a IA.
4. **`assist_upright` só corrige a inclinação** (a guinada fica livre: com ela a curva da ação
   `andar` era impossível) e ganhou `assist_upright_axes` (pesos frente/lado).

## 2. Resultados dos controladores à mão

| Cena | Resultado |
| --- | --- |
| `bodies` `criatura_anda` (chão plano, 20 s) | +4,41 m (0,22 m/s), sem cair (antes +0,13 m em 10 s) |
| Diagnóstico, velocidade 0,3/0,6/1 × curva −0,6/0/+0,6, 10 s, ajuda 0,25 | 9 de 9 sem cair, 0,8–1,6 m |
| Mesmo, ajuda 0 | 2,2–2,7 m em linha reta, mas tomba de lado em cerca de metade das combinações |
| Mundo, cena plana do humano com a criatura (`marcha_mao criatura_plana`) | +1,71 m em 10 s (tombou no último passo) |
| Curva `giro = +0,6` / `−0,6` por 10 s (diagnóstico) | +40° / −24° (direita / esquerda, a convenção da navegação) |
| NPC com corpo, `andar_ate` 4 m de lado (`crates/api/examples/navegacao.rs`, 15 s) | anda 2,8 m (antes +0,17 m), mas a curva é lenta: chega só 0,47 m mais perto do alvo (aviso do exemplo; o resto do exemplo passa) |
| `bodies` `humano_em_pe` (equilíbrio) | em pé, 91% da altura; só músculos cai em 1,9 s (como antes) |

**Ajuda que sobra:** criatura 0,25 (só inclinação: as patas em dobradiça, sem abdução, não
corrigem o rolamento no trote); humano 1,0 (inalterado).

## 3. Pendente

- **Criatura na lama (Fase 2), meta ≥ 3 m em 18 s — pendente.** Na cena `criatura_lama` a
  criatura nasce enterrada (o `no_chao` mede o chão com um raio fino que passa entre os grãos de
  0,2 m e acha a rocha) e, mesmo assentada, afunda entre os grãos até a barriga: +0,19 m em 18 s
  com qualquer controlador. O ambiente `agents::envs::CorpoEnv` assenta o corpo
  (`assentar_no_solo`) e aceita `solo: Some((0.1, 0.1))` (grãos de 0,1 m numa camada de 0,1 m,
  mesmo número de partículas): aí a marcha à mão anda +0,32 m e tomba aos 3,7 s quando a lama
  aparece. Pedidos para a cena e o `world` em `crates/bodies/PEDIDOS_LOCOMOCAO.md` (itens 1 e 6).
- **Treino da criatura (política residual sobre a marcha à mão) — interrompido.** Curva da
  neuroevolução no solo fino, perfil de treino (carne 0,08 m), episódios de 6 s, população 8,
  ~97 s por geração: melhor retorno 2,86 → 4,57 (malha aberta, 6 gerações) → 5,31
  (realimentação, geração 2), ≈ 0,29 → 0,53 m em 6 s. Não foi avaliado no perfil completo.
- **Humano do MPFB + OpenSim andando por controlador treinado (v1.0) — pendente.** Na pose de
  repouso, vários músculos importados estão além do comprimento ótimo (vasti 0,328 m contra
  0,249 m; isquiotibiais e gastrocnêmio no ótimo): nenhuma ativação segura o joelho e o tornozelo
  em pé pelo modelo λ, e a marcha bípede à mão (modo residual) cai em ~1,6 s mesmo com ajuda
  total. Precisa da recalibração dos músculos na importação (pedido 7). O ambiente `humano`
  continua no modo CPG com ajuda 1,0.
- **Curva da criatura — pendente.** As patas só têm dobradiça (sem abdução): a guinada sai da
  diferença de passada entre os lados e exige o pé escorregar de lado; o NPC segue a rota do
  `andar_ate` devagar (2,4–4°/s).
- Pedidos para `spawn.rs`/`corpos.rs`: contato dos ossos de apoio com a carne da pele (as canelas
  da criatura ficaram sem partícula de contato), `apply_assist` da marcha, `set_excitations`
  guardar `2n` valores (replay do modo residual), bípede parado no equilíbrio.

## 4. Eras com seleção

A população agregada e a biomassa saíam zeradas porque região sem biomassa nunca ganhava
vegetação (o crescimento só recomeçava depois de um fogo; `crates/sim-lod/src/world.rs`): os
lagartos morriam de fome no agregado e todos empatavam na aptidão. Agora uma região de terra firme
nua é colonizada por sementes (sorteio determinístico, 0,5 por ano) e o exemplo
`eras_evolucao` (100 anos, esfriando 1 °C por década, décadas 4 a 6 secas) mostra seleção:
agregado 16,9 → 7,6 lagartos (mín. 5,9), biomassa 6,7 → 25,2 t, 20,3 → 11,3 °C; genes médios
força 1,01 → 1,18, gordura 1,00 → 1,14, metabolismo 0,99 → 0,82; três indivíduos sobem ao nível
ativo com corpo gerado do genoma (0,29 m em 2 s, ganho de +0,04 no refino) e 2 traços culturais;
3,5 min.

## 5. Como retomar o treino

Os checkpoints e a política atual estão em `exemplos/criatura/politicas/`
(`criatura.onnx`, `criatura_checkpoint_aberto_residual.json`,
`criatura_checkpoint_residual.json`). O exemplo lê e grava os checkpoints em
`<pasta de build>/politicas/` (ex.: `target/politicas/` com o `target` padrão):

```
mkdir -p target/politicas
cp exemplos/criatura/politicas/criatura_checkpoint_*_residual.json target/politicas/
RAYON_NUM_THREADS=4 cargo run -p agents --release --example fase2_criatura -- 12 residual 6 18 --retomar
```

`--solo-cena` treina no solo da cena (grãos de 0,2 m, onde a criatura afunda); sem a opção, no
solo fino. `--so-avaliar` só avalia a política gravada. Linha de base sem IA:
`cargo run -p agents --release --example marcha_mao -- [criatura|criatura_plana|humano] [segundos]`.
O pool avalia em lotes do tamanho do pool (com mais episódios simultâneos que mundos o rayon
travava).
