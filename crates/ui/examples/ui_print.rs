//! Exemplo: renderiza telas do modelo fora da tela em PNG (egui tesselando o layout calculado
//! pela engine + rasterizador de triângulos na CPU). Grava em `<alvo>/ui_print/` (ou na pasta
//! passada como argumento) e imprime tamanho e tempo de cada imagem.
//!
//! Com `--conferir`, renderiza todas as telas do modelo e dos projetos de `exemplos/` (os que não
//! têm pasta `ui/` usam as telas padrão da engine, as do modelo sem o logotipo) em 1280×720,
//! 1920×1080 e 3840×2160 e confere cada texto desenhado: cabe no seu retângulo (largura e
//! altura da letra; bloco quebrado dentro da altura) e dentro da tela. Termina com código 1 se
//! algum texto não couber.
//!
//! `cargo run -p ui --example ui_print --release [--conferir] [pasta-de-saida]`

mod comum;

use std::path::{Path, PathBuf};
use std::time::Instant;
use ui::egui_backend::RenderizadorCpu;
use ui::format::AlinhamentoTexto;
use ui::{Cor, MedidorEgui, MedidorTexto, UiDadosMemoria, UiDrawCmd, UiInput, UiRuntime};

fn main() {
    let conferir_telas = std::env::args().any(|a| a == "--conferir");
    let saida = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let alvo = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
            PathBuf::from(alvo).join("ui_print")
        });
    if conferir_telas {
        if !conferir(&saida) {
            std::process::exit(1);
        }
        return;
    }
    let mut rt = UiRuntime::new();
    rt.carregar_pasta(comum::pasta_template())
        .expect("pasta ui/ do modelo legível");
    for d in rt.diagnosticos() {
        println!("{d}");
    }
    let mut r = RenderizadorCpu::new();
    let cena = Cor::rgba(38, 52, 44, 255);
    let preto = Cor::rgba(11, 15, 22, 255);

    let base = comum::dados_exemplo();
    let hud = comum::dados_hud();
    let mut sem_dialogo = hud.clone();
    sem_dialogo.dialogo = None;
    // opções com captura em andamento e conflito (F é o alternativo de "interagir")
    let mut opcoes = comum::dados_exemplo();
    opcoes.bindings.insert(("pular".into(), 0), "F".into());
    opcoes.capturando = Some(("inventario".into(), 0));

    let casos: Vec<(
        &str,
        Vec<&str>,
        Option<&str>,
        (u32, u32),
        &UiDadosMemoria,
        Cor,
    )> = vec![
        (
            "menu_principal_1080p",
            vec!["menu_principal"],
            Some("opcoes"),
            (1920, 1080),
            &base,
            preto,
        ),
        (
            "menu_principal_720p",
            vec!["menu_principal"],
            Some("opcoes"),
            (1280, 720),
            &base,
            preto,
        ),
        (
            "opcoes_1080p",
            vec!["opcoes"],
            Some("ctl_pular"),
            (1920, 1080),
            &opcoes,
            preto,
        ),
        (
            "inventario_1080p",
            vec!["hud", "pausa", "inventario"],
            Some("itens#pederneira"),
            (1920, 1080),
            &base,
            cena,
        ),
        (
            "hud_4k",
            vec!["hud"],
            None,
            (3840, 2160),
            &sem_dialogo,
            cena,
        ),
        (
            "hud_dialogo_1080p",
            vec!["hud", "dialogo"],
            Some("caixa_dialogo#op1"),
            (1920, 1080),
            &hud,
            cena,
        ),
        (
            "pausa_720p",
            vec!["hud", "pausa"],
            None,
            (1280, 720),
            &sem_dialogo,
            cena,
        ),
        (
            "vitoria_1080p",
            vec!["hud", "vitoria"],
            None,
            (1920, 1080),
            &base,
            cena,
        ),
        (
            "derrota_1080p",
            vec!["hud", "derrota"],
            None,
            (1920, 1080),
            &base,
            cena,
        ),
    ];
    for (nome, pilha, foco, tam, dados, fundo) in casos {
        rt.substituir_pilha(&pilha).expect("telas existem");
        if let Some(f) = foco {
            if f.starts_with("ctl_") {
                rt.definir_local("aba_opcoes", "controles");
            }
            rt.definir_foco(f);
        }
        // um quadro de update resolve o foco padrão quando não foi definido
        rt.update(&UiInput::nada(), 0.0, tam, dados);
        let t0 = Instant::now();
        let img = r.renderizar(&rt, dados, tam, fundo);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        let arq = saida.join(format!("{nome}.png"));
        img.salvar_png(&arq).expect("gravar PNG");
        let lista = rt.desenhar(tam, dados);
        println!(
            "{nome}: {}×{} ({} comandos de desenho, foco {:?}) em {ms:.0} ms → {}",
            img.largura,
            img.altura,
            lista.comandos.len(),
            rt.foco(),
            arq.display()
        );
    }

    // o HUD com um contador, como `jogo_pronto` o escreve, contra céu claro e escuro
    let hud = std::fs::read_to_string(comum::pasta_template().join("hud.ui.ron"))
        .expect("HUD do modelo legível");
    let marca = hud
        .find("// contadores do jogo:")
        .expect("lugar dos contadores");
    let fim = marca + hud[marca..].find('\n').expect("fim da linha") + 1;
    let hud = format!(
        "{}Texto((id: \"cristais\", texto: \"Cristais 0/4 · Tempo 0:42\")),\n{}",
        &hud[..fim],
        &hud[fim..]
    );
    rt.carregar_texto("hud.ui.ron", &hud).expect("HUD válido");
    rt.substituir_pilha(&["hud"]).expect("tela existe");
    for (nome, ceu) in [
        ("hud_ceu_claro", Cor::rgba(214, 226, 240, 255)),
        ("hud_ceu_escuro", Cor::rgba(10, 14, 28, 255)),
    ] {
        let img = r.renderizar(&rt, &sem_dialogo, (1280, 720), ceu);
        let arq = saida.join(format!("{nome}.png"));
        img.salvar_png(&arq).expect("gravar PNG");
        println!("{nome} → {}", arq.display());
    }
}

/// Telas padrão da engine na ordem em que o runtime as carrega (`runtime::ui_padrao`).
const PADRAO: &[&str] = &[
    "tema",
    "saves",
    "placar",
    "fabricacao",
    "loja",
    "opcoes",
    "inventario",
    "hud",
    "dialogo",
    "vitoria",
    "derrota",
    "pausa",
    "menu_principal",
];

/// Tira os widgets `Imagem((...))` do texto (o runtime faz o mesmo com as imagens que a pasta
/// `ui/` do projeto não tem: sem pasta, o logotipo do modelo some).
fn sem_imagens(texto: &str) -> String {
    let mut saida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(i) = resto.find("Imagem((") {
        let Some(f) = resto[i..].find("))").map(|f| i + f + 2) else {
            break;
        };
        saida.push_str(&resto[..i]);
        resto = resto[f..].strip_prefix(',').unwrap_or(&resto[f..]);
    }
    saida.push_str(resto);
    saida
}

/// Interfaces a conferir: (nome, runtime com as telas carregadas).
fn interfaces() -> Vec<(String, UiRuntime)> {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let mut out = Vec::new();
    let mut modelo = UiRuntime::new();
    modelo
        .carregar_pasta(comum::pasta_template())
        .expect("pasta ui/ do modelo legível");
    out.push(("modelo".to_string(), modelo));
    let mut sem_ui = Vec::new();
    let mut projetos: Vec<PathBuf> = std::fs::read_dir(raiz.join("exemplos"))
        .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    projetos.sort();
    for p in projetos {
        if !p.join("projeto.evengia.ron").is_file() {
            continue;
        }
        let nome = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if p.join("ui").is_dir() {
            let mut rt = UiRuntime::new();
            rt.carregar_pasta(p.join("ui"))
                .unwrap_or_else(|e| panic!("ui/ de {nome}: {e}"));
            out.push((nome, rt));
        } else {
            sem_ui.push(nome);
        }
    }
    if !sem_ui.is_empty() {
        let mut rt = UiRuntime::new();
        for t in PADRAO {
            let arq = comum::pasta_template().join(format!("{t}.ui.ron"));
            let texto = std::fs::read_to_string(&arq).expect("tela padrão legível");
            if let Err(d) = rt.carregar_texto(&format!("_padrao/{t}.ui.ron"), &sem_imagens(&texto))
            {
                panic!("tela padrão {t} rejeitada: {d:?}");
            }
        }
        out.push((format!("padrao ({})", sem_ui.join(", ")), rt));
    }
    out
}

/// Renderiza e confere todas as telas; `true` se todos os textos couberem.
fn conferir(saida: &Path) -> bool {
    let med = MedidorEgui::new();
    let mut r = RenderizadorCpu::new();
    let mut dados = comum::dados_hud();
    // opções com captura em andamento e conflito (F é o alternativo de "interagir")
    dados.bindings.insert(("pular".into(), 0), "F".into());
    dados.capturando = Some(("inventario".into(), 0));
    let fundo = Cor::rgba(38, 52, 44, 255);
    let resolucoes = [(1280u32, 720u32), (1920, 1080), (3840, 2160)];
    let mut problemas: Vec<String> = Vec::new();
    let (mut n_telas, mut n_textos) = (0usize, 0usize);
    for (nome, mut rt) in interfaces() {
        for d in rt.diagnosticos() {
            println!("{nome}: {d}");
        }
        let pasta = saida.join(nome.split(' ').next().unwrap_or("ui"));
        let _ = std::fs::create_dir_all(&pasta);
        let telas = rt.telas();
        println!("{nome}: {} telas ({})", telas.len(), telas.join(", "));
        for tela in &telas {
            rt.substituir_pilha(&[tela.as_str()]).expect("tela existe");
            for tam in resolucoes {
                rt.update(&UiInput::nada(), 0.0, tam, &dados);
                n_telas += 1;
                let lista = rt.desenhar(tam, &dados);
                let (sw, sh) = (tam.0 as f32, tam.1 as f32);
                for c in &lista.comandos {
                    let UiDrawCmd::Texto {
                        rect,
                        texto,
                        tamanho,
                        fonte,
                        alinhamento,
                        quebrar,
                        ..
                    } = c
                    else {
                        continue;
                    };
                    n_textos += 1;
                    let (w, h) = med.medir(texto, *tamanho, *fonte, quebrar.then_some(rect.w));
                    let x0 = match alinhamento {
                        AlinhamentoTexto::Esquerda => rect.x,
                        AlinhamentoTexto::Centro => rect.x + (rect.w - w) * 0.5,
                        AlinhamentoTexto::Direita => rect.x + rect.w - w,
                    };
                    let (y0, y1) = if *quebrar {
                        (rect.y, rect.y + h)
                    } else {
                        let cy = rect.y + rect.h * 0.5;
                        (cy - tamanho * 0.5, cy + tamanho * 0.5)
                    };
                    let mut erros = Vec::new();
                    if !quebrar && w > rect.w + 1.0 {
                        erros.push(format!("largura {w:.0} > caixa {:.0}", rect.w));
                    }
                    if !quebrar && *tamanho > rect.h + 1.0 {
                        erros.push(format!("letra {tamanho:.0} > altura {:.0}", rect.h));
                    }
                    if *quebrar && h > rect.h * 1.02 + 1.0 {
                        erros.push(format!("bloco {h:.0} > altura {:.0}", rect.h));
                    }
                    if x0 < -0.5 || x0 + w > sw + 0.5 || y0 < -0.5 || y1 > sh + 0.5 {
                        erros.push(format!(
                            "fora da tela ({x0:.0}..{:.0} × {y0:.0}..{y1:.0})",
                            x0 + w
                        ));
                    }
                    if !erros.is_empty() {
                        problemas.push(format!(
                            "{nome} / {tela} {}×{}: \"{texto}\" ({tamanho:.1} px): {}",
                            tam.0,
                            tam.1,
                            erros.join("; ")
                        ));
                    }
                }
                let img = r.renderizar(&rt, &dados, tam, fundo);
                let arq = pasta.join(format!("{tela}_{}x{}.png", tam.0, tam.1));
                img.salvar_png(&arq).expect("gravar PNG");
            }
        }
    }
    println!(
        "conferência: {n_telas} telas renderizadas, {n_textos} textos, {} problema(s); PNGs em {}",
        problemas.len(),
        saida.display()
    );
    for p in &problemas {
        println!("  NÃO CABE  {p}");
    }
    problemas.is_empty()
}
