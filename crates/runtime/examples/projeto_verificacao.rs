//! Monta um projeto para exercitar o runtime: projeto novo do modelo embutido
//! (`world::Project::create`, sem telas próprias: o runtime usa as padrão), as amostras de
//! áudio da engine (`assets/audio`: regras de música, faixas, falas e sons de interface) e duas
//! fases com regras de jogo:
//!
//! - `cenas/verificacao_3d.scene.ron`: a cena inicial 3D do modelo + jogador (pedra rígida,
//!   movimento por `andar`), Ana (corpo humano do MPFB, com rosto) que conversa com escolha e
//!   fala gravada, a chave para pegar, objetivos encadeados, checkpoint, música por regra
//!   (exploração → perigo perto da chave → vitória), câmera de terceira pessoa e vitória que
//!   leva à fase 2D;
//! - `cenas/verificacao_2d.scene.ron`: a cena 2D do modelo + jogador, aviso falado por gatilho
//!   (legenda + áudio), música por regra, vitória ao chegar à ponte e derrota se o tempo
//!   (20 s) acabar.
//!
//! `cargo run -p runtime --example projeto_verificacao -- <pasta-nova>`
//! e depois `evengia-runtime --projeto <pasta-nova> --cena cenas/verificacao_3d.scene.ron`.

use anyhow::Context as _;
use game::GameRules;
use std::path::{Path, PathBuf};
use world::{Project, Scene, SceneEntity};

const ENTIDADES_3D: &[&str] = &[
    r#"(id: "jogador", nome: "Jogador", transform: (translation: (0.0, 0.4, 8.0)), tags: ["jogador"], kind: Asset(caminho: "assets/pedra.asset.ron"))"#,
    r#"(id: "ana", nome: "Ana", transform: (translation: (-1.5, 0.02, 3.5)), tags: ["no_chao", "npc"], kind: Corpo(def: "assets/amostras/humano.mhm", controlador: Some("equilibrio")))"#,
    r#"(id: "chave", nome: "Chave da casa", transform: (translation: (3.0, 0.25, 0.0)), tags: ["item"], kind: Gerador(tipo: "bloco", params: {"tamanho": (x: 0.4, y: 0.15, z: 0.15), "material": "ferro", "raio": 0.05, "rigido": true}))"#,
    r#"(id: "cam_jogador", nome: "Terceira pessoa", kind: Camera((id: "cam_jogador", name: "Terceira pessoa", mode: ThirdPerson(target: "jogador", distance: 5.0, height: 1.6, min_distance: 1.0, spring: 6.0, yaw: 0.0, pitch: -14.0), fov_deg: 60.0, near: 0.05, far: 2000.0)))"#,
];

const JOGO_3D: &str = r#"(
    jogador: Some("jogador"),
    variaveis: {"vida": 100.0, "vida_max": 100.0, "ouro": 5, "missao": 0, "motivo_derrota": ""},
    checkpoints: [
        (id: "cp_ana", nome: "Casa da Ana", volume: Esfera(centro: (-1.0, 0.5, 5.0), raio: 3.0)),
    ],
    objetivos: [
        (id: "falar", titulo: "Fale com a Ana", descricao: "Ela está perto da casa de pedra.", concluir: Some("var(\"missao\") >= 1")),
        (id: "pegar", titulo: "Pegue a chave perto do monte de terra", depende_de: ["falar"], concluir: Some("has(\"jogador\", \"chave\")")),
    ],
    vitoria: [
        (id: "achou_chave", titulo: "Chave encontrada", condicoes: ["objective(\"pegar\") == \"done\""], saida: (tela: Some("vitoria"), musica: Some("vitoria"), proxima: Some("cenas/verificacao_2d.scene.ron"))),
    ],
    derrota: [
        (id: "caiu", titulo: "Caiu do mundo", condicoes: ["pos(\"jogador\").y < -3"], saida: (tela: Some("derrota"), musica: Some("derrota"), efeitos: [DefinirVar(nome: "motivo_derrota", valor: "Você caiu do mundo.")])),
    ],
    interacoes: [
        (id: "falar_ana", tipo: Falar, rotulo: "Falar com a Ana", entidade: Some("ana"), alcance: 4.0, efeitos: [IniciarDialogo(id: "conversa")]),
        (id: "pegar_chave", tipo: Pegar, rotulo: "Pegar a chave", entidade: Some("chave"), alcance: 4.0, condicao: Some("var(\"missao\") >= 1"), efeitos: [DarItem(item: "chave"), SomarVar(nome: "chaves", delta: 1.0), DefinirVar(nome: "missao", valor: 2), Esconder(entidade: "chave")], uma_vez: true),
    ],
    dialogos: [
        (id: "conversa", nos: [
            (id: "ola", falante: "ana", texto: "Olá, viajante! Perdi a chave da casa perto do monte de terra.", audio: Some("audio/falas/ola_viajante.wav"), duracao_s: 3.0, expressao: Some("feliz"), opcoes: [
                (texto: "Eu procuro para você.", proximo: Some("aceita"), efeitos: [DefinirVar(nome: "missao", valor: 1)]),
                (texto: "Agora não posso.", proximo: Some("recusa")),
            ]),
            (id: "aceita", falante: "ana", texto: "Obrigada! Cuidado com a chuva.", audio: Some("audio/falas/cuidado.wav"), duracao_s: 2.6),
            (id: "recusa", falante: "ana", texto: "Tudo bem, volte quando puder.", duracao_s: 2.0),
        ]),
    ],
    itens: [
        (id: "chave", nome: "Chave da casa", descricao: "Abre a casa de pedra."),
        (id: "moeda", nome: "Moeda", empilha: 99, descricao: "Moeda de cobre."),
    ],
    inventarios: {"jogador": [(item: "moeda", quantidade: 3)]},
    musica: (padrao: "exploracao", transicao_s: 2.0, regras: [
        (id: "perto_da_chave", estado: "perigo", condicao: "var(\"missao\") == 1 and distance(\"jogador\", \"chave\") < 4", sair_apos_s: 1.0),
    ]),
    movimento: [(entidade: Some("jogador"), velocidade: 4.0)],
)"#;

const ENTIDADES_2D: &[&str] = &[
    r#"(id: "jogador", nome: "Jogador", transform: (translation: (-7.5, 0.5, 0.0)), tags: ["jogador"], kind: Gerador(tipo: "bloco", params: {"tamanho": (x: 0.4, y: 0.4, z: 0.1), "material": "madeira", "raio": 0.05, "rigido": true}))"#,
    r#"(id: "cam_jogador", nome: "Lateral do jogador", kind: Camera((id: "cam_jogador", name: "Lateral do jogador", mode: Side2D(target: "jogador", half_height: 7.0, bounds: Some(((-20.0, 0.0), (20.0, 12.0)))), fov_deg: 60.0, near: 0.05, far: 200.0)))"#,
];

const JOGO_2D: &str = r#"(
    jogador: Some("jogador"),
    variaveis: {"vida": 100.0, "vida_max": 100.0, "ouro": 0, "motivo_derrota": ""},
    gatilhos: [
        (id: "aviso_ponte", volume: Caixa(centro: (-6.5, 2.0, 0.0), meia: (0.5, 4.0, 1.0), rotacao: (0.0, 0.0, 0.0, 1.0)), uma_vez: true, ao_entrar: [Falar(falante: "jogador", texto: "Cuidado: a ponte está quebrada!", duracao_s: 2.6, audio: Some("audio/falas/cuidado.wav"))]),
    ],
    objetivos: [
        (id: "chegar", titulo: "Chegue à ponte quebrada", concluir: Some("pos(\"jogador\").x > -5.2")),
    ],
    vitoria: [
        (id: "na_ponte", titulo: "Na ponte", condicoes: ["objective(\"chegar\") == \"done\""], saida: (tela: Some("vitoria"), musica: Some("vitoria"))),
    ],
    derrota: [
        (id: "afundou", titulo: "Caiu no riacho", condicoes: ["pos(\"jogador\").y < -3"], saida: (tela: Some("derrota"), musica: Some("derrota"), efeitos: [DefinirVar(nome: "motivo_derrota", valor: "O riacho levou você.")])),
        (id: "tempo", titulo: "Tempo esgotado", condicoes: ["time() > 20"], saida: (tela: Some("derrota"), musica: Some("derrota"), efeitos: [DefinirVar(nome: "motivo_derrota", valor: "O tempo acabou (20 s).")])),
    ],
    musica: (padrao: "exploracao", transicao_s: 1.5, regras: [
        (id: "na_ponte", estado: "perigo", condicao: "pos(\"jogador\").x > -6.8", sair_apos_s: 0.5),
    ]),
    movimento: [(entidade: Some("jogador"), velocidade: 5.0)],
)"#;

fn copiar_pasta(de: &Path, para: &Path) -> anyhow::Result<usize> {
    let mut n = 0;
    std::fs::create_dir_all(para)?;
    for e in std::fs::read_dir(de).with_context(|| format!("ler {}", de.display()))? {
        let e = e?;
        let alvo = para.join(e.file_name());
        if e.file_type()?.is_dir() {
            n += copiar_pasta(&e.path(), &alvo)?;
        } else {
            std::fs::copy(e.path(), &alvo)?;
            n += 1;
        }
    }
    Ok(n)
}

fn fase(
    projeto: &Project,
    base: &str,
    nome: &str,
    entidades: &[&str],
    jogo: &str,
    camera: &str,
    destino: &str,
) -> anyhow::Result<PathBuf> {
    let mut cena: Scene<GameRules> =
        Scene::load(&projeto.raiz.join(base)).map_err(|e| anyhow::anyhow!("ler {base}: {e}"))?;
    cena.nome = nome.to_string();
    for t in entidades {
        let e: SceneEntity =
            world::format::from_ron_str(t, "entidade").map_err(|e| anyhow::anyhow!("{e}"))?;
        cena.entidades.retain(|x| x.id != e.id);
        cena.entidades.push(e);
    }
    cena.game = world::format::from_ron_str(jogo, "jogo").map_err(|e| anyhow::anyhow!("{e}"))?;
    cena.camera_ativa = Some(camera.to_string());
    let caminho = projeto.raiz.join(destino);
    cena.save(&caminho)
        .map_err(|e| anyhow::anyhow!("gravar {destino}: {e}"))?;
    let analise = game::analyze_scene(&cena);
    println!(
        "{destino}: {} entidades; análise: {analise:?}",
        cena.entidades.len()
    );
    Ok(caminho)
}

fn main() -> anyhow::Result<()> {
    let pasta = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("uso: projeto_verificacao <pasta-nova>"))?;
    let projeto = Project::create(&pasta, "Verificacao do runtime")
        .map_err(|e| anyhow::anyhow!("criar o projeto: {e}"))?;
    let audio = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio");
    let n = copiar_pasta(&audio, &projeto.raiz.join("audio"))?;
    println!("áudio: {n} arquivo(s) copiado(s) de {}", audio.display());
    fase(
        &projeto,
        "cenas/inicial.scene.ron",
        "Verificação 3D",
        ENTIDADES_3D,
        JOGO_3D,
        "cam_jogador",
        "cenas/verificacao_3d.scene.ron",
    )?;
    fase(
        &projeto,
        "cenas/inicial_2d.scene.ron",
        "Verificação 2D",
        ENTIDADES_2D,
        JOGO_2D,
        "cam_jogador",
        "cenas/verificacao_2d.scene.ron",
    )?;
    let diags = projeto.validate::<GameRules>();
    for d in &diags {
        println!("validação: {d}");
    }
    println!("projeto pronto em {}", projeto.raiz.display());
    Ok(())
}
