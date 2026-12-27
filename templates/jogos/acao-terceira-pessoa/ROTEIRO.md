# Roteiro para estender O Medalhão do Vale

Para a IA (ou pessoa) que vai mudar este jogo. Leia "Como o jogo funciona", ache a receita e termine
pela "Conferência".

## Mapa

| Arquivo | O que tem |
| --- | --- |
| `cenas/menu.scene.ron` | fundo do menu; é a `cena_inicial` do manifesto |
| `cenas/fase1.scene.ron` | vila, anciã, loja, bandidos, baú, plataformas opcionais |
| `cenas/fase2.scene.ron` | pátio, alavanca, Senhor da Guerra (três fases), prisioneiro |
| `controles.ron` | ações e teclas; o jogador anda com `andar`, relativo à câmera |
| `scripts/Atalhos.cs` | H = poção, 1 = espada, 2 = arco |
| `scripts/ComboDaEspada.cs` | terceiro golpe seguido fere mais; conta em `combo` |
| `scripts/BarraDoChefe.cs` | vida do chefe em `chefe_vida`, lida por `ui/chefe.ui.ron` |
| `scripts/MercadorChama.cs` | o mercador chama quem passa |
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
- **Terceira pessoa.** A câmera é `ThirdPerson(target: "jogador", ...)` e o personagem vira para onde
  anda (`gira_ao_andar`, verdadeiro por padrão).
- **Golpe.** `CorpoACorpo` tem preparo, janela de acerto e espera (`cadencia_s`). Cada golpe acerta
  cada alvo uma vez. O preparo longo do inimigo é o aviso para o jogador sair.
- **Barulho.** `sons[].alcance` é até onde os inimigos escutam. Agachado, o jogador é visto de mais
  perto.

## Receitas

### Nova arma do jogador (exemplo: machado)

1. `itens`: `(id: "machado", nome: "Machado")`.
2. `armas`: copie a linha da `espada`, troque `id` e `nome` e ponha `item: Some("machado")`. Mais dano
   pede mais `preparo_s` e `cadencia_s`.
3. `combatentes`, regra `caio`: acrescente o id em `armas` (é a ordem de troca).
4. Entregue o item: `ofertas` da loja, um baú (`DarItem` e `Equipar`) ou `inventarios`.
5. Tecla direta (opcional): ação `arma_3` em `controles.ron` e uma linha em `scripts/Atalhos.cs`.

O arco é `Projetil`: a flecha está em `projeteis` e a aparência é o molde `molde_flecha`, listado em
`escondidas`. Pente de 1 com `recarga_s` faz o papel do tempo de armar a corda.

### Guarda, esquiva e fôlego

Ficam no combatente `caio` das duas fases (`folego`, `defesa`, `esquiva`); a barra de fôlego do HUD lê
`var.folego`. Quem segura `defender` corta o dano que vem de frente. Se a guarda sobe até `aparar_s` antes do
golpe, ele não fere e o atacante fica `abre_s` sem atacar. A mesma seção serve a qualquer combatente.

### Novo inimigo

1. Entidade: copie um bandido. As etiquetas ligam as regras: `inimigo` e `bandido` (fase 1) ou `guarda`
   (fase 2) para as contas, `espadachim` ou `mosqueteiro` para vida e arma. Use `rotation: (0.0, 1.0, 0.0, 0.0)` para virar +Z.
2. `inimigos`: uma regra com `entidade` (patrulha própria) ou `tag` (todos iguais). Vale a primeira
   que casar, então a regra por entidade vem antes da regra por etiqueta.
3. Tipo novo: outra etiqueta, uma linha em `combatentes` e uma arma sem `municao`.
4. Dois inimigos só se ajudam com o mesmo `grupo`; `aviso` é o raio do aviso.

### Novo personagem com missão

1. Entidade com etiqueta `npc`, sem linha em `combatentes`: ninguém o fere.
2. `dialogos`: nós com `opcoes`; a escolha roda `efeitos` (por exemplo `DefinirVar`).
3. `interacoes`: uma por momento da conversa, com `condicao`. A anciã tem três (pedir, lembrar,
   receber). Ponha `dialog() == ''` na condição para não reabrir no meio da fala.
4. `objetivos`: `concluir` olha a variável que o diálogo mudou; `depende_de` dá a ordem.

### Novo item na loja, ou nova loja

Oferta: `(item: "x", compra: Some(10), venda: Some(4), estoque: Some(3))`; o item precisa estar em
`itens`. O preço sai do item `moeda` do inventário. Loja nova: uma entrada em `lojas` com `entidade`
(vendedor a até 3 m) e uma interação com `MostrarTela(tela: "loja", dados: {"loja": "id"})`.

### Item que cura ou faz algo

`itens` mais uma linha em `usos` com `efeitos`. O jogador usa pelo inventário ou por atalho.

### Plataforma que se move

Entidade `Cinematico` e uma máquina como `balsa`: cada estado chama `Deslizar` ao entrar e troca depois
de `apos_s`, maior que `segundos`. Pulo: 1,2 m de altura e uns 3 m de distância; use degraus de até
0,9 m. A navegação não pula: nada obrigatório pode ficar em cima, ou `vencer` não chega lá.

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
com o efeito `MostrarTela(tela: "minha")`. Textos leem variáveis: `"${var.combo}"`.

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

`python templates/ferramentas/vestir_cenas.py acao-terceira-pessoa` refaz tudo sem mexer em ids, posições nem colisões das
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
- **Aspas em condições:** dentro do texto RON use aspas simples: `"has('jogador', 'medalhao')"`.
- **Primeiro que casar vale** em `combatentes` e `inimigos`.
- **Desempenho:** até umas 3.000 partículas ativas. A água da fonte é limitada a 600. Prefira formas
  prontas; não use corpo articulado (`Corpo`).
- **`lod` no manifesto** mantém 140 m ativos. Num mapa maior, aumente ou os inimigos longe dormem.

## Conferência

1. `evengia validar`.
2. No repositório da engine: `cargo run -p exemplos-verif --release --example verificar_projetos -- acao-terceira-pessoa`
   valida e joga todas as partidas de `testes/`, sem janela e sem scripts.
3. As partidas usam as mesmas ações do jogador. `perder` não ataca e morre; `vencer` tem limites de tempo com
   folga. Se uma fase ficou difícil demais para `vencer`, ficou difícil demais.
4. Mudou o mapa? Reveja os pontos de `Ir` e o `alcance` das interações.
