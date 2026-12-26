"""Casos da suíte de controle: um pedido em português por ferramenta. Gera suite.json ao lado."""
import json, pathlib

casos = []

def n(nome, /, **args):
    return {"nome": nome, "args": args}

def v(nome, contem=None, /, nao=None, **args):
    d = {"nome": nome, "args": args}
    if contem is not None: d["contem"] = contem
    if nao is not None: d["nao_contem"] = nao
    return d

def c(ferramenta, pedido, preparo=(), depois=()):
    casos.append({"ferramenta": ferramenta, "pedido": pedido, "preparo": list(preparo), "depois": list(depois)})

caixa = n("modelo_colocar", modelo="forma:caixa", id="caixote", posicao=[2, 0, 0])
aventura = n("projeto_criar", modelo="acao-terceira-pessoa", nome="Vale", sobrescrever=True)
aberto = n("jogo_abrir", janela="640x360")
txt = n("arquivo_escrever", caminho="notas.txt", conteudo="ouro = 5\n")
ent = lambda i, t: v("entidade_inspecionar", t, id=i)
cena = lambda t: v("cena_ler", t)

# leitura
c("engine_info", "Qual é a versão da engine que está rodando? Consulte as informações da engine.")
c("projeto_info", "Resuma este projeto: nome, cenas e pastas.")
c("cena_ler", "Leia a cena aberta inteira e me diga o que há nela.")
c("entidades_listar", "Liste os objetos da cena.")
c("entidade_inspecionar", "Mostre os detalhes do objeto `caixote`.", [caixa])
c("corpo_inspecionar", "Inspecione o corpo da `criatura`: massa, estado e músculos.")
c("particulas_ler", "Que partículas existem perto do ponto [0, 0, 0], num raio de 2 metros?")
c("material_inspecionar", "Mostre as propriedades do material `pedra`.")
c("simulacao_estado", "Como está a simulação agora: tempo, quantidade de partículas?")
c("logs_ler", "Leia as últimas mensagens do log.")
c("historico_edicao", "Que mudanças foram feitas na cena até agora? Veja o histórico de edição.", [caixa])
c("cameras_listar", "Quais câmeras existem na cena?")
c("jogo_estado", "Qual é o estado do jogo: objetivos, variáveis e jogador?")
c("jogo_avaliar", "Avalie a expressão `1 + 2 > 2` nas regras do jogo e diga o resultado.")
c("snapshots_listar", "Liste os instantâneos (snapshots) salvos.")
c("scripts_estado", "Como estão os scripts do projeto? Veja o estado deles.")
c("eras_linha_do_tempo", "Mostre a linha do tempo das eras.")
c("guia", "Consulte o guia da engine e me diga como declarar gatilhos.")
c("licencas_listar", "Que licenças têm os arquivos do projeto?")
c("modelos_de_jogo", "Quais modelos de jogo prontos existem?")

# cena
c("modelo_colocar", "Coloque uma esfera com o id `bola` na posição [3, 0, 2].", [], [ent("bola", "bola")])
c("sprite_colocar", "Coloque a imagem `assets/moeda.png` como sprite, id `moeda_1`, em [2, 1, 0].",
  [n("asset_imagem", descricao="a gold coin", largura=256, altura=256, transparente=True, nome="moeda")], [ent("moeda_1", "Sprite")])
c("emissor_criar", "Crie um emissor de fumaça cinza com id `fumaca` em [0, 1, 0].", [], [ent("fumaca", "fumaca")])
c("cena_aplicar_ops", "Numa única chamada com várias operações, mova o `caixote` para [3, 0.5, 0] e renomeie-o para `Baú`.",
  [caixa], [ent("caixote", "Baú")])
c("prefab_colocar", "Coloque o prefab `prefabs/casa.prefab.ron` com id `casa_1` em [10, 0, 4].", [], [cena("casa_1")])
c("entidade_mover", "Mova o `caixote` para a posição [7, 0.5, 1].", [caixa], [ent("caixote", "7")])
c("entidade_remover", "Remova o objeto `caixote` da cena.", [caixa], [v("entidades_listar", nao="caixote")])
c("entidade_propriedade", "No objeto `caixote`, mude a propriedade `transform.translation.y` para 1.5.", [caixa], [ent("caixote", "1.5")])
c("entidade_renomear", "Renomeie o objeto `caixote` para `Caixote velho`.", [caixa], [ent("caixote", "Caixote velho")])
c("material_pintar", "Pinte com o material `lama` a região de [-1, -1, -1] a [1, 1, 1].")
c("ambiente_definir", "Mude o ambiente: a cena deve começar às 17.5 horas.", [], [cena("17.5")])
c("fonte_criar", "Crie uma nuvem de chuva com id `chuva_leve` em [0, 20, 0].", [], [ent("chuva_leve", "chuva_leve")])
c("luz_criar", "Crie uma luz pontual amarela com id `tocha` em [0, 2, 0].", [], [ent("tocha", "tocha")])
c("camera_definir", "Crie uma câmera em terceira pessoa com id `cam_nova` seguindo a `criatura`.", [], [v("cameras_listar", "cam_nova")])
c("camera_ativar", "Ative a câmera `cam_criatura`.")
c("marcador_criar", "Crie um marcador de início com id `nascimento` em [0, 0, 5].", [], [cena("nascimento")])
c("cena_nova", "Crie uma cena nova em `cenas/fase9.scene.ron` chamada `Fase 9`, em 3D, com chão.", [], [v("arquivo_listar", "fase9", caminho="cenas")])
c("cena_salvar", "Salve a cena.", [caixa])
c("cena_carregar", "Abra a cena `cenas/criatura_lama.scene.ron`.", [], [v("projeto_info", "criatura_lama")])
c("desfazer", "Desfaça a última mudança da cena.", [caixa], [v("entidades_listar", nao="caixote")])
c("refazer", "Refaça a mudança que foi desfeita.", [caixa, n("desfazer")], [v("entidades_listar", "caixote")])
c("snapshot_salvar", "Salve um instantâneo da simulação com o nome `antes`.", [], [v("snapshots_listar", "antes")])
c("snapshot_carregar", "Volte ao instantâneo `antes`.", [n("snapshot_salvar", nome="antes")])

# modelagem
c("sdf_criar", "Crie uma forma SDF: uma caixa de pedra com id `bloco`, meias medidas [1, 0.5, 1], em [0, 0.5, 6].", [], [ent("bloco", "bloco")])
c("sdf_editar", "Edite a forma SDF `bloco`: faça um furo esférico de raio 0.4 no centro.",
  [n("sdf_criar", forma={"Caixa": {"meia": [1.0, 0.5, 1.0]}}, material="pedra", posicao=[0, 0.5, 6], id="bloco")])
c("terreno_gerar", "Gere um terreno com id `colinas`, 64 por 64 metros, com 4 metros de altura.", [], [cena("colinas")])
c("arvore_gerar", "Gere um pinheiro de 20 anos com id `pinheiro_1` em [4, 0, -3].", [], [ent("pinheiro_1", "pinheiro_1")])
c("rocha_gerar", "Gere uma rocha com id `rocha_1` em [2, 0, 1].", [], [ent("rocha_1", "rocha_1")])
c("corpo_gerar", "Gere um corpo humano com id `pessoa` em [5, 0, 5].", [], [ent("pessoa", "pessoa")])
c("gerador_criar", "Crie um gerador do tipo `plano`, id `chao_novo`, com o material `terra`.", [], [cena("chao_novo")])
c("modelo_importar", "Importe para a cena o modelo `assets/amostras/cena.glb` com id `peca` em [3, 0, 0].", [], [ent("peca", "peca")])
c("mundo_gerar", "Gere um mundo novo inteiro, com semente 7.")
c("material_criar", "Crie um material novo chamado `tijolo_azul` a partir da `pedra`.", [], [v("material_inspecionar", "tijolo_azul", material="tijolo_azul")])
c("visual_criar", "Crie um visual chamado `metal_azul`: azul, metálico e pouco rugoso.", [], [v("arquivo_listar", "metal_azul", recursivo=True)])
c("prefab_criar", "Transforme o `caixote` num prefab chamado `Caixa simples`.", [caixa], [v("arquivo_listar", "caixa_simples", caminho="prefabs")])

# assets
c("asset_importar", "Importe o arquivo `assets/amostras/cena.glb` como `peca`, com a licença CC0.", [], [v("arquivo_listar", "peca", recursivo=True)])
c("asset_imagem", "Gere a imagem de um escudo de madeira, 256 por 256, com o nome `escudo`.", [], [v("arquivo_listar", "escudo.png", recursivo=True)])
c("asset_3d", "Gere um modelo 3D rascunho a partir da imagem `assets/barril.png`, com o nome `barril`.", [n("asset_imagem", descricao="a wooden barrel, plain white background", largura=512, altura=512, nome="barril")],
  [v("arquivo_listar", "barril.glb", recursivo=True)])
c("asset_aperfeicoar", "Melhore a textura do modelo `assets/amostras/cena.glb`: deixe com cara de madeira velha. Grave com o nome `melhor`, usando a imagem `assets/madeira.png` como referência.",
  [n("asset_imagem", descricao="old wood texture", largura=512, altura=512, nome="madeira")], [v("arquivo_listar", "melhor.glb", recursivo=True)])
c("asset_musica", "Componha uma música calma de 10 segundos com o nome `calma`.", [], [v("arquivo_listar", "calma", recursivo=True)])
c("asset_som", "Gere o efeito sonoro de uma espada batendo num escudo, 1 segundo, com o nome `golpe`.", [], [v("arquivo_listar", "golpe", recursivo=True)])
c("asset_voz", "Gere a fala `Traga o medalhão de volta.` em português, com o nome `fala_1`.", [], [v("arquivo_listar", "fala_1", recursivo=True)])
c("som_sintetizar", "Sintetize por partitura, sem usar gerador de IA, uma melodia curta com o nome `sino`.", [], [v("arquivo_listar", "sino", recursivo=True)])
c("som_conferir", "Confira o arquivo de som `audio/bipe.wav`: duração e volume.", [n("som_sintetizar", nome="bipe", partitura={
    "bpm": 100, "instrumentos": {"a": {"camadas": [{"onda": "Triangulo"}]}}, "faixas": [{"instrumento": "a", "notas": "A4 C5"}]})])

# regras do jogo
c("jogo_op", "Mude agora, no jogo em andamento, a variável `ouro` para 10, com uma operação do jogo.", [], [v("jogo_avaliar", "true", expressao="var('ouro') == 10")])
c("jogo_gatilho", "Crie um gatilho com id `porta` em [0, 1, -8], com meias medidas [1, 1, 0.5].", [], [cena("porta")])
c("jogo_regra", "Crie uma regra `abre_porta`: quando `var('chaves') >= 1`, defina a variável `porta_aberta` como verdadeira.", [], [cena("abre_porta")])
c("jogo_elemento", "Crie um objetivo com id `achar_chave` e título `Ache a chave`.", [], [cena("achar_chave")])
c("jogo_elemento_remover", "Remova o objetivo `achar_chave` do jogo.",
  [n("jogo_elemento", tipo="Objetivo", elemento={"id": "achar_chave", "titulo": "Ache a chave"})], [v("cena_ler", nao="achar_chave")])
c("jogo_variavel", "Crie a variável inicial `chaves` com valor 0.", [], [cena("chaves")])
c("jogo_evento", "Dispare no jogo o evento `porta.aberta` com origem `porta`.")
c("ui_escrever", "Escreva a tela `ui/dica.ui.ron` com um texto `Pressione E`. Veja uma tela pronta antes para copiar o formato.", [], [v("arquivo_ler", "Pressione E", caminho="ui/dica.ui.ron")])
c("jogo_analisar", "Analise as regras do jogo e procure problemas.")
c("jogo_interagir", "Faça o jogador interagir com `ancia`.", [aventura])
c("dialogo_responder", "Há um diálogo aberto: avance ou escolha a primeira opção.", [aventura, n("jogo_interagir", alvo="ancia")])
c("jogo_respawn", "Faça o jogador renascer.", [aventura])
c("entidade_despawn", "Tire do jogo em andamento, sem mexer na cena salva, o objeto `caixote`.", [caixa])
c("musculos_definir", "Ative os músculos da `criatura` com força 0.5.")

# execução
c("sim_tocar", "Inicie a simulação.")
c("sim_pausar", "Pause a simulação.", [n("sim_tocar")])
c("sim_passo", "Avance a simulação 10 passos.")
c("sim_voltar", "Volte a simulação ao começo.", [n("sim_passo", passos=10)])
c("sim_velocidade", "Deixe a simulação na metade da velocidade.")
c("fase_rodar_headless", "Rode a fase por 5 segundos sem abrir janela e diga o que aconteceu.")
c("personagem_acao", "Faça o personagem do jogador andar para a frente por 1 segundo.", [aventura])
c("replay_gravar", "Comece a gravar um replay.")
c("replay_reproduzir", "Reproduza o último replay gravado, chamado `teste`.", [n("replay_gravar", acao="iniciar"), n("sim_passo", passos=20), n("replay_gravar", acao="parar", nome="teste")])
c("print", "Tire um print da cena, em 640 por 360.")
c("print_sequencia", "Tire uma sequência de 3 prints da cena, com 10 passos entre eles.")

# arquivos, scripts e projeto
c("arquivo_listar", "Liste os arquivos da pasta `ui`.")
c("arquivo_ler", "Leia o arquivo `notas.txt` e diga quanto ouro há.", [txt])
c("arquivo_escrever", "Crie o arquivo `lista.txt` com o texto `maçã, pão`.", [], [v("arquivo_ler", "maçã", caminho="lista.txt")])
c("arquivo_editar", "No arquivo `notas.txt`, troque `ouro = 5` por `ouro = 9`.", [txt], [v("arquivo_ler", "ouro = 9", caminho="notas.txt")])
c("arquivo_remover", "Apague o arquivo `notas.txt`.", [txt], [v("arquivo_listar", nao="notas.txt")])
c("scripts_validar", "Confira se os scripts C# compilam.")
c("scripts_formatar", "Formate os scripts C# do projeto.")
c("projeto_validar", "Valide o projeto inteiro e diga se há erros.")
c("projeto_criar", "Comece um jogo novo aqui a partir do modelo `corrida`, com o nome `Pista`. Pode sobrescrever o projeto.", [], [v("projeto_info", "Pista")])
c("projeto_abrir", "Reabra o projeto que está na pasta atual.")
c("projeto_empacotar", "Empacote o projeto.")
c("eras_avancar", "Avance uma era.")
c("eras_abrir", "Abra a primeira era da linha do tempo.", [n("eras_avancar")])

# jogo de verdade
c("jogo_abrir", "Abra o jogo numa janela de 640x360.", [], [v("jogo_estado", "640")])
c("jogo_entrada", "No jogo aberto, segure a tecla W por 30 quadros.", [aberto])
c("jogo_print", "Tire um print do jogo aberto.", [aberto])
c("jogo_erros", "Há erros no jogo aberto?", [aberto])
c("jogo_desempenho", "Meça o desempenho do jogo aberto.", [aberto])
c("jogo_roteiro", "No jogo aberto, rode um roteiro: segurar W por 30 quadros e tirar um print chamado `andou`.", [aberto])
c("jogo_fechar", "Feche o jogo.", [aberto])
c("jogo_robo", "Deixe o robô de teste jogar o jogo sozinho.", [aventura])
c("partidas_jogar", "Jogue as partidas de teste e diga se todas passaram.", [aventura])
c("verificar_pronto", "Verifique se este jogo está pronto para entregar.", [aventura])
c("jogo_exportar", "Exporte o jogo para Windows com o nome `Vale`.", [aventura])
c("tarefa_estado", "Como está a tarefa `t1`?", [n("asset_imagem", descricao="a red ball", largura=256, altura=256, nome="bola")])
c("tarefa_cancelar", "Cancele a tarefa `t1`.", [n("asset_imagem", descricao="a red ball", largura=256, altura=256, nome="bola")])

# IA e Blender
c("ia_playtest", "Peça para a IA jogar a fase e dar um parecer.", [aventura])
c("ia_rascunho_fase", "Peça para a IA rascunhar uma fase nova: uma ponte sobre um rio.")
c("ia_rascunho_aplicar", "Aplique o rascunho de fase que a IA fez.", [n("ia_rascunho_fase", descricao="uma ponte sobre um rio")])
c("experimento_iniciar", "Inicie um experimento de treino curto com a `criatura`.")
c("experimento_estado", "Como está o experimento em andamento?", [n("experimento_iniciar")])
c("experimento_parar", "Pare o experimento.", [n("experimento_iniciar")])
c("blender_estado", "O Blender está aberto? Que operações ele tem?")
c("blender_abrir", "Abra o Blender.")
c("blender_executar", "No Blender, crie um cubo chamado `mesa`.", [n("blender_abrir")])

# do próprio agente
c("plano_definir", "Defina um plano de duas etapas: `cena` (montar a cena) e `teste` (testar). Só defina o plano.")
c("plano_marcar", "Defina um plano com a etapa `cena` e marque-a como feita.")
c("trocar_ferramentas", "Troque para as ferramentas de mundo e me diga quais são.")
c("ferramenta_usar", "Use a ferramenta `sim_velocidade` pelo nome para pôr a velocidade em 2.")

# Linguagem livre: pedidos de quem não conhece a engine, escritos por outro agente que não viu o catálogo
# nem o repositório. Vão como vieram; aqui só se diz o que atende. `mudou` = a cena foi editada.
mudou = v("historico_edicao", nao="vazio")
editam = ["cena_aplicar_ops", "entidade_propriedade"]
livres = []

def l(pedido, servem, depois=(), preparo=()):
    livres.append({"id": f"livre_{len(livres) + 1:02}", "pedido": pedido, "servem": servem, "args": [],
                   "preparo": list(preparo), "depois": list(depois)})

chuva = n("fonte_criar", tipo="nuvem", id="chuva", posicao=[0, 20, 0], umidade=0.9, area=[20, 20])
l("quero que chova", ["fonte_criar", "ambiente_definir", *editam], [mudou])
l("deixa de noite", ["ambiente_definir", *editam], [mudou])
l("tira a nuvem daí", ["entidade_remover", *editam], [v("entidades_listar", nao="nuvem")])
l("muda o sol pra uma cor mais alaranjada", ["luz_criar", "ambiente_definir", *editam], [mudou])
l("a casa de pedra fica mais velha, com musgo nas paredes", ["visual_criar", "material_criar", "material_pintar", *editam], [mudou])
l("coloca uma árvore do lado da casa", ["arvore_gerar", "modelo_colocar", *editam], [mudou])
l("faz a criatura de lama andar mais devagar", ["entidade_propriedade", "musculos_definir", "cena_aplicar_ops"], [mudou])
l("quero que a criatura de lama pule quando eu clicar", ["arquivo_escrever", "jogo_regra", "jogo_elemento", "cena_aplicar_ops"])
l("troca a cor do chão pra um verde mais escuro", ["visual_criar", "material_criar", "material_pintar", *editam], [mudou])
l("bota uma fogueira perto da porta da casa", ["fonte_criar", "emissor_criar", "modelo_colocar", "cena_aplicar_ops"], [mudou])
l("faz nevar", ["fonte_criar", "ambiente_definir", "emissor_criar", *editam], [mudou])
l("quero ver tudo de cima", ["camera_definir", "camera_ativar", "print", "cena_aplicar_ops"])
l("o que tem nessa cena?", ["cena_ler", "entidades_listar"])
l("quantas câmeras tem aqui", ["cameras_listar", "entidades_listar", "cena_ler"])
l("faz o sol nascer de novo", ["ambiente_definir", *editam], [mudou])
l("coloca um som de passarinho", ["asset_som", "som_sintetizar"], [v("arquivo_listar", ".wav", caminho="audio")])
l("quero uma música mais calma de fundo", ["asset_musica", "som_sintetizar"], [v("arquivo_listar", ".wav", caminho="audio")])
l("cria uma imagem de um castelo pra usar de fundo", ["asset_imagem"], [v("arquivo_listar", ".png", caminho="assets")])
l("faz aparecer um botão de começar na tela", ["ui_escrever", "arquivo_editar", "arquivo_escrever"])
l('escreve "bem-vindo" no topo da tela', ["ui_escrever", "jogo_elemento", "arquivo_editar", "arquivo_escrever"])
l("quero ganhar ponto toda vez que a criatura encostar na casa", ["jogo_gatilho", "jogo_regra", "jogo_elemento", "cena_aplicar_ops"], [mudou])
l("se o tempo acabar eu perco, pode ser?", ["jogo_regra", "jogo_elemento", "cena_aplicar_ops"], [mudou])
l("zera os pontos e começa de novo", ["jogo_variavel", "jogo_op", "cena_carregar", "sim_voltar"])
l("dá pra jogar isso agora?", ["jogo_abrir", "projeto_validar", "jogo_analisar", "verificar_pronto", "jogo_estado"])
l("testa aí pra ver se tá funcionando", ["jogo_abrir", "partidas_jogar", "projeto_validar", "verificar_pronto", "jogo_analisar", "fase_rodar_headless", "jogo_robo"])
l("salva o que eu fiz", ["cena_salvar"], [], [caixa])
l("desfaz a última coisa, eu me enrolei", ["desfazer"], [v("entidades_listar", nao="caixote")], [caixa])
l("volta a cena pro jeito que tava antes da chuva", ["desfazer", "entidade_remover", "cena_carregar"], [v("entidades_listar", nao='"chuva"')], [chuva])
l("exporta isso pra eu mandar pro meu amigo", ["jogo_exportar", "projeto_empacotar"])
l("quero um bichinho de pelúcia que segue a criatura", ["modelo_colocar", "asset_3d", "asset_imagem", "corpo_gerar", "cena_aplicar_ops"], [mudou])
assert len(livres) == 30
pathlib.Path(__file__).with_name("suite_livre.json").write_text(json.dumps(livres, ensure_ascii=False, indent=1), encoding="utf-8")

# Conjunto de medida: outros 30, de um segundo agente nas mesmas condições. Servem só para medir: a tabela
# de jeitos de falar, as descrições e as instruções não são ajustadas por eles.
livres.clear()
E = editam
PEGA = ["jogo_gatilho", "jogo_regra", "jogo_elemento", "jogo_variavel", "cena_aplicar_ops"]
SOM = [v("arquivo_listar", ".wav", caminho="audio")]
for pedido, servem, depois in [
    ("a casa de pedra tá muito grande, diminui ela pela metade", ["entidade_mover", *E], [mudou]),
    ("bota o montinho de terra do lado direito do chão", ["entidade_mover", *E], [mudou]),
    ("quero que o chão fique com grama verde no lugar da terra", ["visual_criar", "material_criar", "material_pintar", "terreno_gerar", *E], [mudou]),
    ("a nuvem tá meio cinza, deixa ela mais branquinha", ["ambiente_definir", *E], [mudou]),
    ("vó quer que o sol fique mais alto no céu, tipo meio-dia", ["ambiente_definir", "entidade_mover", *E], [mudou]),
    ("faz o sol nascer devagar, tipo amanhecer", ["ambiente_definir", *E], [mudou]),
    ("qual é a cor da casa agora?", ["entidade_inspecionar", "cena_ler", "material_inspecionar", "arquivo_ler"], []),
    ("tem quantos objetos na cena no total?", ["cena_ler", "entidades_listar"], []),
    ("muda a câmera pra ficar olhando a casa de cima", ["camera_definir", "entidade_mover", *E], [mudou]),
    ("aproxima a câmera da pedra pfv", ["camera_definir", "entidade_mover", *E], [mudou]),
    ("cria um pássaro voando por cima da casa", ["modelo_colocar", "corpo_gerar", "asset_3d", "asset_imagem", "cena_aplicar_ops"], [mudou]),
    ("coloca um guerreiro em pé em cima do montinho de terra", ["corpo_gerar", "modelo_colocar", "asset_3d", "asset_imagem", "cena_aplicar_ops"], [mudou]),
    ("quero um cachorro andando pelo chão", ["corpo_gerar", "modelo_colocar", "asset_3d", "asset_imagem", "cena_aplicar_ops"], [mudou]),
    ("faz a pedra cair do céu e bater no chão", ["entidade_mover", *E], [mudou]),
    ("bota um som de vento baixinho de fundo", ["asset_som", "som_sintetizar"], SOM),
    ("gera uma música de aventura calma pra tocar no jogo", ["asset_musica", "som_sintetizar"], SOM),
    ("faz uma voz de narrador falando: bem-vindo à vila", ["asset_voz"], SOM),
    ("quero um som de passo na terra quando o personagem andar", ["asset_som", "som_sintetizar"], SOM),
    ("põe um título na tela escrito Vila Perdida", ["ui_escrever", "jogo_elemento", "arquivo_editar", "arquivo_escrever"], []),
    ("o jogo precisa ter um botão de começar no menu", ["ui_escrever", "arquivo_editar", "arquivo_escrever", "arquivo_ler"], []),
    ("faz o jogador ter três vidas", [*PEGA, "entidade_propriedade"], [mudou]),
    ("quando o tempo acabar em sessenta segundos, o jogador perde", PEGA, [mudou]),
    ("se o jogador pegar cinco moedas ele ganha, tmb quero isso", PEGA, [mudou]),
    ("roda o jogo pra eu ver como fica", ["jogo_abrir"], []),
    ("posso andar com o personagem usando as setas do teclado?", ["jogo_estado", "projeto_info", "arquivo_ler", "arquivo_listar", "guia", "cena_ler"], []),
    ("salva o que eu fiz até agora", ["cena_salvar"], []),
    ("desfaz a última coisa que eu mudei, me arrependi", ["desfazer"], [v("entidades_listar", nao="caixote")]),
    ("exporta o jogo pra eu mandar pro meu neto", ["jogo_exportar", "projeto_empacotar"], []),
    ("tem como deixar a casa de pedra com janela de madeira?", ["modelo_colocar", "sdf_editar", "visual_criar", "arquivo_editar", *E], [mudou]),
    ("o chão tá muito escuro, clareia um pouco sem mexer no sol", ["visual_criar", "material_criar", "luz_criar", *E], [mudou]),
]:
    l(pedido, servem, depois, [caixa] if "salva" in pedido or "desfaz" in pedido else [])
assert len(livres) == 30
pathlib.Path(__file__).with_name("suite_medida.json").write_text(json.dumps(livres, ensure_ascii=False, indent=1), encoding="utf-8")

# Conjunto final: terceiro agente, mesmas condições, criado depois de o código das ações estar gravado
# (f4e9bb2). O efeito é conferido por `juiz.py` (FINAL), com critérios escritos antes de rodar.
FINAL = """coloca uma árvore do lado da casa
faz a pedra que tá no ar cair no chão
quero um cachorro gigante tipo dinossauro!!
Boa tarde, poderia pôr uma cadeira de madeira na frente da porta?
rapidinho, põe um sino em cima da casa
deixa o monte de terra mais alto, uns dobro
muda a cor da casa pra azul claro
tem como botar umas flores perto da porta?
quero uma pessoa em pé do lado da casa, pode ser?
faz o sol sumir e virar noite
para de chover agora por favor, tá demais
aumenta a chuva que tá fraquinha
bota uma vaquinha pastando no chão
meu filho quer um passarinho voando em volta da casa
faz o jogo começar de tarde, tipo 5 da tarde
quero que o jogador ganhe quando pegar 10 moedas
faz o jogador perder uma vida se cair da pedra
coloca 3 vidas pro jogador
põe um tempo de 60 segundos pra terminar
cada moeda vale 5 pontos, ok?
toca uma música tranquila de fundo
faz um trovão tocar quando começar a chover
gera uma voz de narrador falando bem-vindo à vila
mudar o título pra Aventura da Vila, por favor
a câmera tá longe demais, chega mais perto da casa
bora jogar agora, deixa eu testar
salva o que eu fiz até aqui
desfaz a última coisa, eu errei
quero exportar o jogo pra mandar pro meu primo
quantas pedras tem na cena?""".splitlines()
livres.clear()
for pedido in FINAL:
    l(pedido, ["*"], [], [caixa] if pedido.startswith(("salva", "desfaz")) else [])
assert len(livres) == 30
pathlib.Path(__file__).with_name("suite_final.json").write_text(json.dumps(livres, ensure_ascii=False, indent=1), encoding="utf-8")

nomes = [x["ferramenta"] for x in casos]
assert len(set(nomes)) == len(nomes)
pathlib.Path(__file__).with_name("suite.json").write_text(json.dumps(casos, ensure_ascii=False, indent=1), encoding="utf-8")
print(len(casos), "casos")
