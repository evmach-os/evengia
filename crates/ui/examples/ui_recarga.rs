//! Exemplo: recarga a quente. Copia a pasta `ui/` do modelo para uma pasta temporária, observa
//! com `notify`, abre o menu principal com o foco em "Opções" e altera o arquivo enquanto a UI
//! "roda": a tela recarrega mantendo a pilha e o foco; um arquivo com erro de sintaxe ou de
//! esquema é rejeitado com `arquivo:linha:coluna` e a versão anterior continua valendo; apagar
//! um arquivo tira as telas dele.
//!
//! `cargo run -p ui --example ui_recarga --release`

mod comum;

use std::path::Path;
use std::time::{Duration, Instant};
use ui::{Conteudo, Recarga, ResultadoRecarga, UiDadosMemoria, UiRuntime};

const TELA: (u32, u32) = (1920, 1080);

fn botoes(rt: &UiRuntime, d: &UiDadosMemoria) -> Vec<String> {
    let lay = rt.layout(TELA, d);
    lay.telas
        .iter()
        .flat_map(|t| t.caixas.iter())
        .filter_map(|c| match &c.conteudo {
            Conteudo::Botao { texto, .. } => Some(format!("{}=\"{texto}\"", c.chave)),
            _ => None,
        })
        .collect()
}

/// Espera o observador notar a mudança (até 3 s) e recarrega.
fn esperar(rt: &mut UiRuntime) -> (Vec<Recarga>, f64) {
    let t0 = Instant::now();
    loop {
        let r = rt.recarregar_se_mudou();
        if !r.is_empty() || t0.elapsed() > Duration::from_secs(3) {
            return (r, t0.elapsed().as_secs_f64() * 1e3);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn mostrar(r: &[Recarga], ms: f64) {
    if r.is_empty() {
        println!("   (nenhuma mudança detectada em {ms:.0} ms)");
    }
    for x in r {
        match &x.resultado {
            ResultadoRecarga::Recarregado { telas, avisos } => {
                println!(
                    "   {}: recarregado em {ms:.0} ms (telas {telas:?}, {} avisos)",
                    x.arquivo,
                    avisos.len()
                )
            }
            ResultadoRecarga::Removido => println!("   {}: removido", x.arquivo),
            ResultadoRecarga::Rejeitado(d) => {
                println!("   {}: REJEITADO (a versão anterior continua):", x.arquivo);
                for e in d {
                    println!("      {e}");
                }
            }
        }
    }
}

fn copiar(de: &Path, para: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(para)?;
    for e in std::fs::read_dir(de)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            copiar(&p, &para.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, para.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn main() {
    let tmp = std::env::temp_dir().join(format!("evengia_ui_recarga_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copiar(&comum::pasta_template(), &tmp).expect("cópia do modelo");
    let arq = tmp.join("menu_principal.ui.ron");
    let original = std::fs::read_to_string(&arq).expect("menu principal");

    let mut rt = UiRuntime::new();
    rt.carregar_pasta(&tmp).expect("pasta legível");
    rt.observar().expect("observador de arquivos");
    rt.substituir_pilha(&["hud", "menu_principal"])
        .expect("telas existem");
    rt.definir_foco("opcoes");
    let d = comum::dados_exemplo();
    println!("pasta: {}", tmp.display());
    println!("antes: pilha {:?}, foco {:?}", rt.pilha(), rt.foco());
    println!("   botões: {:?}", botoes(&rt, &d));

    println!("\n1. muda o texto de \"Novo jogo\" e acrescenta \"Créditos\" antes de \"Opções\"");
    let novo = original
        .replace("texto: \"Novo jogo\"", "texto: \"Começar aventura\"")
        .replace(
            "Botao((id: \"opcoes\"",
            "Botao((id: \"creditos\", texto: \"Créditos\", acao: EmitirEvento(\"creditos\", {}))),\n                    Botao((id: \"opcoes\"",
        );
    std::fs::write(&arq, &novo).expect("gravar");
    let (r, ms) = esperar(&mut rt);
    mostrar(&r, ms);
    println!("   depois: pilha {:?}, foco {:?}", rt.pilha(), rt.foco());
    println!("   botões: {:?}", botoes(&rt, &d));

    println!("\n2. erro de sintaxe (vírgula faltando)");
    std::fs::write(&arq, novo.replace("tipo: Menu,", "tipo: Menu")).expect("gravar");
    let (r, ms) = esperar(&mut rt);
    mostrar(&r, ms);
    println!("   botões continuam: {:?}", botoes(&rt, &d));

    println!("\n3. erro de esquema (tela inexistente e expressão inválida)");
    let ruim = novo
        .replace("AbrirTela(\"opcoes\")", "AbrirTela(\"opcoes_avancadas\")")
        .replace(
            "visivel: \"var.tem_save ou saves.quantidade > 0\"",
            "visivel: \"var.tem_save >\"",
        );
    std::fs::write(&arq, ruim).expect("gravar");
    let (r, ms) = esperar(&mut rt);
    mostrar(&r, ms);

    println!("\n4. corrige (volta ao original)");
    std::fs::write(&arq, &original).expect("gravar");
    let (r, ms) = esperar(&mut rt);
    mostrar(&r, ms);
    println!("   pilha {:?}, foco {:?}", rt.pilha(), rt.foco());
    println!("   botões: {:?}", botoes(&rt, &d));

    println!("\n5. apaga dialogo.ui.ron");
    std::fs::remove_file(tmp.join("dialogo.ui.ron")).expect("apagar");
    let (r, ms) = esperar(&mut rt);
    mostrar(&r, ms);
    println!("   telas: {:?}", rt.telas());

    drop(rt);
    let _ = std::fs::remove_dir_all(&tmp);
}
