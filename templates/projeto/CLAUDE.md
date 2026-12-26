# {{nome}} — projeto Evengia

Este é um projeto da engine Evengia ({{versao_engine}}): uma simulação de materiais, corpos e
clima (partículas + restrições), com o jogo como camada em cima. Tudo o que o projeto precisa
está nesta pasta; a engine instalada abre, reconstrói os caches e roda.

## Servidor MCP

O `.mcp.json` registra o servidor `evengia` (comando `evengia-mcp --projeto .`, transporte stdio).
Ele conversa com o editor aberto ou abre a engine sem janela. Use as ferramentas do servidor
para ler e mudar a cena, rodar a simulação, tirar screenshots e validar; não edite arquivos
binários à mão. Toda mudança feita pelo MCP entra no desfazer do editor com o autor `claude`.

## Pastas

| Pasta | Conteúdo |
| --- | --- |
| `cenas/` | Cenas autorais `*.scene.ron` (texto, versionável no git) |
| `prefabs/` | Prefabs `*.prefab.ron`: conjuntos parametrizados que se colocam nas cenas |
| `materiais/` | Materiais do projeto `*.material.ron` (substituem os padrão de mesmo nome) |
| `assets/` | Modelos e assets de partículas (`*.glb`, `*.gltf`, `*.asset.ron`, `*.mhm`, `*.osim`) |
| `ui/` | Telas de jogo `*.ui.ron` |
| `scripts/` | Scripts de jogo em C# (recarregados a quente) |
| `audio/` | Sons e músicas |
| `regras/` | Regras de transição de material `*.rules.ron` e regras de jogo |
| `.evengia/` | Caches, snapshots, replays, eras e estado do editor — gerado, fora do git e do pacote |

`projeto.evengia.ron` é o manifesto: versão da engine, versões dos formatos, dependências
externas usadas e a cena inicial.

## Formatos

- Cena `*.scene.ron`: `version`, `nome`, `dim` (`D2` ou `D3`), `seed`, `sim`, `ambiente`,
  `entidades`, `referencias` (outras cenas montadas como regiões), `camera_ativa`, `variaveis`
  e `game` (regras de jogo). Cada entidade tem `id` (único, sem `/`), `nome`, `transform`,
  `tags` e `kind`: `Asset`, `Gerador`, `Sdf`, `Corpo`, `Prefab`, `Camera`, `Fonte` (`Nuvem`,
  `Nascente`, `Vento`, `Ignicao`, `Temperatura`), `PinturaMaterial`, `Marcador`, `Luz`.
- Prefab `*.prefab.ron`: `params` com tipo e padrão, `entidades` (podem ter
  `quando: Some("quebrada == true")` e `chance: Some(0.5)`), textos com `${param}`. Uma
  instância na cena guarda só os parâmetros e as sobrescritas (`overrides`) por id de entidade;
  o resto acompanha o original.
- Geradores (`Gerador(tipo, params)`): `plano`, `caixa_estatica`, `mapa_alturas`, `bloco`,
  `terreno` (mapa de alturas + solo granular em partículas na `regiao_ativa`), `arvore`,
  `rocha`, `agua` (lago, rio, caixa), `sdf`, `spec`, `arquivo` (`*.gen.ron`, `*.sdf.ron`).
  `Corpo(def, controlador)`: `def` é um caminho (`*.body.ron`, `*.mhm`, `*.osim`), um mapa
  com `osim` + `mhm` ou parâmetros do gerador de corpos (`species`, `height`, `mass`...);
  controladores `equilibrio`, `marcha[:padrão[:velocidade]]`, `animacao:<clipe>`, `jogador`,
  `externo`/`ia:<...>`, `nenhum`. A etiqueta `no_chao` assenta a entidade sobre o que estiver
  embaixo; `jogador`/`player` faz dela um foco dos níveis de detalhe.
- Material `*.material.ron`: um material por arquivo (`version: 1`).
- Snapshot `*.evsnap`, replay `*.evreplay` e pacote `*.evpack` são binários gerados pela engine.
- Os textos são RON padrão (sem extensões): variantes que embrulham uma estrutura levam
  parênteses duplos (`Camera((id: "cam", ...))`, `Luz((tipo: Sol, ...))`) e opções de estrutura
  são `Some((min: ..., max: ...))`. Mapas livres (parâmetros, propriedades) são
  `{"chave": valor}`; vetores dentro deles, `(x: 1.0, y: 2.0, z: 3.0)`.
- Unidades SI (metros, quilogramas, segundos, °C); Y para cima; ângulos em graus só em câmeras.
  Em 2D tudo fica no plano `z = 0`.

## Materiais `mb:*`

Objetos vindos do Blender/MPFB trazem materiais com prefixo `mb:` (`mb:carvalho`). A engine tira
o prefixo e procura `carvalho` em `materiais/` e na biblioteca padrão. Nome sem tabela vira o
material `desconhecido` (rosa no editor): crie o `*.material.ron` correspondente.

## Validação

Antes de dar uma tarefa por concluída, valide:

```
evengia validate
```

O validador confere a sintaxe e o esquema de cenas, prefabs e materiais, ids únicos, caminhos
relativos existentes, parâmetros de prefab e câmeras, e mostra cada problema como
`arquivo:linha:coluna: erro[código]: mensagem`. Corrija todos os erros; avisos merecem atenção.

## Regras de segurança

- Todos os caminhos são relativos à pasta do projeto. Caminhos absolutos, `..` que sobem acima
  da pasta e links que levam para fora são recusados (pela engine e pelo servidor MCP).
- Não grave nada fora desta pasta e não mexa em `.evengia/` à mão.
- Blender, MPFB e OpenSim são opcionais: o projeto abre e roda sem eles.
- Sorteios da simulação vêm do `seed` da cena: mudar o seed muda o resultado, de forma
  reproduzível.
