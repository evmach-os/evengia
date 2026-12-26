//! Exemplo: carrega todos os `*.ui.ron` do modelo de projeto, valida e calcula o layout de cada
//! tela em 1280 × 720, 1920 × 1080 e 3840 × 2160 (e uma ultralarga 2560 × 1080), imprimindo
//! retângulos-chave em pixels. Confere a escala: nas telas 16:9 o layout em unidades virtuais
//! é idêntico e o retângulo em pixels é o virtual × escala, a menos de 1 px de arredondamento.
//!
//! `cargo run -p ui --example ui_layout --release`

mod comum;

use std::time::Instant;
use ui::{Retangulo, UiData, UiRuntime};

const TAMANHOS: [(u32, u32); 4] = [(1280, 720), (1920, 1080), (3840, 2160), (2560, 1080)];

fn main() {
    let pasta = comum::pasta_template();
    let t0 = Instant::now();
    let mut rt = UiRuntime::new();
    rt.carregar_pasta(&pasta)
        .expect("pasta ui/ do modelo legível");
    println!(
        "carregados {} arquivos, {} telas em {:.1} ms: {:?}",
        rt.documentos().len(),
        rt.telas().len(),
        t0.elapsed().as_secs_f64() * 1e3,
        rt.telas()
    );
    let diags = rt.diagnosticos();
    if diags.is_empty() {
        println!("validação: nenhum erro nem aviso");
    }
    for d in &diags {
        println!("  {d}");
    }
    let dados = comum::dados_hud();
    let chaves: &[(&str, &[&str])] = &[
        (
            "menu_principal",
            &["menu_principal/0.0", "jogar", "opcoes", "sair"],
        ),
        ("pausa", &["pausa_continuar", "pausa_menu"]),
        (
            "opcoes",
            &["aba_video", "qualidade", "escala", "opcoes_voltar"],
        ),
        (
            "inventario",
            &["itens#tocha", "itens#cantil", "inventario_voltar"],
        ),
        (
            "hud",
            &[
                "barra_vida",
                "alerta_vida",
                "hud_objetivo#fundo",
                "hud_chaves",
                "hud_interacao",
            ],
        ),
        (
            "dialogo",
            &["caixa_dialogo", "caixa_dialogo#op0", "caixa_dialogo#op2"],
        ),
        ("vitoria", &["vitoria_proxima", "vitoria_menu"]),
        ("derrota", &["derrota_tentar"]),
    ];
    let mut pior_virtual = 0.0f32;
    let mut pior_px = 0.0f32;
    let t0 = Instant::now();
    let mut n_layouts = 0;
    for (tela, ks) in chaves {
        println!("\n== {tela}");
        let base = rt
            .layout_tela(tela, (1920, 1080), &dados)
            .expect("tela existe");
        println!(
            "   1920×1080: {} caixas, {} focáveis",
            base.caixas.len(),
            base.focaveis.len()
        );
        for k in *ks {
            let mut linha = format!("   {k:<22}");
            for &tam in &TAMANHOS {
                let lt = rt.layout_tela(tela, tam, &dados).expect("tela existe");
                n_layouts += 1;
                let s = UiRuntime::escala(tam);
                match lt.caixa(k) {
                    Some(c) => {
                        linha.push_str(&format!(" | {}×{}: {}", tam.0, tam.1, fmt(&c.rect)));
                        // proporcionalidade (só nas telas 16:9)
                        if tam.0 * 9 == tam.1 * 16
                            && let Some(b) = base.caixa(k)
                        {
                            pior_virtual =
                                pior_virtual.max(desvio(&c.rect_virtual, &b.rect_virtual, 1.0));
                        }
                        pior_px = pior_px.max(desvio_px(&c.rect, &c.rect_virtual, s));
                    }
                    None => linha.push_str(&format!(" | {}×{}: (ausente)", tam.0, tam.1)),
                }
            }
            println!("{linha}");
        }
    }
    println!(
        "\n{n_layouts} layouts em {:.1} ms; diferença do layout virtual entre 1280×720, 1920×1080 e 3840×2160: {:.4} unidades; maior diferença entre pixels e virtual × escala: {:.2} px",
        t0.elapsed().as_secs_f64() * 1e3,
        pior_virtual,
        pior_px
    );
    println!(
        "escalas: 1280×720 → {:.4}, 1920×1080 → {:.4}, 3840×2160 → {:.4}, 2560×1080 → {:.4} (sobra horizontal vai para as âncoras)",
        UiRuntime::escala((1280, 720)),
        UiRuntime::escala((1920, 1080)),
        UiRuntime::escala((3840, 2160)),
        UiRuntime::escala((2560, 1080))
    );
    let _ = dados.resolucao();
}

fn fmt(r: &Retangulo) -> String {
    format!("({:.0},{:.0} {:.0}×{:.0})", r.x, r.y, r.w, r.h)
}

/// Maior diferença entre um retângulo dividido pela escala e outro.
fn desvio(r: &Retangulo, base: &Retangulo, s: f32) -> f32 {
    [
        (r.x / s - base.x).abs(),
        (r.y / s - base.y).abs(),
        (r.w / s - base.w).abs(),
        (r.h / s - base.h).abs(),
    ]
    .into_iter()
    .fold(0.0, f32::max)
}

/// Maior diferença, em pixels, entre o retângulo final e o virtual × escala (bordas).
fn desvio_px(px: &Retangulo, v: &Retangulo, s: f32) -> f32 {
    [
        (px.x - v.x * s).abs(),
        (px.y - v.y * s).abs(),
        (px.direita() - v.direita() * s).abs(),
        (px.base() - v.base() * s).abs(),
    ]
    .into_iter()
    .fold(0.0, f32::max)
}
