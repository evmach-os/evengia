//! Toda ferramenta que altera algo recusa campo e id que não existem e diz o que mudou. O teste passa por
//! todas as registradas: uma ferramenta nova entra aqui sem que ninguém a acrescente.

use std::path::PathBuf;

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use serde_json::{Value, json};

use super::{EngineToolsProvider, FonteEngine};
use crate::{Catalogo, Content, McpConfig, McpServer, ToolError, ToolOutput};

const INVENTADO: &str = "campo_inventado_zz";

/// Objetos de conteúdo livre: o autor escolhe os nomes, e não há o que recusar.
const LIVRES: &[(&str, &str)] = &[
    ("som_sintetizar", "/partitura/instrumentos"),
    ("sprite_colocar", "/animacoes"),
    // os argumentos são conferidos pelo add-on, dentro do Blender
    ("blender_executar", "/argumentos"),
    // quem confere é a ferramenta chamada
    ("ferramenta_usar", "/argumentos"),
];

struct Banco {
    base: PathBuf,
    servidor: McpServer,
}

impl Drop for Banco {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn banco(nome: &str) -> Banco {
    let base = std::env::temp_dir().join(format!("evengia-escrita-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let projeto = base.join("projeto");
    world::Project::create(&projeto, nome).unwrap();
    let mut cfg = McpConfig::new(&projeto);
    // nada da configuração de quem roda o teste
    cfg.dados_usuario = Some(base.join("dados"));
    let servidor = McpServer::new(cfg).unwrap();
    let raiz = projeto.clone();
    let fonte = FonteEngine::sob_demanda(move || {
        let mut c = EngineConfig::new(&raiz, EngineMode::Headless);
        c.scripts = ScriptHostMode::Off;
        EngineHandle::open(c).map_err(|e| e.to_string())
    });
    let provedor = EngineToolsProvider::com_fonte(fonte, servidor.sandbox().clone());
    let servidor = servidor.with_provider(provedor);
    servidor.consentimento().definir_autonomo(true).unwrap();
    Banco { base, servidor }
}

impl Banco {
    /// O projeto novo já nasce com um `jogador`; quem prova a criação de um tira esse antes.
    async fn sem_protagonista(&self) {
        self.certo("entidade_remover", json!({ "id": "jogador" }))
            .await;
    }

    async fn chamar(&self, nome: &str, args: Value) -> Result<ToolOutput, ToolError> {
        Catalogo::novo(&self.servidor, "teste")
            .chamar(nome, args, |_| {})
            .await
    }

    async fn certo(&self, nome: &str, args: Value) -> (String, Value) {
        let r = self
            .chamar(nome, args.clone())
            .await
            .unwrap_or_else(|e| panic!("{nome} {args}: {}", e.mensagem));
        let texto = r
            .conteudo
            .iter()
            .filter_map(|c| match c {
                Content::Text { text } => Some(text.as_str()),
                Content::Image { .. } => None,
            })
            .collect();
        (texto, r.estruturado.unwrap_or_default())
    }

    async fn erro(&self, nome: &str, args: Value) -> String {
        match self.chamar(nome, args.clone()).await {
            Err(e) => e.mensagem,
            Ok(r) => panic!("{nome} {args} devia falhar: {r:?}"),
        }
    }

    async fn com_caixote(&self) {
        self.certo(
            "modelo_colocar",
            json!({ "modelo": "caixa", "id": "caixote", "posicao": [0, 0, 0] }),
        )
        .await;
    }
}

/// Exemplo da ferramenta, sem depender de arquivos que o projeto do teste não tem.
fn argumentos(nome: &str) -> Value {
    let mut a = crate::exemplos::exemplo(nome).unwrap_or_else(|| json!({}));
    if nome == "modelo_colocar" {
        a["modelo"] = json!("caixa");
    }
    a
}

/// Caminhos de todos os objetos dentro de `v`, menos a raiz.
fn objetos(v: &Value, em: &str, l: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if !em.is_empty() {
                l.push(em.to_string());
            }
            for (k, x) in o {
                objetos(x, &format!("{em}/{k}"), l);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                objetos(x, &format!("{em}/{i}"), l);
            }
        }
        _ => {}
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn toda_ferramenta_de_escrita_recusa_campo_inventado() {
    let b = banco("campos");
    b.com_caixote().await;
    let mut falhas = Vec::new();
    let mut conferidas = 0;
    for t in b.servidor.definicoes() {
        if t.annotations.read_only_hint == Some(true) {
            continue;
        }
        conferidas += 1;
        let base = argumentos(&t.nome);
        let mut onde = vec![String::new()];
        objetos(&base, "", &mut onde);
        for em in onde {
            if LIVRES.contains(&(t.nome.as_str(), em.as_str())) {
                continue;
            }
            let mut a = base.clone();
            let Some(o) = a.pointer_mut(&em).and_then(Value::as_object_mut) else {
                continue;
            };
            o.insert(INVENTADO.into(), json!(1));
            match b.chamar(&t.nome, a).await {
                Err(e) if e.mensagem.contains(INVENTADO) => {}
                Err(e) => falhas.push(format!(
                    "{}{em}: o erro não fala do campo: {}",
                    t.nome, e.mensagem
                )),
                Ok(_) => falhas.push(format!("{}{em}: aceitou", t.nome)),
            }
        }
    }
    assert!(conferidas > 40, "só {conferidas} ferramentas de escrita");
    assert!(falhas.is_empty(), "{}", falhas.join("\n"));
}

/// O exemplo é o que o modelo copia: além de caber no esquema, a engine tem de aceitá-lo.
#[tokio::test(flavor = "multi_thread")]
async fn exemplos_de_criacao_funcionam() {
    let b = banco("exemplos");
    b.sem_protagonista().await;
    b.com_caixote().await;
    let jogador = json!({
        "modelo": "capsula", "id": "jogador", "tags": ["jogador"], "personagem": {}
    });
    b.certo("modelo_colocar", jogador).await;
    let mut falhas = Vec::new();
    for nome in [
        "sdf_criar",
        "terreno_gerar",
        "arvore_gerar",
        "rocha_gerar",
        "gerador_criar",
        "entidade_mover",
        "entidade_propriedade",
        "entidade_renomear",
        "material_pintar",
        "ambiente_definir",
        "fonte_criar",
        "luz_criar",
        "camera_definir",
        "camera_ativar",
        "marcador_criar",
        "material_criar",
        "visual_criar",
        "jogo_op",
        "jogo_gatilho",
        "jogo_regra",
        "jogo_elemento",
        "jogo_elemento_remover",
        "jogo_variavel",
        "jogo_evento",
        "ui_escrever",
        "arquivo_escrever",
        "arquivo_editar",
        "personagem_acao",
        "cena_nova",
        "cena_carregar",
        "cena_aplicar_ops",
    ] {
        if let Err(e) = b.chamar(nome, argumentos(nome)).await {
            falhas.push(format!("{nome}: {}", e.mensagem));
        }
    }
    assert!(falhas.is_empty(), "{}", falhas.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn id_que_nao_existe_e_recusado_com_o_parecido() {
    let b = banco("ids");
    b.com_caixote().await;
    let mut falhas = Vec::new();
    for (nome, args) in [
        (
            "entidade_mover",
            json!({ "id": "caixotte", "posicao": [1, 0, 0] }),
        ),
        ("entidade_remover", json!({ "id": "caixotte" })),
        (
            "entidade_propriedade",
            json!({ "id": "caixotte", "caminho": "nome", "valor": "x" }),
        ),
        (
            "entidade_renomear",
            json!({ "id": "caixotte", "nome": "x" }),
        ),
        ("entidade_despawn", json!({ "id": "caixotte" })),
        ("camera_ativar", json!({ "id": "caixotte" })),
        (
            "sdf_editar",
            json!({ "id": "caixotte", "material": "pedra" }),
        ),
        (
            "musculos_definir",
            json!({ "id": "caixotte", "ativacoes": [0.5] }),
        ),
        (
            "personagem_acao",
            json!({ "entidade": "caixotte", "acao": "pular" }),
        ),
        (
            "jogo_interagir",
            json!({ "ator": "caixotte", "interacao": "abrir" }),
        ),
    ] {
        match b.chamar(nome, args).await {
            Ok(r) => falhas.push(format!("{nome}: aceitou {r:?}")),
            Err(e) if nome != "jogo_interagir" && !e.mensagem.contains("`caixote`") => {
                falhas.push(format!("{nome}: sem o parecido: {}", e.mensagem));
            }
            Err(_) => {}
        }
    }
    assert!(falhas.is_empty(), "{}", falhas.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn resposta_traz_o_antes_e_o_depois_ou_diz_que_nada_mudou() {
    let b = banco("mudou");
    b.com_caixote().await;
    let args = json!({ "id": "caixote", "caminho": "kind.material", "valor": "ferro" });
    let (texto, v) = b.certo("entidade_propriedade", args.clone()).await;
    assert!(texto.contains("→ ferro"), "{texto}");
    let m = &v["mudancas"][0];
    assert_eq!(m["onde"], "caixote.kind.material");
    assert_eq!(m["depois"], "ferro");
    assert_ne!(m["antes"], "ferro");

    // o mesmo valor de novo não é erro
    let (texto, v) = b.certo("entidade_propriedade", args).await;
    assert!(
        texto.contains("Nada mudou") && v["mudou"] == false,
        "{texto} {v}"
    );

    // campo que não existe: erro com o parecido, e nada entra no desfazer
    let antes = b
        .certo(
            "entidade_propriedade",
            json!({ "id": "caixote", "caminho": "nome", "valor": "A" }),
        )
        .await
        .1["tamanho_historico"]
        .clone();
    let e = b
        .erro(
            "entidade_propriedade",
            json!({ "id": "caixote", "caminho": "kind.materiall", "valor": "ferro" }),
        )
        .await;
    assert!(e.contains("quis dizer `material`"), "{e}");
    let depois = b
        .certo(
            "entidade_propriedade",
            json!({ "id": "caixote", "caminho": "nome", "valor": "B" }),
        )
        .await
        .1["tamanho_historico"]
        .clone();
    assert_eq!(depois.as_u64(), antes.as_u64().map(|n| n + 1));

    // da cena também
    let e = b
        .erro(
            "entidade_propriedade",
            json!({ "caminho": "ambiente.hora_inicail", "valor": 5 }),
        )
        .await;
    assert!(e.contains("`hora_inicial`"), "{e}");
    let (texto, _) = b
        .certo("ambiente_definir", json!({ "hora_inicial": 5.5 }))
        .await;
    assert!(
        texto.contains("`ambiente.hora_inicial`") && texto.contains("→ 5.5"),
        "{texto}"
    );

    let (texto, _) = b
        .certo(
            "entidade_mover",
            json!({ "id": "caixote", "posicao": [2, 0.5, 0] }),
        )
        .await;
    assert!(texto.contains("caixote.transform.translation"), "{texto}");
    let (texto, _) = b
        .certo(
            "entidade_mover",
            json!({ "id": "caixote", "posicao": [2, 0.5, 0] }),
        )
        .await;
    assert!(texto.contains("Nada mudou"), "{texto}");

    let (texto, _) = b.certo("sim_velocidade", json!({ "velocidade": 2 })).await;
    assert!(texto.contains("`simulacao.velocidade`: 1"), "{texto}");
    let (texto, _) = b.certo("sim_velocidade", json!({ "velocidade": 2 })).await;
    assert!(texto.contains("Nada mudou"), "{texto}");

    let ouro = json!({ "nome": "ouro", "valor": 10 });
    let (texto, _) = b.certo("jogo_variavel", ouro.clone()).await;
    assert!(texto.contains("ouro"), "{texto}");
    let (texto, _) = b.certo("jogo_variavel", ouro).await;
    assert!(texto.contains("Nada mudou"), "{texto}");

    let metal = json!({ "nome": "metal", "metalico": 1.0 });
    let (texto, _) = b.certo("visual_criar", metal.clone()).await;
    assert!(texto.contains("assets/metal.visual.ron"), "{texto}");
    let (texto, _) = b.certo("visual_criar", metal).await;
    assert!(texto.contains("Nada mudou"), "{texto}");

    let nota = json!({ "caminho": "notas.txt", "conteudo": "oi" });
    assert_eq!(
        b.certo("arquivo_escrever", nota.clone()).await.1["mudou"],
        true
    );
    assert_eq!(b.certo("arquivo_escrever", nota).await.1["mudou"], false);
}

/// Vale logo depois de colocar, sem nenhum passo da simulação.
#[tokio::test(flavor = "multi_thread")]
async fn superficie_acha_o_topo_do_objeto_e_o_que_ha_embaixo() {
    let b = banco("superficie");
    let caixa = |id: &str, y: f64| json!({ "modelo": "caixa", "id": id, "posicao": [40, y, 40], "tamanho": [2, 1, 2] });
    b.certo("modelo_colocar", caixa("mesa", 10.0)).await;
    b.certo("modelo_colocar", caixa("telhado", 15.0)).await;
    let altura = |v: &Value| v["ponto"][1].as_f64().unwrap();
    let (_, v) = b.certo("superficie_em", json!({ "x": 40, "z": 40 })).await;
    assert_eq!(
        (&v["achou"], &v["entidade"]),
        (&json!(true), &json!("telhado"))
    );
    assert!(
        (altura(&v) - 16.0).abs() < 0.01 && v["normal"][1].as_f64() > Some(0.99),
        "{v}"
    );
    for a in [
        json!({ "x": 40, "z": 40, "ignorar": ["telhado"] }),
        json!({ "x": 40, "z": 40, "de_altura": 14 }),
    ] {
        let (_, v) = b.certo("superficie_em", a).await;
        assert_eq!(v["entidade"], "mesa");
        assert!((altura(&v) - 11.0).abs() < 0.01, "{v}");
    }
    let e = b
        .erro(
            "superficie_em",
            json!({ "x": 0, "z": 0, "ignorar": ["telhadoo"] }),
        )
        .await;
    assert!(e.contains("telhadoo"), "{e}");
    b.certo("cena_nova", json!({ "caminho": "cenas/vazia.scene.ron" }))
        .await;
    let (_, v) = b.certo("superficie_em", json!({ "x": 0, "z": 0 })).await;
    assert_eq!(v["achou"], false);
}

/// O pedido é a medida final, qualquer que seja a da forma pronta.
#[tokio::test(flavor = "multi_thread")]
async fn forma_pronta_sai_do_tamanho_pedido() {
    let b = banco("tamanho");
    for forma in ["caixa", "esfera", "cilindro", "capsula", "cone"] {
        let (texto, _) = b
            .certo(
                "modelo_colocar",
                json!({ "modelo": forma, "tamanho": [0.6, 1.7, 0.6] }),
            )
            .await;
        assert!(texto.contains("0.60×1.70×0.60 m"), "{forma}: {texto}");
    }
}

/// O jogo de quem começa: cena nova com chão e um personagem. Ele fica no chão.
#[tokio::test(flavor = "multi_thread")]
async fn personagem_fica_no_chao_da_cena_nova() {
    let b = banco("chao");
    b.certo(
        "cena_nova",
        json!({ "caminho": "cenas/chao.scene.ron", "chao": true }),
    )
    .await;
    b.certo(
        "modelo_colocar",
        json!({ "modelo": "capsula", "id": "jogador", "tags": ["jogador"], "personagem": {} }),
    )
    .await;
    b.certo("sim_passo", json!({ "passos": 90 })).await;
    let (_, v) = b
        .certo("jogo_avaliar", json!({ "expressao": "pos('jogador').y" }))
        .await;
    let y = v["valor"].as_f64().unwrap();
    assert!(y.abs() < 0.05, "{y}");
}

#[tokio::test(flavor = "multi_thread")]
async fn permissoes_listam_so_o_que_nao_passa_direto() {
    let b = banco("permissoes");
    // no modo autônomo, que a bancada liga, tudo passa direto
    b.servidor.consentimento().definir_autonomo(false).unwrap();
    let (texto, v) = b.certo("mcp_permissoes", json!({})).await;
    assert!(texto.len() < 4000, "{} bytes", texto.len());
    let l = v["ferramentas"].as_array().unwrap();
    assert!(l.iter().all(|f| f["decisao"] != "permitir"), "{l:?}");
    assert!(texto.contains("projeto_abrir"), "{texto}");
}

/// Quem vem de fora acha os personagens e as peças prontas sem conhecer o repositório.
#[tokio::test(flavor = "multi_thread")]
async fn kit_se_lista_se_coloca_e_leva_a_procedencia() {
    let b = banco("kit");
    b.sem_protagonista().await;
    let (texto, _) = b.certo("kit_listar", json!({})).await;
    assert!(
        texto.contains("personagens: ") && texto.contains("carvalho"),
        "{texto}"
    );
    let r = b
        .chamar(
            "kit_listar",
            json!({ "categoria": "personagens", "fotos": true }),
        )
        .await
        .unwrap();
    assert!(
        r.conteudo
            .iter()
            .any(|c| matches!(c, Content::Image { .. }))
    );
    // a imagem só vai a quem pede
    let r = b
        .chamar("kit_listar", json!({ "categoria": "personagens" }))
        .await
        .unwrap();
    assert!(r.conteudo.iter().all(|c| matches!(c, Content::Text { .. })));
    let e = b
        .erro("modelo_colocar", json!({ "modelo": "kit:dragao" }))
        .await;
    assert!(e.contains("kit_listar"), "{e}");
    let e = b.erro("modelo_colocar", json!({})).await;
    assert!(e.contains("kit_listar"), "{e}");

    // quem esquece a etiqueta fica sabendo por que o teclado não responde
    let (texto, _) = b
        .certo(
            "modelo_colocar",
            json!({ "modelo": "kit:morador", "id": "morador", "posicao": [3, 0, 0] }),
        )
        .await;
    assert!(texto.contains("etiqueta `jogador`"), "{texto}");
    // sem modelo, o personagem é um do kit
    let (texto, _) = b
        .certo(
            "modelo_colocar",
            json!({ "id": "jogador", "tags": ["jogador"], "personagem": {} }),
        )
        .await;
    assert!(texto.contains("assets/kit/aventureiro.glb"), "{texto}");
    let (_, v) = b
        .certo("entidade_inspecionar", json!({ "id": "jogador" }))
        .await;
    let m = &v["definicao"]["kind"]["Modelo"];
    assert_eq!(m["animacao"]["inicial"], "parado", "{m}");
    b.certo(
        "modelo_colocar",
        json!({ "modelo": "kit:casa_a", "id": "casa", "posicao": [8, 0, 0] }),
    )
    .await;
    // a árvore é da engine: vai por gerador, na altura pedida, sem arquivo no projeto
    b.certo(
        "modelo_colocar",
        json!({ "modelo": "kit:pinheiro", "id": "pinheiro", "posicao": [-8, 0, 0], "altura": 10 }),
    )
    .await;
    let (_, v) = b
        .certo("entidade_inspecionar", json!({ "id": "pinheiro" }))
        .await;
    let g = &v["definicao"]["kind"]["Gerador"];
    assert_eq!(g["tipo"], "arvore_cenario", "{v}");
    let p = std::fs::read_to_string(b.base.join("projeto/assets/procedencia.ron")).unwrap();
    assert!(!p.contains("pinheiro"), "{p}");
    assert!(
        p.contains("assets/kit/casa_a.glb") && p.contains("proprio"),
        "{p}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn jogador_de_forma_simples_vira_aviso() {
    let b = banco("simples");
    b.certo(
        "cena_nova",
        json!({ "caminho": "cenas/f.scene.ron", "chao": true }),
    )
    .await;
    for (modelo, avisa) in [("capsula", true), ("kit:aventureiro", false)] {
        b.certo(
            "modelo_colocar",
            json!({ "modelo": modelo, "id": "jogador", "tags": ["jogador"], "personagem": {} }),
        )
        .await;
        b.certo("cena_salvar", json!({})).await;
        let (texto, v) = b.certo("projeto_validar", json!({})).await;
        assert_eq!(texto.contains("forma simples"), avisa, "{texto}");
        assert_eq!(v["erros"], 0, "{texto}");
        b.certo("entidade_remover", json!({ "id": "jogador" }))
            .await;
    }
}

/// Um tipo novo em `game` tem de aparecer aqui, ou quem usa o MCP conclui que não existe.
#[test]
fn jogo_elemento_oferece_todos_os_tipos() {
    let e = serde_json::from_value::<game::rules::TipoElemento>(json!("NaoExiste"))
        .unwrap_err()
        .to_string();
    let faltam: Vec<&str> = e
        .split('`')
        .skip(3)
        .step_by(2)
        .filter(|t| !super::jogo::TIPOS.contains(t))
        .collect();
    assert!(
        e.contains("Inimigo") && faltam.is_empty(),
        "{faltam:?} em {e}"
    );
}

/// Inimigo e aliado lutam de verdade, só com o que a ferramenta montou.
#[tokio::test(flavor = "multi_thread")]
async fn inimigo_e_aliado_prontos_lutam() {
    let b = banco("prontos");
    b.certo("cena_nova", json!({ "caminho": "cenas/luta.scene.ron" }))
        .await;
    b.certo(
        "modelo_colocar",
        json!({ "modelo": "caixa", "id": "piso", "tamanho": [60, 0.5, 60], "posicao": [0, -0.5, 0] }),
    )
    .await;
    b.certo(
        "modelo_colocar",
        json!({ "id": "jogador", "tags": ["jogador"], "personagem": {}, "posicao": [0, 0, 2] }),
    )
    .await;
    for a in [
        json!({ "tipo": "inimigo", "id": "ladrao", "posicao": [0, 0, -5], "giro_graus": 180,
                "saque": [{ "item": "moeda", "quantidade": 5 }] }),
        json!({ "tipo": "aliado", "id": "amigo", "posicao": [20, 0, 0] }),
        json!({ "tipo": "inimigo", "id": "outro", "posicao": [20, 0, -8], "vida": 9 }),
    ] {
        b.certo("jogo_pronto", a).await;
    }
    let (texto, v) = b.certo("projeto_validar", json!({})).await;
    assert_eq!(v["erros"], 0, "{texto}");
    b.certo("sim_passo", json!({ "passos": 900 })).await;
    let vale = |e: &'static str| json!({ "expressao": e });
    let (t, v) = b
        .certo("jogo_avaliar", vale("health('jogador') < 100"))
        .await;
    assert_eq!(v["verdadeiro"], true, "o ladrão não feriu o jogador: {t}");
    let (t, v) = b
        .certo("jogo_avaliar", vale("dead('outro') or not exists('outro')"))
        .await;
    assert_eq!(v["verdadeiro"], true, "o aliado não venceu: {t}");
    let e = b
        .erro(
            "jogo_pronto",
            json!({ "tipo": "inimigo", "id": "ladrao", "posicao": [0, 0, 0] }),
        )
        .await;
    assert!(e.contains("já há"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn porta_pronta_abre_para_o_lado_dela() {
    let b = banco("porta");
    b.com_caixote().await;
    let (texto, _) = b
        .certo(
            "jogo_pronto",
            json!({ "tipo": "porta", "id": "porta", "posicao": [3, 0, 0], "giro_graus": 90,
                    "modelo": "caixa", "tamanho": [2, 2.4, 0.1], "condicao": "has('@ator', 'chave')" }),
        )
        .await;
    assert!(!texto.contains("ATENÇÃO: por um vão"), "{texto}");
    let (cena, _) = b.certo("cena_ler", json!({})).await;
    assert!(
        cena.contains("abrir_porta") && cena.contains("fechar_porta"),
        "{cena}"
    );
    let e = b
        .erro(
            "jogo_pronto",
            json!({ "tipo": "porta", "id": "p2", "posicao": [0, 0, 9], "patrulha": [] }),
        )
        .await;
    assert!(e.contains("não vale para"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn musica_e_contador_prontos() {
    let b = banco("musica");
    let som = |nome: &str| {
        json!({ "nome": nome, "partitura": { "instrumentos": { "s": { "camadas": [{ "onda": "Seno" }] } },
                "faixas": [{ "instrumento": "s", "notas": "A4:1" }] } })
    };
    for n in ["calma", "briga"] {
        b.certo("som_sintetizar", som(n)).await;
    }
    let faixas = json!({ "menu": "audio/calma.wav", "exploracao": "audio/calma.wav", "luta": "audio/briga.wav" });
    b.certo("jogo_pronto", json!({ "tipo": "musica", "faixas": faixas }))
        .await;
    // de novo, só a que muda
    b.certo(
        "jogo_pronto",
        json!({ "tipo": "musica", "faixas": { "vitoria": "audio/calma.wav" } }),
    )
    .await;
    let p = b.base.join("projeto/audio/fundo.music.ron");
    // lido como o jogo lê: um estado entre aspas seria recusado
    let ler = |p: &std::path::Path| {
        audio::MusicRules::de_ron(&std::fs::read_to_string(p).unwrap(), p).unwrap()
    };
    assert_eq!(ler(&p).estados.len(), 4);
    // regras com outro nome, numa subpasta: muda essas, mantém o resto e não cria um segundo arquivo
    let outra = b.base.join("projeto/audio/trilha/minha.music.ron");
    std::fs::create_dir_all(outra.parent().unwrap()).unwrap();
    std::fs::rename(&p, &outra).unwrap();
    b.certo(
        "jogo_pronto",
        json!({ "tipo": "musica", "faixas": { "exploracao": "audio/briga.wav" } }),
    )
    .await;
    let r = ler(&outra);
    assert_eq!(r.estados.len(), 4, "{r:?}");
    let faixa = &r.faixas[&r.estados[&audio::EstadoMusica::Exploracao].faixa];
    assert!(outra.with_file_name(&faixa.arquivo).is_file(), "{faixa:?}");
    assert!(!p.exists());
    let e = b
        .erro(
            "jogo_pronto",
            json!({ "tipo": "musica", "faixas": { "festa": "audio/calma.wav" } }),
        )
        .await;
    assert!(e.contains("exploracao"), "{e}");
    let e = b
        .erro(
            "jogo_pronto",
            json!({ "tipo": "musica", "faixas": { "luta": "audio/nao.wav" } }),
        )
        .await;
    assert!(e.contains("som_sintetizar"), "{e}");

    let c = |id: &str, t: &str| json!({ "tipo": "contador", "id": id, "texto": t });
    b.certo(
        "jogo_pronto",
        c("cristais", "Cristais ${var.cristais:.0}/4"),
    )
    .await;
    b.certo("jogo_pronto", c("tempo", "Tempo ${var.tempo:t}"))
        .await;
    b.erro("jogo_pronto", c("cristais", "outro")).await;
    b.erro("jogo_pronto", c("ruim", "${var.x +}")).await;
    b.certo("cena_salvar", json!({})).await;
    let (texto, v) = b.certo("projeto_validar", json!({})).await;
    assert_eq!(v["erros"], 0, "{texto}");
    let hud = std::fs::read_to_string(b.base.join("projeto/ui/hud.ui.ron")).unwrap();
    assert!(hud.contains("contador_cristais") && hud.contains("contador_tempo"));
    assert!(!hud.contains("contador_ruim"));
}

/// Aprova tudo e guarda o que foi perguntado.
#[derive(Default)]
struct Aprova(parking_lot::Mutex<Vec<crate::permissions::ConfirmRequest>>);

impl crate::permissions::ConfirmHandler for Aprova {
    fn confirmar(
        &self,
        p: crate::permissions::ConfirmRequest,
    ) -> crate::BoxFuture<'static, crate::permissions::ConfirmDecision> {
        self.0.lock().push(p);
        Box::pin(async { crate::permissions::ConfirmDecision::Aprovar })
    }
}

/// Trocar o que a pessoa fez por um modelo: a cópia fica em disco e sobrevive a reabrir, com a cena aberta
/// entre os arquivos trocados (a engine recusa a edição) e fora deles (a engine a aceita, em memória).
#[tokio::test(flavor = "multi_thread")]
async fn sobrescrever_pergunta_com_a_lista_e_deixa_copia_em_disco() {
    for (nome, outra_cena) in [("troca-aberta", false), ("troca-outra", true)] {
        let b = banco(nome);
        let projeto = b.base.join("projeto");
        if outra_cena {
            b.certo("cena_nova", json!({ "caminho": "cenas/outra.scene.ron" }))
                .await;
        } else {
            b.certo("cena_ler", json!({})).await;
        }
        let rel = "cenas/inicial.scene.ron";
        let cena = projeto.join(rel);
        let da_pessoa = format!(
            "{}\n// feito pela pessoa\n",
            std::fs::read_to_string(&cena).unwrap()
        );
        std::fs::write(&cena, &da_pessoa).unwrap();
        let quem = std::sync::Arc::new(Aprova::default());
        b.servidor.definir_confirmacao(quem.clone());

        // sem `sobrescrever`, recusa e nem pergunta
        let e = b.erro("projeto_criar", json!({ "nome": nome })).await;
        assert!(e.contains(rel), "{e}");
        assert_eq!(std::fs::read_to_string(&cena).unwrap(), da_pessoa);

        let (texto, v) = b
            .certo(
                "projeto_criar",
                json!({ "nome": nome, "sobrescrever": true }),
            )
            .await;
        // no modo autônomo, que a bancada liga
        let pedidos = std::mem::take(&mut *quem.0.lock());
        assert_eq!(pedidos.len(), 1, "{nome}");
        assert!(pedidos[0].descricao.contains(rel), "{:?}", pedidos[0]);
        assert_eq!(
            pedidos[0].arquivos.len(),
            v["trocados"].as_array().unwrap().len(),
            "{nome}"
        );
        assert!(
            v["trocados"].as_array().unwrap().contains(&json!(rel)),
            "{v}"
        );
        assert_ne!(std::fs::read_to_string(&cena).unwrap(), da_pessoa);
        let pasta = v["copia"].as_str().unwrap();
        assert!(texto.contains(pasta), "{texto}");

        let sandbox = crate::sandbox::ProjectSandbox::new(&projeto).unwrap();
        let _reaberto = crate::Desfazer::new(std::sync::Arc::new(sandbox));
        let copia = projeto.join(pasta).join("arquivos").join(rel);
        assert_eq!(std::fs::read_to_string(copia).unwrap(), da_pessoa, "{nome}");

        // tudo igual ao modelo: não há o que perguntar
        b.certo(
            "projeto_criar",
            json!({ "nome": nome, "sobrescrever": true }),
        )
        .await;
        assert!(quem.0.lock().is_empty(), "{nome}");
    }
}

/// Modo autônomo, projeto ocupado e ninguém para confirmar: nada muda, nem com `sem_editor: permitir`.
#[tokio::test(flavor = "multi_thread")]
async fn sobrescrever_sem_ninguem_para_confirmar_nao_muda_nada() {
    let b = banco("troca-sozinho");
    let projeto = b.base.join("projeto");
    b.servidor
        .permissoes()
        .definir_sem_editor(crate::permissions::PoliticaSemEditor::Permitir)
        .unwrap();
    let cena = projeto.join("cenas/inicial.scene.ron");
    std::fs::write(&cena, "da pessoa").unwrap();
    let foto = || -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        walkdir::WalkDir::new(&projeto)
            .into_iter()
            .filter_entry(|e| e.file_name() != ".evengia")
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap()))
            .collect()
    };
    let f = foto();
    let e = b
        .erro(
            "projeto_criar",
            json!({ "nome": "x", "sobrescrever": true }),
        )
        .await;
    assert!(
        e.contains("Recusado") && e.contains("cenas/inicial.scene.ron"),
        "{e}"
    );
    assert!(f == foto());
    assert!(!projeto.join(".evengia/desfazer/copias").exists());
}

/// Deixa no projeto só o manifesto: aplicar um modelo troca ele e cria o resto.
fn so_o_manifesto(b: &Banco) -> PathBuf {
    let projeto = b.base.join("projeto");
    for e in std::fs::read_dir(&projeto).unwrap().flatten() {
        let (p, nome) = (e.path(), e.file_name());
        if nome == ".evengia" || nome == "projeto.evengia.ron" {
            continue;
        }
        if p.is_dir() {
            std::fs::remove_dir_all(p).unwrap();
        } else {
            std::fs::remove_file(p).unwrap();
        }
    }
    projeto.join("projeto.evengia.ron")
}

#[tokio::test(flavor = "multi_thread")]
async fn manifesto_intocado_sai_sem_pergunta_e_fica_na_copia() {
    let b = banco("manifesto-novo");
    let manifesto = so_o_manifesto(&b);
    let antes = std::fs::read_to_string(&manifesto).unwrap();
    // ninguém para confirmar: se perguntasse, seria recusado
    let (_, v) = b
        .certo("projeto_criar", json!({ "nome": "Outro jogo" }))
        .await;
    assert_eq!(v["trocados"], json!(["projeto.evengia.ron"]));
    let agora = std::fs::read_to_string(&manifesto).unwrap();
    assert!(agora.contains("Outro jogo") && agora != antes, "{agora}");
    let copia = b
        .base
        .join("projeto")
        .join(v["copia"].as_str().unwrap())
        .join("arquivos/projeto.evengia.ron");
    assert_eq!(std::fs::read_to_string(copia).unwrap(), antes);
}

#[tokio::test(flavor = "multi_thread")]
async fn manifesto_mudado_pela_pessoa_pergunta() {
    let b = banco("manifesto-dela");
    let manifesto = so_o_manifesto(&b);
    let t = std::fs::read_to_string(&manifesto).unwrap();
    let dela = t.replace("\"passos_por_segundo\": 60", "\"passos_por_segundo\": 30");
    assert_ne!(t, dela);
    std::fs::write(&manifesto, &dela).unwrap();
    let e = b
        .erro("projeto_criar", json!({ "nome": "Outro jogo" }))
        .await;
    assert!(
        e.contains("Recusado") && e.contains("projeto.evengia.ron"),
        "{e}"
    );
    assert_eq!(std::fs::read_to_string(&manifesto).unwrap(), dela);
    assert!(!b.base.join("projeto/cenas").exists());

    let quem = std::sync::Arc::new(Aprova::default());
    b.servidor.definir_confirmacao(quem.clone());
    let (_, v) = b
        .certo("projeto_criar", json!({ "nome": "Outro jogo" }))
        .await;
    assert_eq!(quem.0.lock()[0].arquivos, ["projeto.evengia.ron"]);
    let copia = b
        .base
        .join("projeto")
        .join(v["copia"].as_str().unwrap())
        .join("arquivos/projeto.evengia.ron");
    assert_eq!(std::fs::read_to_string(copia).unwrap(), dela);
}

/// A cena na memória continuaria a antiga, e salvar depois apagaria a do modelo.
#[tokio::test(flavor = "multi_thread")]
async fn cena_aberta_por_salvar_nao_e_trocada() {
    let b = banco("troca-suja");
    let quem = std::sync::Arc::new(Aprova::default());
    b.servidor.definir_confirmacao(quem.clone());
    let cena = b.base.join("projeto/cenas/inicial.scene.ron");
    let pessoa = format!(
        "{}\n// da pessoa\n",
        std::fs::read_to_string(&cena).unwrap()
    );
    std::fs::write(&cena, &pessoa).unwrap();
    b.com_caixote().await;
    let args = json!({ "nome": "x", "sobrescrever": true });
    let e = b.erro("projeto_criar", args.clone()).await;
    assert!(e.contains("cena_salvar"), "{e}");
    assert!(quem.0.lock().is_empty(), "nem chega a perguntar");
    assert_eq!(std::fs::read_to_string(&cena).unwrap(), pessoa);
    b.certo("cena_salvar", json!({})).await;
    b.certo("projeto_criar", args).await;
}

/// Projeto recém-criado e intocado, com `sobrescrever`: a proteção nova não pergunta, mas a permissão de sempre
/// continua pedindo confirmação fora do modo autônomo. Um arquivo da pessoa basta para perguntar por todos.
#[tokio::test(flavor = "multi_thread")]
async fn projeto_intocado_so_dispensa_a_pergunta_nova() {
    let b = banco("intocado");
    let projeto = b.base.join("projeto");
    let args = |nome: &str| json!({ "nome": nome, "sobrescrever": true });
    let manifesto = projeto.join("projeto.evengia.ron");
    let antes = std::fs::read_to_string(&manifesto).unwrap();

    // modo padrão, sem ninguém para confirmar
    b.servidor.consentimento().definir_autonomo(false).unwrap();
    let e = b.erro("projeto_criar", args("Outro")).await;
    assert!(e.contains("Recusado"), "{e}");
    assert_eq!(std::fs::read_to_string(&manifesto).unwrap(), antes);
    // e com alguém: a pergunta é a da permissão
    let quem = std::sync::Arc::new(Aprova::default());
    b.servidor.definir_confirmacao(quem.clone());
    b.certo("projeto_criar", args("Outro")).await;
    let pedidos = std::mem::take(&mut *quem.0.lock());
    assert_eq!(pedidos.len(), 1);
    assert_ne!(
        pedidos[0].origem,
        crate::permissions::OrigemRegra::TrocaArquivos
    );

    // modo autônomo: segue sem pergunta, com cópia
    b.servidor.consentimento().definir_autonomo(true).unwrap();
    let (_, v) = b.certo("projeto_criar", args("Terceiro")).await;
    assert!(quem.0.lock().is_empty());
    let trocados = v["trocados"].as_array().unwrap().len();
    assert!(trocados > 1, "{v}");
    assert!(
        projeto
            .join(v["copia"].as_str().unwrap())
            .join("indice.txt")
            .is_file()
    );

    // um arquivo da pessoa: pergunta por todos
    let tema = projeto.join("ui/tema.ui.ron");
    let t = std::fs::read_to_string(&tema).unwrap();
    std::fs::write(&tema, format!("{t}// da pessoa\n")).unwrap();
    b.certo("projeto_criar", args("Quarto")).await;
    let pedidos = std::mem::take(&mut *quem.0.lock());
    assert_eq!(pedidos.len(), 1);
    assert_eq!(
        pedidos[0].origem,
        crate::permissions::OrigemRegra::TrocaArquivos
    );
    assert_eq!(pedidos[0].arquivos.len(), trocados, "{:?}", pedidos[0]);
}

/// Intocada no disco, a cena não gera pergunta; com mudanças só na memória, ainda assim não pode ser trocada.
/// Vai direto às duas conferências: nenhum modelo embutido traz outra `cenas/inicial.scene.ron`.
#[tokio::test(flavor = "multi_thread")]
async fn cena_intocada_no_disco_e_mudada_na_memoria_nao_e_trocada() {
    let b = banco("suja-na-memoria");
    let saem = ["cenas/inicial.scene.ron".to_string()];
    b.certo("cena_ler", json!({})).await;
    assert!(crate::troca::cena_por_salvar(b.servidor.desfazer(), &saem).is_ok());
    b.com_caixote().await;
    assert!(crate::troca::da_pessoa(b.servidor.sandbox(), &saem).is_empty());
    let e = crate::troca::cena_por_salvar(b.servidor.desfazer(), &saem).unwrap_err();
    assert!(e.contains("cena_salvar"), "{e}");
    let outra = ["cenas/outra.scene.ron".to_string()];
    assert!(crate::troca::cena_por_salvar(b.servidor.desfazer(), &outra).is_ok());
}

/// Regravar por cima perderia o campo que a engine não conhece; editar o texto o preserva.
#[tokio::test(flavor = "multi_thread")]
async fn material_com_campo_desconhecido_nao_e_regravado() {
    let b = banco("material-campo");
    let rel = "materiais/lodo.material.ron";
    let real = b.base.join("projeto").join(rel);
    let texto = "(\n    version: 1,\n    name: \"lodo\",\n    physics: (\n        aderencia_magnetica: 5.0,\n        friction: 0.7,\n    ),\n)\n";
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    std::fs::write(&real, texto).unwrap();
    let e = b
        .erro("material_criar", json!({ "nome": "lodo", "base": "lama" }))
        .await;
    assert!(
        e.contains("`aderencia_magnetica` (linha 5)") && e.contains("Nada foi alterado"),
        "{e}"
    );
    assert_eq!(std::fs::read_to_string(&real).unwrap(), texto);
    b.certo(
        "arquivo_editar",
        json!({ "caminho": rel, "antigo": "friction: 0.7", "novo": "friction: 0.2" }),
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(&real).unwrap(),
        texto.replace("0.7", "0.2")
    );
}

/// `arquivo_escrever` por cima do que existia: a primeira versão fica em disco, e só ela.
#[tokio::test(flavor = "multi_thread")]
async fn arquivo_trocado_deixa_a_versao_anterior_em_disco() {
    let b = banco("escrever-copia");
    let projeto = b.base.join("projeto");
    std::fs::write(projeto.join("scripts/A.txt"), "da pessoa").unwrap();
    let escrever = |c: &str, t: &str| json!({ "caminho": c, "conteudo": t });
    b.certo("arquivo_escrever", escrever("scripts/Novo.txt", "x"))
        .await;
    b.certo("arquivo_escrever", escrever("scripts/A.txt", "da pessoa"))
        .await;
    let copias = projeto.join(".evengia/desfazer/copias");
    assert!(!copias.exists(), "nada foi trocado ainda");
    let (t, _) = b
        .certo("arquivo_escrever", escrever("scripts/A.txt", "um"))
        .await;
    assert!(t.contains("/arquivos/scripts/A.txt"), "{t}");
    let (t, _) = b
        .certo("arquivo_escrever", escrever("scripts/A.txt", "dois"))
        .await;
    assert!(!t.contains("versão anterior"), "{t}");
    let pastas: Vec<_> = std::fs::read_dir(&copias).unwrap().flatten().collect();
    assert_eq!(pastas.len(), 1);
    assert_eq!(
        std::fs::read_to_string(pastas[0].path().join("arquivos/scripts/A.txt")).unwrap(),
        "da pessoa"
    );
}

/// Ferramentas que trocam ou apagam arquivo do projeto e rodam nesta bancada: arquivo que já existia e as
/// chamadas que o trocam. O teste confere a cópia de cada uma.
fn que_trocam() -> Vec<(&'static str, &'static str, Vec<Value>)> {
    let com = |nome: &str, extra: Value| {
        let mut a = crate::exemplos::exemplo(nome).unwrap();
        for (k, v) in extra.as_object().unwrap() {
            a[k] = v.clone();
        }
        a
    };
    vec![
        // primeiro: gravando, a engine não troca de cena
        (
            "replay_gravar",
            "replays/a.evreplay",
            vec![
                json!({ "acao": "iniciar", "caminho": "replays/a.evreplay" }),
                json!({ "acao": "parar" }),
            ],
        ),
        (
            "arquivo_escrever",
            "scripts/a.txt",
            vec![json!({ "caminho": "scripts/a.txt", "conteudo": "novo" })],
        ),
        (
            "arquivo_editar",
            "scripts/b.txt",
            vec![json!({ "caminho": "scripts/b.txt", "antigo": "pessoa", "novo": "ia" })],
        ),
        (
            "arquivo_remover",
            "notas/c.txt",
            vec![json!({ "caminho": "notas", "recursivo": true })],
        ),
        ("cena_salvar", "cenas/inicial.scene.ron", vec![json!({})]),
        (
            "material_criar",
            "materiais/tijolo.material.ron",
            vec![com("material_criar", json!({}))],
        ),
        (
            "visual_criar",
            "assets/metal_azul.visual.ron",
            vec![com("visual_criar", json!({}))],
        ),
        (
            "prefab_criar",
            "prefabs/caixa.prefab.ron",
            vec![json!({ "nome": "caixa", "entidades": ["caixote"] })],
        ),
        (
            "ui_escrever",
            "ui/aviso.ui.ron",
            vec![com("ui_escrever", json!({}))],
        ),
        (
            "jogo_pronto",
            "ui/hud.ui.ron",
            vec![json!({ "tipo": "contador", "id": "x", "texto": "Pontos" })],
        ),
        (
            "som_sintetizar",
            "audio/vila.wav",
            vec![com("som_sintetizar", json!({ "sobrescrever": true }))],
        ),
        (
            "asset_importar",
            "assets/marca.png",
            vec![json!({
                "origem": "ui/imagens/logo.png", "nome": "marca", "licenca": "CC0", "sobrescrever": true
            })],
        ),
        (
            "projeto_empacotar",
            "jogo.evpack",
            vec![json!({ "saida": "jogo.evpack" })],
        ),
        (
            "cena_nova",
            "cenas/velha.scene.ron",
            vec![json!({ "caminho": "cenas/velha.scene.ron", "sobrescrever": true })],
        ),
        (
            "mundo_gerar",
            "cenas/mundo.scene.ron",
            vec![
                json!({ "caminho": "cenas/mundo.scene.ron", "tamanho_m": 100, "sobrescrever": true }),
            ],
        ),
        (
            "projeto_criar",
            "CLAUDE.md",
            vec![json!({ "nome": "Outro", "sobrescrever": true })],
        ),
    ]
}

/// Também trocam arquivo, pelo mesmo ponto (`Desfazer::antes_de_gravar`), mas pedem o que esta bancada não tem.
const TROCAM_SEM_BANCADA: &[(&str, &str)] = &[
    ("asset_imagem", "motor-llm; grava por `criacao::gravar`"),
    ("asset_3d", "motor-llm; grava por `criacao::gravar`"),
    (
        "asset_aperfeicoar",
        "motor-llm; grava por `criacao::gravar`",
    ),
    ("asset_voz", "motor-llm; grava por `criacao::gravar`"),
    ("asset_musica", "motor-llm; grava por `criacao::gravar`"),
    ("asset_som", "motor-llm; grava por `criacao::gravar`"),
    (
        "blender_executar",
        "Blender; `antes` em cada saída declarada, não no que o Python livre grava",
    ),
    ("scripts_formatar", "dotnet e um .csproj; guarda todo `.cs`"),
    ("jogo_abrir", "janela; salva a cena aberta"),
    (
        "desfazer",
        "só volta o que uma edição já guardou; à força, guarda o que perde",
    ),
    (
        "refazer",
        "só volta o que uma edição já guardou; à força, guarda o que perde",
    ),
];

/// Mudam a cena aberta ou o jogo em andamento, na memória. O teste roda o exemplo de cada uma e confere que
/// nenhum arquivo mudou.
const SO_NA_MEMORIA: &[&str] = &[
    "print_sequencia",
    "sdf_criar",
    "sdf_editar",
    "terreno_gerar",
    "arvore_gerar",
    "rocha_gerar",
    "corpo_gerar",
    "gerador_criar",
    "modelo_importar",
    "cena_aplicar_ops",
    "prefab_colocar",
    "entidade_mover",
    "entidade_propriedade",
    "entidade_renomear",
    "material_pintar",
    "ambiente_definir",
    "fonte_criar",
    "luz_criar",
    "camera_definir",
    "camera_ativar",
    "marcador_criar",
    "modelo_colocar",
    "sprite_colocar",
    "emissor_criar",
    "jogo_op",
    "jogo_gatilho",
    "jogo_regra",
    "jogo_elemento",
    "jogo_elemento_remover",
    "jogo_variavel",
    "jogo_evento",
    "jogo_interagir",
    "jogo_respawn",
    "dialogo_responder",
    "personagem_acao",
    "musculos_definir",
    "sim_tocar",
    "sim_pausar",
    "sim_passo",
    "sim_voltar",
    "sim_velocidade",
    "entidade_despawn",
    "entidade_remover",
];

/// Não tocam em arquivo da pessoa, e por quê.
const NAO_TROCAM: &[(&str, &str)] = &[
    ("cena_carregar", "só lê"),
    ("projeto_abrir", "só lê"),
    ("replay_reproduzir", "só lê"),
    ("snapshot_carregar", "só lê"),
    ("snapshot_salvar", "grava em `.evengia/snapshots`"),
    ("jogo_exportar", "grava a pasta do jogo exportado"),
    ("blender_abrir", "abre o programa"),
    ("jogo_fechar", "age no jogo aberto"),
    ("jogo_entrada", "age no jogo aberto"),
    ("jogo_roteiro", "age no jogo aberto"),
    ("tarefa_cancelar", "age na tarefa"),
    ("ferramenta_usar", "a ferramenta chamada é que grava"),
    ("eras_abrir", "mundo de `.evengia`"),
    ("eras_avancar", "mundo de `.evengia`"),
    ("ia_rascunho_aplicar", "muda a cena na memória"),
    ("experimento_iniciar", "grava em `.evengia`"),
    ("experimento_parar", "grava em `.evengia`"),
];

/// Arquivos do projeto, sem o que a engine gera.
fn retrato(projeto: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    walkdir::WalkDir::new(projeto)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".evengia")
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e.path().strip_prefix(projeto).unwrap();
            (
                rel.to_string_lossy().replace('\\', "/"),
                std::fs::read(e.path()).unwrap(),
            )
        })
        // o livro das origens só ganha linhas
        .filter(|(r, _)| r != "assets/procedencia.ron")
        .collect()
}

/// O que mudou ou sumiu entre os retratos e não está em nenhuma cópia; e quantos mudaram.
fn sem_copia(
    projeto: &std::path::Path,
    antes: &std::collections::BTreeMap<String, Vec<u8>>,
) -> (usize, Vec<String>) {
    let agora = retrato(projeto);
    let copias: Vec<PathBuf> = std::fs::read_dir(projeto.join(".evengia/desfazer/copias"))
        .map(|d| d.flatten().map(|e| e.path().join("arquivos")).collect())
        .unwrap_or_default();
    let mudaram: Vec<_> = antes
        .iter()
        .filter(|(r, b)| agora.get(*r) != Some(b))
        .collect();
    let faltam = mudaram
        .iter()
        .filter(|(r, b)| {
            !copias
                .iter()
                .any(|c| std::fs::read(c.join(r)).is_ok_and(|x| x == **b))
        })
        .map(|(r, _)| r.to_string())
        .collect();
    (mudaram.len(), faltam)
}

/// Ferramenta nova que grava ou apaga tem de entrar numa das listas acima, e a lista diz a verdade.
#[tokio::test(flavor = "multi_thread")]
async fn toda_ferramenta_que_troca_arquivo_deixa_copia_em_disco() {
    let b = banco("todas-copiam");
    let projeto = b.base.join("projeto");
    b.servidor
        .definir_confirmacao(std::sync::Arc::new(Aprova::default()));
    let casos = que_trocam();
    let mut falhas = Vec::new();

    let conhecidas: Vec<&str> = casos
        .iter()
        .map(|c| c.0)
        .chain(TROCAM_SEM_BANCADA.iter().map(|x| x.0))
        .chain(SO_NA_MEMORIA.iter().copied())
        .chain(NAO_TROCAM.iter().map(|x| x.0))
        .collect();
    for t in b.servidor.definicoes() {
        if t.annotations.read_only_hint == Some(true) {
            continue;
        }
        match conhecidas.iter().filter(|n| **n == t.nome).count() {
            1 => {}
            0 => falhas.push(format!("{}: não está em nenhuma lista", t.nome)),
            _ => falhas.push(format!("{}: está em mais de uma lista", t.nome)),
        }
    }

    b.com_caixote().await;
    let antes = retrato(&projeto);
    for nome in SO_NA_MEMORIA {
        // recusar também serve: o que importa é não mexer em arquivo
        let _ = b.chamar(nome, argumentos(nome)).await;
        let (mudaram, _) = sem_copia(&projeto, &antes);
        if mudaram > 0 {
            falhas.push(format!("{nome}: trocou arquivo; passe para `que_trocam`"));
        }
    }
    // o caixote pode ter saído nos exemplos; `prefab_criar` precisa dele
    let _ = b
        .chamar(
            "modelo_colocar",
            json!({ "modelo": "caixa", "id": "caixote", "posicao": [0, 0, 0] }),
        )
        .await;

    for (nome, rel, chamadas) in casos {
        let real = projeto.join(rel);
        if !real.exists() {
            std::fs::create_dir_all(real.parent().unwrap()).unwrap();
            std::fs::write(&real, format!("da pessoa: {nome}")).unwrap();
        }
        let antes = retrato(&projeto);
        for a in chamadas {
            if let Err(e) = b.chamar(nome, a).await {
                falhas.push(format!("{nome}: {}", e.mensagem));
            }
        }
        if retrato(&projeto).get(rel) == antes.get(rel) {
            falhas.push(format!("{nome}: não trocou `{rel}`, o caso não prova nada"));
        }
        let (_, faltam) = sem_copia(&projeto, &antes);
        if !faltam.is_empty() {
            falhas.push(format!("{nome}: sem cópia de {}", faltam.join(", ")));
        }
    }
    assert!(falhas.is_empty(), "{}", falhas.join("\n"));
}

/// A IA salva a cena que a pessoa editou no Studio: o arquivo leva o trabalho dela, e a gravação seguinte o guarda.
#[tokio::test(flavor = "multi_thread")]
async fn cena_salva_com_trabalho_da_pessoa_e_guardada_antes_da_proxima() {
    let b = banco("cena-dela");
    let projeto = b.base.join("projeto");
    let cena = projeto.join("cenas/inicial.scene.ron");
    let copias =
        || std::fs::read_dir(projeto.join(".evengia/desfazer/copias")).map_or(0, Iterator::count);
    b.com_caixote().await;
    b.certo("cena_salvar", json!({})).await;
    b.certo(
        "entidade_renomear",
        json!({ "id": "caixote", "nome": "Da IA" }),
    )
    .await;
    b.certo("cena_salvar", json!({})).await;
    assert_eq!(copias(), 1, "só a versão de antes da sessão");

    let op = json!({ "Renomear": { "id": "caixote", "nome": "Da pessoa" } }).to_string();
    b.servidor
        .desfazer()
        .engine_aberta()
        .unwrap()
        .with_mut(|e| e.apply_ops_json(&[op], world::Author::User, false))
        .unwrap();
    b.certo("cena_salvar", json!({})).await;
    let dela = std::fs::read_to_string(&cena).unwrap();
    assert!(dela.contains("Da pessoa"));
    b.certo("entidade_remover", json!({ "id": "caixote" }))
        .await;
    b.certo("cena_salvar", json!({})).await;
    assert!(
        !std::fs::read_to_string(&cena)
            .unwrap()
            .contains("Da pessoa")
    );
    let guardada = std::fs::read_dir(projeto.join(".evengia/desfazer/copias"))
        .unwrap()
        .flatten()
        .any(|p| {
            std::fs::read_to_string(p.path().join("arquivos/cenas/inicial.scene.ron"))
                .is_ok_and(|t| t == dela)
        });
    assert!(guardada);
}
