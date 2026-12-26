//! O que vai no save só muda com a versão. O postcard não guarda nomes nem tamanhos: um campo novo, uma
//! variante no meio de um enum ou uma troca de ordem tornam ilegíveis os saves já gravados.
//!
//! A descrição do formato é tirada do código: as definições de todos os tipos alcançados a partir do estado
//! gravado, sem comentários. Cada versão tem a sua em `tests/dados/estado_v<N>.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const RAIZES: [&str; 3] = ["EstadoJogo", "Persistente", "EstadoJog"];

fn fontes(pasta: &Path, saida: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(pasta).expect("pasta de fontes").flatten() {
        let p = e.path();
        if p.is_dir() {
            fontes(&p, saida);
        } else if p.extension().is_some_and(|x| x == "rs") {
            saida.push(p);
        }
    }
}

/// Nome → definição (`struct` ou `enum`, com os atributos do serde), num espaço só.
fn definicoes(texto: &str, saida: &mut BTreeMap<String, String>) {
    let linhas: Vec<&str> = texto.lines().map(str::trim_end).collect();
    let mut i = 0;
    while i < linhas.len() {
        let l = linhas[i].trim_start();
        let sem_pub = l
            .strip_prefix("pub(crate) ")
            .or_else(|| l.strip_prefix("pub "))
            .unwrap_or(l);
        let nome = ["struct ", "enum "].iter().find_map(|k| {
            let n: String = sem_pub
                .strip_prefix(k)?
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!n.is_empty()).then_some(n)
        });
        let Some(nome) = nome else {
            i += 1;
            continue;
        };
        let mut atributos: Vec<&str> = linhas[..i]
            .iter()
            .rev()
            .map(|x| x.trim_start())
            .take_while(|x| x.starts_with("#[") || x.starts_with("//"))
            .filter(|x| x.starts_with("#["))
            .collect();
        atributos.reverse();
        let gravavel = atributos.iter().any(|a| a.contains("Serialize"));
        let mut corpo = String::new();
        let mut aberto = 0_i32;
        loop {
            let limpa = linhas[i].split("//").next().unwrap_or("").trim();
            for c in limpa.chars() {
                aberto += i32::from(matches!(c, '{' | '(')) - i32::from(matches!(c, '}' | ')'));
            }
            if !limpa.is_empty() {
                corpo.push_str(limpa);
                corpo.push(' ');
            }
            i += 1;
            if (aberto == 0 && limpa.ends_with(['}', ';'])) || i >= linhas.len() {
                break;
            }
        }
        if gravavel {
            let serde: String = atributos
                .iter()
                .filter(|a| a.starts_with("#[serde"))
                .map(|a| format!("{a} "))
                .collect();
            let corpo = corpo.replace("pub(crate) ", "").replace("pub ", "");
            saida.insert(nome, format!("{serde}{}", corpo.trim_end()));
        }
    }
}

fn formato() -> String {
    let aqui = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut arquivos = vec![aqui.join("../sim-core/src/rng.rs")];
    fontes(&aqui.join("src"), &mut arquivos);
    // os do runtime por último: são eles que vão no save, se houver nome repetido
    arquivos.sort_by_key(|p| {
        (
            p.components().any(|c| c.as_os_str() == "runtime"),
            p.clone(),
        )
    });
    let mut todas = BTreeMap::new();
    for a in arquivos {
        definicoes(&std::fs::read_to_string(&a).expect("fonte"), &mut todas);
    }
    let mut vistos = BTreeSet::new();
    let mut fila: Vec<String> = RAIZES.iter().map(|r| (*r).to_string()).collect();
    while let Some(n) = fila.pop() {
        let Some(d) = todas.get(&n) else {
            assert!(!RAIZES.contains(&n.as_str()), "não achei {n} no código");
            continue;
        };
        if vistos.insert(n) {
            fila.extend(
                d.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .filter(|p| p.starts_with(|c: char| c.is_ascii_uppercase()))
                    .map(str::to_string),
            );
        }
    }
    vistos.iter().map(|n| format!("{}\n", todas[n])).collect()
}

#[test]
fn formato_do_estado_so_muda_com_a_versao() {
    let v = game::runtime::VERSAO_ESTADO;
    let arq = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/dados/estado_v{v}.txt"));
    let agora = formato();
    if std::env::var_os("EVENGIA_GRAVAR_FORMATO").is_some() && !arq.exists() {
        std::fs::write(&arq, &agora).expect("gravar");
    }
    let gravado = std::fs::read_to_string(&arq)
        .unwrap_or_else(|_| {
            panic!(
                "falta {}: a versão {v} é nova; rode este teste com EVENGIA_GRAVAR_FORMATO=1 e guarde o arquivo",
                arq.display()
            )
        })
        .replace('\r', "");
    let mudou: Vec<&str> = agora
        .lines()
        .filter(|l| !gravado.lines().any(|g| g == *l))
        .chain(gravado.lines().filter(|l| !agora.lines().any(|a| a == *l)))
        .collect();
    assert!(
        mudou.is_empty(),
        "o formato do estado mudou e VERSAO_ESTADO continua {v}: os saves dos jogadores ficariam ilegíveis. \
         Suba a versão, congele a forma antiga em src/runtime/salvo.rs e grave a descrição nova.\n{}",
        mudou.join("\n")
    );
}

#[test]
fn a_descricao_pega_campo_novo_e_variante_fora_de_ordem() {
    let ler = |t: &str| {
        let mut m = BTreeMap::new();
        definicoes(t, &mut m);
        m
    };
    let a = ler(
        "/// Doc.\n#[derive(Clone, Serialize)]\n#[serde(default)]\npub struct A {\n    /// x\n    pub x: u32, // nota\n}\n#[derive(Serialize)]\nenum M {\n    Um,\n    Dois(f32),\n}\nstruct Fora {\n    y: u8,\n}\n",
    );
    assert_eq!(a["A"], "#[serde(default)] struct A { x: u32, }");
    assert_eq!(a["M"], "enum M { Um, Dois(f32), }");
    assert!(!a.contains_key("Fora"));
    let b = ler("#[derive(Serialize)]\nenum M {\n    Dois(f32),\n    Um,\n}\n");
    assert_ne!(a["M"], b["M"]);
}

/// Save real do modelo de ação em 3ª pessoa, feito em 23/12/2026 pelo primeiro programa. O seguinte o abria com
/// 25 moedas e sem o arco, sem avisar.
#[test]
fn save_do_primeiro_programa_abre_com_o_progresso() {
    use game::{GameRuntime, cond::evaluate_bool};
    use world::{Snapshot, World, WorldOptions};
    let arq = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/acao3_original.evsnap");
    let s = Snapshot::load(&arq).expect("save");
    let b = &s.dados.extensoes[game::runtime::NOME_EXTENSAO];
    assert_eq!(
        game::runtime::conferir_estado_salvo(b),
        Ok(Some("versão 2, original"))
    );
    let o = WorldOptions {
        extensoes: vec![GameRuntime::boxed()],
        ..Default::default()
    };
    let mut w = World::from_snapshot(&s, o).expect("mundo");
    let conferir = |w: &World<game::GameRules>, quando: &str| {
        for c in [
            "quantity('jogador', 'moeda') == 42",
            "quantity('jogador', 'arco') == 1",
            "var('missao') == true",
            "dead('bandido_1')",
            "health('jogador') < 120",
        ] {
            assert!(evaluate_bool(w, c).expect("condição"), "{quando}: {c}");
        }
    };
    conferir(&w, "ao abrir");
    // continua valendo depois de um passo e de salvar de novo, já na versão atual
    w.step();
    let de_novo = w.snapshot("de_novo").expect("salvar");
    let b = &de_novo.dados.extensoes[game::runtime::NOME_EXTENSAO];
    assert_eq!(game::runtime::conferir_estado_salvo(b), Ok(None));
    let o = WorldOptions {
        extensoes: vec![GameRuntime::boxed()],
        ..Default::default()
    };
    let w = World::from_snapshot(&de_novo, o).expect("mundo");
    conferir(&w, "depois de salvar de novo");
}

/// Saves reais abertos no mundo inteiro: nenhum estado de jogo ilegível, e o que se regrava já é da versão
/// atual. O conteúdo é conferido em `src/runtime/salvo.rs`.
#[test]
#[ignore = "precisa de uma pasta de saves reais em EVENGIA_SAVES"]
fn saves_reais_voltam_ao_mundo() {
    use game::{GameRules, GameRuntime};
    use world::{Snapshot, World, WorldOptions};
    let pasta = std::env::var("EVENGIA_SAVES").expect("EVENGIA_SAVES");
    let mut arquivos: Vec<PathBuf> = std::fs::read_dir(pasta)
        .expect("pasta")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "evsnap"))
        .collect();
    arquivos.sort();
    let (mut abertos, mut ruins) = (0, Vec::new());
    for a in arquivos {
        let nome = a
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let Ok(s) = Snapshot::load(&a) else {
            println!("{nome} | não é deste formato de snapshot");
            continue;
        };
        let o = WorldOptions::<GameRules> {
            extensoes: vec![GameRuntime::boxed()],
            ..Default::default()
        };
        let w = match World::from_snapshot(&s, o) {
            Ok(w) => w,
            Err(e) => {
                println!("{nome} | o mundo não abre: {e}");
                ruins.push(nome);
                continue;
            }
        };
        abertos += 1;
        for d in w
            .diagnosticos
            .iter()
            .filter(|d| d.mensagem.contains("'jogo'"))
        {
            println!("{nome} | {}", d.mensagem);
            ruins.push(nome.clone());
        }
        let de_novo = w.snapshot("x").expect("regravar");
        let b = &de_novo.dados.extensoes[game::runtime::NOME_EXTENSAO];
        assert_eq!(game::runtime::conferir_estado_salvo(b), Ok(None), "{nome}");
    }
    println!("{abertos} abertos");
    assert!(abertos > 0 && ruins.is_empty(), "{ruins:?}");
}
