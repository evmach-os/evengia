//! O que um pedido mudou de fato, em linguagem de quem não programa. Sai da diferença entre a cena e os
//! arquivos de antes e de depois: um modelo pequeno diz que fez o que não fez.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// A cena e os arquivos num instante.
#[derive(Clone, Debug, Default)]
pub(crate) struct Retrato {
    pub cena: Value,
    /// Arquivo do projeto e quando mudou pela última vez (tamanho e hora).
    pub arquivos: BTreeMap<String, (u64, std::time::Duration)>,
    /// Texto das regras de música: é nelas, e não na cena, que a trilha é citada.
    pub musicas: String,
}

impl Retrato {
    pub(crate) fn novo(cena: Value, projeto: &Path) -> Self {
        let arquivos = Self::arquivos_de(projeto);
        let musicas = arquivos
            .keys()
            .filter(|c| c.ends_with(".music.ron"))
            .filter_map(|c| std::fs::read_to_string(projeto.join(c)).ok())
            .collect();
        Self {
            cena,
            arquivos,
            musicas,
        }
    }

    /// Arquivos do projeto, sem a pasta de estado.
    pub(crate) fn arquivos_de(raiz: &Path) -> BTreeMap<String, (u64, std::time::Duration)> {
        fn andar(raiz: &Path, pasta: &Path, v: &mut BTreeMap<String, (u64, std::time::Duration)>) {
            for e in std::fs::read_dir(pasta).into_iter().flatten().flatten() {
                let c = e.path();
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if c.is_dir() {
                    andar(raiz, &c, v);
                } else if let (Ok(m), Ok(rel)) = (e.metadata(), c.strip_prefix(raiz)) {
                    let quando = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .unwrap_or_default();
                    v.insert(rel.to_string_lossy().replace('\\', "/"), (m.len(), quando));
                }
            }
        }
        let mut v = BTreeMap::new();
        andar(raiz, raiz, &mut v);
        v
    }
}

fn entidades(cena: &Value) -> BTreeMap<&str, &Value> {
    cena["entidades"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e["id"].as_str()?, e)))
        .collect()
}

/// Nome que a pessoa reconhece.
fn nome(e: &Value) -> String {
    let n = e["nome"].as_str().filter(|n| !n.is_empty());
    n.or(e["id"].as_str()).unwrap_or("objeto").to_string()
}

fn vetor(v: &Value, padrao: f64) -> [f64; 3] {
    let n = |i: usize| v[i].as_f64().unwrap_or(padrao);
    [n(0), n(1), n(2)]
}

/// Número curto, com vírgula.
fn num(x: f64) -> String {
    let t = format!("{x:.1}");
    t.trim_end_matches(".0").replace('.', ",")
}

fn juntos(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [um] => um.clone(),
        [inicio @ .., fim] => format!("{} e {fim}", inicio.join(", ")),
    }
}

/// Junta os iguais: oito vezes "moeda" vira uma, com a conta.
fn sem_repetir(v: Vec<String>) -> Vec<String> {
    let mut unicos: Vec<(String, usize)> = Vec::new();
    for x in v {
        match unicos.iter_mut().find(|(u, _)| *u == x) {
            Some((_, n)) => *n += 1,
            None => unicos.push((x, 1)),
        }
    }
    unicos
        .into_iter()
        .map(|(x, n)| if n > 1 { format!("{x} ({n} vezes)") } else { x })
        .collect()
}

/// O que mudou, uma frase por coisa.
pub(crate) fn descrever(antes: &Retrato, depois: &Retrato) -> Vec<String> {
    let mut v = Vec::new();
    // Cena trocada por outra: comparar objeto a objeto não diz nada.
    let (na, nd) = (&antes.cena["nome"], &depois.cena["nome"]);
    let (ea, ed) = (entidades(&antes.cena), entidades(&depois.cena));
    let novos: Vec<String> = ed
        .iter()
        // Câmera nova não é coisa posta na cena; a troca de câmera é dita à parte.
        .filter(|(i, e)| !ea.contains_key(*i) && e["kind"].get("Camera").is_none())
        .map(|(_, e)| format!("\"{}\"", nome(e)))
        .collect();
    if !novos.is_empty() {
        v.push(format!("pus na cena: {}", juntos(&sem_repetir(novos))));
    }
    let fora: Vec<String> = ea
        .iter()
        .filter(|(i, _)| !ed.contains_key(*i))
        .map(|(_, e)| format!("\"{}\"", nome(e)))
        .collect();
    if !fora.is_empty() {
        v.push(format!("tirei da cena: {}", juntos(&sem_repetir(fora))));
    }
    for (id, d) in &ed {
        if let Some(a) = ea.get(id).filter(|a| *a != d) {
            v.push(mudanca(a, d));
        }
    }
    v.extend(do_mundo(&antes.cena, &depois.cena));
    v.extend(do_jogo(&antes.cena["game"], &depois.cena["game"]));
    if na != nd && antes.cena.is_object() {
        v.push(format!("a cena agora se chama {nd}"));
    }
    v.extend(dos_arquivos(antes, depois));
    sem_repetir(v)
}

fn mudanca(a: &Value, d: &Value) -> String {
    let quem = nome(d);
    let mut m = Vec::new();
    let t = |e: &Value, c: &str, p: f64| vetor(&e["transform"][c], p);
    let (pa, pd) = (t(a, "translation", 0.0), t(d, "translation", 0.0));
    let longe = (0..3).map(|i| (pa[i] - pd[i]).powi(2)).sum::<f64>().sqrt();
    if longe > 0.01 {
        m.push(format!("mudou de lugar, {} m", num(longe)));
    }
    let (sa, sd) = (t(a, "scale", 1.0), t(d, "scale", 1.0));
    if sa != sd && sa[1] != 0.0 {
        let f = sd[1] / sa[1];
        m.push(if f < 1.0 {
            format!("ficou menor, com {} % do tamanho", num(100.0 * f))
        } else {
            format!("ficou maior, {} vezes o tamanho", num(f))
        });
    }
    if a["transform"]["rotation"] != d["transform"]["rotation"] {
        m.push("girou".into());
    }
    let camera = d["kind"].get("Camera").is_some();
    let cor = |e: &Value| {
        e["kind"]
            .as_object()
            .and_then(|k| k.values().next())
            .map(|k| k["cor"].clone())
    };
    if a["kind"] != d["kind"] {
        m.push(if camera {
            "agora enquadra outro ponto".into()
        } else if cor(a) != cor(d) {
            "mudou de cor".into()
        } else {
            "mudou de aparência ou de configuração".into()
        });
    }
    if a["nome"] != d["nome"] {
        m.push(format!("antes se chamava \"{}\"", nome(a)));
    }
    if m.is_empty() {
        m.push("mudou de configuração".into());
    }
    format!("\"{quem}\" {}", juntos(&m))
}

fn do_mundo(a: &Value, d: &Value) -> Vec<String> {
    let mut v = Vec::new();
    let (aa, ad) = (&a["ambiente"], &d["ambiente"]);
    if aa["hora_inicial"] != ad["hora_inicial"]
        && let Some(h) = ad["hora_inicial"].as_f64()
    {
        let minutos = (h * 60.0).round() as i64;
        v.push(format!(
            "o jogo começa às {:02}:{:02}",
            minutos / 60 % 24,
            minutos % 60
        ));
    }
    let sem_hora = |x: &Value| {
        let mut x = x.clone();
        if let Some(o) = x.as_object_mut() {
            o.remove("hora_inicial");
        }
        x
    };
    if sem_hora(aa) != sem_hora(ad) {
        v.push("mudei o clima".into());
    }
    if a["camera_ativa"] != d["camera_ativa"] && d["camera_ativa"].is_string() {
        v.push("troquei a câmera que está mostrando a cena".into());
    }
    v
}

fn do_jogo(a: &Value, d: &Value) -> Vec<String> {
    let mut v = Vec::new();
    let lista = |x: &Value, c: &str| x[c].as_array().cloned().unwrap_or_default();
    for (campo, novo, sai) in [
        ("vitoria", "novo jeito de ganhar", "um jeito de ganhar"),
        ("derrota", "novo jeito de perder", "um jeito de perder"),
        ("objetivos", "novo objetivo", "um objetivo"),
        ("regras", "nova regra", "uma regra"),
        ("gatilhos", "nova área que reage ao jogador", "uma área"),
    ] {
        let (la, ld) = (lista(a, campo), lista(d, campo));
        for x in ld.iter().filter(|x| !la.contains(x)) {
            let titulo = ["titulo", "nome", "id"]
                .iter()
                .find_map(|c| x[*c].as_str().filter(|t| !t.is_empty()))
                .unwrap_or_default();
            v.push(format!("{novo}: \"{titulo}\""));
        }
        if ld.len() < la.len() {
            v.push(format!("tirei {sai}"));
        }
    }
    let vazio = serde_json::Map::new();
    let vars = |x: &Value| x["variaveis"].as_object().cloned().unwrap_or(vazio.clone());
    let (va, vd) = (vars(a), vars(d));
    let novas: Vec<String> = vd
        .iter()
        .filter(|(k, x)| va.get(*k) != Some(x))
        .map(|(k, x)| format!("{k} = {x}"))
        .collect();
    if !novas.is_empty() {
        v.push(format!("marcador do jogo: {}", novas.join(", ")));
    }
    if a["musica"] != d["musica"] {
        v.push("mudei a música que toca no jogo".into());
    }
    v
}

fn dos_arquivos(antes: &Retrato, depois: &Retrato) -> Vec<String> {
    let cena = depois.cena.to_string();
    let mut v = Vec::new();
    for (c, x) in &depois.arquivos {
        let novo = !antes.arquivos.contains_key(c);
        if antes.arquivos.get(c) == Some(x)
            || c.ends_with("procedencia.ron")
            || c.starts_with("blender/")
            || crate::agente::veio_do_kit(c)
        {
            continue;
        }
        // Nas regras de música o caminho é relativo à pasta delas.
        let na_musica = depois
            .musicas
            .contains(&format!("\"{}\"", c.rsplit('/').next().unwrap_or(c)));
        let usado = cena.contains(c.as_str()) || na_musica;
        let fim = c.rsplit('.').next().unwrap_or_default().to_lowercase();
        let (o_que, solto) = match fim.as_str() {
            "wav" | "ogg" => ("o som", "ainda não toca em nenhum lugar do jogo"),
            "png" | "jpg" => ("a imagem", "ainda não aparece em nenhum lugar do jogo"),
            "glb" | "gltf" => ("o modelo 3D", "ainda não está na cena"),
            _ if c.starts_with("ui/") => ("a tela", ""),
            _ if c.starts_with("cenas/") => ("a cena", ""),
            _ if c.starts_with("scripts/") => ("o script", ""),
            _ => ("o arquivo", ""),
        };
        let verbo = match (novo, c.starts_with("cenas/")) {
            (_, true) => "salvei",
            (true, _) => "criei",
            _ => "mudei",
        };
        let mas = if solto.is_empty() || usado {
            String::new()
        } else {
            format!(", mas {solto}")
        };
        v.push(format!("{verbo} {o_que} `{c}`{mas}"));
    }
    let fora = antes
        .arquivos
        .keys()
        .filter(|c| !depois.arquivos.contains_key(*c));
    v.extend(fora.map(|c| format!("apaguei `{c}`")));
    v
}

/// O texto afirma ter feito algo ("criei", "já implementei"). Sem mudança verificada, é invenção.
pub(crate) fn afirma_feito(texto: &str) -> bool {
    let t = crate::internas::sem_acento(texto);
    t.split(|c: char| !c.is_alphanumeric()).any(|p| {
        matches!(
            p,
            "fiz"
                | "pus"
                | "criei"
                | "mudei"
                | "adicionei"
                | "coloquei"
                | "implementei"
                | "configurei"
                | "alterei"
                | "ajustei"
                | "defini"
                | "movi"
                | "gerei"
                | "ativei"
                | "removi"
                | "apaguei"
                | "salvei"
                | "exportei"
                | "corrigi"
                | "aumentei"
                | "diminui"
                | "pintei"
                | "troquei"
        )
    })
}

/// A resposta ao usuário: primeiro o que a engine viu mudar, depois o que falhou. O texto do modelo só entra
/// quando nada devia mudar, e nunca afirmando um efeito.
pub(crate) fn responder(
    mudou: &[String],
    fatos: &[String],
    erro: Option<&str>,
    so_leu: bool,
    modelo: &str,
) -> String {
    let mut feito: Vec<String> = mudou.to_vec();
    feito.extend_from_slice(fatos);
    if !feito.is_empty() {
        let mut t = format!("Pronto. {}.", primeira_maiuscula(&feito.join("; ")));
        if let Some(e) = erro {
            t.push_str(&format!(" Uma parte não deu certo: {e}"));
        }
        return t;
    }
    match erro {
        Some(e) => format!("Não mudei nada. O que impediu: {e}"),
        None if so_leu && !afirma_feito(modelo) => modelo.trim().to_string(),
        None if so_leu => "Não mudei nada no projeto.".into(),
        // A ação rodou sem erro e não teve efeito: não é falha, nem é mudança.
        None => "Nada mudou: do jeito que você pediu, já estava assim. Se não era isso, me diga o que está diferente do que você quer.".into(),
    }
}

fn primeira_maiuscula(t: &str) -> String {
    let mut c = t.chars();
    c.next()
        .map(|p| p.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn musica_citada_nas_regras_ja_toca() {
        let mut d = com(json!({}), &["audio/calma.wav"]);
        d.musicas = "faixas: { \"fundo\": (arquivo: \"calma.wav\") }".into();
        let v = descrever(&com(json!({}), &[]), &d);
        assert_eq!(v, ["criei o som `audio/calma.wav`"]);
    }

    #[test]
    fn iguais_aparecem_uma_vez_com_a_conta() {
        let v = ["moeda", "casa", "moeda", "moeda"]
            .map(str::to_string)
            .to_vec();
        assert_eq!(sem_repetir(v), ["moeda (3 vezes)", "casa"]);
    }

    fn com(cena: Value, arquivos: &[&str]) -> Retrato {
        Retrato {
            cena,
            arquivos: arquivos
                .iter()
                .map(|a| ((*a).to_string(), (1, std::time::Duration::ZERO)))
                .collect(),
            musicas: String::new(),
        }
    }

    fn casa(escala: f64) -> Value {
        json!({
            "nome": "X", "ambiente": { "hora_inicial": 9.0 }, "game": {},
            "entidades": [{ "id": "casa1", "nome": "Casa", "kind": { "Prefab": {} },
                "transform": { "translation": [0.0, 0.0, 0.0], "scale": [escala, escala, escala] } }]
        })
    }

    #[test]
    fn diz_o_que_mudou() {
        assert_eq!(
            descrever(&com(casa(1.0), &[]), &com(casa(0.5), &[])),
            ["\"Casa\" ficou menor, com 50 % do tamanho"]
        );
        let mut noite = casa(1.0);
        noite["ambiente"]["hora_inicial"] = json!(20.5);
        assert_eq!(
            descrever(&com(casa(1.0), &[]), &com(noite, &[])),
            ["o jogo começa às 20:30"]
        );
        assert!(descrever(&com(casa(1.0), &["a"]), &com(casa(1.0), &["a"])).is_empty());
    }

    #[test]
    fn som_solto_nao_vira_musica_do_jogo() {
        let a = com(casa(1.0), &[]);
        let v = descrever(&a, &com(casa(1.0), &["audio/calma.wav"]));
        assert_eq!(
            v,
            ["criei o som `audio/calma.wav`, mas ainda não toca em nenhum lugar do jogo"]
        );
        let mut usa = casa(1.0);
        usa["game"] = json!({ "musica": { "padrao": "audio/calma.wav" } });
        let v = descrever(&a, &com(usa, &["audio/calma.wav"]));
        assert!(
            v.contains(&"criei o som `audio/calma.wav`".to_string()),
            "{v:?}"
        );
        assert!(v.iter().any(|x| x.contains("música")), "{v:?}");
    }

    /// Frases que o modelo escreveu de verdade sem ter feito nada.
    #[test]
    fn modelo_nao_afirma_o_que_a_engine_nao_viu() {
        let mentira = "Sim, já implementei a ação de andar usando as setas do teclado.";
        let r = responder(&[], &[], None, true, mentira);
        assert_eq!(r, "Não mudei nada no projeto.");
        let r = responder(&[], &[], Some("o arquivo não existe"), false, mentira);
        assert!(r.starts_with("Não mudei nada") && !r.contains("implementei"));
        // Rodou sem erro e não teve efeito: um caso próprio, nem erro nem mudança.
        let r = responder(&[], &[], None, false, mentira);
        assert!(r.starts_with("Nada mudou") && !r.contains("impediu"), "{r}");
        // Pergunta respondida com o que leu continua valendo.
        let r = responder(&[], &[], None, true, "A cena tem 8 objetos.");
        assert_eq!(r, "A cena tem 8 objetos.");
        let r = responder(
            &["tirei da cena: \"Nuvem\"".into()],
            &[],
            None,
            false,
            mentira,
        );
        assert_eq!(r, "Pronto. Tirei da cena: \"Nuvem\".");
    }
}
