//! Recursos do projeto citados pela seção de jogo: áudios das falas, clipes de animação,
//! expressões faciais e estados de música (com a faixa de cada estado nas regras de música do
//! projeto e o arquivo dela). O validador de cena chama [`check_resources`] pelo
//! [`world::SceneGame::check_resources`] e mostra cada falta como aviso em
//! arquivo:linha:coluna, na posição do texto citado. Avisos e não erros: a fase roda sem o
//! recurso (a fala fica sem som, o clipe ou a expressão são ignorados com aviso no log).

use super::refs::efeitos_com_local;
use super::{AcaoRoteiro, Effect, GameRules};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use world::ProjectPaths;

/// Recurso citado pela seção de jogo que não existe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecursoFaltando {
    /// Onde (`dialogos[0] 'oi'.nos[2] 'fim'.audio`).
    pub local: String,
    /// Texto citado (o validador acha a linha e a coluna dele no arquivo).
    pub citado: String,
    /// Mensagem.
    pub mensagem: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tipo {
    Audio,
    Clipe,
    Expressao,
    Musica,
}

/// Estados de música aceitos pelo áudio do runtime (com os sinônimos), já normalizados.
fn estado_canonico(nome: &str) -> Option<&'static str> {
    Some(match crate::input::normalizar(nome).as_str() {
        "silencio" | "nenhum" | "nenhuma" | "off" | "" => "silencio",
        "exploracao" | "explorar" | "calmo" => "exploracao",
        "perigo" | "tensao" | "alerta" => "perigo",
        "combate" | "luta" | "batalha" => "combate",
        "vitoria" | "venceu" => "vitoria",
        "derrota" | "perdeu" => "derrota",
        "menu" => "menu",
        _ => return None,
    })
}

/// O que interessa das regras de música do projeto (`audio/*.rules.ron`, formato do `audio`).
#[derive(Debug, Default, Deserialize)]
struct RegrasMusica {
    #[serde(default)]
    faixas: BTreeMap<String, FaixaMusica>,
    #[serde(default)]
    estados: BTreeMap<EstadoMusica, EstadoDef>,
}

#[derive(Debug, Deserialize)]
struct FaixaMusica {
    arquivo: String,
}

#[derive(Debug, Deserialize)]
struct EstadoDef {
    faixa: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
enum EstadoMusica {
    Silencio,
    Exploracao,
    Perigo,
    Combate,
    Vitoria,
    Derrota,
    Menu,
}

impl EstadoMusica {
    fn nome(self) -> &'static str {
        match self {
            EstadoMusica::Silencio => "silencio",
            EstadoMusica::Exploracao => "exploracao",
            EstadoMusica::Perigo => "perigo",
            EstadoMusica::Combate => "combate",
            EstadoMusica::Vitoria => "vitoria",
            EstadoMusica::Derrota => "derrota",
            EstadoMusica::Menu => "menu",
        }
    }
}

/// Acha as regras de música do projeto como o runtime acha: o primeiro `*.music.ron`,
/// `musica.ron` ou `*.rules.ron` em `audio/` (até duas subpastas) com `faixas` e `estados`.
/// Devolve as regras, o caminho relativo do arquivo (para as mensagens) e a pasta dele.
fn regras_musica(raiz: &Path) -> Option<(RegrasMusica, String, PathBuf)> {
    fn listar(p: &Path, prof: u32, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(p) else {
            return;
        };
        let mut v: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        v.sort();
        for x in v {
            if x.is_dir() {
                if prof < 2 {
                    listar(&x, prof + 1, out);
                }
            } else if let Some(n) = x.file_name().and_then(|n| n.to_str()) {
                let n = n.to_lowercase();
                if n.ends_with(".music.ron") || n == "musica.ron" || n.ends_with(".rules.ron") {
                    out.push(x);
                }
            }
        }
    }
    let pasta = raiz.join("audio");
    let mut candidatos = Vec::new();
    listar(&pasta, 0, &mut candidatos);
    candidatos.sort_by_key(|p| {
        let n = p.to_string_lossy().to_lowercase();
        (!n.ends_with(".music.ron"), !n.ends_with("musica.ron"), n)
    });
    for c in candidatos {
        let Ok(texto) = std::fs::read_to_string(&c) else {
            continue;
        };
        if !(texto.contains("faixas") && texto.contains("estados")) {
            continue;
        }
        if let Ok(r) = world::format::ron_options().from_str::<RegrasMusica>(&texto) {
            let rel = c
                .strip_prefix(raiz)
                .unwrap_or(&c)
                .to_string_lossy()
                .replace('\\', "/");
            let base = c.parent().unwrap_or(&pasta).to_path_buf();
            return Some((r, rel, base));
        }
    }
    None
}

/// Tudo que a seção de jogo cita: (tipo, onde, texto).
fn citacoes(r: &GameRules) -> Vec<(Tipo, String, String)> {
    let mut out: Vec<(Tipo, String, String)> = Vec::new();
    let mut add = |t: Tipo, local: String, v: &str| out.push((t, local, v.to_string()));
    for (i, d) in r.dialogos.iter().enumerate() {
        for (ni, n) in d.nos.iter().enumerate() {
            let b = format!("dialogos[{i}] '{}'.nos[{ni}] '{}'", d.id, n.id);
            if let Some(a) = &n.audio {
                add(Tipo::Audio, format!("{b}.audio"), a);
            }
            if let Some(x) = &n.expressao {
                add(Tipo::Expressao, format!("{b}.expressao"), x);
            }
            if let Some(c) = &n.animacao {
                add(Tipo::Clipe, format!("{b}.animacao"), c);
            }
        }
    }
    for (i, ro) in r.roteiros.iter().enumerate() {
        for (fi, f) in ro.faixas.iter().enumerate() {
            for (ci, c) in f.chaves.iter().enumerate() {
                let b = format!("roteiros[{i}] '{}'.faixas[{fi}].chaves[{ci}]", ro.id);
                match &c.acao {
                    AcaoRoteiro::Fala { audio: Some(a), .. } => {
                        add(Tipo::Audio, format!("{b}.audio"), a)
                    }
                    AcaoRoteiro::Animacao { clipe, .. } => {
                        add(Tipo::Clipe, format!("{b}.clipe"), clipe)
                    }
                    AcaoRoteiro::Expressao { expressao, .. } => {
                        add(Tipo::Expressao, format!("{b}.expressao"), expressao)
                    }
                    _ => {}
                }
            }
        }
    }
    for (i, s) in r.sons.iter().enumerate() {
        for a in &s.arquivos {
            add(Tipo::Audio, format!("sons[{i}] '{}'.arquivos", s.id), a);
        }
    }
    for (i, a) in r.armas.iter().enumerate() {
        add(
            Tipo::Clipe,
            format!("armas[{i}] '{}'.clipe", a.id),
            &a.clipe,
        );
        add(
            Tipo::Clipe,
            format!("armas[{i}] '{}'.clipe_recarga", a.id),
            &a.clipe_recarga,
        );
    }
    for (local, e) in efeitos_com_local(r) {
        match &e {
            Effect::TocarSom { som, .. } if som.contains('/') => {
                add(Tipo::Audio, format!("{local}.som"), som)
            }
            Effect::Falar { audio: Some(a), .. } => add(Tipo::Audio, format!("{local}.audio"), a),
            Effect::Animar { clipe, .. } => add(Tipo::Clipe, format!("{local}.clipe"), clipe),
            Effect::Expressao { expressao, .. } => {
                add(Tipo::Expressao, format!("{local}.expressao"), expressao)
            }
            Effect::Musica { estado: Some(m) } => add(Tipo::Musica, format!("{local}.estado"), m),
            Effect::Vencer { saida, .. } | Effect::Perder { saida, .. } => {
                if let Some(m) = &saida.musica {
                    add(Tipo::Musica, format!("{local}.saida.musica"), m);
                }
            }
            _ => {}
        }
    }
    for (campo, lista) in [("vitoria", &r.vitoria), ("derrota", &r.derrota)] {
        for (i, f) in lista.iter().enumerate() {
            if let Some(m) = &f.saida.musica {
                add(
                    Tipo::Musica,
                    format!("{campo}[{i}] '{}'.saida.musica", f.id),
                    m,
                );
            }
        }
    }
    // o padrão só quando escrito (o valor padrão da seção não está no arquivo)
    if r.musica.padrao != super::Musica::default().padrao {
        add(Tipo::Musica, "musica.padrao".into(), &r.musica.padrao);
    }
    for (i, m) in r.musica.regras.iter().enumerate() {
        add(
            Tipo::Musica,
            format!("musica.regras[{i}] '{}'.estado", m.chave()),
            &m.estado,
        );
    }
    out
}

/// Papéis de `world::scene::AnimacaoDef`: valem em qualquer personagem híbrido.
const PAPEIS_ANIMACAO: &[&str] = &[
    "parado", "andar", "correr", "pular", "cair", "agachar", "nadar", "atacar", "ferido", "morrer",
];

/// Nomes dos clipes que vêm dentro dos modelos (`.glb`) em `assets/`. Lê só o cabeçalho de cada arquivo.
fn clipes_dos_modelos(raiz: &Path) -> BTreeSet<String> {
    fn cabecalho(p: &Path) -> Option<serde_json::Value> {
        let mut f = std::fs::File::open(p).ok()?;
        let mut c = [0u8; 20];
        f.read_exact(&mut c).ok()?;
        if &c[..4] != b"glTF" || &c[16..] != b"JSON" {
            return None;
        }
        let n = u32::from_le_bytes([c[12], c[13], c[14], c[15]]);
        let mut json = Vec::new();
        f.take(u64::from(n)).read_to_end(&mut json).ok()?;
        serde_json::from_slice(&json).ok()
    }
    let mut out = BTreeSet::new();
    let mut pastas = vec![raiz.join("assets")];
    while let Some(d) = pastas.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            // `file_type` não segue link simbólico: sem volta sem fim
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                pastas.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb"))
                && let Some(v) = cabecalho(&p)
            {
                let clipes = v["animations"].as_array().into_iter().flatten();
                out.extend(clipes.filter_map(|a| a["name"].as_str().map(str::to_string)));
            }
        }
    }
    out
}

/// Confere os recursos citados pela seção de jogo contra o projeto em `raiz` (ver o módulo).
/// Um aviso por recurso faltando (o mesmo nome citado em vários lugares avisa uma vez, no
/// primeiro). Textos com `${param}` (prefabs) não são conferidos.
pub fn check_resources(r: &GameRules, raiz: &Path) -> Vec<RecursoFaltando> {
    let caminhos = ProjectPaths::new(raiz);
    let embutidos: Vec<String> = bodies::builtin_clips()
        .into_iter()
        .map(|c| c.name)
        .collect();
    let modelos = std::cell::OnceCell::new();
    let clipe_existe = |nome: &str| {
        embutidos.iter().any(|c| c == nome)
            || PAPEIS_ANIMACAO.contains(&nome)
            || caminhos
                .resolve(&format!("animacoes/{nome}.anim.ron"))
                .is_ok_and(|p| p.is_file())
            || modelos
                .get_or_init(|| clipes_dos_modelos(raiz))
                .contains(nome)
    };
    let do_projeto = || -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(raiz.join("animacoes")) else {
            return Vec::new();
        };
        let mut v: Vec<String> = rd
            .filter_map(Result::ok)
            .filter_map(|e| {
                e.file_name()
                    .to_str()
                    .and_then(|n| n.strip_suffix(".anim.ron"))
                    .map(str::to_string)
            })
            .collect();
        v.sort();
        v
    };
    let expressoes: Vec<&str> = bodies::Expression::ALL.iter().map(|e| e.name()).collect();
    let mut musica: Option<Option<(RegrasMusica, String, PathBuf)>> = None;
    let mut vistos: BTreeSet<(Tipo, String)> = BTreeSet::new();
    let mut out = Vec::new();
    for (tipo, local, valor) in citacoes(r) {
        let v = valor.trim();
        if v.is_empty() || v.contains("${") || !vistos.insert((tipo, v.to_string())) {
            continue;
        }
        let mensagem = match tipo {
            Tipo::Audio => match caminhos.resolve(v) {
                Err(e) => Some(format!("{local}: caminho de áudio '{v}' inválido: {e}")),
                Ok(p) if !p.is_file() => Some(format!(
                    "{local}: o áudio '{v}' não existe no projeto"
                )),
                Ok(_) => None,
            },
            Tipo::Clipe => (!clipe_existe(v)).then(|| {
                let proj = do_projeto();
                format!(
                    "{local}: o clipe de animação '{v}' não existe nem nos modelos de assets/ (embutidos: {}; do projeto, em animacoes/<nome>.anim.ron: {})",
                    embutidos.join(", "),
                    if proj.is_empty() {
                        "nenhum".to_string()
                    } else {
                        proj.join(", ")
                    }
                )
            }),
            Tipo::Expressao => bodies::Expression::from_name(v).is_none().then(|| {
                format!(
                    "{local}: expressão facial '{v}' desconhecida (use {})",
                    expressoes.join(", ")
                )
            }),
            Tipo::Musica => match estado_canonico(v) {
                None => Some(format!(
                    "{local}: estado de música '{v}' desconhecido (use exploracao, perigo, combate, vitoria, derrota ou silencio)"
                )),
                Some("silencio") => None,
                Some(canon) => {
                    let regras = musica.get_or_insert_with(|| regras_musica(raiz));
                    regras.as_ref().and_then(|(rm, arq, base)| {
                        let Some((_, def)) = rm.estados.iter().find(|(k, _)| k.nome() == canon)
                        else {
                            return Some(format!(
                                "{local}: o estado de música '{v}' não tem regra em {arq} (fica em silêncio)"
                            ));
                        };
                        let Some(faixa) = rm.faixas.get(&def.faixa) else {
                            return Some(format!(
                                "{local}: o estado de música '{v}' usa a faixa '{}', que não existe em {arq}",
                                def.faixa
                            ));
                        };
                        (!base.join(&faixa.arquivo).is_file()).then(|| {
                            format!(
                                "{local}: o arquivo da faixa '{}' do estado de música '{v}' ({}, relativo a {arq}) não existe",
                                def.faixa, faixa.arquivo
                            )
                        })
                    })
                }
            },
        };
        if let Some(mensagem) = mensagem {
            out.push(RecursoFaltando {
                local,
                citado: valor,
                mensagem,
            });
        }
    }
    out
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Clipe que vem dentro de um GLB do projeto existe; o que não está em lugar nenhum continua avisado.
    #[test]
    fn clipe_dentro_do_modelo_existe() {
        let raiz = std::env::temp_dir().join(format!("evengia-clipes-{}", std::process::id()));
        std::fs::create_dir_all(raiz.join("assets/gente")).expect("cria a pasta");
        let json = br#"{"animations":[{"name":"atirar_arco"}]} "#;
        let mut glb = b"glTF".to_vec();
        for n in [2, 20 + json.len() as u32, json.len() as u32] {
            glb.extend(n.to_le_bytes());
        }
        glb.extend(b"JSON");
        glb.extend(json);
        std::fs::write(raiz.join("assets/gente/heroi.glb"), glb).expect("grava o modelo");
        std::fs::write(raiz.join("assets/ruim.glb"), b"glTF").expect("grava o truncado");
        let avisos = |clipe: &str| {
            let r: GameRules = world::format::ron_options()
                .from_str(&format!(r#"(armas: [(id: "a", clipe: "{clipe}")])"#))
                .expect("regras");
            check_resources(&r, &raiz).len()
        };
        let (dentro, fora) = (avisos("atirar_arco"), avisos("atirar_pedra"));
        std::fs::remove_dir_all(&raiz).expect("apaga a pasta");
        assert_eq!((dentro, fora), (0, 1));
    }
}
