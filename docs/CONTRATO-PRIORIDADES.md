# Simulação por prioridade

Quando falta tempo, o jogador e o que está perto dele não podem ser os primeiros a
sofrer; o que é pesado e pode esperar roda com atraso ou em metade dos passos.

Base medida: no vale da corrida, carros, colisões, chuva e rivais custam 1,2 ms por passo; 977 partículas de lama, 16 ms.
Hoje tudo anda no mesmo passo, então a lama atrasa o carro.

## 1. Camadas

| Camada | O que entra | Ritmo | Se faltar tempo |
| --- | --- | --- | --- |
| **Principal** | jogador, o que ele dirige ou segura, câmera, o que o toca, projéteis dele | todo passo | nunca reduz |
| **Necessária** | corpos rígidos, personagens e inimigos próximos, regras, gatilhos, vitória e derrota | todo passo | última a reduzir: 1/2 só longe |
| **Normal** | as partículas do `Sim` principal, todas com o mesmo divisor | 1/1 a 1/8 | divisor maior |
| **Pesada** | o que já é separado: regiões reduzidas, clima, navegação, streaming | 1/2 a 1/8, em tarefa própria | 1/8, ou espera |

Na primeira versão há **um divisor só** para o `Sim` principal: água perto e longe se tocam, e ritmos diferentes
pediriam dois `Sim` com fronteira. As assinaturas levam o índice do conjunto para aceitar mais de um depois.

- A camada sai de regras automáticas (distância, visão, contato, quem o jogador usa) e a cena pode fixar
  (`simulacao.prioridade` por entidade). Quem encosta no jogador sobe na hora; desce só depois de 1 s, para não oscilar.
- Partícula dormindo não está em camada nenhuma: não custa.

### Repouso: planta e estrutura intocadas

Planta, casa, muro ou pedra presa ao chão que ninguém toca **não está em camada nenhuma**: dorme na pose em que está,
mesmo com as pontas tremendo ao vento, e o balanço é só desenho. Fica no `Sim`, como obstáculo parado; por isso
colisão, navegação, save e desenho não mudam, e a troca não dá salto. Código: `world::ext::repouso`.

- **Entra:** tem forma própria e partículas fixas no chão, e está calma por 1,5 s. Calma é: até 10% das partículas acima
  de 0,6 m/s, centro andando menos de 8 cm/s e descendo menos de 2, perto da temperatura do ar, sem fogo a 1,5 m, sem enchente no pé e vento
  até 9 m/s.
- **Sai inteira, na mesma pose, no passo do toque:** contato, edição, corte, colisor que muda, calor, fogo perto,
  enchente ou vento forte. Fica pelo menos 3 s acordada antes de poder voltar.
- **Desenho:** `EstadoEntidade::balanco` traz o peso (0 a 1), o vento e o ponto preso ao chão. O peso sobe em 1 s e
  desce em 0,3 s, por cima da pose viva. Casa, muro e planta caída ou cortada têm peso 0. Longe, fora do `Sim`,
  a planta tem peso 1.
- **Determinismo:** a decisão só usa o estado da simulação, e o estado do repouso vai no snapshot e no hash.
- **Depende da `sim`:** `Sim::repousar`, aplicado por ela no começo do passo, porque escrever o sono com um passo em voo
  não é seguro. Sem isso o repouso só vale no motor da CPU. Dela também: líquido que bate não acorda ilha ligada, e
  sólido acorda a partir de 1 N·s.

## 2. Dois relógios

- **Rígido e jogo** (Principal e Necessária): passo fixo, 60 ou 120 Hz, na thread da simulação. **Nunca espera
  partícula.** `sim.step_index` é o passo do jogo e anda a cada um deles.
- **Partículas:** um passo de `divisor × dt`, lançado no passo `k` e aplicado no passo marcado `k + divisor`, com o estado
  que tinham em `k`. O que for editado no meio é somado ao resultado, como o `voo` da `sim` já faz.
- **Não ficou pronto no passo marcado:** o jogo segue, com a força retida, e o resultado entra no próximo múltiplo
  (`k + 2 × divisor`). As partículas andam menos tempo que o jogo; o passo delas nunca cresce para compensar. O
  segundo adiamento seguido sobe o divisor um degrau (1, 2, 3, 4, 8).
- **Contato novo e forte com o jogador** antecipa o próximo passo marcado para o próximo passo do jogo em que o
  resultado estiver pronto. Não espera por ele.

O ganho é tirar o custo das partículas do caminho do carro. O divisor sozinho não promete uma economia igual a ele: um
passo mais longo pede mais subpassos para a mesma estabilidade. A `sim` mede e publica quantos (`subpassos_para`).

### Acoplamento

- **Apoio de sólidos** (caixa ou personagem parado na areia): são as células que o mundo rígido já monta a partir das
  partículas (`rigidos::cenario`), refeitas a cada resultado. O apoio é resolvido a cada passo rígido; por isso não
  afunda nem quica com divisor 4. A força retida não entra em quem está apoiado.
- **Empurrão e atrito de sólidos sem apoio:** o impulso do intervalo é entregue em parcelas iguais nos passos seguintes.
  A soma das parcelas é o impulso recebido.
- **Empuxo e arrasto:** a cada passo rígido, recalculados com o nível e a velocidade do líquido retidos e a pose de
  agora. Aqui o impulso não é conservado de propósito: conservar com a pose velha faz o barco oscilar.
- **Resultado atrasado:** até o passo marcado a força retida vale inteira. Depois dele cai em linha reta até zero em dois
  ciclos: força velha não empurra para sempre.
- **Do corpo para as partículas:** cada `ColisorMovel` leva a pose de `k` e a velocidade média prevista até
  `k + divisor`. O erro da previsão aparece no lançamento seguinte, que parte da pose real.

### Determinismo

- O divisor e cada adiamento dependem do tempo da máquina, então são **entradas gravadas** (`InputEvent::Particulas`, a acrescentar com a ligação no `World`),
  como a troca de `dt`. Replay e retomada as repetem: no passo em que a gravação aplicou, espera-se o resultado.
- Sem janela (testes, treino, exportação de eras): divisor 1 e nenhum adiamento.
- O passo em voo, o ciclo e a força retida entram no snapshot e no hash. O salvamento espera o voo **fora** do passo.

### Interface

Em `world::prioridade` (já no código):

```rust
pub enum Camada { Principal, Necessaria, Normal, Pesada }
pub const DIVISORES: [u32; 5] = [1, 2, 3, 4, 8];

/// Agenda dos passos de um conjunto de partículas. Sem relógio: recebe se o resultado está pronto.
pub struct Ciclo { .. }
impl Ciclo {
    pub fn no_passo(&mut self, passo: u64, pronto: bool) -> Acao;  // começo de cada passo do jogo
    pub fn repetir(&mut self, passo: u64, gravado: Option<Resolucao>) -> Acao;  // replay
    pub fn pedir_divisor(&mut self, divisor: u32);  // vale no próximo lançamento
    pub fn antecipar(&mut self);  // contato forte com o jogador
    pub fn validade(&self, passo: u64) -> f32;  // peso da força retida: 1, caindo a 0
}
pub enum Acao { Seguir, Lancar { passos: u32 }, AplicarELancar { passos: u32 }, Adiar }

/// Impulso de um intervalo entregue em parcelas.
pub struct Parcelas { .. }
```

Na `sim` (a implementar; `conjunto` é sempre 0 na primeira versão):

```rust
impl Sim {
    /// Lança um passo de `passos × config.dt` com o estado de agora, na CPU (tarefa) ou na placa.
    pub fn lancar(&mut self, conjunto: u32, passos: u32);
    /// O resultado do voo já pode ser aplicado sem esperar.
    pub fn voo_pronto(&self, conjunto: u32) -> bool;
    /// Aplica o resultado, esperando se preciso, e preenche `impulsos` e `events`.
    pub fn aplicar(&mut self, conjunto: u32);
    /// Avança `step_index` e `time` de um passo do jogo, sem mexer nas partículas.
    pub fn marcar_passo(&mut self);
    /// Subpassos que um passo de `passos × dt` pede para a mesma estabilidade.
    pub fn subpassos_para(&self, passos: u32) -> u32;
}
/// Líquido em volta de um corpo no fim do intervalo. Campo novo `ImpulsoColisor::liquido`.
pub struct LiquidoRetido { pub nivel: Vec3, pub normal: Vec3, pub velocidade: Vec3, pub densidade: f32 }
```

`Sim::step()` continua: é lançar, aplicar e marcar com `passos = 1`.

Na `rigido`: `receber_impulsos` passa a receber de `world::prioridade` a parcela do passo, e o empuxo sai de uma função da
`sim` com `LiquidoRetido`, a pose e a velocidade de agora.

## 3. Desenho

- Todos usam o mesmo relógio de exibição; cada camada interpola entre os seus dois últimos resultados. O quadro publicado
  traz os dois resultados das partículas e o tempo de jogo de cada um. Isso é o "quadro
  intermediário": a tela continua lisa mesmo com partículas a 30 Hz.
- Câmera e alvo da câmera saem sempre da camada Principal, no mesmo instante.

## 4. Governador

- Orçamento por camada: Principal e Necessária têm o delas garantido; Normal e Pesada dividem o resto.
- Reduz por degraus, da Pesada para cima, e devolve com folga de 3 s. Antes de reduzir ritmo, reduz o que não se vê.
- Só se as duas primeiras não couberem é que o tempo do jogo desacelera, e devagar.
- **Determinismo:** a decisão depende de tempo de máquina, então é ENTRADA gravada (como a troca de `dt` já é): replay e
  jogo salvo repetem as mesmas camadas e divisores. Sem janela, tudo a 1/1.

## 5. Provas

- Corrida no vale com a lama artificialmente 10 vezes mais cara: o carro continua a 120 Hz, sem salto; só a lama perde ritmo.
- Barco sobre água a 1/2 e a 1/4: boia na mesma altura (até 2 cm) e sem tremer.
- Personagem parado e andando sobre areia a 1/2 e a 1/4: não afunda nem quica.
- Resultado que nunca chega: a força retida some em dois ciclos e o jogo segue no ritmo dele.
- Replay com o governador agindo: hash idêntico.
- Orçamento visível no F3 e em `jogo_desempenho`: camada, quantos, ritmo e custo.

## 6. Donos

`mundo` lidera (camadas, dois relógios, governador, replay); `sim` (passo das partículas com divisor, tarefa e força
retida); `rigido` (acoplamento em parcelas); `render` (interpolação por camada); `ferramentas` (F3, editor, MCP).
