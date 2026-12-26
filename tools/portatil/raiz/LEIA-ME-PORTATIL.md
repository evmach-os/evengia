# Evengia {versao} — portátil

Engine de simulação (materiais, corpos e clima) com o jogo por cima: editor, runtime de jogo,
scripts C# com recarga a quente, servidor MCP para o Claude Code e os projetos de exemplo.
Esta pasta é autocontida: **não precisa instalar nada** (nem Rust, nem .NET, nem o
redistribuível do Visual C++). Tudo roda a partir desta pasta; os caminhos são relativos a ela.

## Requisitos

- Windows 10 ou 11, 64 bits (x64).
- Placa de vídeo com DirectX 12 ou Vulkan (qualquer GPU integrada ou dedicada dos últimos ~8
  anos; drivers atualizados).
- ~2 GB livres (a pasta + caches dos projetos). Teclado e mouse; controle (Xbox/XInput)
  opcional.
- Opcionais: Claude Code (`claude`) para o servidor MCP; motor-llm aberto para o chat e a geração de
  assets; Blender 5.0 ou mais novo para importar FBX, OBJ e `.blend`.

- Seus dados (preferências, opções, controles) ficam aqui mesmo, na pasta `dados\`.
- Apague `portatil.txt` para usar a pasta do Windows (`%APPDATA%\Evengia\`).
- Para trocar de versão, copie a pasta `dados\` para a nova.

Caches, snapshots, replays e saves de cada projeto ficam em
`<projeto>\.evengia\`.

## O que tem aqui

| Pasta / arquivo | O quê |
| --- | --- |
| `bin\evengia-editor.exe` | editor |
| `bin\evengia-runtime.exe` | o jogo sem editor (menus, HUD, áudio, saves) |
| `bin\evengia.exe` | linha de comando: `novo`, `validar`, `rodar`, `empacotar`, `exportar`, `playtest`, `eras`, `mcp`... |
| `bin\evengia-mcp.exe` | servidor MCP do Claude Code |
| `bin\evengia-scripthost.exe` (+ DLLs do .NET) | host dos scripts C# (Roslyn embutido) |
| `exemplos\` | projetos de exemplo (`fase-2d`, `fase-3d`, `humano`, `criatura`, `eras`...) |
| `templates\`, `assets\`, `docs\` | modelo de projeto, cinco modelos de jogo (`templates\jogos\`), biblioteca padrão, documentação |
| `tools\evengia-blender\` | add-on do Blender: programa à parte, licença GPL (veja o `LICENSE` da pasta) |
| `LICENSE`, `LICENCA.md`, `LICENCAS-TERCEIROS.txt` | licença da Evengia (gratuita até US$ 200 mil de receita bruta por ano; depois, com taxa) e das bibliotecas; código-fonte em <https://github.com/evmach-os/evengia> |
| `Abrir editor.cmd` | escolhe um exemplo (ou outra pasta) e abre no editor |
| `Jogar exemplo 2D.cmd` / `Jogar exemplo 3D.cmd` | abrem os exemplos no runtime |
| `Novo projeto.cmd` | cria um projeto do modelo (com `.mcp.json` apontando para este `bin\`) |
| `Registrar no Claude Code.cmd` | `claude mcp add --scope user evengia -- ...\bin\evengia-mcp.exe --projeto <pasta>` |
| `Prompt da Evengia.cmd` | prompt com `bin\` no PATH |

## Como rodar

- **Editor**: `Abrir editor.cmd` (ou `bin\evengia-editor.exe --projeto exemplos\fase-3d`).
  Botão direito + WASD voa; Q/W/E/R trocam a ferramenta; Espaço toca/pausa; Ctrl+Z/Ctrl+Y;
  P (ou Ver → Malhas / partículas) alterna o desenho com malhas e a depuração por partículas.
  A aba "Linha do tempo" tem tocar/pausar, **ritmo da simulação** (Adaptativo ou Fixo com o
  passo escolhido) com as métricas (passo, custo p50/p99, passos/s, latência das entradas) e o
  voltar no tempo.
- **Criar um jogo**: no editor, Novo projeto e escolha um modelo de jogo; ou a aba Chat, com o motor-llm
  aberto. Passo a passo em `docs\GUIA.md`, §23.
- **Jogo**: `Jogar exemplo 2D.cmd` / `Jogar exemplo 3D.cmd` (ou
  `bin\evengia-runtime.exe --projeto <pasta>`). F3 mostra o desempenho (inclusive o ritmo) e,
  com ele aberto, F4 alterna malhas ↔ partículas; F5 salva, F9 carrega, F6 troca a qualidade,
  F11 tela cheia. `--qualidade baixa|media|alta|ultra|auto` e `--placa 1660` (parte do nome) escolhem a
  qualidade e a placa. `--ritmo fixo:100` força passos de
  100 ms (o quadro interpola entre os passos); `--ritmo adaptativo` é o padrão.
- **Linha de comando**: `Prompt da Evengia.cmd`, depois por exemplo
  `evengia validar exemplos\fase-2d`, `evengia novo C:\jogos\teste`,
  `evengia empacotar exemplos\fase-2d --saida fase2d.evpack`.
- **Exportar o jogo**: `evengia exportar <projeto> --nome "Meu jogo" --empresa "Meu estúdio"
  --icone icone.png` monta em `<projeto>\.evengia\exportados\` a pasta e o `.zip` para o jogador:
  executável com nome e ícone próprios, dados empacotados e `LICENCAS.txt`, sem o editor e sem as
  fontes C#. Leia os avisos de licença no fim.
- **Testar as fases**: `evengia playtest <projeto> --todas --min-vitorias 20` joga cada cena sem
  janela e termina com erro se o critério não for cumprido (`--json` para automação).
- **Claude Code**: `Registrar no Claude Code.cmd` (precisa do `claude` no PATH). Projetos
  criados pelo `Novo projeto.cmd` já trazem `.mcp.json` com o caminho absoluto deste
  `evengia-mcp.exe`. Com o editor aberto, o `evengia-mcp` conversa com ele; sem o editor, abre a
  engine sem janela.

Se a pasta for movida, rode de novo o `Registrar no Claude Code.cmd` (o registro guarda o
caminho do `evengia-mcp.exe`).

## Roteiro de testes (outra máquina)

A versão 2 ainda não passou por este roteiro. Anote o que não bater com o "observe". Os logs aparecem na janela de console de cada programa
(o editor também mostra na aba "Logs").

1. **Abrir o editor sem projeto** — `Abrir editor.cmd` → `V`. Observe: a janela abre em menos de
   ~10 s, sem erro de DLL faltando; na primeira vez aparece o assistente de ferramentas externas
   (pode fechar). Feche a janela: o processo termina em ~1 s.
2. **Abrir um exemplo no editor** — `Abrir editor.cmd` → o número de `fase-3d`. Observe: o vale
   com terreno, córrego e personagens aparece no viewport; a barra de status mostra o projeto, o
   passo e `dt ... ms`. Espaço toca: a água corre, os corpos se equilibram. Na aba
   "Linha do tempo", troque o ritmo para "Fixo" e escolha 100 ms: o movimento continua suave
   (sem saltos de 100 ms); as métricas mostram passo 100 ms e ~10 passos/s. Volte para
   "Adaptativo". Arraste o slider "voltar no tempo" para trás: o mundo volta, e o que você
   editou na cena continua lá.
3. **Editar e desfazer** — no editor, selecione uma entidade, mova com o gizmo (W), Ctrl+Z e
   Ctrl+Y. Observe: a entidade volta exatamente ao lugar (entidades "no chão" continuam
   assentadas sobre o terreno, não afundam em y = 0).
4. **Jogar 2D com teclado** — `Jogar exemplo 2D.cmd`. Observe: menu principal com música;
   "Jogar" leva à praia; A/D anda, Shift corre, E interage, Esc pausa; falas com legenda e voz.
   Opções → Controles: escolha "Andar para frente"/"para a esquerda"..., aperte uma tecla nova e
   confirme que ela passa a andar (e que a tecla antiga deixa de andar); "Restaurar controles
   padrão" desfaz.
5. **Jogar 3D com teclado, mouse e controle** — `Jogar exemplo 3D.cmd`. Observe: WASD anda,
   mouse olha, E fala com a Iara; conecte um controle (Xbox): alavanca esquerda anda, direita
   olha, A pula, Start pausa — a dica de botões na tela troca para o controle. F3 mostra
   FPS, o ritmo (passo, p50/p99, passos/s, latência das entradas, alpha); com o F3 aberto, F4
   troca as malhas (pele dos personagens, pedras, árvores) pelas partículas da simulação e
   volta. F5 salva; F9 carrega.
6. **Script C# com o jogo rodando** — com o exemplo 3D aberto no runtime (ou no editor tocando),
   abra `exemplos\fase-3d\scripts\IaraAcompanha.cs` num editor de texto, mude uma mensagem de log
   ou um número e salve. Observe: em ~1–3 s o console mostra a recarga do script (sem fechar o
   jogo); com um erro de sintaxe proposital, o erro aparece na tela com arquivo e linha, e some
   ao corrigir.
7. **Projeto novo** — `Novo projeto.cmd` (nome `teste`, pasta padrão). Observe: o projeto é
   criado em `Documentos\Evengia\teste` e abre no editor com a cena inicial (chão, casa de
   pedra, nuvem de chuva).
8. **Empacotar e desempacotar** — no `Prompt da Evengia.cmd`:
   `evengia empacotar exemplos\fase-2d --saida %TEMP%\fase2d.evpack` e depois
   `evengia desempacotar %TEMP%\fase2d.evpack %TEMP%\fase2d` e
   `evengia validar %TEMP%\fase2d`. Observe: o pacote é gerado, abre numa pasta nova e a
   validação termina sem erros; `bin\evengia-runtime.exe --projeto %TEMP%\fase2d` joga.
9. **Eras** — no editor com um projeto aberto, aba "Linha do tempo": acelere 100 anos com um nome
   de snapshot e abra a era. Ou: `evengia eras --projeto exemplos\eras --anos 100`.
   Observe: termina em segundos, a vegetação e o terreno mudam, a era aparece na lista.
10. **Prints** — no editor, menu "Ver" → print do viewport; no runtime,
    `bin\evengia-runtime.exe --projeto exemplos\fase-2d --print-a-cada 120 %TEMP%\prints`.
    Observe: PNGs gravados na pasta indicada.
11. **Claude Code** (se instalado) — `Registrar no Claude Code.cmd` com a pasta de um projeto;
    depois, numa pasta qualquer, `claude` e `/mcp`. Observe: o servidor "evengia" aparece
    conectado; peça "liste as entidades da cena" e "tire um print do viewport" (com o editor
    aberto no mesmo projeto, a alteração aparece no editor e entra no Ctrl+Z).

12. **Modelo de jogo** — no editor, Novo projeto → "Volta Rápida". Toque no viewport e depois use "Jogar em
    janela". Observe: menu, contagem, rivais correndo, lama segurando o carro, tela de vitória ou derrota.
    Com o F3 aberto, anote quadros por segundo, p99, qualidade e placa.
13. **Exportar** — `evengia exportar` nesse projeto; abra o `.exe` da pasta gerada. Observe: nome e ícone
    próprios, o jogo começa sem `--projeto`, o save volta depois de fechar e abrir, e `LICENCAS.txt` está
    na pasta.
14. **Blender** (se instalado) — arraste um `.fbx` ou `.obj` para o editor; depois "Abrir no Blender", mude
    algo e salve lá. Observe: o modelo aparece com as texturas e a mudança volta ao projeto.

## Problemas comuns

- **"Falha ao criar o dispositivo"/tela preta**: atualize o driver de vídeo; em máquinas
  virtuais sem GPU, o Windows precisa do WARP (DirectX 12 por software), que é lento.
- **Antivírus segurando os .exe**: a primeira execução pode demorar alguns segundos.
- **Placa errada em uso**: escolha no menu de opções do jogo, com `--placa` ou com a variável
  `EVENGIA_PLACA`.
- **Porta ocupada (47960/47961)**: outro editor/runtime aberto; feche-o ou use `--porta`.
