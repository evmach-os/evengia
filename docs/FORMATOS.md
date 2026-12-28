# Evengia — Referência dos formatos de arquivo

Todos os formatos da engine, com a versão atual, os campos e exemplos tirados dos arquivos reais
do repositório (`templates/projeto/`, `assets/`, `exemplos/`). Os tipos citados são os do código
(crate e caminho entre parênteses) — em caso de dúvida, o código é a fonte da verdade.

- Texto (RON, versionável no git): manifesto, cenas, prefabs, materiais, compostos, regras de
  transição, corpos, geradores, formas SDF, assets de partículas, telas de UI, controles, regras
  de música, aparência de modelos, procedência dos assets, partidas de teste, linha do tempo das eras.
- Binário (gerado pela engine, fora do git): snapshot `*.evsnap`, replay `*.evreplay`, pacote
  `*.evpack`, caches `*.evpart` e `*.evmodelo`, memória compartilhada, política `*.onnx`.

Todo formato tem número de versão. Um arquivo de versão mais nova que a engine é recusado com
mensagem clara; o que acontece com os antigos está em [Migrações](#migrações).

## Sumário

1. [Convenções do RON](#1-convenções-do-ron)
2. [Versões](#2-versões)
3. [Manifesto do projeto](#3-manifesto-do-projeto-projetoevengiaron)
4. [Cena](#4-cena-sceneron)
5. [Seção de jogo da cena](#5-seção-de-jogo-game)
6. [Linguagem de condições](#6-linguagem-de-condições)
7. [Prefab](#7-prefab-prefabron)
8. [Materiais, compostos e regras de transição](#8-materiais-compostos-e-regras-de-transição)
9. [Corpos, geradores, SDF e assets de partículas](#9-corpos-geradores-sdf-e-assets-de-partículas)
10. [Telas de UI](#10-telas-de-ui-uiron)
11. [Controles](#11-controles-controlesron)
12. [Regras de música](#12-regras-de-música-rulesron-de-áudio)
13. [Gerador de mundo](#13-parâmetros-do-gerador-de-mundo)
14. [Formatos binários](#14-formatos-binários)
15. [Pastas de um projeto](#15-pastas-de-um-projeto)
16. [Aparência de modelos](#16-aparência-de-modelos-visualron)
17. [Procedência dos assets](#17-procedência-dos-assets-assetsprocedenciaron)
18. [Testes jogados](#18-testes-jogados)
19. [Partitura (som e música por síntese)](#19-partitura-som-e-música-por-síntese)

---

## 1. Convenções do RON

Os arquivos de texto são [RON](https://github.com/ron-rs/ron) padrão, sem extensões:

- Estruturas: `(campo: valor, ...)`. Campos com padrão podem ser omitidos; campos desconhecidos
  são erro (`deny_unknown_fields`), com linha e coluna.
- Variantes de enum: `Nome`, `Nome(valor)` ou `Nome(campo: valor)`. Uma variante que **embrulha
  uma estrutura** leva parênteses duplos: `Camera((id: "cam", ...))`, `Luz((tipo: Sol, ...))`,
  `Painel((filhos: [...]))`.
- `Option`: `Some(...)` ou `None`. Opção de estrutura: `Some((min: (...), max: (...)))`.
- Vetores (`glam::Vec3`): tupla `(1.0, 2.0, 3.0)`. Quatérnios: `(x, y, z, w)`.
- Mapas livres (parâmetros de gerador, propriedades de marcador, variáveis): `{"chave": valor}`.
  Dentro deles, vetores vão como `(x: 1.0, y: 2.0, z: 3.0)`, listas como `[...]`, mapas como
  `{...}`; números inteiros e reais são distintos (`1` × `1.0`).
- Comentários `//` são permitidos (e usados para documentar as cenas de exemplo).
- Unidades SI (m, kg, s, N), temperatura em °C, ângulos em graus nos dados de autor (câmeras,
  rotações SDF) e em radianos no código. Y para cima, mão direita. No 2D tudo fica em `z = 0`.
- Caminhos sempre relativos à pasta do projeto, com `/`. Caminho absoluto ou `..` que sai do
  projeto é recusado.

Diagnósticos de validação saem como `arquivo:linha:coluna: erro[código]: mensagem`
(`evengia validar`, ferramenta MCP `projeto_validar`, editor). Recursos citados pela seção de jogo
de uma cena ou de um prefab e que faltam no projeto viram **avisos** `aviso[jogo-recurso]`, na
posição do texto citado (`game::rules::recursos::check_resources`): áudio de fala que não existe,
clipe de animação que não é embutido nem está em `animacoes/<nome>.anim.ron`, expressão facial
desconhecida e estado de música desconhecido, sem regra nas regras de música do projeto, com faixa
inexistente ou com o arquivo da faixa faltando. São avisos e não erros: a fase roda sem o recurso
(a fala fica sem som, o clipe ou a expressão são ignorados com aviso no log). Cada nome avisa uma
vez; textos com `${param}` (prefabs) não são conferidos.

## 2. Versões

| Formato | Arquivo | Versão | Tipo no código |
| --- | --- | --- | --- |
| Manifesto | `projeto.evengia.ron` | 1 | `world::ProjectManifest` |
| Cena e prefab | `*.scene.ron`, `*.prefab.ron` | 2 | `world::Scene<G>`, `world::PrefabDef<G>` |
| Material | `*.material.ron` | 1 | `materials::MaterialDef` |
| Composto | `*.composite.ron` | 1 | `materials::Composite` |
| Regras de transição | `*.rules.ron` (em `regras/` ou `materiais/`) | 1 | `materials::RuleSet` |
| Corpo | `*.body.ron` | 1 | `bodies::BodyDef` |
| Gerador | `*.gen.ron` | 1 (`versao`) | `generators::GeneratorSpec` |
| Forma SDF | `*.sdf.ron` | 1 (`versao`) | `generators::SdfSpec` |
| Asset de partículas | `*.asset.ron` | 2 (os de versão 1 continuam lidos) | `generators::ParticleAsset` |
| Telas de UI | `ui/*.ui.ron` | 1 | `ui::UiDocumento` |
| Controles | `controles.ron` | 1 | `game::input::ArquivoControles` |
| Regras de música | `audio/*.rules.ron` (ou `*.music.ron`) | 1 | `audio::MusicRules` |
| Aparência de modelo | `*.visual.ron` | 1 | `visual::arquivo::ArquivoVisual` |
| Procedência | `assets/procedencia.ron` | 1 (`versao`) | `exportar::procedencia::Procedencia` |
| Partida gravada | `testes/*.partida.ron` | 1 | `exemplos_verif::partida::Partida` |
| Parâmetros do gerador de mundo | RON/JSON livre | 1 (`versao`) | `generators::worldgen::WorldGenParams` |
| Linha do tempo das eras | `.evengia/eras/timeline.ron` | — | `world::Timeline` |
| Snapshot | `*.evsnap` | 1, com a simulação na 4 (`sim_core::SIM_FORMAT_VERSION`) | `world::Snapshot` (contêiner `EVSN`) |
| Replay | `*.evreplay` | 2 | `world::Replay` (contêiner `EVRP`) |
| Pacote | `*.evpack` | 1 | `world::project::pack` |
| Cache de partículas | `.evengia/cache/particles/<blake3>.evpart` | 1 | `import` (cabeçalho `EVPA`) |
| Cache de modelos | `.evengia/cache/modelos/<blake3>.evmodelo` | 3 (`visual::VERSAO_FORMATO`) | `import::modelo` |
| Jogo exportado | `jogo.ron` | 1 (`formato`) | `exportar::ManifestoJogo` |
| Marca da exportação | `.evengia-exportacao.json` | — | `exportar::marca` |
| Memória compartilhada | `.evengia/shm/particles.bin` | 1 | `api::shm` (cabeçalho `EVSM`) |

As versões em uso pelo projeto ficam no manifesto (`formatos`).

### Migrações

| Arquivo | O que acontece com o antigo |
| --- | --- |
| Cena e prefab, formato 1 | Migrado na memória ao abrir, com aviso. Só muda quem usa `Asset` com `.glb` ou `.gltf`: a entidade ganha meia volta em Y (o GLB voxelizado passou a olhar para -Z, como os modelos) e continua igual no mundo |
| Cena, formato 0 | Migrada na memória, com aviso |
| Snapshot de outra versão da simulação | Não abre; o erro diz as versões. O arquivo não é alterado, e salvar com o mesmo nome guarda o antigo ao lado como `.antigo` |
| Replay do formato 1 | Não abre: o replay 2 guarda também o motor (CPU ou GPU) da gravação |
| Caches | Descartados e refeitos |

`evengia abrir --migrar` (`Project::migrate`) reescreve cenas e prefabs no formato atual. Do formato 1,
troca só os trechos que mudam: comentários, ordem e formatação ficam. A cópia vai para
`.evengia/migracao/v<versão>/`. Num prefab com o arquivo por parâmetro (`"${modelo}"`), a migração põe
a etiqueta `formato1:frente`, resolvida na instância; não a escreva à mão.

## 3. Manifesto do projeto (`projeto.evengia.ron`)

```ron
(
    version: 1,
    nome: "Enseada do Farol",
    versao_engine: "0.1.0",
    formatos: (cena: 2, material: 1, snapshot: 1, replay: 2, ui: 1, corpo: 1, pacote: 1),
    dependencias_externas: {
        "blender": (usada: false, uso: "Não usado"),
        "claude_code": (usada: true, uso: "Edição assistida pelo servidor MCP da engine (.mcp.json)"),
        "mpfb": (usada: true, uso: "assets/humano.mhm", versao: Some("2.0")),
        "opensim": (usada: false, uso: "Não usado"),
    },
    cena_inicial: "cenas/enseada.scene.ron",
    configuracoes: {"dim_padrao": "2d", "passos_por_segundo": 60},
)
```

| Campo | Significado |
| --- | --- |
| `version` | versão do formato do manifesto |
| `nome` | nome do projeto (aparece no editor, no runtime e na pasta do jogador em `%APPDATA%`) |
| `versao_engine` | versão da engine que gravou; diferença gera aviso ao abrir |
| `formatos` | versões dos formatos usados (cena, material, snapshot, replay, ui, corpo, pacote) |
| `dependencias_externas` | Blender, MPFB, OpenSim, Claude Code: `usada`, `uso`, `versao` opcional. Nenhuma é necessária para abrir e rodar |
| `cena_inicial` | cena aberta pelo editor, pelo runtime e pelo "Novo jogo" do menu. Se ela for só o fundo do menu, `textos: {"cena_inicial": "cenas/fase1.scene.ron"}` em `ui/tema.ui.ron` diz qual o "Novo jogo" abre |
| `configuracoes` | mapa livre; as chaves abaixo são lidas pela engine |

Chaves de `configuracoes` lidas pela engine:

| Chave | Valor | Quem lê |
| --- | --- | --- |
| `modbridge` | `true`/`false` ou o endereço (`"tcp://127.0.0.1:47910"`, só loopback) | `api::ModBridgeConfig::requested`: sobe o adaptador do ModBridge no `evengia-runtime`, no `evengia-editor` e no `evengia servidor` (como `--modbridge`; a opção e `EVENGIA_MODBRIDGE` têm precedência no endereço) |
| `lod` | mapa com os campos de `world::ext::lod::LodConfig` (os que faltam ficam no padrão) | níveis de detalhe do mundo (extensão `lod`); valor inválido vira aviso no log e fica o padrão |
| `id_jogo` | texto com letras, números, ponto e hífen | exportação: identificador fixo do jogo (pasta dos saves). Sem ele, sai do nome e da empresa |
| `rigidos` | `{"distancia_suspensao": 45.0}` | física rígida: distância dos focos, em metros, além da qual um corpo fora das regiões ativas fica suspenso (0 = nunca). O campo `rigidos` da cena tem precedência |

Campos de `lod` (padrões entre parênteses): `tamanho_regiao` (16 m, lado das regiões);
`politica` (`sim_lod::LodPolicy`: `active_radius` 30 m, `reduced_radius` 90 m, `hysteresis` 8 m,
`reduced_every` 4 passos, `merge_factor` 2, `unload_radius` 400 m, `load_radius` 300 m,
`stray_check_every` 10 passos, `aggregate_interval_s` 1 s); `adiar_longe` (`true`: o mundo nasce
no nível certo, com as entidades longe dos focos adormecidas); `orcamento_subidas` (4 regiões por
passo), `orcamento_descidas` (16), `orcamento_disco` (16 leituras e gravações por passo; 0 = sem
limite nos três); `decidir_a_cada` (10 passos); `max_individuos_por_regiao` (4);
`max_particulas_soltas` (4000 por região ao sair do agregado; acima disso as soltas voltam maiores,
com a mesma massa); `pasta_regioes` (padrão `.evengia/regioes`); `especies` (parâmetros da
população agregada por espécie). Exemplo (`exemplos/mundo-aberto/projeto.evengia.ron`):

```ron
configuracoes: {
    "lod": {
        "tamanho_regiao": 8.0,
        "politica": {"active_radius": 4.0, "reduced_radius": 32.0, "hysteresis": 4.0,
                     "unload_radius": 64.0, "load_radius": 48.0},
        "orcamento_subidas": 2,
    },
},
```

O projeto novo (`evengia novo`, editor, `world::Project::create`) vem do modelo
`templates/projeto/`.

## 4. Cena (`*.scene.ron`)

Tipo `world::Scene<G>`; no jogo, `G = game::GameRules`. Exemplo mínimo (`world/src/scene/mod.rs`):

```ron
(
    version: 2,
    nome: "Vale",
    dim: D3,
    seed: 42,
    entidades: [
        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
        (
            id: "casa1",
            transform: (translation: (10.0, 0.0, 4.0)),
            kind: Prefab(caminho: "prefabs/casa.prefab.ron", params: {"material": "pedra"}),
        ),
        (id: "cam", kind: Camera((id: "cam", name: "Principal", mode: Free(position: (0.0, 5.0, 20.0), yaw: 0.0, pitch: -10.0), fov_deg: 60.0, near: 0.05, far: 2000.0))),
    ],
    camera_ativa: Some("cam"),
)
```

### 4.1 Topo

| Campo | Tipo | Padrão | Significado |
| --- | --- | --- | --- |
| `version` | inteiro | — | 2 |
| `nome`, `descricao` | texto | — / `""` | |
| `dim` | `D2` \| `D3` | — | 2D trava as partículas no plano `z = plane_z` |
| `seed` | inteiro | — | todo sorteio da cena deriva dele |
| `sim` | estrutura | ver 4.2 | configuração da simulação |
| `ambiente` | estrutura | ver 4.3 | hora, estação, clima e vento |
| `rigidos` | `Some((distancia_suspensao: 45.0))` | `None` | ajustes da física rígida; ausente = os do projeto |
| `entidades` | lista | `[]` | ver 4.4 |
| `referencias` | lista | `[]` | outras cenas montadas como regiões: `(id, caminho, transform)`; ids ganham o prefixo `id/` |
| `camera_ativa` | `Some("id")` | `None` | câmera ao abrir |
| `variaveis` | mapa | `{}` | variáveis de jogo iniciais |
| `game` | estrutura | vazia | seção de jogo (seção 5) |

### 4.2 `sim`

```ron
sim: (
    dt: 0.016666668,          // passo fixo, s
    substeps: 8,              // subpassos por passo
    iterations: 1,            // iterações do solver por subpasso
    gravity: (0.0, -9.81, 0.0),
    max_velocity: 60.0,       // m/s
    thermal: true,            // calor e umidade
    bounds: Some((min: (-34.0, -9.0, -1.0), max: (38.0, 20.0, 1.0))), // quem sai é removido; área do clima
    plane_z: 0.0,             // plano do 2D
    impact_threshold: 0.05,   // impulso mínimo para evento de impacto, N·s
),
```

Campos omitidos quando valem o padrão: `collision_iterations` (1), `soft_extra_iterations` (`false`) e
`adaptive_substeps` (`true`). Líquidos pedem mais subpassos (8); cenas grandes, menos (4). Corpos
articulados ganham os subpassos extras sozinhos, sem subir os da cena.

### 4.3 `ambiente`

| Campo | Padrão (Temperado) | Significado |
| --- | --- | --- |
| `hora_inicial` | 8.0 | hora do dia ao abrir (0..24) |
| `dia_do_ano` | 80.0 | 0..365 |
| `ano_inicial` | 0 | ano do calendário (eras) |
| `latitude` | -23.5 | graus; negativa = hemisfério sul |
| `clima` | `Temperado` | `Temperado`, `Tropical`, `Arido`, `Frio`, `Polar` (predefinições de temperatura e umidade) |
| `temperatura_media` | 18.0 | °C |
| `amplitude_diaria`, `amplitude_sazonal` | 6.0, 6.0 | meia amplitude, °C |
| `umidade_base` | 0.65 | 0..1 |
| `vento` | `(direcao: (1.0, 0.0, 0.0), velocidade: 2.0, rajada: 1.0)` | vento predominante |
| `aceleracao_tempo` | 1.0 | relógio do mundo (60 = um minuto por segundo simulado) |
| `beira_do_ceu` | nenhuma | a que distância da chuva o céu começa a se fechar, m; ausente = 45 m, ou um quarto do lado da região que chove quando isso dá mais, até 150 m; só o desenho lê |
| `grama` | nenhum | gramado da cena (abaixo); ausente = automático |
| `grade_clima` | ver abaixo | grade grossa do clima (omitida quando é a padrão) |

**Gramado (`grama`, opcional).** A grama nasce sozinha onde o material do terreno cria grama (terra, solo, húmus, campo,
grama) e o clima deixa; nunca em pedra, piso, casa ou rio. Este campo diz qual ela é.

| Campo | Padrão | Significado |
| --- | --- | --- |
| `especie` | `Automatica` | `Gramado` (baixa e fechada), `Campo` (altura da canela), `Alto` (touceiras de meio metro), `Seco` (palha) ou `Automatica` (campo com manchas de capim alto, mais seco no clima seco) |
| `altura` | nenhuma | altura média das folhas, m, até 1,2; ausente = a da espécie |
| `densidade` | 1 | multiplica a quantidade de folhas; 0 = só a cor do chão |
| `cor` | nenhuma | cor linear das folhas vivas; ausente = a da espécie |

```ron
ambiente: (clima: Temperado, grama: Some((especie: Gramado, densidade: 1.2))),
```

Quem passa deita a grama no rumo do movimento. A pisada leve levanta em segundos; a pesada, em minutos; o lugar muito
pisado vira trilha. Isso é estado do mundo e vai no save. O jogador escolhe quanto ver em `Opcao("vegetacao")`: `Simples`
(os tufos de antes), `Baixa`, `Média`, `Alta` (o padrão) ou `Ultra`.

Limite de hoje: o gramado de folhas não queima, não corta e não molha. O fogo passa por ele sem mudar as folhas, e a
lâmina e a água também. O material `grama` posto na cena em partículas (feno, fardo) reage a tudo isso.

`grade_clima` (`world::ClimateConfig`): `celula` (16 m), `area` (`None` = limites da simulação),
`passo` (1 s), `material_agua` (`"agua"`), `raio_gota` (0.05 m), `velocidade_gota` (6 m/s),
`altura_chuva` (20 m), `max_gotas_por_passo` (64), `max_agua_viva` (20 000), `taxa_evaporacao`,
`velocidade_parada`, `temperatura_evaporacao_min`, `tau_superficie`, `profundidade_superficie`,
`tau_ar`, `tau_umidade`, `limiar_chuva`, `ganho_pressao`, `max_campos_vento`.

### 4.4 Entidades

```ron
(
    id: "fogueira",                  // único na cena, sem "/"
    nome: "Fogueira do acampamento", // opcional
    transform: (translation: (-29.5, 0.25, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0)), // opcional
    tags: ["fogo"],                  // opcional
    kind: Gerador(tipo: "bloco", params: {"material": "madeira", "tamanho": (x: 1.2, y: 0.5, z: 0.2), "raio": 0.05}),
)
```

Etiquetas com efeito na engine: `jogador`/`player` (entidade do jogador e foco dos níveis de
detalhe), `no_chao` (assenta a entidade sobre o que estiver embaixo ao montar o mundo),
`da_passagem` (personagem parado e sem ordem sai da frente de quem encosta nele, em 3D, se houver piso
seguro ao lado; quem segue alguém com `andar_ate` dá passagem sempre),
`chama:material` ou `chama:material:kW` num `Emissor` (enquanto ele está ligado, é desenhado como a chama desse
combustível, com a potência dada ou 30 kW, no lugar das partículas dele: `chama:madeira:40`),
`importante` (identidade preservada nos níveis de detalhe), `sempre_ativo` (o corpo rígido não é
suspenso longe do jogador), `passagem` (construção por onde se passa: dormindo longe do jogador, continua
servindo de chão; a de `montagem` `ponte` já conta). Só em prefabs: `quando` e `chance`
(seção 7).

Tipos (`kind`, `world::EntityKind`):

| Tipo | Forma | Significado |
| --- | --- | --- |
| `Asset` | `Asset(caminho: "assets/pedra.asset.ron", materiais: {"mb:carvalho": "pinho"})` | asset em **partículas**; malhas são voxelizadas (`.glb`, `.gltf`, `.mhm`, `.osim`, `.body.ron`, `*.sdf.ron`, `*.gen.ron`, `.asset.ron`, `.evpart`) |
| `Gerador` | `Gerador(tipo: "...", params: {...})` | gerador procedural (4.5) |
| `Sdf` | `Sdf(forma: {...}, material: "pedra")` | forma por campo de distância preenchida de partículas (9.3) |
| `Corpo` | `Corpo(def: ..., controlador: Some("jogador"))` | corpo articulado (4.6) |
| `Prefab` | `Prefab(caminho: "prefabs/concha.prefab.ron", params: {...}, overrides: {...})` | instância de prefab (seção 7) |
| `Camera` | `Camera((id, name, mode, fov_deg, near, far))` | câmera (4.7) |
| `Fonte` | `Fonte(Nuvem(...))` | fonte ou condição de clima (4.8) |
| `PinturaMaterial` | `PinturaMaterial(regiao: Caixa(min: ..., max: ...), material: "areia", apenas: Some("terra"))` | troca o material do terreno e do que está solto na região; com `apenas`, o de tudo o que é daquele material, objetos inclusive (`Caixa`, `Esfera(centro, raio)`, `Poligono(pontos, y_min, y_max)`) |
| `Modelo` | `Modelo((caminho: "assets/caixa.glb", material: "madeira", ...))` | malha com textura, que não vira partículas; pode ter física, personagem, veículo e animação (4.9) |
| `Sprite` | `Sprite((imagem: "assets/heroi.png", ...))` | imagem num plano, inteira ou em folha de quadros (4.9) |
| `Emissor` | `Emissor((taxa: 40.0, ...))` | efeito só visual (4.9) |
| `Marcador` | `Marcador(tipo: "item", props: {"item": "chave"})` | ponto de jogo (spawn, item, porta, NPC sem corpo...). Com `props.visual` (imagem ou modelo) é desenhado; sem, só aparece como ícone no editor |
| `Luz` | `Luz((tipo: Ponto, cor: (1.0, 0.9, 0.6), intensidade: 400.0, alcance: 30.0, angulo_deg: 45.0, sombras: false, acompanha_sol: false))` | `Sol`, `Ponto`, `Holofote`, `Ambiente`. `intensidade` em lux no sol e em candelas em ponto e holofote |

### 4.5 Geradores

| `tipo` | Parâmetros | Resultado |
| --- | --- | --- |
| `plano` / `chao` | `material` (`terra`), `altura` (0), `normal` (Y) | colisor plano |
| `caixa_estatica` | `material` (`pedra`), `meia` (0.5³) | colisor de caixa (gira com a entidade) |
| `mapa_alturas` | `material`, `nx`, `nz`, `celula` (1 m), `alturas` (`nx*nz`, linha a linha, x mais rápido) | colisor de alturas a partir da posição da entidade |
| `bloco` | `material`, `tamanho` (vetor), `raio` (0.05), `fase` (`liquido`/`solido`/`gas`), `temperatura`, `umidade`, `velocidade`, `ligado`, `rigidez` (0.9), `quebra`, `rigido`, `fratura`, `importante` | retícula de partículas |
| `terreno` | `parametros` (`generators::TerrainParams`: `tamanho`, `resolucao`, `origem`, `seed`, `oitavas`, `frequencia`, `lacunaridade`, `ganho`, `escala_altura`, `cristas`, `distorcao`, `rocha`, `camadas`, `leitos`: rios e bacias escavados, cada um com `pontos` (o `y` é o fundo), `larguras` do fundo e `margem`), `regiao_ativa` (`{"min": ..., "max": ...}`), `espacamento_solo`, `borda_cheia` (`false`; `true` enche também a rampa em volta da região, e o solo fica rente ao terreno, sem placa saltada), `material_solo` (material dos grãos no lugar do das camadas), `umidade` | colisor de alturas + solo granular em partículas só na região ativa |
| `arvore` | `generators::TreeParams`: `especie` (`Carvalho`, `Pinheiro`, `Betula`), `idade_anos`, `seed`, `espacamento`, `folhas`, `folhas_por_ponta`, materiais de casca/cerne/folha, `agrupamento`, `rigidez_grupos`... | árvore de partículas com casca, cerne e folhas. Também os arbustos (abaixo) |
| `arvore_cenario` | os de `arvore`, mais `colisor` (padrão `true`: segura corpos e câmera pelo tronco; `false` = só desenho) | a mesma árvore só no desenho, sem partículas: balança com o vento, mas não corta, não queima e não cai. As de mesmos parâmetros partilham a malha: numa mata, poucas idades e sementes, e a variedade por giro e escala. Só aqui a `especie` aceita também `Coqueiro` (estipe curvo com anéis, folhas longas e cocos; valem `idade_anos`, `seed`, `folhas` e os materiais de casca e folha): na `arvore`, ela é erro no `validar` |
| `mata` | `generators::mata::MataParams` (abaixo) | milhares de árvores de cenário numa entidade só, plantadas por semente numa área |
| `rocha` | `generators::RockParams`: `tamanho`, `espacamento`, `seed`... | rocha rígida |
| `agua` | `tipo`: `lago` (`contorno` em volta da posição, nível = altura da entidade, `profundidade_max`), `rio` (`pontos`, `larguras`, `profundidade`; com `corrente`, veja abaixo), `caixa` (`meia`); `material` (`agua`), `espacamento` (0.25), `max_particulas` (20 000), `nivelada` (`false`; `true` conta as camadas da superfície para baixo e não deixa partícula nascer dentro do barranco, e a água assenta enquanto a cena carrega: abre parada, em vez de balançar por segundos) | partículas líquidas do fundo (o que estiver embaixo) até a superfície |
| `agua_cenario` | uma forma só, em volta da posição (nível = altura da entidade): `raio` (disco, m), `tamanho` (`(x, z)`, m) ou `contorno` (pontos, o `y` não conta); `material` (`agua`), que dá a cor | só a superfície, com o visual da `agua`: ondas leves e beira que encosta no chão. Sem partículas nem física: ninguém nada, boia, bebe ou se molha nela. O fundo é o que a cena puser embaixo: quanto mais longe, mais fechada a cor. Numa cena com terreno, o chão que continua até o horizonte pode cobrir um mar mais baixo: `horizonte: Desligado` em `ambiente` |
| `construcao` | `generators::construcao::ConstrucaoSpec`: `montagem` (`casa`, `ponte`, `parede_alvenaria`, `parede_madeira`, `piso`, `telhado`, `chamine`, `fundacao`, `barraca`, `tenda`, `cerca`, `lenha`), `material` (`madeira`, `pedra`, `tijolo`...), `material_madeira`, `material_telhado`, `ligante`, `comprimento`, `largura`, `altura`, `espessura`, `andares`, `com_chamine`, `porta`, `janelas`, `quebrada`, `corrimao`, `estilo` (`toras`, `arco`, `lajes`, `irregular`), `inclinacao_graus`, `raio`, `seed`, `pecas_soltas` (0 ou vazio = padrão da montagem) | construção de peças reais (tijolos, blocos, tábuas, vigas, caibros, ripas, telhas, toras) unidas por ligante (seção 8.4) |
| `sdf` | `generators::SdfSpec` | forma SDF |
| `spec` | `generators::GeneratorSpec` inteiro | qualquer gerador descrito em RON |
| `arquivo` | `caminho` (`*.gen.ron` ou `*.sdf.ron`) | gerador lido de arquivo |

**Arbustos.** São espécies da `arvore` e da `arvore_cenario`, com vários caules saindo do chão. Em partículas, a
touceira se divide onde é cortada, e os galhos cedem mais que os de uma árvore. No cenário eles
nascem sem `colisor` (ligue com `colisor: true`) e abrem passagem: os ramos se afastam dos pés de quem passa e
voltam em poucos segundos. Nenhuma folha atravessa a flor da própria planta: ela se vira, recua ou encurta. Quem diz onde alguém pisou é a memória do chão, que só existe em terreno que cria
vegetação; em areia e pedra os ramos não se mexem.

| `especie` | porte adulto | flor ou fruto |
| --- | --- | --- |
| `Samambaia` | 0,5 m | não tem; as frondes de baixo secam, as novas nascem enroladas no meio |
| `Lavanda` | 0,55 m | espigas roxas |
| `Cotoneaster` | 0,4 m, rasteiro | frutos vermelhos |
| `Buxo` | 1 m | brotação verde-clara |
| `AlecrimDoCampo` | 1,5 m | capítulos brancos e palha |
| `Azaleia` | 1,2 m | flor rosa, vermelha ou branca, conforme a semente |
| `Aveleira` | 3,3 m | avelãs |
| `Hibisco` | 2,3 m | flor grande vermelha, rosa, amarela ou branca, conforme a semente |
| `Sabugueiro` | 3 m | flores creme em prato |
| `Bambu` | 3,5 m | não tem; um pouco de folha seca |

`idade_anos` dá o porte, `seed` a forma, `vico` (0 a 1, padrão 1) quanto há de galho e folha, e `floracao` (0 a 1,
padrão 0.5) quanto há de flor ou fruto. Os dois últimos só valem para arbustos.

Limites do arbusto em partículas (`arvore`):

- Numa ventania de 14 m/s por 30 s, `Sabugueiro` e `Bambu` ainda podem perder uma partícula em mais de cinco mil.
- Uma copa em chamas pesa: na CPU, com um arbusto só, cada passo leva de dezenas a centenas de ms até o fogo acabar,
  cerca de meio minuto. Perto de fogo, prefira `arvore_cenario`, que não queima.

**Mata por área.** Uma `arvore_cenario` por árvore serve para um jardim; numa mata, a cena, o save e a
abertura pagariam por entidade. O gerador `mata` guarda só a definição, e o plantio sai dela e do terreno da
cena, sempre igual:

```ron
(
    id: "mata",
    transform: (translation: (2000.0, 0.0, 2000.0)),
    kind: Gerador(tipo: "mata", params: {
        "seed": 7, "tamanho": [4000.0, 4000.0], "densidade": 110.0,
        "especies": [
            {"especie": "Carvalho", "altitude": [-20.0, 170.0], "umidade": 0.45, "idades": [5.0, 12.0, 18.0]},
            {"especie": "Pinheiro", "altitude": [90.0, 640.0], "umidade": 0.35, "idades": [5.0, 12.0, 18.0]},
        ],
        "livres": [{"centro": [3000.0, 2400.0], "raio": 38.0}],
        "evitar": [{"tag": "estrada", "folga": 3.5}, {"tag": "rio", "folga": 2.0}],
    }),
)
```

| Parâmetro | Padrão | O que faz |
| --- | --- | --- |
| `seed` | 1 | semente: a mesma dá a mesma mata |
| `tamanho` | `[100, 100]` | retângulo (x, z) em volta da entidade, m |
| `contorno` | vazio | polígono (x, z) em volta da entidade, no lugar de `tamanho` |
| `densidade` | 110 | árvores por hectare no miolo dos grupos (até 400) |
| `escala` | 90 | tamanho dos grupos e das clareiras, m |
| `clareiras` | 0.4 | parte da área aberta, 0 a 1 |
| `mudas` | 0.3 | mudas entre as crescidas e na beira dos grupos |
| `inclinacao` | `[18, 38]` | graus: cheia até a primeira, nenhuma árvore a partir da segunda |
| `umidade` | 0.4 | umidade longe da água; perto de rios e lagos (`agua`) sobe |
| `especies` | as três | `especie` (o coqueiro e os arbustos não), `peso`, `altitude` (m, no mundo), `umidade` preferida, `idades` (da mais nova para a mais velha) |
| `formas` | 2 | formas diferentes de cada espécie e idade |
| `espacamento` | 0.2 | o da `arvore`, para montar as formas |
| `livres` | vazio | círculos sem árvores (`centro` x, z no mundo; `raio`) |
| `sub_bosque` | nenhum | arbustos embaixo das árvores: `densidade` por hectare (0; até 1500) e `especies`, no mesmo formato (vazio = samambaia, azaleia e aveleira). As árvores da mata continuam as mesmas com ou sem ele |
| `evitar` | vazio | contorna as entidades com a `tag`, a `folga` metros da forma delas: contorno de pintura e de lago, traçado de rio, ou o ponto |
| `colisor` | `true` | o tronco segura corpos e câmera |

- As árvores são de cenário: não cortam, não queimam e não caem. As `arvore` de partículas da cena continuam
  como são; ponha a etiqueta delas em `evitar`.
- O corpo do tronco só existe num raio de 16 a 32 m de jogadores, personagens, veículos e corpos que se movem.
  Além disso, um raio ou um projétil passa pelo tronco.
- Cada espécie × idade × forma é uma malha na memória: 18 formas dão uma mata variada, com giro, tamanho e cor
  de cada árvore. Longe, a copa fica com menos cartões e maiores, aos poucos.
- Os arbustos do sub-bosque não têm corpo, abrem passagem como os de `arvore_cenario` e somem aos poucos entre 60 e
  85 m, onde têm poucos pixels.
- Até 200 mil plantas por mata, com os arbustos. O chão é o dos mapas de alturas e planos da cena; onde não há, não nasce árvore.
- Só em 3D.

**Rio com corrente.** Com `corrente` (m/s, até 4; só em 3D), o rio é desenhado inteiro e só o trecho perto do
jogador tem água simulada: entra numa ponta, corre e sai na outra, e o trecho anda com ele. É a mesma água de
qualquer outra: molha, apaga, faz boiar e leva o que cai nela. `janela` (30) é o comprimento desse trecho, em
metros, e `espacamento` e `max_particulas` valem para ele: são os números que decidem o custo. `pontos` fica no
nível da água, `larguras` deve chegar às margens, e o barranco precisa de uns 50 cm acima da água para ela não
transbordar. O trecho não passa de um degrau no nível (uma queda), nasce com o jogador a 18 m da margem e some a 26 m.
Fora dele não há partículas: só os personagens sentem a água, pela definição.

**Sem sobreposição ao nascer.** Duas partículas no mesmo lugar são separadas pelo solver num
subpasso, e saem a metros por segundo (a água "espirrava para todo lado" no início e depois o
resto se juntava). Por isso: material solto (água, solo, areia) não nasce onde já há partículas
— dois geradores de água que se encostam (fim de um rio dentro de um lago) dividem o volume, e
o primeiro da cena fica com a parte comum; um objeto com forma (pedras, lenha, construções,
árvores) que nasce dentro de material solto o desloca (o solo ou a água sob ele somem); e
partícula solta que nasceria enterrada num colisor (a margem inclinada de um rio, a borda de
uma região ativa) já nasce encostada nele. O diagnóstico da partida de `prints_exemplo`
([COMO-RODAR.md](COMO-RODAR.md)) mostra o que ainda sai rápido no começo.

Exemplo (terreno com solo úmido, `exemplos/criatura/cenas/criatura_lama.scene.ron`):

```ron
kind: Gerador(
    tipo: "terreno",
    params: {
        "parametros": {
            "tamanho": (24.0, 24.0), "resolucao": 0.5, "origem": (x: -12.0, y: 0.0, z: -12.0),
            "seed": 3, "oitavas": 3, "frequencia": 0.06, "escala_altura": 0.4,
            "cristas": 0.0, "distorcao": 0.0, "rocha": "pedra",
            "camadas": [{"material": "terra", "espessura": 0.4, "variacao": 0.0, "inclinacao_max": 60.0, "granular": true}],
        },
        "regiao_ativa": {"min": (x: -2.5, y: -3.0, z: -3.0), "max": (x: 2.5, y: 4.0, z: 4.5)},
        "espacamento_solo": 0.2,
        "umidade": 0.34,
    },
),
```

### 4.6 Corpos

`def` aceita quatro formas:

| Forma | Exemplo |
| --- | --- |
| caminho de arquivo | `def: "assets/humano.mhm"` (MPFB → parâmetros do gerador), `"assets/perna.osim"` (OpenSim), `"corpos/lobo.body.ron"` |
| OpenSim + MPFB | `def: {"osim": "assets/humano_corpo.osim", "mhm": "assets/humano.mhm", "seed": 1}` — esqueleto e músculos do OpenSim na altura, massa e carne do MPFB |
| definição completa | mapa com `bones`, `joints`, `muscles`... (`bodies::BodyDef`) |
| parâmetros do gerador | `{"species": "Humanoid", "height": 1.72, "mass": 68.0, "age": 30.0, "muscle_strength": 1.0, "fat": 1.0, "proportions": {"legs": 4.0}}` (`Humanoid`, `Quadruped`, `Critter`, `Worm`) |

Chaves extras em qualquer forma de mapa: `especie` (nome na população agregada), `importante`,
`seed`, e as da carne:

| Chave | Padrão | Efeito |
| --- | --- | --- |
| `carne` | `true` | carne ligada aos ossos, preenchendo o volume da pele. `false` deixa só os ossos (para treino barato; não use em cena de jogo) |
| `carne_capsulas` | `false` | `true` = carne em cápsulas em volta dos ossos (mais leve) em vez de preencher a pele |
| `ligamentos` | `true` | `false` tira a cápsula articular (ligamentos) das articulações |
| `espacamento_carne` | o da definição | espaçamento das partículas da carne, m |
| `recalibrar_musculos` | `true` | corpos do OpenSim (`osim`): fibra ótima e folga do tendão escaladas pelo caminho de repouso no motor, para a pose de repouso ficar segura com ativação 0,3 (`import::osim::recalibrate_muscle`). `false` mantém os valores do arquivo (políticas treinadas sem a recalibração, como a do exemplo `humano`) |
| `aparencia` | nenhum | modelo `.glb`/`.gltf` que veste o corpo no lugar da pele (só humanoide). Veja abaixo |

**`aparencia`** — `def: {"species": "Humanoid", "height": 1.7, "mass": 68.0, "aparencia": "modelos/tecela.gltf"}`.
Num corpo que vem de um arquivo só: `def: {"arquivo": "assets/humano.mhm", "aparencia": "..."}`.
Só desenho: a simulação é a mesma com ou sem a chave, e cada osso do corpo leva a junta de mesmo nome.

- O modelo é uma malha com esqueleto, em pé, de frente para +Z, com as 17 juntas do humanoide: `pelvis`,
  `spine_01`, `spine_02`, `neck_01`, `head` e, com `_l` e `_r`, `upperarm`, `lowerarm`, `hand`, `thigh`, `calf`
  e `foot`. A pose dos braços é livre; com um clipe `parado`, o corpo em repouso fica com os braços desse clipe, e
  braço que o corpo não simula (esqueleto do OpenSim) pende do ombro quando o tronco inclina. Toda malha fica presa ao esqueleto; as outras juntas são recusadas.
- O modelo é ajustado à altura do corpo e guarda as próprias proporções; só braços e pernas esticam até o
  comprimento do osso. Membro fora de 60% a 160% da proporção dele: o modelo é recusado.
- Modelo que falta, está quebrado ou não serve: aviso no log com o motivo, e fica a pele comum.
- Longe da câmera ele usa os níveis de detalhe do modelo (`nome_lod1`, ou os gerados na importação), com
  folga na troca.
- Marcas de ferimento ficam presas ao osso atingido.
- Imagens iguais em modelos diferentes ocupam a memória de vídeo uma vez só. Para variar a cor de uma roupa,
  use a mesma imagem com outra cor base no material.
- Limites: corpo que perde partículas volta à pele comum; não há tampa no corte nem membro separado vestido.

A pele (malha visual ligada aos ossos, `bodies::skin`) vem junto: o humanoide usa a malha base
do MakeHuman (CC0, `assets/modelos/humano_base.evhm`; origem e licença em
`assets/modelos/LICENCA-MakeHuman.md`) ajustada ao esqueleto (altura, idade, proporções; gênero,
idade, peso e músculo pelos alvos macro do MakeHuman); quadrúpedes, criaturas, vermes e modelos
do OpenSim ganham pele procedural (união suave das cápsulas dos ossos → marching cubes). A carne
é amostrada dentro dessa pele.

Controladores (`world::BodyControl`, texto do campo `controlador`):

| Texto | Comportamento |
| --- | --- |
| ausente, `equilibrio`, `roteiro` | fica em pé (controlador de equilíbrio) |
| `nenhum` | músculos relaxados (boneco de pano) |
| `marcha_animada` (`animada`, `assistida`) | locomoção assistida por animação (`bodies::AnimatedLocomotion`): cápsula conduz a raiz, ciclo de marcha procedural com IK de pé, a física segue a pose; derruba com impacto forte e levanta sozinho |
| `marcha[:padrão[:velocidade]]` | anda sozinho pelos músculos (**alpha**, docs/IA-LOCOMOCAO.md); padrões `auto`, `passo`, `trote`, `esquipado`, `salto`, `ondulacao` |
| `marcha_musculos[:padrão[:velocidade]]` | a mesma marcha dos músculos, explícita: não é trocada pela `marcha_animada` quando a navegação manda andar |
| `animacao:<clipe>[:peso]` | clipe como alvo dos músculos sobre o equilíbrio |
| `jogador` | ações do jogador: `andar` (y = frente, x = virar; na marcha animada y até 2 = correr, negativo = de costas), `correr`, `virar`, `parar`, `pular`. Em corpo com pernas anda pela `marcha_animada` |
| `externo`, `ia:<arquivo.onnx>` | excitações vindas de fora; `ia:` é executado pela extensão de políticas do crate `agents` (ver docs/IA.md) |

### 4.7 Câmeras

```ron
(id: "cam_3p", kind: Camera((id: "cam_3p", name: "Terceira pessoa",
    mode: ThirdPerson(target: "bento", distance: 5.0, height: 1.8, min_distance: 1.0, spring: 6.0, yaw: 0.0, pitch: -15.0),
    fov_deg: 60.0, near: 0.05, far: 500.0))),
```

| Modo | Campos |
| --- | --- |
| `Head(entity)` | olhos do corpo ou do personagem (primeira pessoa: o próprio modelo só projeta sombra) |
| `ThirdPerson(target, distance, height, min_distance, spring, yaw, pitch)` | braço de mola com colisão. Nasce atrás do alvo e gira pelo olhar do jogador, não pela rotação do corpo |
| `FixedLookAt(position, target)` | parada, girando para acompanhar o alvo |
| `Fixed(position, rotation)` | travada |
| `Orbit(center: Point((x, y, z)) \| Entity("id"), radius, height, speed_deg_s)` | gira em torno |
| `Rail(points, look: Forward \| Entity("id") \| Point((...)), duration_s, looped)` | trilho Catmull-Rom (cinemáticas) |
| `Free(position, yaw, pitch)` | voo livre |
| `Side2D(target, half_height, bounds: Some(((xmin, ymin), (xmax, ymax))))` | 2D lateral |
| `Top2D(target, half_height, bounds)` | 2D de cima |

Transição entre câmeras (`world::CameraTransition`): `Cut` ou `Smooth(duration_s: 1.5)`.

### 4.8 Fontes e condições de clima

```ron
kind: Fonte(Nuvem(umidade: 1.0, altitude: 7.0, area: (8.0, 11.0), taxa: 600.0, deriva: false)),
kind: Fonte(Nascente(taxa: 4.0, material: "agua", velocidade: (0.6, 0.0, 0.0))),
kind: Fonte(Vento(direcao: (1.0, 0.0, 0.2), velocidade: 6.0, rajada: 3.0, area: Some((5.0, 6.0, 15.0)))),
kind: Fonte(Ignicao(pos: (0.0, 0.0, 0.0), temperatura: 800.0, raio: 0.6, instante: 3.0)),
kind: Fonte(Temperatura(curva: (base: Some(25.0), por_hora: [(6.0, -4.0), (15.0, 5.0)], por_estacao: []), area: None)),
```

| Fonte | Campos |
| --- | --- |
| `Nuvem` | `umidade` (0..1), `altitude` da base sobre a entidade, `area` (meias dimensões x, z), `taxa` (mm/h), `deriva` (levada pelo vento) |
| `Nascente` | `taxa` (L/s, vazão contínua enquanto a simulação toca), `material` (`agua`), `velocidade`. Cada gota nasce num ponto livre da boca (raio de 3 gotas); com a boca toda ocupada, a vazão espera a água escoar (guarda até meio segundo dela) em vez de empilhar partículas |
| `Vento` | `direcao`, `velocidade` (m/s), `rajada`, `area` (meias dimensões; ausente = global) |
| `Ignicao` | `pos` (local), `temperatura` (°C), `raio` (0.5 m), `instante` (s de simulação) |
| `Temperatura` | `curva` (`base`, `por_hora`, `por_estacao`: pontos de deslocamento em °C, cíclicos), `area` |

### 4.9 Modelos, sprites e emissores

Entidades que não são feitas de partículas (`world::scene::hibrido`), mas colidem e trocam forças com
elas. Todos os campos têm padrão; mostre só o que muda.

```ron
// caixa que cai, boia e é empurrada pela água
(id: "caixa", transform: (translation: (0.0, 3.0, 0.0)),
 kind: Modelo((caminho: "forma:caixa", material: "madeira", fisica: Some((tipo: Dinamico))))),

// personagem com animação
(id: "jogador", tags: ["jogador"],
 kind: Modelo((caminho: "assets/heroi.glb", material: "carne",
    personagem: Some((velocidade: 4.0, corrida: 7.0)),
    animacao: Some((inicial: "parado"))))),

// porta com dobradiça presa ao mundo
(id: "porta", kind: Modelo((caminho: "assets/porta.glb", material: "madeira",
    fisica: Some((tipo: Dinamico)),
    juntas: [(tipo: Dobradica(eixo: (0.0, 1.0, 0.0), limites: Some((0.0, 100.0))), ancora: (-0.5, 0.0, 0.0))]))),
```

**`ModeloDef`**

| Campo | Padrão | Significado |
| --- | --- | --- |
| `caminho` | — | `.glb`, `.gltf`, `.fbx`, `.obj` ou `.blend` do projeto (os três últimos passam pelo Blender), ou `forma:caixa`, `esfera`, `cilindro`, `capsula`, `plano`, `cone` (1 m) |
| `visuais` | `{}` | troca de materiais: nome no modelo, ou `*` → `*.visual.ron` (seção 16) |
| `cor` | `None` | cor linear com alfa que multiplica a do material |
| `material` | `""` | material **físico** da biblioteca: massa, atrito e som. Vazio = `madeira` |
| `fisica` | `None` | corpo rígido. `None` = só visual, sem colisão |
| `personagem`, `veiculo` | `None` | um exclui o outro |
| `animacao` | `None` | clipes |
| `juntas` | `[]` | ligações com outros corpos |
| `sem_sombra` | `false` | não projeta sombra |

A frente do modelo é **-Z** e a origem do personagem fica nos pés. Exporte o glTF no padrão dele
(frente +Z): o importador vira. No modelo, um nó `_col` serve de colisor e não é desenhado.

**`FisicaDef`**

| Campo | Padrão | Significado |
| --- | --- | --- |
| `tipo` | `Estatico` | `Estatico`, `Dinamico` (movido pela física) ou `Cinematico` (movido por regras; empurra os outros) |
| `forma` | `Auto` | `Auto`: estático = malha exata, os que se movem = casco convexo, `forma:*` = a própria forma. Ou `Caixa((x, y, z))` (meias medidas), `Esfera(r)`, `Capsula(meia_altura, r)`, `Cilindro(meia_altura, r)`, `Convexo`, `Decomposto` (côncavo que se move), `Malha` (só estático) |
| `centro` | `(0, 0, 0)` | centro do colisor na entidade |
| `massa`, `atrito` | `None` | `None` = do material (massa = volume × densidade) |
| `quique` | 0 | restituição, 0..1 |
| `amortecimento`, `amortecimento_angular` | 0,05 | 1/s |
| `gravidade` | 1 | multiplicador |
| `sem_rotacao`, `sensor`, `continua` | `false` | trava a rotação; só detecta; detecção contínua (projéteis) |
| `particulas` | `true` | colide e troca forças com as partículas |
| `vedacao` | `1` (veículo: `0.2`) | parte do volume que desloca líquido, de 0 (entra tudo) a 1 (vedado). Só muda o empuxo, não o arrasto. Barco e anfíbio com `veiculo` pedem `1` |
| `camadas` | 1 | bits: 1 objetos, 2 personagens, 4 projéteis, 8 sensores, 16 partículas; os demais são livres |
| `colide_com` | todas | bits das camadas com que colide |

**`PersonagemDef`**: `altura` (1,8 m), `raio` (0,3), `massa` (75 kg), `velocidade` (4 m/s), `corrida`
(7), `agachado` (2), `aceleracao` (40 m/s²), `controle_no_ar` (0,35), `pulo` (altura, 1,1 m),
`pulos_extras` (0), `tolerancia_pulo` (0,1 s), `preparo_pulo` (0,1 s dobrando os joelhos antes de sair do
chão; 0 sai na hora), `gravidade` (1,5), `rampa_max` (48°), `degrau` (0,35 m), `gira_ao_andar` (`true`; use `false` em primeira pessoa), `nada_acima` (0,6: nada quando a
água passa dessa fração da altura) e `pes` (opcional: `sola` (comprimento, largura), `abertura`, `patas`
e `passada`, em metros; o que falta sai da altura). Do joelho para baixo, quem toca água, lama e grãos são
os pés: o apoiado fica parado, o outro passa pelo ar. `patas` maior que 0 dá quatro pés, com essa distância
do meio do corpo às da frente e às de trás. `passos.passada` da cena vale mais que `pes.passada`.

**`VeiculoDef`**: `rodas` (lista de `(no: Some("roda_fe"), posicao, raio, direcao, tracao)`),
`forca_motor` (6000 N), `forca_freio` (9000 N), `angulo_max` (32°), `velocidade_max` (45 m/s),
`suspensao` (0,25 m), `rigidez` (30), `amortecimento` (0,6), `aderencia` (1,6).

**`AnimacaoDef`**: `inicial` (clipe ao nascer), `clipes` (papel → clipe do modelo), `fontes` (arquivos
com clipes extras do mesmo esqueleto), `marcas` (clipe → `[(segundo, "nome")]`, vira o evento
`animacao.marca`), `transicao` (0,2 s), `velocidade` (1). Papéis tocados sozinhos no personagem:
`parado`, `andar`, `trotar` (opcional: passa a valer por volta de 2,5 m/s numa pessoa de 1,75 m; sem ele, `andar`),
`correr`, `preparar_pulo` (esticado para caber em `preparo_pulo`), `pular`, `cair`, `aterrissar` (só parado ou devagar),
`agachar`, `nadar`, `atacar`, `ferido`, `morrer`.

**`juntas`**: `(com, tipo, ancora, colidem)`. `com` vazio = o mundo. Tipos: `Fixa`,
`Dobradica(eixo, limites, motor)` (graus; motor = graus/s e N·m), `Trilho(eixo, limites, motor)` (metros;
motor = m/s e N) e `Corda(distancia)`.

**`SpriteDef`**: `imagem` (PNG), `tamanho` (`(1, 1)` m), `folha` (`(colunas, linhas)`), `animacoes`
(`{"andar": (primeiro_quadro, quantidade, quadros_por_segundo)}`), `inicial`, `cor`, `camada` (maior = na
frente), `voltado` (sempre virado para a câmera, em 3D), `fisica`, `personagem`.

**`EmissorDef`** (não entra no hash nem afeta o mundo): `imagem` (vazio = disco suave), `taxa` (20/s),
`rajada` (0), `duracao` (0 = contínua), `vida` (`(0.6, 1.2)` s), `velocidade` (`(0.5, 1.5)` m/s), `cone`
(25° em volta de +Y), `raio` (0,1 m), `tamanho` (`(0.15, 0.02)`, começo e fim), `cor_inicio`, `cor_fim`,
`gravidade` (0; negativo sobe), `arrasto`, `aditivo`, `desligado` (o efeito `Emitir` liga).

## 5. Seção de jogo (`game`)

`game::GameRules` (crate `game`, `rules/mod.rs`). Tudo opcional. Exemplo completo e comentado:
`exemplos/fase-2d/cenas/enseada.scene.ron` e `exemplos/fase-3d/cenas/vale.scene.ron`; referência
mínima: `crates/game/examples/dados/fase_vila.scene.ron`. Combate, sobrevivência, corrida e sensores em uso:
`templates/jogos/*/cenas/`.

| Campo | O que é |
| --- | --- |
| `jogador` | id da entidade do jogador (ausente = a primeira com a etiqueta `jogador`) |
| `variaveis` | variáveis iniciais (só as que o mundo ainda não tem) |
| `gatilhos` | volumes que disparam ao entrar, sair, permanecer ou com condição |
| `spawns` | pontos de nascimento de jogador, NPC ou objeto, com ondas |
| `checkpoints` | volumes que gravam o mundo inteiro num snapshot nomeado |
| `respawn` | `(ativo: true, atraso_s: 1.5, vida: 100.0, respiro_s: 0.0)`; `respiro_s` = quanto tempo depois da volta os inimigos não percebem nem ferem o jogador (acaba se ele atacar) |
| `objetivos` | grafo de objetivos com dependências |
| `vitoria`, `derrota` | condições de fim (`Final`) com interação de saída |
| `roteiros` | linhas do tempo com faixas (cinemáticas) |
| `maquinas` | máquinas de estados de missão |
| `interacoes` | ações entre ator e alvo (pegar, falar, usar, abrir, empurrar, personalizada) |
| `dialogos` | árvores de falas com opções, condições, efeitos e áudio |
| `itens`, `inventarios` | definições de itens e inventários iniciais por entidade |
| `musica` | estado padrão, transição e regras por condição |
| `regras` | regra simples: condição (borda de subida) ou evento → efeitos |
| `movimento` | movimento cinemático simples por `andar` para entidades sem corpo |
| `acoes_extras` | ações de controle só desta fase (não mexem nas globais) |
| `escondidas` | entidades escondidas ao abrir (modelos, recompensas) |
| `sons` | sons nomeados, citados por armas, passos e `TocarSom` |
| `armas`, `projeteis`, `combatentes` | combate (5.4) |
| `inimigos` | comportamento: patrulha, percepção, perseguição, cobertura, fases de chefe (5.4) |
| `usos`, `receitas`, `lojas`, `construcoes`, `necessidades`, `ciclo` | sobrevivência (5.5) |
| `corridas` | pontos de volta, voltas e adversários (5.6) |
| `sensores` | peças ativadas pelo que as partículas fazem (5.7) |
| `passos` | som de passo por material: `(quem, passada, sons: {"areia": "passo_areia"})` |

### 5.1 Blocos

```ron
gatilhos: [
    (
        id: "queda_poco", nome: "Beira do poço",
        volume: Caixa(centro: (-6.0, 0.5, 0.0), meia: (1.9, 1.0, 1.0)),   // Esfera(centro, raio), Capsula(a, b, raio); rotacao opcional na Caixa
        seguir: None,              // entidade que o volume acompanha
        filtro: (tags: [], entidades: []),   // vazio = etiqueta "jogador"; tags: ["*"] = qualquer
        se: Some("var('ponte_posta') != true"),   // guarda dos efeitos (os eventos saem sempre)
        ao_entrar: [Mover(entidade: "@ator", ponto: (-6.0, -2.6, 0.0))],
        ao_sair: [],
        ao_permanecer: Some((segundos: 0.5, repetir: true, efeitos: [...])),
        condicao: Some("water_depth('poco') > 0.5"), ao_condicao: [Matar(entidade: "@ator")],
        condicao_sem_ocupante: false, uma_vez: false, ativo: true,
    ),
],
spawns: [(id: "inicio", tipo: Jogador, modelo: Entidade(id: "jogador"), ponto: (-25.0, 0.5, 0.0))],
// Spawn: tipo Jogador|Npc|Objeto, modelo Prefab(caminho, params)|Entidade(id), guinada_graus, espalhar,
// quantidade, ondas: Some((quantidade, intervalo_s, esperar_limpar)), condicao, atraso_s, tags, max_vivos, ao_spawnar
checkpoints: [(id: "cp_poco", nome: "Depois do poço", volume: Esfera(centro: (-2.5, 0.5, 0.0), raio: 1.0), efeitos: [MostrarTela(tela: "aviso_checkpoint")])],
objetivos: [
    (id: "ponte", titulo: "Cubra o poço com a tábua", descricao: "", depende_de: ["tabua"],
     opcional: false, oculto: false, concluir: Some("var('ponte_posta') == true"), falhar: None,
     ao_ativar: [], ao_concluir: [], ao_falhar: []),
],
vitoria: [(id: "fuga", titulo: "Nina a salvo no barco", condicoes: ["objectives_done()", "inside('jogador', 'barco_area')"], qualquer: false,
           saida: (camera: Some("cam_final"), transicao: Smooth(duration_s: 1.5), dialogo: None, roteiro: Some("final"),
                   tela: Some("vitoria"), proxima: None, musica: Some("vitoria"), efeitos: []))],
```

Estados de objetivo: `locked` → `active` (dependências concluídas) → `done` ou `failed`.
`objectives_done()` ignora os opcionais.

```ron
roteiros: [(
    id: "abertura", nome: "Chegada", cinematica: true, iniciar_quando: Some("time() > 0.1"), repetir: false,
    duracao_s: None,   // ausente = fim da última chave
    faixas: [
        (nome: "camera", chaves: [(t: 0.0, acao: Camera(camera: "cam_panorama")), (t: 4.0, acao: Camera(camera: "cam_jogador", transicao: Smooth(duration_s: 1.5)))]),
        (nome: "falas", chaves: [(t: 0.5, acao: Fala(falante: "tome", texto: "Ei, você aí!", duracao_s: 2.2, audio: Some("audio/falas/tome_chegou.wav"), ouvinte: ""))]),
        (nome: "anim:tome", chaves: [(t: 0.5, acao: Animacao(entidade: "tome", clipe: "acenar", peso: 1.0, velocidade: 1.0, repetir: false)),
                                     (t: 2.8, acao: Expressao(entidade: "tome", expressao: "preocupado", intensidade: 0.9, duracao_s: 3.0))]),
        (nome: "logica", chaves: [(t: 5.0, acao: Esperar(condicao: "distance('jogador', 'tome') < 4", limite_s: Some(10.0))),
                                  (t: 5.8, acao: Variavel(nome: "abertura_vista", valor: true)),
                                  (t: 5.9, acao: Efeitos(efeitos: [MostrarTela(tela: "hud")])),
                                  (t: 6.0, acao: Evento(tipo: "abertura.fim", alvo: "", dados: {}))]),
    ],
    ao_terminar: [],
)],
maquinas: [(id: "mare", inicial: "calma", estados: [
    (id: "calma", transicoes: [(para: "subindo", condicao: Some("time() > 300"))]),   // também: evento, de, apos_s, efeitos
    (id: "subindo", ao_entrar: [Falar(falante: "tome", texto: "A maré está subindo!", duracao_s: 2.0)], ao_sair: []),
])],
interacoes: [(id: "abrir_porta", tipo: Abrir, rotulo: "Abrir a porta do farol", entidade: Some("porta_farol"), tag: None,
              alcance: 2.0, ator: (tags: [], entidades: []), condicao: Some("has('@ator', 'chave')"),
              efeitos: [TirarItem(item: "chave"), Remover(entidade: "@alvo")], uma_vez: false, prioridade: 0)],
// tipo: Pegar | Falar | Usar | Empurrar | Abrir | Personalizada("nome"); a ação "interagir" executa a disponível mais próxima
dialogos: [(id: "tome", inicio: "", nos: [
    (id: "pedido", falante: "tome", texto: "Pode ajudar?", ouvinte: "", audio: Some("audio/falas/tome_pedido.wav"), duracao_s: 0.0,
     expressao: Some("preocupado"), animacao: None, condicao: None, efeitos: [],
     opcoes: [(texto: "Eu vou buscá-la.", condicao: None, efeitos: [DefinirVar(nome: "falou_tome", valor: true)], proximo: Some("instrucoes"))],
     proximo: None),
], ao_terminar: [Evento(tipo: "conversa.tome")])],
itens: [(id: "concha", nome: "Concha", empilha: 10, descricao: "")],
inventarios: {"jogador": [(item: "lanterna", quantidade: 1)]},
musica: (padrao: "exploracao", transicao_s: 2.0, regras: [
    (id: "", estado: "perigo", condicao: "inside('jogador', 'zona_lava')", prioridade: 2, entrar_apos_s: 0.0, sair_apos_s: 2.0),
]),
regras: [(id: "vida_cheia", quando: None, evento: Some("respawn"), de: None, efeitos: [DefinirVar(nome: "vida", valor: 100.0)], uma_vez: false)],
movimento: [(entidade: Some("jogador"), tag: None, velocidade: 4.0, acao: "andar", correr: "correr", fator_corrida: 1.8)],
acoes_extras: [(nome: "chamar", tipo: Botao, descricao: "Chamar a Nina", ligacoes: [Tecla(tecla: "q"), BotaoControle(botao: "rb")])],
escondidas: ["ponte_tabua"],
```

Referências de contexto nos nomes de entidade: `@ator` (quem disparou), `@alvo` (alvo da interação
ou NPC do diálogo), `@jogador`. Dentro de prefabs, ids citados ganham o prefixo da instância;
`/id` cita algo de fora do prefab.

### 5.2 Efeitos (`game::Effect`)

| Efeito | Campos |
| --- | --- |
| `DefinirVar`, `SomarVar`, `ApagarVar` | `nome`, `valor` / `delta` |
| `DarItem`, `TirarItem` | `entidade` (`@ator`), `item`, `quantidade` (1) |
| `Evento` | `tipo` (sem ponto vira `game.<tipo>`), `origem`, `alvo`, `dados` |
| `IniciarDialogo`, `EncerrarDialogo` | `id` |
| `IniciarRoteiro`, `PararRoteiro` | `id` |
| `Camera` | `id`, `transicao` |
| `Cena` | `op` (a mesma `world::edit::SceneOp` do compositor) |
| `Spawnar` | `spawn` |
| `Criar` | `id`, `modelo`, `ponto`, `tags` |
| `Remover`, `Esconder`, `Mostrar` | `entidade` |
| `Mover` | `entidade`, `ponto` |
| `Matar`, `Dano`, `Curar` | `entidade` (`@ator`), `quantidade` |
| `MostrarTela`, `EsconderTela` | `tela`, `dados` |
| `Checkpoint` | `id` |
| `Vencer`, `Perder` | `motivo`, `saida` |
| `Falar` | `falante`, `texto`, `ouvinte`, `duracao_s` (0 = pelo tamanho do texto), `audio` |
| `Animar` | `entidade`, `clipe`, `peso`, `velocidade`, `repetir` |
| `Expressao` | `entidade`, `expressao`, `intensidade`, `duracao_s` |
| `Musica` | `estado` (ausente = volta às regras) |
| `ConcluirObjetivo`, `FalharObjetivo` | `id` |
| `AtivarGatilho` | `id`, `ativo` |
| `IrPara` | `maquina`, `estado` |
| `Acao` | `entidade`, `acao`, `valor` (a mesma ação nomeada do jogador e da IA) |
| `TocarSom`, `PararSom` | `som` (id de `sons`, caminho `audio/...` ou síntese), `entidade`, `ponto`, `volume`, `tom` |
| `Atacar` | `entidade` (`@ator`), `alvo` (vazio = para onde olha) |
| `Ferir` | `entidade`, `quantidade`, `tipo` (`fisico`), `autor`. Passa por resistência, equipe e invulnerabilidade; `Dano` tira vida direto |
| `Equipar` | `entidade`, `arma` |
| `Empurrar` | `entidade`, `velocidade` (m/s) |
| `Invulneravel` | `entidade`, `segundos` |
| `Explodir` | `entidade` ou `ponto`, `explosao: (raio, dano, tipo_dano, empurrao, calor, som)` |
| `Alertar` | `grupo` (vazio = todos), `entidade` que passam a perseguir |
| `Repor` | `necessidade`, `quantidade` |
| `Largar` | `corrida` |
| `EmitirParticulas` | `material`, `ponto`, `raio`, `quantidade`, `tamanho`, `velocidade`, `temperatura`: partículas de verdade |
| `Aquecer` | `regiao`, `graus` |
| `Emitir` | `entidade` (um `Emissor`), `ligado` |
| `Deslizar` | `entidade`, `ponto`, `segundos`: portas, comportas, elevadores |
| `Se` | `condicao`, `entao`, `senao` |

### 5.3 Eventos emitidos

`trigger.enter`/`exit`/`stay`/`condition`, `objective.activated`/`done`/`failed`,
`game.won`/`game.lost`, `scene.load`, `dialog.start`/`line`/`choice`/`end`, `interaction`,
`script.start`/`end`, `fsm.state`, `inventory.changed`, `checkpoint`, `respawn`,
`entity.died`/`spawned`, `music.state`, `camera.switch`, `anim.play`, `face.expression`,
`ui.show`/`hide`, `rule.fired`, `game.error`, `game.refused` (pedido do jogador recusado),
`audio.play`/`stop`, `combat.attack`/`dry`/`hit`/`blocked`/`reload`/`reloaded`/`equip`/`projectile`/`explosion`,
`enemy.state`/`alert`/`phase`, `item.used`, `craft.done`, `build.done`, `shop.trade`, `need.empty`,
`day.sunrise`/`sunset`, `race.countdown`/`start`/`point`/`lap`/`finish`/`timeout`, `sensor.on`/`off` (tabela
com origem, alvo e dados no topo de `crates/game/src/runtime/mod.rs`). Do mundo: `input.action`,
`body.step`, `body.fell`, `nav.started`/`arrived`/`failed`/`stopped`, `physics.*`, `climate.*`,
`simulacao.motor_trocado` e os dos corpos rígidos: `contato.inicio`/`fim`, `sensor.entrou`/`saiu`,
`animacao.fim`/`marca`, `personagem.pulou`/`pousou`, `veiculo.desvirou`, `entity.lost`.

`sensor.entrou` é de um corpo rígido com `sensor: true`; `sensor.on` é de um sensor de partículas (5.7).

### 5.4 Combate e inimigos

```ron
sons: [(id: "tiro_leve", sintese: "tiro", volume: 0.8, alcance: 25.0)],
armas: [
    (id: "espada", dano: 25.0, tipo_dano: "corte", empurrao: 3.0, cadencia_s: 0.6,
     modo: CorpoACorpo(alcance: 1.8, arco_graus: 100.0, preparo_s: 0.15, janela_s: 0.2)),
    (id: "pistola", dano: 20.0, som: Some("tiro_leve"), modo: Raio(alcance: 60.0, dispersao_graus: 1.0),
     municao: Some((item: "bala", pente: 12, recarga_s: 1.4))),
    (id: "arco", dano: 30.0, modo: Projetil(projetil: "flecha")),
],
projeteis: [(id: "flecha", velocidade: 30.0, vida_s: 4.0, gravidade: 1.0)],
combatentes: [
    (id: "heroi", entidade: Some("@jogador"), vida: 100.0, armas: ["espada", "pistola"]),
    (id: "bandidos", tag: Some("bandido"), equipe: "bandidos", vida: 40.0, armas: ["pistola"], sumir_apos_s: 8.0),
],
inimigos: [(id: "bandidos", tag: Some("bandido"), patrulha: [(0.0, 0.0, 0.0), (6.0, 0.0, 0.0)], grupo: "acampamento")],
```

- **`sons`**: `arquivos` (WAV ou OGG; com vários, sorteia um), `sintese` (sem arquivo: `tiro`,
  `tiro_pesado`, `espada`, `soco`, `disparo_arco`, `explosao`, `recarga`, `vazia`, `ferido`, `morte`,
  `pulo`, `pouso`, `coleta`, `moeda`, `motor`, `largada`, `bipe`, `porta`, `alavanca`...; lista em
  `audio::receitas::nomes`), `volume` (0,8), `variacao_tom` (0,05), `alcance` (até onde os **inimigos**
  escutam, m; 0 = não escutam), `canal` (`Efeitos`, `Interface`, `Vozes`), `repetir`.
- **`armas`**: `item` (exigido no inventário), `modo` — `CorpoACorpo(alcance, arco_graus, preparo_s,
  janela_s)`, `Raio(alcance, dispersao_graus, chumbos)` ou `Projetil(projetil, dispersao_graus,
  chumbos)` —, `dano` (10), `tipo_dano` (`fisico`), `empurrao` (2 m/s), `cadencia_s` (0,5), `automatica`,
  `municao: Some((item, pente, recarga_s, automatica))` (`item` vazio = reserva infinita), `boca`, `mira`
  (fração da dispersão ao mirar, 0,4), `clipe`, `clipe_recarga`, `som`, `som_acerto`, `som_recarga`,
  `som_vazia`, `ao_atacar`, `ao_acertar`.
- **Arma na mão**: com `modelo` em alguma arma do combatente, o corpo e a sombra dele mostram a que está na mão, presa ao nó
  `arma_mao` do personagem, no lugar da que vem no corpo; arma sem `modelo` = mão vazia. No nó, a origem fica na mão; o
  cano aponta para -Y e a lâmina para +Z. O objeto tem a origem na empunhadura, o cano em +Z e a lâmina em +Y.
  O personagem pode trazer, para `assets/arma_arco.glb`, o nó `arma_mao_arco` (encaixe só desse objeto, em qualquer das mãos) e os
  clipes de uma pose `pega_arco` (dedos) e `bracos_arco` (braços, na medida da escala do nó `segura`). `pega_vazia` é a mão sem nada.
  `bracos_arco_longe` troca `bracos_arco` na medida da escala do nó `afasta`: a pose dos clipes em que as pernas sobem até as mãos.
  Arco com a corda separada traz os nós `corda_cima` e `corda_baixo`, com a origem nas pontas: enquanto o nó `corda` do personagem está em
  escala 1, as duas metades vão até ele; sem esses nós, a arma é desenhada em repouso.
- **`projeteis`**: `modelo`, `velocidade` (25), `raio` (0,08), `vida_s` (4), `gravidade` (1), `atravessa`,
  `quique`, `explosao`, `ao_acertar`.
- **`combatentes`**: `entidade` ou `tag`, `equipe` (não se fere entre si; vazia = o id), `vida`,
  `regenera`, `regenera_apos_s`, `invulneravel_s`, `resistencias` (`{"fogo": 0.0, "corte": 2.0}`; 0 =
  imune), `empurravel`, `armas` (ordem de troca), `altura`, `raio`, `ao_sofrer`, `ao_morrer`, `saque`,
  `sumir_apos_s` (negativo = fica).
- **`inimigos`** (sobre a navegação): `patrulha`, `espera_s`, `visao` (14 m), `campo_graus` (110),
  `audicao`, `reacao_s`, `memoria_s`, `velocidade_patrulha`, `velocidade`, `distancia_ataque` (0 = a da
  arma), `distancia_minima`, `intervalo_s`, `erro_graus`, `recuar_abaixo` (fração da vida), `cobertura`,
  `grupo` e `aviso` (raio do alerta), `limite` (distância do posto), `alvo` (etiqueta, `jogador`),
  `fases` (`(vida_abaixo, arma, velocidade, intervalo, ao_entrar)`), `ao_perceber`.

As ações do jogador são `atacar`, `mirar`, `recarregar` e `trocar_arma`; as duas últimas não estão no
conjunto padrão de controles e precisam ser declaradas em `controles.ron`.

### 5.5 Sobrevivência

```ron
usos: [(item: "fruta", efeitos: [Repor(necessidade: "fome", quantidade: 25.0)])],
receitas: [(id: "corda", gasta: [(item: "fibra", quantidade: 2)], produz: [(item: "corda", quantidade: 1)], estacao: Some("bancada"), tempo_s: 1.0)],
lojas: [(id: "barraca", entidade: Some("iara"), ofertas: [(item: "oleo", compra: Some(10), venda: Some(4), estoque: Some(2))])],
construcoes: [(id: "cerca", modelo: Prefab(caminho: "prefabs/cerca.prefab.ron"), gasta: [(item: "madeira", quantidade: 2)], grade: 0.5)],
necessidades: [(id: "sede", por_minuto: 22.0, dano: 3.0)],
ciclo: (amanhecer: 6.0, anoitecer: 18.0, ao_anoitecer: [SomarVar(nome: "noite", delta: 1.0)]),
```

| Lista | Campos |
| --- | --- |
| `usos` | `item`, `condicao`, `gasta` (`true`), `efeitos` |
| `receitas` | `id`, `nome`, `gasta`, `produz`, `estacao` (etiqueta que precisa estar perto), `tempo_s`, `condicao` |
| `lojas` | `id`, `nome`, `moeda` (item usado como dinheiro, `moeda`), `entidade` (exige estar perto), `ofertas` (`item`, `compra`, `venda`, `estoque`; ausente = infinito) |
| `construcoes` | `id`, `nome`, `modelo`, `gasta`, `alcance` (4 m), `grade` (0 = livre), `espaco` (raio livre, 1 m), `tags`, `ao_construir` |
| `necessidades` | `id` (e nome da propriedade), `nome`, `entidade` (`@jogador`), `maximo` (100), `por_minuto` (10), `condicao` (só cai se verdadeira), `recupera` (por segundo, se falsa), `dano` (por segundo em zero, 2), `ao_zerar` |

### 5.6 Corridas

`corridas: [(id, pontos, voltas, corredores, adversarios, contagem_s, limite_s, automatica, ao_largar,
ao_completar_volta, ao_chegar)]`. `pontos` são volumes na ordem; o primeiro é a largada e a chegada, e um
ponto só conta depois do anterior. Padrões: 3 voltas, `corredores: ["@jogador"]`, contagem de 3 s, sem
limite, largada automática. Adversário: `(entidade, habilidade: 0.8, desvio: 0.0)`; precisa ser um
`Modelo` com `veiculo`.

Adversário preso, ou com o próximo ponto atrás por 2 s, manobra de ré; sem chegar ao ponto em 10 s, mais o tempo do
trecho a um quarto da velocidade, volta ao último ponto e sai o evento `race.return`.

### 5.7 Sensores de partículas

```ron
sensores: [(id: "tanque_cheio", volume: Caixa(centro: (3.2, 0.7, -4.2), meia: (1.25, 0.75, 1.25)),
            material: "agua", medida: Massa, minimo: Some(750.0), segurar_s: 3.0, trava: true,
            ao_ativar: [Deslizar(entidade: "portao", ponto: (0.0, 4.0, -9.9), segundos: 1.2)])],
```

`medida`: `Massa` (kg), `Quantidade`, `Profundidade` (m), `Temperatura` (°C) ou `Umidade` (0..1).
`material` vazio = qualquer. Fica ativo entre `minimo` e `maximo` depois de `segurar_s`; `trava` o mantém
ativo. Também há `ao_desativar`.

## 6. Linguagem de condições

Texto avaliado sobre o mundo (crate `game`, módulo `cond`). Operadores: `and`, `or`, `not`,
`==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`, parênteses; textos com aspas simples ou
duplas; vetores com `.x`, `.y`, `.z`.

| Função | Resultado |
| --- | --- |
| `alive(e)`, `dead(e)`, `exists(e)` | booleano |
| `pos(e)` | vetor; `pos('player').y > 3` |
| `distance(a, b)` | m, entre entidades ou vetores |
| `inside(e, regiao)` | regiao = id de gatilho, checkpoint ou entidade com volume |
| `count_alive(tag)`, `count_in(tag, regiao)`, `occupants(gatilho)` | contagens |
| `health(e)`, `prop(e, chave)` | vida e propriedade de jogo |
| `var(nome[, padrão])` | variável de jogo (ausente = 0 ou o padrão) |
| `has(e, item[, n])`, `quantity(e, item)` | inventário |
| `material_in(material, regiao)`, `particles_in(material, regiao)` | massa (kg) e contagem de partículas |
| `temperature_in(regiao)`, `water_depth(regiao)`, `moisture_in(regiao)`, `burning_in(regiao)` | simulação |
| `time()`, `step()`, `hour()` | relógio |
| `objective(id)` | `"locked"`, `"active"`, `"done"`, `"failed"` |
| `objectives_done()`, `state(maquina)`, `event(tipo[, origem])`, `deaths()`, `music()`, `dialog()` | estado do jogo |
| `ammo(e)`, `weapon(e)` | tiros no pente (-1 = não gasta munição) e arma empunhada |
| `sensor(id)` | sensor de partículas ativo |
| `daytime()` | é dia, pelo `ciclo` |
| `race_position(e, corrida)`, `race_lap(e, corrida)`, `race_finished(e, corrida)`, `race_time(corrida)` | posição (1 = primeiro; 0 = não corre), voltas completas, chegou, segundos desde a largada |
| `random()`, `vec(x, y, z)`, `abs`, `min`, `max`, `floor`, `ceil`, `round`, `sqrt`, `clamp` | utilidades |

Nomes, aridade e tipos são conferidos na validação (com coluna); a análise da fase
(`game::analyze_*`, `evengia validar`) aponta objetivos inalcançáveis, ciclos, vitória/derrota
impossíveis e referências quebradas.

## 7. Prefab (`*.prefab.ron`)

Uma cena referenciável com parâmetros (`world::PrefabDef`). Exemplo (`exemplos/fase-2d/prefabs/concha.prefab.ron`):

```ron
(
    version: 2,
    nome: "Concha",
    descricao: "Concha coletável (objetivo opcional da fase).",
    categoria: "jogo",
    params: {
        "tipo": (tipo: Texto, padrao: "rajada", opcoes: ["rajada", "perolada", "espiral"], descricao: "Tipo da concha"),
        "brilha": (tipo: Bool, padrao: false, descricao: "Concha que brilha no escuro"),
    },
    entidades: [
        (id: "concha", nome: "Concha ${tipo}", tags: ["concha"], kind: Marcador(tipo: "item", props: {"item": "concha", "tipo": "${tipo}"})),
        (id: "brilho", transform: (translation: (0.0, 0.3, 0.0)), kind: Luz((tipo: Ponto, ...)), quando: Some("brilha == true")),
    ],
    game: (interacoes: [(id: "pegar", tipo: Pegar, entidade: Some("concha"), efeitos: [DarItem(item: "concha"), Remover(entidade: "@alvo")])]),
)
```

- Tipos de parâmetro: `Bool`, `Inteiro`, `Real`, `Texto`, `Vetor`, `Lista`, `Mapa`; com `padrao`,
  `opcoes`, `min`, `max`, `descricao`.
- `${param}` em qualquer texto vira o valor (um valor que é só `${param}` vira o valor tipado);
  `${id}` vira o id da instância.
- `quando: Some("material == 'pedra' and not ruina")` e `chance: Some(0.5)` (sorteada pelo seed da
  instância) decidem se a entidade existe.
- Na cena, a instância guarda só `params` e `overrides` por id de entidade
  (`transform`, `nome`, `tags`, `props` por caminho, `removida`); o resto acompanha o original
  (herança viva). Ids expandidos: `<instância>/<id>` (`concha2/concha`, `concha2/pegar`).

## 8. Materiais, compostos e regras de transição

Biblioteca padrão em `assets/materials/` e `assets/rules/`; o projeto substitui pelo nome com
`materiais/*.material.ron`, `materiais/*.composite.ron` e `regras/*.rules.ron` (recarga a quente).

### 8.1 Material (`*.material.ron`)

```ron
Material(
    version: 1,
    name: "madeira",
    display_name: "Madeira",
    sound: "madeira",
    physics: (
        density: 600.0, stiffness: 0.8, friction: 0.5, cohesion: 0.0, wet_cohesion: 0.0, viscosity: 0.0,
        thermal_conductivity: 0.14, specific_heat: 1700.0,
        melting_point: inf, boiling_point: inf, ignition_point: 300.0, heat_value: 16000000.0,
        water_absorption: 0.6, tear_resistance: 0.03, restitution: 0.25,
        default_phase: Solid, granular: false,
    ),
    visual: (color: (0.62, 0.46, 0.28), wet_color: (0.45, 0.33, 0.19), burnt_color: (0.09, 0.07, 0.06),
             frozen_color: (0.85, 0.90, 0.95), roughness: 0.8, emissive: 0.0, opacity: 1.0),
)
```

**Reologia por umidade (`physics.rheology`, opcional).** Até 4 pontos que dizem como o material
se comporta conforme a água que tem; a `saturation` vai de 0 (seco) a 1 (`moisture` =
`water_absorption`) e entre os pontos os valores são interpolados (fora deles vale o ponto da
ponta). Cada ponto, tudo 0..1:

| Campo | Efeito |
| --- | --- |
| `cohesion` | gruda nos vizinhos (granular: ponte de água entre grãos; líquido: tensão só na superfície) |
| `viscosity` | arrasta a velocidade dos vizinhos (mel, lama grossa) |
| `fluidity` | quanto escoa: em granular, ≥ 0,5 passa a escoar como líquido (pressão de fluido) e o atrito cai na mesma proporção |
| `elasticity` | volta à forma: líquido gelatinoso / pasta que segura forma (0 = água) |

```ron
rheology: [
    (saturation: 0.0, cohesion: 0.15, viscosity: 0.0, fluidity: 0.0, elasticity: 0.0), // terra seca
    (saturation: 0.3, cohesion: 0.55, viscosity: 0.15, fluidity: 0.0, elasticity: 0.0), // de chuva
    (saturation: 0.6, cohesion: 0.6, viscosity: 0.4, fluidity: 0.3, elasticity: 0.0),   // encharcada
    (saturation: 0.8, cohesion: 0.45, viscosity: 0.6, fluidity: 0.6, elasticity: 0.05), // quase lama
],
```

Sem `rheology`, vale o comportamento clássico: coesão de `cohesion` (seco) a `wet_cohesion`
(encharcado), `viscosity` fixa, sem fluidez nem elasticidade. Material sem `water_absorption`
fica sempre no primeiro ponto (uma curva de um ponto só fixa o comportamento, como na `lava`).
A validação recusa saturações fora de ordem e valores fora de 0..1, e avisa curva em material
que não absorve água.

**Chama (`chama`, opcional).** Como a chama deste combustível aparece, e quanta fumaça ele faz. Altura, largura,
inclinação e luz saem do calor que cada partícula solta na simulação e do vento; aqui ficam as cores e o jeito.
Só `fumaca` chega à simulação. A seção não vai no save: vale a do projeto aberto, pelo nome do material.

| Campo | Padrão | Significado |
| --- | --- | --- |
| `miolo` | `(1.0, 0.78, 0.36)` | cor (sRGB) do miolo, onde a fuligem é mais quente |
| `borda` | `(1.0, 0.42, 0.07)` | cor da borda e das pontas |
| `base` | `(0.25, 0.38, 1.0)` | cor do pé, onde o gás ainda queima sem fuligem |
| `pe` | 0,08 | parte da altura com a cor do pé; 1 = chama toda sem fuligem (álcool, gás) |
| `brilho` | 1 | luz em relação à chama de madeira; abaixo de 1 ela também deixa ver o que está atrás |
| `altura` | 1 | altura em relação à que o calor dá |
| `fagulhas` | 0 | fagulhas em relação às de madeira |
| `carvao` | 0 | parte do maior calor que a partícula já soltou, 0 a 1, abaixo da qual a chama dá lugar à do material `brasa` (0 = nunca) |
| `fumaca` | `None` | `Some((quanta: 0.6, material: "fumaca_preta"))` troca a fumaça da regra `Burn` só para este material: `quanta` é a fração da massa queimada que vira fumaça (0 = não faz). Há `fumaca`, `fumaca_preta` e `fumaca_branca`. `None` = a da regra |

```ron
chama: (miolo: (1.0, 0.92, 0.62), borda: (1.0, 0.68, 0.22), base: (0.18, 0.32, 1.0), pe: 0.22), // cera
chama: (miolo: (0.45, 0.60, 1.0), borda: (0.16, 0.30, 1.0), base: (0.16, 0.30, 1.0), pe: 1.0,
        brilho: 0.1, fumaca: Some((quanta: 0.0))), // álcool: azul, quase invisível de dia, sem fumaça
chama: (miolo: (0.55, 1.0, 0.62), borda: (0.05, 0.85, 0.28), base: (0.10, 0.45, 0.95), pe: 0.15,
        brilho: 0.6), // sal de cobre: verde
```

O material também precisa de `ignition_point`, de `heat_value` e de estar nas regras que acendem e queimam (§8.3).

**Queima (`queima`, opcional).** Como o fogo anda neste material; o resto da combustão está nas regras (§8.3).

| Campo | Padrão | Significado |
| --- | --- | --- |
| `area_por_kg` | 0 | área das folhas por kg, contando as duas faces, m²/kg: quem representa um tufo recebe a radiação e os gases quentes por ela, e não pela esfera da partícula (0 = a esfera). Folha de verdade: 10 a 40 |
| `altura_da_chama` | 1 | altura da chama em relação à padrão, que é baixa por ter sido calibrada com capim denso; 7,8 = a correlação de Heskestad inteira |
| `massa_do_tufo` | 0 | massa de folhagem que uma partícula representa para o fogo, kg, seja qual for o espaçamento das partículas (0 = a dela) |
| `carboniza` | `false` | só no desenho: o que queima escurece até o preto, com brasa na frente do fogo, em vez de ficar claro (ligado nas madeiras e na casca) |

A seção não vai no save: vale a do projeto aberto, pelo nome do material.

```ron
queima: (area_por_kg: 40.0, massa_do_tufo: 0.1, altura_da_chama: 7.8), // a folha padrão
```

**Árvore morta ou na seca.** A `folha` é tecido vivo: a seiva a deixa verde em cerca de um minuto, mesmo que a cena peça
`umidade` baixa. Para a copa continuar seca, escolha `folha_seca` no gerador da árvore: ela não tem seiva, molha na chuva,
volta a secar e queima como a copa seca.

```ron
(tipo: "arvore", params: {"especie": "Carvalho", "umidade": 0.1, "material_folha": "folha_seca"})
```

**Respingo (`respingo`, opcional).** O que salta quando algo pisa ou bate no material. É só desenho e não vai no save:
vale a seção do projeto aberto, pelo nome do material. A quantidade e a altura saem também da força do golpe.

| Campo | Padrão | Significado |
| --- | --- | --- |
| `tipo` | `None` | `Some(Gotas)`, `Lama`, `Graos`, `Poeira`, `Neve`, `Folhas`, `Lascas`, `Faiscas`, `Po`, `Cacos` ou `Nenhum`. `None` = o que combina com a fase, o `sound` e o grão do material |
| `quantidade` | 1 | em relação à normal, 0 a 10 (0 = nada) |
| `altura` | 1 | em relação à normal, 0 a 10 |
| `cor` | `None` | cor (sRGB); `None` = a do material |

```ron
respingo: (tipo: Some(Graos), quantidade: 0.6, altura: 1.4), // brita miúda
```

O jogador liga e desliga em `Opcao("respingos")` (`Ligado`, o padrão, ou `Desligado`).

Materiais vindos do Blender/MPFB com prefixo `mb:` perdem o prefixo; nome sem tabela vira
`desconhecido` (id 0, rosa no editor).

### 8.2 Composto (`*.composite.ron`)

```ron
Composite(
    version: 1,
    name: "tronco",
    display_name: "Tronco de árvore",
    layers: [(material: "casca", max_depth: Some(0.02)), (material: "cerne", max_depth: None)],
)
```

Camadas por profundidade a partir da superfície (`casca`/`cerne`, `pele`/`gordura`/`musculo`).

### 8.3 Regras de transição (`*.rules.ron`)

```ron
RuleSet(
    version: 1,
    rules: [
        (
            name: "terra_vira_lama",
            description: "Terra encharcada vira lama.",
            materials: ["terra"],
            when: [MoistureAbove(0.4)],
            hold_s: 0.0,
            then: [Become(material: "lama")],
            enabled: true,
        ),
    ],
)
```

Condições: `TemperatureAbove/Below`, `AboveMelting/BelowMelting`, `AboveBoiling/BelowBoiling`,
`AboveIgnition/BelowIgnition` (deslocamento em °C), `MoistureAbove/Below`, `FuelAbove/Below`,
`FuelShareBelow` (combustível sobre a massa do grão, 0..1), `DamageAbove/Below`, `Phase(...)`, `Burning(bool)`, `Combustible`, `Near(materials, radius,
min_count)`, `NotNear(...)`. Ações: `Become(material, latent_heat, fuel_fraction, keep_burning,
resize)`, `SetPhase`, `Ignite(fuel_fraction, cap_fuel, flame_flux_max)`, `Extinguish`,
`CoolWith(from, radius, floor)` (passa calor às vizinhas dadas até igualar a temperatura ou chegar ao piso),
`Release` (solta do corpo sem mudar de material: o capim queimado cai antes de virar cinza),
`Burn(rate, max_temperature, share_radius, share_fraction, smoke, smoke_fraction,
smoke_particle_mass, smoke_radius, wet_penalty, radiant_fraction, plume_fraction, flame_reach)`,
`DryByHeat(boiling, latent_heat, latent_per_moisture)`, `Evaporate`, `Replenish(target, rate)`, `Absorb(from, radius, rate)`, `Emit`,
`Heat(W/kg)`, `Radiate(radius, emissivity)`, `Dissipate`. Regras do projeto com o mesmo `name`
substituem as padrão. A biblioteca inteira está em `assets/rules/transicoes.ron`.

Fogo (`materials::chama`):

| Campo | Padrão | Significado |
| --- | --- | --- |
| `Ignite.fuel_fraction` | 0,8 | fração da massa seca que é combustível (combustível zerado é inicializado assim) |
| `Ignite.cap_fuel` | `false` | limita também o combustível que a partícula já tinha (o `world` cria partículas com combustível = massa inteira) a `fuel_fraction × massa seca`: o resto vira cinza e a chama de capim e folha dura segundos |
| `Ignite.flame_flux_max` | 150 000 | fluxo máximo de calor de chama sobre a superfície (`4π r²`) das partículas dos materiais da regra, W/m² — radiação e coluna das chamas a distância e calor repartido pelas vizinhas que queimam. O padrão é o fluxo de quem está dentro de uma chama, certo para madeira (o tronco verde esquenta em minutos, não em segundos); `inf` tira o teto (capim e folha: uma partícula representa muitas lâminas finas). Vale a primeira regra com `Ignite` de cada material; precisa ser > 0 |
| `Burn.radiant_fraction` | 0 | fração do calor liberado que a chama irradia até `flame_reach` (fonte no meio da altura da chama, deitada pelo vento; cai com o quadrado da distância) |
| `Burn.plume_fraction` | 0 | fração levada pela coluna de gases quentes, que sobe e deita com o vento até `flame_reach` (aquece o que está em cima e, com vento, o combustível à frente) |
| `Burn.flame_reach` | 0 | alcance da radiação e da coluna, m (0 = só as vizinhas de `share_radius`; acima de 6 m o validador avisa) |
| `Burn.wet_penalty` | 0,85 | quanto a umidade freia a queima (0 = nada, 1 = encharcada não queima) |

`share_fraction + radiant_fraction + plume_fraction` não passa de 1 (as frações da chama são
reduzidas para caber, com aviso); o resto aquece a própria partícula até `max_temperature`. Só a
superfície exposta recebe o calor a distância (o miolo de um tronco fica na sombra das vizinhas).
`Replenish(target, rate)` repõe a água contida até `target` (limitado à absorção do material) a
uma fração `rate` da diferença por segundo, sem mudar a massa: é a seiva de folha e casca de
árvore viva (`seiva_repoe_agua`, abaixo de 60 °C e sem fogo), que por isso precisam ser secas
pelo calor (patamar de 100 °C do `seca_no_calor`) antes de acender.

### 8.4 Ligantes

Um material pode ser **ligante** (seção `ligante` do `*.material.ron`, `materials::ligante`):
é o que une as peças das construções. Exemplo (`assets/materials/argamassa.material.ron`):

```ron
ligante: Some((
    tipo: Junta,              // Junta (pela área de contato), Pontual (por ponto) ou Amarracao
    tracao: 150000.0,         // resistência à tração, Pa
    compressao: 2500000.0,    // resistência à compressão (esmagamento), Pa
    cisalhamento: 250000.0,   // resistência ao cisalhamento, Pa
    deformacao_ruptura: 0.06, // deformação relativa ao romper por tração
    amolece_c: 650.0,         // °C em que começa a perder resistência (inf = nunca)
    perde_c: 1100.0,          // °C em que a ligação se perde de vez
    queima_da_peca_s: inf,    // s de queima da peça em volta até soltar (madeira pregada)
    umidade_residual: 0.7,    // fração da resistência com as peças encharcadas
)),
```

Ligantes da biblioteca padrão: `argamassa`, `cimento`, `cola`, `barro` (junta), `prego`,
`parafuso`, `cavilha` (pontuais) e `corda` (amarração); peças: `tijolo`, `telha`, `pedra`,
`madeira`... As ligações são restrições `DistanceKind::Ligante(material)` que quebram por tração
e enfraquecem ou soltam com fogo, queima da madeira, umidade e esmagamento.

## 9. Corpos, geradores, SDF e assets de partículas

### 9.1 Corpo (`*.body.ron`, `bodies::BodyDef`)

`version`, `name`, `params` (`BodyParams`: `species`, `height`, `age`, `mass`,
`muscle_strength`, `fat`, `proportions`, `metabolism`), `bones` (`name`, `parent`, `head`,
`tail`, `radius`, `mass`, `material`...), `joints` (`name`, `parent`, `child`, `anchor`,
`kind`: `Hinge(...)`, `Ball(...)`, `Fixed`), `muscles` (`name`, `origin`/`insertion`/`via`
como `(bone, pos)`, `max_isometric_force`, `optimal_fiber_length`, `tendon_slack_length`,
`pennation`, `max_contraction_velocity`), `flesh` (`composite`, `thickness` por osso,
`default_thickness`, `spacing`, `stiffness`, `layers`), `head_bone`, `eye_offset`. Gerado por
`bodies::generate` (gerador de corpos) ou importado de `.mhm`/`.osim` pelo crate `import`.

### 9.2 Gerador (`*.gen.ron`, `generators::GeneratorSpec`)

```ron
// Gerador de exemplo: pinheiro de 10 anos (GeneratorSpec::Arvore).
Arvore((versao: 1, especie: Pinheiro, idade_anos: 10.0, seed: 7, folhas: true, folhas_por_ponta: 4))
```

Variantes: `Terreno((parametros, regiao_ativa, espacamento_solo))`, `Arvore((...))`,
`Rocha((...))`, `Sdf((...))`, `Construcao((montagem: Casa, material: "pedra", andares: 2,
com_chamine: true, seed: 7))`. Usado como `Asset(caminho: "assets/pinheiro.gen.ron")` ou
`Gerador(tipo: "arquivo", params: {"caminho": "..."})`.

### 9.3 Forma SDF (`*.sdf.ron`, `generators::SdfSpec`)

```ron
(
    versao: 1,
    nome: "bloco_furado",
    forma: Subtracao(
        base: UniaoSuave(k: 0.15, filhos: [Esfera(raio: 0.35), Transformada(translacao: (0.0, -0.25, 0.0), filho: Caixa(meias: (0.45, 0.15, 0.3), arredondamento: 0.03))]),
        menos: [Transformada(rotacao_graus: (90.0, 0.0, 0.0), filho: Cilindro(raio: 0.1, meia_altura: 1.0))],
    ),
    espacamento: 0.05,
    material: Camadas([(0.05, "pedra"), (1000.0, "granito")]),
    ...
)
```

Nós: `Esfera`, `Elipsoide`, `Capsula`, `Caixa`, `Cilindro`, `Toro`, `Plano`, `Uniao([...])`,
`Subtracao(base, menos)`, `Intersecao([...])`, `UniaoSuave(k, filhos)`,
`Transformada(translacao, rotacao_graus, escala, filho)`, `Ruido(...)`. Na entidade `Sdf` da
cena também vale a forma curta em mapa: `Sdf(forma: {"tipo": "cilindro", "raio": 0.4, "altura": 2.0,
"raio_particula": 0.1, "rigido": true}, material: "pedra")` (tipos `esfera`, `caixa`, `cilindro`,
`capsula`, `elipsoide`, `toro`, `uniao`, `intersecao`, `uniao_suave`, `subtracao`).

### 9.4 Asset de partículas (`*.asset.ron`, `generators::ParticleAsset`)

```ron
(
    version: 1,
    name: "pedra",
    materials: ["pedra"],
    particles: [(pos: (-0.1, -0.1, -0.1), radius: 0.1, material: 0, phase: Solid, depth: 0.1), ...],
    links: [], shape_groups: [], bodies: [], markers: [], anchors: [],
)
```

Paleta de materiais por nome, partículas locais (índice na paleta), ligações, grupos rígidos,
corpos e marcadores (spawn, gatilho... viram entidades filhas `<id>/<nome>`).

## 10. Telas de UI (`*.ui.ron`)

Todos os `ui/*.ui.ron` do projeto são carregados juntos (alvos de `AbrirTela` entre arquivos,
imagens relativas a `ui/`), com recarga a quente. Unidades virtuais na referência 1920 × 1080.

```ron
(
    version: 1,
    tema: (cores: {"primaria": "#F2A65A"}, tamanho_fonte: 30, area_segura: Some(0.04), estilos: {"titulo": (tamanho_fonte: 92, cor_texto: "#FBE3C3")}),
    telas: [
        (
            id: "hud", tipo: Hud,   // Menu | Hud | Sobreposicao | Modal
            pausa_jogo: false, fundo: "", foco_inicial: "", ao_voltar: None, area_segura: true,
            raiz: Painel((estilo: "camada", largura: Preencher, altura: Preencher, filhos: [
                Barra((id: "barra_vida", valor: "var.vida", maximo: "100", cor_baixa: "perigo", limiar_baixo: 0.3, texto: "${valor:.0} / ${maximo:.0}")),
                ObjetivoAtual((ancora: TopoDireita, largura: Fixo(560))),
                IndicadorDeInteracao((ancora: Base, deslocamento: (0, -80))),
            ])),
        ),
    ],
)
```

- Widgets: `Painel`, `Coluna`, `Linha`, `Grade`, `Texto`, `Botao`, `Barra`, `Imagem`,
  `ListaItens`, `Slider`, `Alternador`, `Seletor`, `SeletorDeControle`, `CaixaDeDialogo`,
  `IndicadorDeInteracao`, `ObjetivoAtual`, `Lista`, `Minimapa`, `IconeItem`, `Mira`, `Espaco`. Campos comuns: `id`, `ancora`
  (`TopoEsquerda` ... `BaseDireita`), `deslocamento`, `largura`/`altura` (`Auto`, `Fixo(n)`,
  `Fracao(f)`, `Preencher`), `preenchimento`, `visivel` (expressão), `estilo`.
- Ações (`acao`): `Nenhuma`, `AbrirTela("id")`, `FecharTela`, `Voltar`, `IniciarJogo("cenas/...")`,
  `Continuar`, `Sair`, `DefinirVariavel("nome", valor)`, `AlternarVariavel("nome")`,
  `EmitirEvento("tipo", {...})`, `DefinirQualidade("alta")`, `AbrirSeExistir("id")`,
  `DefinirLocal("aba", "video")`, `Jogo(...)`, `Varias([...])`.
- `Jogo(...)` pede algo ao jogo ou às opções: `ProximaFase`, `ReiniciarFase`, `VoltarAoMenu`,
  `Salvar("slot_1")`, `Carregar("")` (vazio = o mais recente), `FabricarReceita`, `Comprar(loja, item,
  quantidade)`, `Vender(...)`, `Construir`, `EmpunharArma`, `EscolherPlaca`, `DefinirEscala`,
  `DefinirTelaCheia`, `DefinirSincronia`, `DefinirSensibilidade`, `DefinirInverterY`.
- `Lista(fonte: ...)` repete linhas sobre `Placar`, `Corredores`, `Receitas`, `Construcoes`, `Loja`, `Saves`,
  `Armas`, `Necessidades`, `Objetivos` ou `Inventario("jogador")`, com `titulo`, `detalhe`, `direita`,
  `filtro`, `barra` (textos e expressões sobre `item.<campo>`) e `acao` (`Fabricar`, `Comprar`, `Vender`,
  `Construir`, `Empunhar`, `Carregar`, `Salvar`, `Usar`).
  `habilitado: "<expressão>"` apaga a linha que não vale. Em `Saves`, `item.incompativel` e `item.motivo`
  dizem se o save é de outra versão e por quê, e `item.detalhe` já traz o motivo ou a cena com a data:
  use `habilitado: "nao item.incompativel"`.
- Ligações: `Slider(ligacao: Volume(Musica|Efeitos|Vozes|Interface) | Variavel("nome"))`,
  `Seletor(ligacao: Qualidade | Variavel("nome"))`, `Alternador(variavel: "nome")`,
  `SeletorDeControle(acao: "pular", indice: 0)`.
- Estado local da tela em `iniciais: {"aba": "video"}`, lido como `ui.aba`. Textos do tema em
  `textos: {"titulo": "..."}`, lidos como `tema.titulo`.
- Expressões de visibilidade e textos: `var.<nome>`, `objetivos.concluidos`,
  `objetivos.quantidade`, `dialogo.ativo`, `inventario.<entidade>.quantidade`,
  `volume.<canal>`, e as raízes `combate`, `necessidades.<id>`, `corrida`, `minimapa`, `receitas`,
  `construcoes`, `loja`, `resultado`, `placar`, `saves`, `video` e `entrada` (campos em
  `ui::expr::campos`); operadores com `e`/`ou`. Formatos: `"${var.vida:.0}"` (decimais), `03` (zeros), `%`,
  `t` (`m:ss`) e `tc` (com centésimos).
- Ids padrão que o runtime usa: `menu_principal`, `hud` (todas as `Hud` e `Sobreposicao`),
  `pausa`, `opcoes`, `inventario`, `fabricacao`, `loja`, `placar`, `saves`, `vitoria`, `derrota` (telas
  que faltam vêm de um conjunto padrão). Eventos tratados pelo runtime: `ir_menu_principal`, `proxima_fase`,
  `recarregar_checkpoint`, `carregar_save {slot}`, `salvar_jogo {slot}`, `restaurar_controles`.

## 11. Controles (`controles.ron`)

```ron
(
    version: 1,
    acoes: [
        (nome: "andar", tipo: Eixo2D, descricao: "Andar", ligacoes: [Composto2D(cima: "w", baixo: "s", esquerda: "a", direita: "d"), Stick2D(x: "lx", y: "ly")]),
        (nome: "olhar", tipo: Eixo2D, ligacoes: [Mouse2D(escala: 0.1), Stick2D(x: "rx", y: "ry")]),
        (nome: "pular", tipo: Botao, ligacoes: [Tecla(tecla: "espaco"), BotaoControle(botao: "sul")]),
        (nome: "confirmar", tipo: Botao, contexto: "menu", ligacoes: [Tecla(tecla: "enter"), BotaoControle(botao: "sul")]),
    ],
)
```

- Tipos: `Botao`, `Eixo1D`, `Eixo2D`. Contexto (`jogo` por padrão, `menu`...): conflitos só
  contam dentro do mesmo contexto.
- Ligações: `Tecla(tecla, mods: [Ctrl|Shift|Alt], escala)`, `BotaoMouse(botao, mods)`,
  `EixoMouse(eixo: X|Y|Roda, escala)`, `Mouse2D(escala, inverter_y)`, `BotaoControle(botao)`,
  `EixoControle(eixo, escala, zona_morta, invertido)`, `Stick2D(x, y, zona_morta, escala,
  inverter_y)`, `Composto1D(negativo, positivo)`, `Composto2D(cima, baixo, esquerda, direita)`.
- Nomes de entrada: teclas `a`..`z`, `0`..`9`, `f1`..`f12`, `espaco`, `enter`, `esc`, `tab`,
  `retrocesso`, `shift`/`shift_esq`/`shift_dir`, `ctrl...`, `alt...`, `seta_cima`... ; mouse
  `esquerdo`, `direito`, `meio`, `x1`, `x2`; controle `sul`, `leste`, `oeste`, `norte`, `lb`, `rb`,
  `lt`, `rt`, `l3`, `r3`, `select`, `start`, `guia`, `dpad_*`; eixos `lx`, `ly`, `rx`, `ry`, `lt`, `rt`.
- As direções de um `Composto2D` são partes remapeáveis da ação: `andar_frente`, `andar_tras`,
  `andar_esquerda` e `andar_direita` (é o que o `SeletorDeControle` das opções usa para trocar
  W/A/S/D uma a uma).
- Sem o arquivo, vale o conjunto padrão (`andar`, `olhar`, `pular`, `interagir`, `mirar`,
  `atacar`, `correr`, `agachar`, `pausa`, `inventario` e as de menu).
- Ações extras da fase ficam na cena (`game.acoes_extras`), com nome que não pode ser de uma
  global. As escolhas do jogador vão para `%APPDATA%/Evengia/<projeto>/controles.ron`
  (`(version: 1, projeto: "...", ligacoes: {"pular": [...]})`), só as trocadas.

## 12. Regras de música (`*.rules.ron` de áudio)

```ron
(
    version: 1,
    crossfade_s: 2.5,
    entrar_no_compasso: false,
    faixas: {
        "exploracao": (arquivo: "musica/exploracao.wav", bpm: 90.0, batidas_por_compasso: 4, repetir: true, volume: 1.0),
        "combate": (arquivo: "musica/combate.wav", bpm: 140.0, batidas_por_compasso: 4, repetir: true, volume: 1.0),
        "tambores": (arquivo: "musica/tambores.wav", bpm: 140.0, batidas_por_compasso: 4, repetir: true, volume: 1.0),
    },
    estados: {
        exploracao: (faixa: "exploracao", volume: 1.0),
        combate: (faixa: "combate", camadas: [(faixa: "tambores", volume: 0.8)], volume: 1.0, crossfade_s: Some(1.0), entrar_no_compasso: Some(true)),
    },
)
```

Pelo MCP, `jogo_pronto` com `tipo: "musica"` escreve este arquivo. Estados: `exploracao`, `perigo`, `combate`, `vitoria`,
`derrota` e `menu` (menu principal; sem faixa, ele fica em silêncio) (os nomes do `game.musica` e do
efeito `Musica` precisam ser estes). Caminhos das faixas relativos à pasta do arquivo. O runtime
procura em `audio/` um `*.music.ron`, `musica.ron` ou `*.rules.ron` com conteúdo de música.
As amostras da engine (`assets/audio/`) são sintetizadas por `cargo run -p audio --example
gerar_amostras`; as falas dos exemplos, por `cargo run -p exemplos-verif --example gerar_falas`.

## 13. Parâmetros do gerador de mundo

`generators::worldgen::WorldGenParams` (RON ou JSON, `evengia mundo --params`):

| Campo | Padrão | Significado |
| --- | --- | --- |
| `versao` | 1 | |
| `seed` | 1 | |
| `tamanho_m` | 4000 | lado do mundo quadrado (4000 = 16 km²) |
| `resolucao` | 8 | célula da grade, m |
| `clima` | — | `(temperatura_media, umidade, latitude)` |
| `nivel_do_mar`, `altura_max`, `profundidade_mar`, `fracao_oceano` | 0, 1700, 60, 0.22 | relevo |
| `densidade_populacao` | 0.5 | 0..1 |
| `era` | `Medieval` | `Antiga`, `Medieval`, `Industrial` |
| `tamanho_regiao_m` | 500 | lado de uma região |
| `densidade_arvores`, `densidade_rochas` | 5, 1.5 | por hectare |
| `area_minima_rio_km2` | 0.15 | bacia mínima para virar rio |
| `sementes_regiao` | `{}` | `"x_z"` → seed de detalhe (regenera árvores e rochas da região) |

A cena gerada usa ids `r_<x>_<z>.<local>` e as etiquetas `gerado`, `regiao:r_x_z`, `bioma:...`,
o tipo e `hash:<blake3>` (para `regenerate_region` preservar o que foi editado à mão).

## 14. Formatos binários

- **Contêiner** (`world::format`): `mágica [4 bytes] | versão u32 LE | tamanho do cabeçalho u32 LE |
  cabeçalho (postcard) | corpo zstd(postcard)`. O cabeçalho fica sem compressão para listar
  arquivos sem abrir o corpo.
- **Snapshot `*.evsnap`** (`EVSN`): `Sim` inteira (com o motor escolhido e o sono), materiais,
  variáveis, relógio, clima, entidades vivas, câmeras, ações correntes e blobs das extensões (`lod`,
  `corpos`, `rigidos`, `jogo`, `nav`...); cena autoral e seção de jogo como texto RON. Saves do runtime (`.evengia/saves/`),
  snapshots nomeados (`.evengia/snapshots/`), checkpoints (dentro do mundo, `jogo:checkpoint:<id>`)
  e eras (`.evengia/eras/`) usam este formato.
- **Replay `*.evreplay`** (`EVRP`): cabeçalho com seed, cena e hash blake3 dela, passos e hash
  final e revisão da física (`sim_core::REVISAO_FISICA`; ausente = anterior à 1); corpo com snapshot inicial opcional, entradas (`world::InputEvent`) por passo e hashes de
  verificação a cada N passos, mais o motor (CPU ou GPU) em que foi gravado. Entradas: `Acao(entidade, acao, valor, eixo, params)`,
  `Musculos(entidade, ativacoes)`, `Cena(op JSON)`, `Jogo(tipo, origem, alvo, dados)`,
  `Variavel(nome, valor)`, `Sistema(dt_ms)` (troca do passo pelo governador).
- **Linha do tempo** (`.evengia/eras/timeline.ron`): lista de eras (`nome`, `arquivo`,
  `descricao`, `passo`, `anos_mundo`, `ano`, `dia`, `relogio`, `tamanho`, `gravado_em_ms`).
- **Pacote `*.evpack`**: zip (deflate) do projeto sem `.evengia/`, caches e temporários
  (`evengia empacotar`, `world::pack`/`unpack`).
- **Cache de partículas** `.evengia/cache/particles/<blake3>.evpart`: postcard + zstd com cabeçalho
  `EVPA` + versão, invalidado pelo hash da origem + versão do importador.
- **Cache de modelos** `.evengia/cache/modelos/<blake3>.evmodelo` (postcard + zstd): modelo pronto para
  desenhar e colidir. A chave cobre a origem, as dependências e a versão do importador. Os campos de
  distância das malhas ocas ficam em `.evengia/cache/campos`.
- **Memória compartilhada** `.evengia/shm/particles.bin` (docs/CONTRACTS.md §8.2): cabeçalho de 64
  bytes (`EVSM`, versão, contador seqlock, passo, quantidade, capacidade, sinais, tempo) seguido de
  `count` × (x, y, z, temperatura) f32 e `count` × u16 de material.
- **Política `*.onnx`**: rede exportada pelo crate `agents` com a configuração do agente nos
  metadados (`evengia.corpo`, JSON) — ver docs/IA.md.

## 15. Pastas de um projeto

| Pasta | Conteúdo |
| --- | --- |
| `projeto.evengia.ron` | manifesto |
| `cenas/` | `*.scene.ron` |
| `prefabs/` | `*.prefab.ron` |
| `materiais/` | `*.material.ron`, `*.composite.ron` (substituem os padrão de mesmo nome) |
| `regras/` | `*.rules.ron` de transição de material |
| `assets/` | `.glb`, `.gltf`, `.fbx`, `.obj`, `.blend`, imagens `.png`, `*.visual.ron`, `procedencia.ron`, `.mhm`, `.osim`, `*.asset.ron`, `*.gen.ron`, `*.sdf.ron`, `*.body.ron` |
| `ui/` | `*.ui.ron` e imagens |
| `audio/` | regras de música, músicas, falas e sons (WAV ou OGG) |
| `testes/` | partidas e roteiros automáticos (seção 18) |
| `scripts/` | scripts C# (recarregados a quente) |
| `politicas/` | políticas ONNX (`ia:<arquivo>`) |
| `controles.ron` | ações globais |
| `.mcp.json`, `CLAUDE.md` | servidor MCP e instruções para o Claude Code |
| `.evengia/` | gerado: caches, snapshots, saves, replays, eras, regiões em disco, memória compartilhada, estado do editor e do MCP, sessões do estúdio, jogos exportados (fora do git e do pacote) |

## 16. Aparência de modelos (`*.visual.ron`)

Material PBR que um `Modelo` usa em `visuais`. É só aparência: massa, atrito e som vêm do material
físico (seção 8.1).

```ron
(
    version: 1,
    nome: "madeira pintada",
    cor_base: (0.8, 0.3, 0.2, 1.0),   // linear, com alfa
    rugosidade: 0.7,
    tex_cor: Some("assets/tabuas_cor.png"),
    tex_normal: Some("assets/tabuas_normal.png"),
)
```

| Campo | Padrão | Significado |
| --- | --- | --- |
| `cor_base`, `emissivo` | branco, preto | lineares |
| `metalico`, `rugosidade` | 0, 0,8 | 0..1 |
| `forca_normal`, `forca_oclusao` | 1, 1 | |
| `tex_cor`, `tex_emissivo` | `None` | sRGB, caminho no projeto |
| `tex_metal_rug` | `None` | rugosidade no G, metálico no B |
| `tex_normal`, `tex_oclusao` | `None` | oclusão no R |
| `alfa`, `limiar_alfa` | `Opaco`, 0,5 | `Opaco`, `Recorte` ou `Mistura` |
| `dois_lados`, `sem_luz`, `pixelada` | `false` | desenha os dois lados; ignora a iluminação; sem suavização (pixel art) |

## 17. Procedência dos assets (`assets/procedencia.ron`)

De onde veio cada arquivo de `assets/` e `audio/`. As ferramentas que geram e importam gravam sozinhas;
um arquivo seu entra à mão com `origem: "proprio"`.

```ron
(
    versao: 1,
    arquivos: {
        "assets/heroi.glb": (origem: "gerado", modelo: "...", online: false, licenca: "MIT", restricao: "", pedido: "herói de capa", custo_usd: None, data: "2026-12-23T12:00:00Z"),
        "audio/tema.ogg": (origem: "proprio"),
    },
)
```

`origem` é `gerado`, `importado` ou `proprio`. Geram aviso (`licencas_listar` e exportação), sem bloquear:
`restricao` preenchida, `licenca` vazia em arquivo que não é próprio e arquivo sem registro. O
`LICENCAS.txt` do jogo exportado usa este arquivo, sem o pedido nem o custo.

## 18. Testes jogados

- **Partida** (`testes/*.partida.ron`): intenções, cumpridas olhando o estado do jogo, então continuam
  valendo quando um número da fase muda. Rodam sem janela em `evengia playtest --gravadas` e em
  `verificar_projetos`.

  ```ron
  (
      version: 1,
      cena: Some("cenas/fase1.scene.ron"),   // ausente = a inicial do projeto
      espera: Vitoria,                       // ou Derrota
      limite_s: 300.0,
      passos: [
          Ir(entidade: Some("chave")),
          Interagir(),
          Lutar(tag: "inimigo", distancia: 8.0, ate: "count_alive('inimigo') == 0"),
          Esperar(condicao: "objectives_done()"),
      ],
  )
  ```

  | Passo | Campos (padrão) |
  | --- | --- |
  | `Ir` | `entidade` ou `ponto`; `distancia` de chegada, m (1), `limite_s` (30), `opcional` (`false`). Vai pela navegação |
  | `Andar` | `ponto`, `distancia` (1), `limite_s` (30). Em linha reta |
  | `Acao` | `nome`, `valor` (1), `eixo`, `segundos` (0 = um passo) |
  | `Interagir` | `id` e `alvo` (ausentes = o que estiver mais perto) |
  | `Conversar` | `escolhas: [0, 1]` |
  | `Lutar` | `tag`, `distancia`, `ate` (condição), `limite_s` (30) |
  | `Comando` | `tipo` (`jogo.*`), `alvo`, `dados`, `vezes` (1) |
  | `Pilotar` | `corrida`, `habilidade` (0 a 1) |
  | `Esperar` | `condicao`, `limite_s` (30) |
  | `Rodar` | `segundos` |
  | `Conferir` | `condicao`, que tem de valer naquele instante |

  Para entrar num gatilho pequeno, use uma `distancia` menor: a posição de quem anda é a dos pés, e a
  distância até um volume suspenso conta também a altura.
- **Roteiro** (`.ron` ou `.json`, ferramenta `jogo_roteiro`): entradas reais no jogo aberto em janela, com
  os itens `entrada`, `menu`, `esperar`, `conferir` e `print`. O estúdio usa
  `testes/vitoria.roteiro.json` e `testes/derrota.roteiro.json`.

## 19. Partitura (som e música por síntese)

O argumento `partitura` da ferramenta `som_sintetizar` (`audio::partitura::Partitura`). O resultado é um WAV de
48 kHz; a partitura não fica no projeto.

| Campo | Padrão | Significado |
| --- | --- | --- |
| `bpm` | 60 | batidas por minuto; com 60, uma batida é um segundo |
| `duracao_s` | até a última nota | corta ou completa com silêncio (até 600 s) |
| `emenda` | `false` | laço: o rabo das notas e dos efeitos continua no começo |
| `semente` | 1 | varia os ruídos |
| `pico_db` | -3 | volume final do ponto mais alto, dBFS |
| `mono` | `false` | um canal; use em sons posicionados no mundo |
| `instrumentos` | — | nome → instrumento |
| `faixas` | — | somadas |
| `eco` | — | `{batidas: 0.75, retorno: 0.35, mistura: 0.25}` |
| `reverberacao` | — | `{tamanho: 0.5, mistura: 0.2}` |

**Instrumento**: `camadas` (até 16), `ataque` (0,005 s), `decaimento` (0,1 s), `sustentacao` (0,7: volume enquanto a
nota dura; 0 em percussão), `soltura` (0,1 s), `filtro`, `vibrato` (`[Hz, semitons]`), `tremolo` (`[Hz, 0..1]`),
`deslize` (`[semitons, s]`: a nota começa deslocada e chega à altura; tiro e pulo usam valores grandes), `saturacao`
(0 a 1), `ganho`.

**Camada**: `onda`, `ganho` (1), `semitons` (0), `desafinar` (centésimos; duas camadas com -6 e 6 engrossam o som),
`largura` (0,5, da `Quadrada`), `razao` (2), `indice` (2) e `indice_cai_s` (da `Fm`: sino e piano elétrico). Ondas: `Seno`,
`Triangulo`, `Serra`, `Quadrada`, `Ruido`, `RuidoRosa`, `RuidoMarrom`, `Fm`, `Corda`.

**Filtro**: `tipo` (`PassaBaixa`, `PassaAlta`, `PassaBanda`), `corte` (2000 Hz), `q` (0,7), `desvio` (Hz somados ao corte no
começo da nota) e `desvio_s` (tempo para sumirem).

**Faixa**: `instrumento`, `notas`, `ganho` (1), `pan` (-1 a 1), `inicio` (batida), `repetir` (1), `transpor` (semitons).

**Notas**, separadas por espaço: `C4:1` (nota, oitava, duração em batidas), `F#3`, `Bb2`, `440hz`, `*0.6` no fim (força),
`-:2` (pausa), `[C4 E4 G4]:2` (acorde), `(C3:1 G3)x4` (repetição) e `x` (sem altura definida, para ruído). `|` só separa.
Sem oitava ou duração, valem as da nota anterior.

Receitas: **passo** `Ruido` com passa-baixa em 900 Hz, `decaimento` 0,08 e `sustentacao` 0. **Golpe** `Ruido` com
passa-banda e `desvio` 3000. **Explosão** `RuidoMarrom` com `decaimento` 1,5, mais `Seno` com `deslize: [24, 0.2]`. **Moeda** `Quadrada`
com `B5:0.08 E6:0.4`. **Bumbo** `Seno` com `deslize: [36, 0.06]` e `C2`. **Colchão** `Serra` em duas camadas
desafinadas, `ataque` 0,8 e passa-baixa em 1200 Hz.
