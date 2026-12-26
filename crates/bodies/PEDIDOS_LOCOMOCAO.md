# Pedidos da locomoção para spawn.rs / instance.rs / def.rs / tissue.rs / world ext corpos.rs

Estado (dezembro de 2026): itens 1, 3, 4, 5, 6 e 7 **resolvidos**, 2 conferido. A
locomoção treinada por músculos (marcha dos músculos, IA) segue em alpha; personagens jogáveis e
NPCs usam a `marcha_animada` (`bodies::locomotion`, locomoção assistida por animação).

Arquivos de outro agente; o agente da locomoção (gait/balance/control/muscle/sensors/kinematics)
descreve aqui o que precisa. Medidas com `cargo run -p bodies --release --example
diagnostico_locomocao` (chão rígido plano, 16 subpassos × 3 iterações).

## 1. Contato dos ossos de apoio com `flesh_from_skin = true` (spawn.rs) — RESOLVIDO

**Resolvido** (`spawn.rs`, montagem da instância): o contato de cada osso é a camada de fora da
carne e, se ela tiver menos de 6 partículas ou nenhuma na metade de baixo do osso (até meio raio
acima da ponta de baixo), as estações do osso entram também. Canelas de patas com 1 ou 2
partículas de carne voltam a ter contato pelo osso; pés humanos (sola coberta pela carne) ficam
como estavam.

Pedido original:

Com a carne tirada da malha da pele (padrão novo), as canelas da criatura (`Species::Critter`,
os ossos de apoio) ficam com 1 ou 2 partículas de carne, e `BoneInstance::contact` dessas canelas
vira essa partícula solta a ~0,17 m do chão. O contato do pé passa a ser **sempre 0** (o
`BodyKinematics::contact`, o `body_kinematics` do world e os sensores), embora a canela esteja
apoiada pelas estações do osso:

```
osso shin_fl  partículas 33 (y 0.001..0.225) carne 1 contato 1 (y 0.171..0.171)
```

Sem contato do pé: o reflexo de toque da marcha, a detecção de apoio do equilíbrio, o evento
`body.step` e o sensor de contato da IA ficam mudos. Pedido: para ossos de apoio (e, por
segurança, qualquer osso cuja carne não cubra a ponta de baixo), `contact` deve incluir as
partículas mais externas da sola — se a carne do osso tiver poucas partículas (ex.: menos de 6)
ou nenhuma na metade de baixo, usar as estações do osso (como já é feito quando não há carne),
ou garantir uma camada de sola na carne gerada da pele. Com `flesh_from_skin = false` o contato
volta a funcionar (fração 0,17 das partículas de contato tocando no apoio).

## 2. `ensure_body_sim_config` (world/ext/corpos.rs) — informativo, CONFERIDO

**Conferido**: `ensure_body_sim_config` só sobe subpassos e iterações e desliga os subpassos
adaptativos; não copia a configuração inteira, então `contact_order` fica como a cena pôs (`Auto`
por padrão).

Pedido original:

O `sim-core` ganhou `SimConfig::contact_order` (`Auto` por padrão: contatos depois do shape
matching e dos músculos quando há músculos). Nada a fazer se a cena não mexer no campo; se
`ensure_body_sim_config` passar a copiar a configuração inteira do `recommended_sim_config`,
manter `contact_order` em `Auto`/`Last` (com `First` o pé que carrega o corpo escorrega com
μ efetivo de 0,03, contra 0,21–0,31 com `Last`).

## 3. Ajuda da marcha em `BodyRuntime::control` (world/ext/corpos.rs) — RESOLVIDO

**Resolvido**: o ramo da marcha (controles `marcha`, `marcha_musculos` e o `andar` sem marcha
animada) chama `g.apply_assist(inst, sim, kin, dt)` depois do `MuscleDriver::drive`.

Pedido original:

No ramo da marcha, trocar a chamada fixa
`bodies::balance::assist_upright(inst, sim, kin, dt, &AssistGains { amount: g.assist, upright: 150.0, com: 0.0, damping: 1.0 }, inst.spawn.rotation, Vec3::ZERO)`
por `g.apply_assist(inst, sim, kin, dt)` (novo em `GaitController`). Ela usa a frente da marcha e
o peso `assist_pitch`: nos bípedes a ajuda fica só de lado (a frente-trás é dos músculos), nos
quadrúpedes a ajuda residual é 0,25 (as patas em dobradiça não corrigem o rolamento no trote).
`assist_upright` já não segura a guinada (só a inclinação), então a curva da ação `andar`
funciona mesmo sem essa troca.

## 4. `BodiesExtension::set_excitations` (world/ext/corpos.rs) — replay da política residual — RESOLVIDO

**Resolvido**: `set_excitations` (e o caminho de `InputEvent::Musculos`, que passa por ele)
guarda `2n` valores quando chegam `2n` (força + postura) e `n` nos demais casos.

Pedido original:

Os controladores de marcha e o modo residual da IA mandam `2n` valores (força de cada músculo
seguida do comando de postura, ver `bodies::MuscleDriver`). `set_excitations` corta para `n`
(`r.externas.resize(n, 0.0)`), então um replay gravado com `InputEvent::Musculos` de `2n` valores
perde a postura. Pedido: `let m = if ex.len() >= 2 * n { 2 * n } else { n }; r.externas.resize(m, 0.0);`.
Enquanto isso, o `agents::corpo::CorpoAgente` escreve as `2n` excitações direto em
`BodyRuntime::externas` depois do `apply_input` (o treino e a avaliação ficam certos; só o replay
gravado reproduz com a postura cortada).

## 5. Bípede parado com controle `marcha` (world/ext/corpos.rs) — RESOLVIDO

Resolvido: em `BodyRuntime::control`, um bípede (duas pernas) com `marcha` de velocidade ~0 e sem
ação de andar nem girar usa o `BalanceController` (o mesmo do `equilibrio`); com velocidade ou
giro volta ao `GaitController`. Bípedes que precisam ficar em pé e andar continuam podendo usar o
`marcha_animada`; um corpo com `marcha` que recebe `andar_ate` da navegação passa para ele.

Pedido original:

Com `BodyControl::Marcha { velocidade: 0 }` e sem ação `andar`, um bípede fica na marcha parada
(as duas pernas apoiadas, sem estratégia de tornozelo). Para bípedes, melhor usar o
`BalanceController` quando `g.speed` e `g.turn` são ~0 (como já acontece com o controle
`equilibrio`/`jogador`).

## 6. `no_chao` enterra o corpo em solo granular (world/src/world.rs, `ground_height`) — RESOLVIDO

**Resolvido** para corpos: depois do spawn de um corpo com `no_chao`, `corpos.rs`
(`settle_on_ground`) mede o chão embaixo de cada partícula de contato e de osso dos ossos de apoio
com a sonda grossa `bodies::ground_height` (topo de toda partícula sólida cujo centro fica a até
`raio + 0,75·r` da coluna, colisores por distância com sinal; só até 40 cm acima do fundo da
partícula, para não contar copa de árvore) e sobe o corpo inteiro até a partícula mais enterrada
encostar no chão (nunca desce). O `World::ground_height` da coluna (dono: mundo) também passou a
contar o topo das partículas perto da coluna, e o `Sim::raycast` ficou grosso (1,5× o raio).

Pedido original:

Na cena `criatura_lama`, `ground_height` lança um raio fino de cima para baixo; ele passa entre os
grãos de terra (espaçamento 0,2 m) e acha o colisor de rocha embaixo. A criatura nasce com o
ponto mais baixo em −0,06 m e o topo do solo em volta a 0,21 m: patas e barriga enterradas em
terra solta, por isso ela não saía do lugar (~0,2 m em qualquer controlador). Pedido: medir o chão
com uma sonda grossa (maior topo das partículas num raio de alguns centímetros da coluna, ou um
raio por partícula com o raio somado) em `ground_height`/`chao_na_coluna`. O ambiente
`agents::envs::CorpoEnv` já corrige no seu mundo (`assentar_no_solo`), mas a cena aberta no editor,
no jogo e em `exemplos/criatura` continua enterrando a criatura.

## 7. Calibração dos músculos importados do OpenSim (crate `import`, osim.rs) — RESOLVIDO

Resolvido: `OsimOptions::recalibrar_musculos` (ligado por padrão) chama
`import::osim::recalibrate_muscle` em cada músculo na conversão para `BodyDef`: fibra ótima e folga
do tendão são escaladas pelo mesmo fator `k = caminho_repouso / (fibra·(1 − 0,3·0,5) + folga)`
(mesma convenção do gerador, `REST_ACTIVATION`/`REST_CONTRACTION`), mantendo a proporção
fibra/tendão e a força máxima; a pose de repouso fica segura com ativação 0,3. Teste em
`osim.rs` (`recalibra_pela_ativacao_de_repouso`, com os números do `vasti_r`).

Pedido original:

Com o humano `{"osim": humano_corpo.osim, "mhm": humano.mhm}`, o comprimento do caminho de vários
músculos na pose de repouso do motor está além do comprimento ótimo músculo-tendão:

```
vasti_r      ótimo 0.249  folga 0.138  repouso 0.328   (32% acima do ótimo)
hamstrings_r ótimo 0.466  folga 0.357  repouso 0.474
gastroc_r    ótimo 0.504  folga 0.437  repouso 0.507
```

O solver resolve o músculo como distância ativa com alvo `L* = fibra·(1 − a·c) + folga ≤ ótimo`:
não existe ativação que segure o joelho ou o tornozelo na pose de repouso (a ativação de ponto de
equilíbrio dá 0 para vasti, isquiotibiais e gastrocnêmio), então qualquer controlador por
postura (equilíbrio, marcha, IA no modo λ) deixa o humano sentar/cair para trás em ~1,6 s mesmo
com a ajuda no tronco. O gerador de corpos usa a convenção `fibra ótima = fibra de repouso /
(1 − 0,3 × 0,5)` (repouso alcançável com ativação 0,3). Pedido: na importação (ou no spawn de
corpos importados), recalibrar `optimal_fiber_length`/`tendon_slack_length` pela razão entre o
comprimento de repouso no motor e o do OpenSim (os caminhos em segmentos retos com pontos de
passagem ficam mais longos que os do OpenSim com superfícies de contorno), mantendo a força.
