//! Validação completa de um projeto com as APIs da engine.

use game::{AcaoRoteiro, ActionMap, Effect, GameRules, Gravidade};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use world::{EntityKind, Project, Scene, SceneGame, Severity};

/// Resultado da validação de um projeto.
#[derive(Clone, Debug, Default)]
pub struct Relatorio {
    /// Nome do projeto (manifesto).
    pub projeto: String,
    /// Erros (impedem abrir ou rodar).
    pub erros: Vec<String>,
    /// Avisos.
    pub avisos: Vec<String>,
    /// O que foi conferido (uma linha por item).
    pub conferido: Vec<String>,
}

impl Relatorio {
    /// Sem erros.
    pub fn ok(&self) -> bool {
        self.erros.is_empty()
    }

    fn erro(&mut self, m: impl Into<String>) {
        self.erros.push(m.into());
    }

    fn aviso(&mut self, m: impl Into<String>) {
        self.avisos.push(m.into());
    }

    fn feito(&mut self, m: impl Into<String>) {
        self.conferido.push(m.into());
    }

    /// Imprime o relatório.
    pub fn imprimir(&self) {
        println!("  validação de \"{}\":", self.projeto);
        for c in &self.conferido {
            println!("    ok  {c}");
        }
        for a in &self.avisos {
            println!("    aviso  {a}");
        }
        for e in &self.erros {
            println!("    ERRO  {e}");
        }
        println!(
            "    => {} erro(s), {} aviso(s)",
            self.erros.len(),
            self.avisos.len()
        );
    }
}

/// Caminhos de áudio citados pela seção de jogo (falas de diálogo, roteiros e efeitos).
pub fn audios_citados(regras: &GameRules) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for d in &regras.dialogos {
        for n in &d.nos {
            if let Some(a) = &n.audio {
                out.insert(a.clone());
            }
        }
    }
    for r in &regras.roteiros {
        for f in &r.faixas {
            for c in &f.chaves {
                if let AcaoRoteiro::Fala { audio: Some(a), .. } = &c.acao {
                    out.insert(a.clone());
                }
            }
        }
    }
    let mut copia = regras.clone();
    copia.visit_effects(&mut |e| {
        if let Effect::Falar { audio: Some(a), .. } = e {
            out.insert(a.clone());
        }
    });
    out
}

/// Telas de UI citadas pela seção de jogo (saídas de vitória/derrota e `MostrarTela`).
pub fn telas_citadas(regras: &GameRules) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for f in regras.vitoria.iter().chain(&regras.derrota) {
        if let Some(t) = &f.saida.tela {
            out.insert(t.clone());
        }
    }
    let mut copia = regras.clone();
    copia.visit_effects(&mut |e| match e {
        Effect::MostrarTela { tela, .. } | Effect::EsconderTela { tela } => {
            out.insert(tela.clone());
        }
        Effect::Vencer { saida, .. } | Effect::Perder { saida, .. } => {
            if let Some(t) = &saida.tela {
                out.insert(t.clone());
            }
        }
        _ => {}
    });
    out
}

/// Estados de música citados pela seção de jogo.
pub fn estados_de_musica(regras: &GameRules) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    out.insert(regras.musica.padrao.clone());
    for r in &regras.musica.regras {
        out.insert(r.estado.clone());
    }
    for f in regras.vitoria.iter().chain(&regras.derrota) {
        if let Some(m) = &f.saida.musica {
            out.insert(m.clone());
        }
    }
    let mut copia = regras.clone();
    copia.visit_effects(&mut |e| {
        if let Effect::Musica { estado: Some(m) } = e {
            out.insert(m.clone());
        }
    });
    out
}

fn existe(p: &Project, rel: &str) -> bool {
    p.resolve(rel).map(|c| c.is_file()).unwrap_or(false)
}

/// Executável do host de scripts C#, se já compilado.
pub fn script_host() -> Option<PathBuf> {
    let base = crate::raiz_repositorio().join("scripting/src/Evengia.ScriptHost/bin");
    ["Release", "Debug"]
        .iter()
        .map(|c| base.join(c).join("net10.0/evengia-scripthost.exe"))
        .find(|p| p.is_file())
}

/// Valida o projeto em `raiz`.
pub fn validar(raiz: &Path) -> Relatorio {
    let mut r = Relatorio::default();
    let (proj, avisos) = match Project::open(raiz) {
        Ok(x) => x,
        Err(e) => {
            r.projeto = raiz.display().to_string();
            r.erro(format!("projeto não abre: {e}"));
            return r;
        }
    };
    r.projeto = proj.manifesto.nome.clone();
    for a in avisos {
        r.aviso(format!("versão: {a:?}"));
    }
    r.feito(format!(
        "manifesto {} (engine {}, cena inicial {})",
        world::project::MANIFEST_FILE,
        proj.manifesto.versao_engine,
        proj.manifesto.cena_inicial
    ));

    // Cenas e prefabs (sintaxe, esquema, ids, caminhos, parâmetros, câmeras, materiais e a
    // seção de jogo tipada).
    let diags = proj.validate::<GameRules>();
    let mut n_erros = 0;
    for d in &diags {
        match d.severidade {
            Severity::Erro => {
                n_erros += 1;
                r.erro(d.to_string());
            }
            Severity::Aviso => r.aviso(d.to_string()),
        }
    }
    let cenas = proj.scenes();
    let prefabs = proj.prefabs();
    if n_erros == 0 {
        r.feito(format!(
            "{} cena(s) e {} prefab(s) validados (Project::validate)",
            cenas.len(),
            prefabs.len()
        ));
    }

    // Telas de UI.
    let pasta_ui = proj.raiz.join("ui");
    let mut telas: BTreeSet<String> = BTreeSet::new();
    if pasta_ui.is_dir() {
        let mut rt = ui::UiRuntime::new();
        match rt.carregar_pasta(&pasta_ui) {
            Ok(()) => {
                telas = rt.telas().into_iter().collect();
                let mut e = 0;
                for d in rt.diagnosticos() {
                    match d.severidade {
                        Severity::Erro => {
                            e += 1;
                            r.erro(format!("ui: {d}"));
                        }
                        Severity::Aviso => r.aviso(format!("ui: {d}")),
                    }
                }
                if e == 0 {
                    r.feito(format!(
                        "{} tela(s) de UI validadas: {}",
                        telas.len(),
                        telas.iter().cloned().collect::<Vec<_>>().join(", ")
                    ));
                }
            }
            Err(e) => r.erro(format!("ui: {e}")),
        }
    }

    // Materiais do projeto.
    let pasta_mat = proj.raiz.join("materiais");
    if pasta_mat.is_dir() {
        let ds = materials::validate_dir(&pasta_mat);
        let erros: Vec<_> = ds
            .iter()
            .filter(|d| d.severity == materials::Severity::Error)
            .collect();
        for d in &ds {
            match d.severity {
                materials::Severity::Error => r.erro(format!("material: {d}")),
                materials::Severity::Warning => r.aviso(format!("material: {d}")),
                materials::Severity::Info => {}
            }
        }
        if erros.is_empty() {
            let n = std::fs::read_dir(&pasta_mat)
                .map(|it| it.filter_map(Result::ok).count())
                .unwrap_or(0);
            r.feito(format!("{n} arquivo(s) em materiais/ validados"));
        }
    }

    // Controles.
    let mapa = match ActionMap::load_project(&proj.raiz) {
        Ok(m) => {
            let tem_arquivo = proj.raiz.join(game::input::ARQUIVO_CONTROLES).is_file();
            for c in m.conflicts() {
                r.erro(format!("controles: {c}"));
            }
            r.feito(format!(
                "controles: {} ações globais ({})",
                m.global_actions().len(),
                if tem_arquivo {
                    "controles.ron"
                } else {
                    "conjunto padrão"
                }
            ));
            Some(m)
        }
        Err(e) => {
            r.erro(format!("controles.ron: {e}"));
            None
        }
    };

    // Regras de música.
    let arq_musica = proj.raiz.join("audio/musica.rules.ron");
    let mut estados_definidos: BTreeSet<String> = BTreeSet::new();
    if arq_musica.is_file() {
        match audio::MusicRules::carregar(&arq_musica) {
            Ok(regras) => {
                if let Err(e) = regras.validar() {
                    r.erro(format!("audio/musica.rules.ron: {e}"));
                }
                for f in regras.faixas.values() {
                    if !proj.raiz.join("audio").join(&f.arquivo).is_file() {
                        r.erro(format!(
                            "audio/musica.rules.ron: faixa '{}' não existe",
                            f.arquivo
                        ));
                    }
                }
                estados_definidos = regras
                    .estados
                    .keys()
                    .map(|k| k.nome().to_string())
                    .collect();
                r.feito(format!(
                    "música: {} faixas, estados {}",
                    regras.faixas.len(),
                    estados_definidos
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            Err(e) => r.erro(format!("audio/musica.rules.ron: {e}")),
        }
    }

    // Conferências da seção de jogo de cada cena (o que o validador do world não olha).
    for rel in &cenas {
        let Ok(arq) = proj.resolve(rel) else { continue };
        let cena: Scene<GameRules> = match Scene::load(&arq) {
            Ok(c) => c,
            Err(e) => {
                r.erro(format!("{rel}: {e}"));
                continue;
            }
        };
        // Analisa a cena resolvida (prefabs expandidos com as regras deles), que é o que o
        // mundo roda; sem a biblioteca, só a seção de jogo da própria cena.
        let mut lib = proj.prefab_library::<GameRules>();
        let res = world::resolve_scene(&cena, &mut lib);
        // Cena sem regra de jogo nenhuma (simulação pura, como o vale da v1.0): sem análise.
        let sem_jogo = res.as_ref().is_ok_and(|r| r.game.is_empty()) && cena.game.is_empty();
        let analise = match res {
            Ok(res) => {
                let mut ids: BTreeSet<String> =
                    res.entidades.iter().map(|e| e.id.clone()).collect();
                ids.extend(cena.entity_ids());
                let mut vars = res.variaveis.clone();
                for (k, v) in &cena.variaveis {
                    vars.entry(k.clone()).or_insert_with(|| v.clone());
                }
                game::analyze_with(
                    &res.game,
                    &game::ContextoAnalise {
                        entidades: Some(ids),
                        variaveis: vars,
                    },
                )
            }
            Err(e) => {
                r.erro(format!("{rel}: prefabs não resolvem: {e}"));
                game::analyze_scene(&cena)
            }
        };
        if sem_jogo {
            r.feito(format!("{rel}: cena sem seção de jogo (só simulação)"));
        }
        for p in analise.problemas.iter().filter(|_| !sem_jogo) {
            let m = format!("{rel}: análise {} {}: {}", p.codigo, p.local, p.mensagem);
            match p.gravidade {
                Gravidade::Erro => r.erro(m),
                Gravidade::Aviso => r.aviso(m),
            }
        }
        let g = &cena.game;
        if !g.objetivos.is_empty() || !g.vitoria.is_empty() {
            r.feito(format!(
                "{rel}: análise da fase — ordem dos objetivos {:?}, vitória alcançável {}, derrota alcançável {}",
                analise.ordem_objetivos, analise.vitoria_alcancavel, analise.derrota_alcancavel
            ));
        }
        let audios = audios_citados(g);
        let faltando: Vec<_> = audios.iter().filter(|a| !existe(&proj, a)).collect();
        for a in &faltando {
            r.erro(format!("{rel}: áudio de fala '{a}' não existe"));
        }
        if !audios.is_empty() && faltando.is_empty() {
            r.feito(format!("{rel}: {} áudio(s) de fala existem", audios.len()));
        }
        for t in telas_citadas(g) {
            if !telas.contains(&t) {
                r.erro(format!(
                    "{rel}: tela de UI '{t}' citada pela cena não existe"
                ));
            }
        }
        if !estados_definidos.is_empty() {
            for m in estados_de_musica(g) {
                if !estados_definidos.contains(&m) {
                    r.erro(format!(
                        "{rel}: estado de música '{m}' sem faixa em audio/musica.rules.ron"
                    ));
                }
            }
        }
        for f in g.vitoria.iter().chain(&g.derrota) {
            if let Some(p) = &f.saida.proxima
                && !existe(&proj, p)
            {
                r.erro(format!("{rel}: próxima cena '{p}' não existe"));
            }
        }
        if let Some(m) = &mapa {
            let mut m = m.clone();
            for e in m.set_phase_actions(&g.acoes_extras) {
                r.erro(format!("{rel}: ação extra: {e}"));
            }
            for c in m.conflicts() {
                r.erro(format!("{rel}: ação extra em conflito: {c}"));
            }
            if !g.acoes_extras.is_empty() {
                r.feito(format!(
                    "{rel}: ações extras da fase {:?}",
                    g.acoes_extras.iter().map(|a| &a.nome).collect::<Vec<_>>()
                ));
            }
        }
        for e in &cena.entidades {
            if let EntityKind::Corpo {
                controlador: Some(c),
                ..
            } = &e.kind
                && let Some(arq) = c.strip_prefix("ia:")
            {
                if existe(&proj, arq) {
                    r.feito(format!("{rel}: política '{arq}' de '{}' existe", e.id));
                } else {
                    r.erro(format!("{rel}: política '{arq}' de '{}' não existe", e.id));
                }
            }
        }
    }

    // Scripts C#: compila com o host (`evengia-scripthost --check`), se ele estiver compilado.
    let pasta_scripts = proj.raiz.join("scripts");
    let tem_cs = std::fs::read_dir(&pasta_scripts)
        .map(|it| {
            it.filter_map(Result::ok)
                .any(|e| e.path().extension().is_some_and(|x| x == "cs"))
        })
        .unwrap_or(false);
    if tem_cs {
        match script_host() {
            Some(exe) => match std::process::Command::new(&exe)
                .arg("--check")
                .arg("--scripts")
                .arg(&pasta_scripts)
                .output()
            {
                Ok(saida) if saida.status.success() => {
                    r.feito("scripts C# compilam (evengia-scripthost --check)".to_string());
                }
                Ok(saida) => {
                    let texto = String::from_utf8_lossy(&saida.stdout).to_string()
                        + &String::from_utf8_lossy(&saida.stderr);
                    r.erro(format!("scripts C# não compilam:\n{}", texto.trim()));
                }
                Err(e) => r.aviso(format!("não foi possível rodar o host de scripts: {e}")),
            },
            None => r.aviso(
                "host de scripts não compilado (dotnet build scripting/Evengia.Scripting.sln): scripts não conferidos",
            ),
        }
    }
    r
}
