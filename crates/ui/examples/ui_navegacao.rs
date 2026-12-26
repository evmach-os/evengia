//! Exemplo: navegação só por teclado e depois só por controle, sem mouse. Percorre o menu
//! principal e as opções (volumes, qualidade, alternadores, remapeamento com aviso de conflito)
//! e, já no jogo, a pausa e o inventário. Imprime o foco depois de cada entrada e os comandos
//! emitidos; um "jogo" mínimo aplica os comandos (variáveis, volumes, troca de telas).
//!
//! `cargo run -p ui --example ui_navegacao --release`

mod comum;

use ui::{BotaoControle, ControlsBackend, TeclaUi, UiCommand, UiDadosMemoria, UiInput, UiRuntime};

const TELA: (u32, u32) = (1920, 1080);

struct Jogo {
    rt: UiRuntime,
    dados: UiDadosMemoria,
    passo: u32,
}

impl Jogo {
    fn entrada(&mut self, nome: &str, input: UiInput) {
        self.entrada_dt(nome, input, 1.0 / 60.0);
    }

    fn entrada_dt(&mut self, nome: &str, input: UiInput, dt: f32) {
        self.passo += 1;
        let cmds = self.rt.update(&input, dt, TELA, &self.dados);
        let mut extra = String::new();
        for c in &cmds {
            self.dados.aplicar(c);
            match c {
                // o jogo reage: começar troca a pilha para o HUD
                UiCommand::IniciarJogo(cena) => {
                    extra.push_str(&format!(" [jogo: carregando {cena}]"));
                    let _ = self.rt.substituir_pilha(&["hud"]);
                }
                UiCommand::Remapear { acao, indice } => {
                    extra.push_str(&format!(" [jogo: esperando tecla para {acao}#{indice}]"));
                }
                _ => {}
            }
        }
        println!(
            "{:>3}. {:<28} foco: {:<24} pilha: {:<32} {}{}",
            self.passo,
            nome,
            self.rt.foco().unwrap_or_else(|| "-".into()),
            self.rt.pilha().join(" > "),
            if cmds.is_empty() {
                String::new()
            } else {
                format!("→ {cmds:?}")
            },
            extra
        );
    }

    fn tecla(&mut self, t: TeclaUi) {
        self.entrada(&format!("tecla {t:?}"), UiInput::tecla(t));
    }

    fn botao(&mut self, b: BotaoControle) {
        self.entrada(&format!("controle {b:?}"), UiInput::botao(b));
    }
}

fn main() {
    let mut rt = UiRuntime::new();
    rt.carregar_pasta(comum::pasta_template())
        .expect("pasta ui/ do modelo legível");
    rt.abrir("menu_principal").expect("tela existe");
    let mut j = Jogo {
        rt,
        dados: comum::dados_exemplo(),
        passo: 0,
    };

    println!("=== só teclado: menu principal → opções ===");
    j.entrada("(primeiro quadro)", UiInput::nada());
    j.tecla(TeclaUi::Baixo);
    j.tecla(TeclaUi::Baixo);
    j.tecla(TeclaUi::Baixo); // dá a volta para "Novo jogo"
    j.tecla(TeclaUi::Tab);
    j.tecla(TeclaUi::Enter); // abre opções (foco inicial: aba de vídeo)
    j.tecla(TeclaUi::Baixo);
    j.tecla(TeclaUi::Direita); // qualidade alta → ultra
    j.tecla(TeclaUi::Baixo);
    j.tecla(TeclaUi::Esquerda); // escala da resolução 100 % → 95 %
    j.rt.definir_foco("aba_som");
    j.tecla(TeclaUi::Enter); // troca de aba
    j.tecla(TeclaUi::Baixo);
    j.tecla(TeclaUi::Direita); // música 80 % → 85 %
    println!(
        "     volume da música agora: {:.2}",
        j.dados.volumes[&ui::CanalVolume::Musica]
    );
    j.tecla(TeclaUi::Baixo);
    j.tecla(TeclaUi::Esquerda); // efeitos 80 % → 75 %
    j.rt.definir_foco("legendas");
    j.tecla(TeclaUi::Enter); // legendas: liga → desliga
    j.tecla(TeclaUi::Direita); // liga de novo
    j.rt.definir_foco("aba_controles");
    j.tecla(TeclaUi::Enter);
    j.rt.definir_foco("ctl_pular");
    j.tecla(TeclaUi::Enter); // remapear "Pular"
    j.tecla(TeclaUi::Baixo); // ignorado durante a captura
    // o jogo captura a tecla F, que já é o alternativo de "interagir"
    let conflitos = j.dados.concluir_captura("F");
    println!(
        "     tecla capturada: F; conflitos: {:?}",
        conflitos
            .iter()
            .map(|c| format!("{}#{}", c.acao, c.indice))
            .collect::<Vec<_>>()
    );
    let lay = j.rt.layout(TELA, &j.dados);
    if let Some(c) = lay.caixa("ctl_pular") {
        println!("     widget mostra: {:?}", c.conteudo);
    }
    j.tecla(TeclaUi::Enter); // remapear de novo
    j.tecla(TeclaUi::Esc); // cancela a captura
    println!("     capturando depois do Esc: {:?}", j.dados.capturando());
    j.tecla(TeclaUi::Esc); // volta ao menu principal
    println!(
        "     dados: legendas = {:?}, qualidade = {}, efeitos = {:.2}",
        j.dados.vars.get("legendas"),
        j.dados.qualidade,
        j.dados.volumes[&ui::CanalVolume::Efeitos]
    );

    println!("\n=== só controle: menu principal → opções → jogo ===");
    j.botao(BotaoControle::A); // o foco lembrado está em "Opções"
    // analógico segurado para baixo: 1 passo imediato + repetições após 0,35 s
    for k in 0..8 {
        j.entrada_dt(
            &format!("analógico ↓ t={:.1}s", k as f32 * 0.1),
            UiInput::analogico(0.0, 0.9),
            0.1,
        );
    }
    j.entrada("analógico solto", UiInput::nada());
    j.botao(BotaoControle::DPadDireita); // ajusta o item focado
    j.botao(BotaoControle::Rb); // próximo na ordem
    j.botao(BotaoControle::B); // volta ao menu
    j.botao(BotaoControle::DPadCima);
    j.botao(BotaoControle::A); // Jogar → o jogo troca para o HUD

    println!("\n=== no jogo: pausa e inventário pelo controle ===");
    // Start abre a pausa (o jogo decide isso pelo mapeamento "pausa")
    j.rt.abrir("pausa").expect("tela existe");
    j.entrada("(abriu a pausa)", UiInput::nada());
    j.botao(BotaoControle::DPadBaixo);
    j.botao(BotaoControle::A); // inventário
    j.botao(BotaoControle::DPadDireita);
    j.botao(BotaoControle::DPadDireita);
    j.botao(BotaoControle::DPadBaixo); // segunda linha da grade
    j.botao(BotaoControle::A); // usa o item
    j.botao(BotaoControle::DPadBaixo); // vai para "Voltar"
    j.botao(BotaoControle::B); // volta para a pausa
    j.botao(BotaoControle::B); // "voltar" na pausa = continuar
    println!(
        "\npilha final: {:?}; jogo pausado: {}",
        j.rt.pilha(),
        j.rt.pausa_jogo()
    );
}
