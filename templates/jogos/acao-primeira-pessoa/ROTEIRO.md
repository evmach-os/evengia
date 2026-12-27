# Roteiro para estender o Posto Avançado

Para a IA (ou pessoa) que vai mudar este jogo. Leia "Como o jogo funciona", ache a receita e termine
pela "Conferência".

## Mapa

| Arquivo | O que tem |
| --- | --- |
| `cenas/menu.scene.ron` | fundo do menu; é a `cena_inicial` do manifesto |
| `cenas/fase1.scene.ron` | pátio, cartão, portão, rádio, três ondas, extração |
| `cenas/fase2.scene.ron` | corredor e o Comandante (três fases) |
| `controles.ron` | ações e teclas; o jogador anda com `mover` |
| `scripts/Atalhos.cs` | H = kit, 1 a 3 e G = arma |
| `scripts/Pontaria.cs` | conta tiros, acertos e abates nas variáveis da tela de vitória |
| `scripts/BarraDoChefe.cs` | vida do chefe em `chefe_vida`, lida por `ui/chefe.ui.ron` |
| `scripts/AjudaDinamica.cs` | kit e balas extras depois de duas mortes |
| `ui/tema.ui.ron` | título, cores e a cena do botão "Novo jogo" |
| `ui/*.ui.ron` | telas; todas são carregadas juntas |
| `assets/*.glb`, `assets/tex/` | pessoas, de `templates/ferramentas/gente` da engine; o baú, de `gerar_modelos.py` |
| `assets/cenario/*` | árvores, pedras, casas, revestimento das caixas e chão pintado, de `templates/ferramentas/vestir_cenas.py` |
| `testes/*.partida.ron` | partidas automáticas: uma que vence e uma que perde por fase |

## Como o jogo funciona

- **Tudo é dado.** A seção `game` da cena declara armas, combatentes, inimigos, objetivos e finais. As
  listas se ligam por id e por etiqueta (`tags` da entidade).
- **Uma cena por fase.** Cada fase é um mundo novo: inventário e variáveis não passam de uma para
  outra. O que o jogador traz é declarado em `inventarios`. Armas, sons e itens usados nas duas
  fases estão nas duas cenas: mudou num arquivo, mude no outro.
- **Encadeamento.** `vitoria[].saida.proxima` aponta a próxima cena. Sem ela, a tela de
  vitória não mostra "Próxima fase".
- **Morte.** `respawn.ativo` é falso: morrer dispara a derrota, e a tela volta ao último checkpoint.
  Toda fase precisa de um checkpoint em cima do nascimento, senão não há para onde voltar.
- **Primeira pessoa.** A câmera é `Head(entity: "jogador")` e o personagem tem `gira_ao_andar: false`.
- **Barulho.** `sons[].alcance` é até onde os inimigos escutam. Agachado, o jogador é visto de mais
  perto.

## Receitas

### Nova arma do jogador (exemplo: submetralhadora)

1. `itens`: `(id: "sub", nome: "Submetralhadora")`. Munição nova também é item.
2. `sons`: `(id: "tiro_sub", sintese: "tiro", alcance: 25.0)`.
3. `armas`: copie a linha do `rifle`, troque `id`, `nome`, `item`, `som` e os números.
   `modo` é `Raio(...)` (na hora), `Projetil(...)` (viaja) ou `CorpoACorpo(...)`.
4. `combatentes`, regra `lia`: acrescente o id em `armas` (é a ordem de troca).
5. Entregue o item: num baú (`DarItem` e `Equipar`), em `inventarios` ou no `saque` de um inimigo.
6. Tecla direta (opcional): ação `arma_5` em `controles.ron` e uma linha em `scripts/Atalhos.cs`.

Projétil que explode: declare em `projeteis` com `explosao: Some((raio: ..., dano: ...))`. Para
aparecer, dê `modelo: Some(Entidade(id: "molde_x"))` e ponha `molde_x` em `escondidas`.

### Mãos e arma na câmera

`visao_em_primeira_pessoa` da arma aponta para `assets/maos_<arma>.glb`, onde o modelo fica na câmera (`encaixe`, e
`encaixe_mirando` ao mirar), o recuo e os clipes. As mãos saem de `templates/ferramentas/gerar_maos.py`: uma função por arma,
cor da luva e da manga em `CORES`. Modelo seu serve, com a frente em +Z, a origem na empunhadura e clipes com os nomes dos papéis.
`modelo` é a arma como objeto (`prefabs/arma_*.prefab.ron`): cai no chão quando quem a segura morre.

### Novo inimigo

1. Entidade: copie um guarda. As etiquetas ligam as regras: `inimigo` e `guarda` para as contas,
   `atirador` ou `espadachim` para vida e arma. Use `rotation: (0.0, 1.0, 0.0, 0.0)` para virar +Z.
2. `inimigos`: uma regra com `entidade` (patrulha própria) ou `tag` (todos iguais). Vale a primeira
   que casar, então a regra por entidade vem antes da regra por etiqueta.
3. Tipo novo: outra etiqueta, uma linha em `combatentes` e uma arma sem `municao`.
4. Dois inimigos só se ajudam com o mesmo `grupo`; `aviso` é o raio do aviso.

### Nova onda, ou mais ondas

Mude `ondas: Some((quantidade: ...))` nos spawns `onda_oeste` e `onda_leste`. O fim da defesa conta
mortes: `resistir.concluir` precisa de levas × quantidade somadas (hoje 2 × 2 × 3 = 12), e a regra
de música `ondas` usa o mesmo número. Quem nasce em onda usa as etiquetas `onda_*`, porque é
`onda_mortos` que soma.

### Fase de chefe

Em `inimigos`, `fases` vai da maior `vida_abaixo` para a menor. Cada uma pode trocar `arma`,
`velocidade`, `intervalo` e rodar `ao_entrar`. A arma da fase não precisa estar no combatente.

### Nova fase

1. Copie `cenas/fase2.scene.ron` para `cenas/fase3.scene.ron` e troque `nome`, `seed` e o mapa.
2. Na fase 2, ponha `proxima: Some("cenas/fase3.scene.ron")` na vitória.
3. Ajuste `sim.bounds` ao mapa: a navegação só existe dentro dele.
4. Checkpoint no nascimento, `inventarios`, uma derrota e uma vitória alcançáveis.
5. Crie `testes/vencer_fase3.partida.ron` e `testes/perder_fase3.partida.ron`.

### Novo som ou música

Som: uma linha em `sons`, com `sintese` (receita da engine) ou `arquivos: ["audio/x.wav"]`. Receitas:
tiro, tiro_pesado, disparo_arco, espada, soco, acerto, ferido, morte, explosao, recarga, vazia,
coleta, moeda, porta, botao, alavanca, confirmar, cancelar, erro, vitoria, derrota, bipe, largada,
pulo, pouso, agua, fogo, vapor, construir, comer, beber, motor.

Música: a trilha é sintetizada pela engine a partir dos estados `exploracao`, `perigo`, `combate`,
`vitoria` e `derrota`. Para usar arquivos, crie `audio/musica.rules.ron`.

### Nova tela

Crie `ui/minha.ui.ron` com uma tela de `id` único. Tipo `Hud` aparece sempre; `Menu` e `Modal` abrem
com o efeito `MostrarTela(tela: "minha")`. Textos leem variáveis: `"${var.abates}"`.

### Novo script

Uma classe por arquivo em `scripts/`, com `[Script("nome")]`, herdando de `GameScript`. Só escreva
script quando a regra não der conta: ler os dados de um evento, contar tempo entre eventos, escolher
entre muitos alvos. Guarde em `ctx.Vars` o que precisa sobreviver ao checkpoint e retome no evento
`respawn`. Não chame a engine a cada tick se duas vezes por segundo bastarem.

## Cenário

O bloco entre `==== cenário: início ====` e `==== cenário: fim ====` de cada cena, os modelos de
`assets/cenario/` e o chão pintado saem de código, na engine:

- `templates/ferramentas/kit_cenario.py`: as peças (uma função por peça) e a paleta `CORES`;
- `templates/ferramentas/chao_pintado.py`: manchas, trilhas e lajes do chão;
- `templates/ferramentas/vestir_cenas.py`: uma função por cena, que espalha as peças.

`python templates/ferramentas/vestir_cenas.py acao-primeira-pessoa` refaz tudo sem mexer em ids, posições nem colisões das
caixas do jogo. O bloco é reescrito: acrescente à mão fora dele. Para trocar a arte, basta mudar o
`caminho` do modelo e manter `fisica`.

## Limites e armadilhas

- **Navegação:** corpo de 0,3 m de raio e degrau de 0,4 m. Deixe passagens de 2 m ou mais.
- **`velocidade` de inimigo** multiplica a do personagem até 1. Acima de 1,4 ele corre; entre 1 e 1,4
  nada muda.
- **Portas** são `Estatico` movidas por `Deslizar`: assim a navegação e a visão dos inimigos as
  enxergam. `Cinematico` empurra quem está em cima, mas a navegação o ignora.
- **`@ator` numa regra com `evento`** é a origem do evento; os dados dele só chegam a scripts.
- **Alvo de `Interacao`** mede de origem a origem, em 3D: some a altura do objeto ao escolher `alcance`.
- **Aspas em condições:** dentro do texto RON use aspas simples: `"has('jogador', 'cartao')"`.
- **Primeiro que casar vale** em `combatentes` e `inimigos`.
- **Desempenho:** até umas 3.000 partículas ativas. O monte de areia tem perto de 250. Prefira formas
  prontas; não use corpo articulado (`Corpo`).
- **`lod` no manifesto** mantém 140 m ativos. Num mapa maior, aumente ou os inimigos longe dormem.

## Conferência

1. `evengia validar`.
2. No repositório da engine: `cargo run -p exemplos-verif --release --example verificar_projetos -- acao-primeira-pessoa`
   valida e joga todas as partidas de `testes/`, sem janela e sem scripts.
3. As partidas usam as mesmas ações do jogador. `perder` não ataca e morre; `vencer` tem limites de tempo com
   folga. Se uma fase ficou difícil demais para `vencer`, ficou difícil demais.
4. Mudou o mapa? Reveja os pontos de `Ir` e o `alcance` das interações.
