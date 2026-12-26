//! Seção "Programas de IA (MCP)" das ferramentas externas: registra e retira o servidor da Evengia no
//! Claude Code, no Codex e no Grok (`mcp::registro`) e mostra o estado da ligação. O que lê arquivos ou
//! abre processos roda fora da interface.

use mcp::registro::{Ligacao, Programa, conferir};
use mcp::{Perfil, Perfis};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const BOM: egui::Color32 = egui::Color32::from_rgb(90, 200, 120);
const ATENCAO: egui::Color32 = egui::Color32::from_rgb(230, 170, 60);
const RUIM: egui::Color32 = egui::Color32::from_rgb(230, 90, 90);

/// O que se sabe de um programa.
#[derive(Clone, Default)]
struct Situacao {
    executavel: Option<PathBuf>,
    /// Arquivos de configuração e como a Evengia está em cada um.
    arquivos: Vec<(PathBuf, Result<Option<Ligacao>, String>)>,
}

/// Resultado de uma ação ou de um teste: deu certo e o texto.
type Retorno = (bool, String);

#[derive(Default)]
struct Linha {
    situacao: Situacao,
    /// Arquivo escolhido, quando há mais de um.
    escolhido: usize,
    trabalho: Option<Receiver<Retorno>>,
    retorno: Option<Retorno>,
}

/// Estado da seção.
pub struct ProgramasIa {
    linhas: [Linha; 3],
    lendo: Option<Receiver<[Situacao; 3]>>,
    http: bool,
    /// `None` = o que serve melhor a cada programa.
    perfil: Option<Perfil>,
}

fn ler() -> [Situacao; 3] {
    Programa::TODOS.map(|p| Situacao {
        executavel: p.executavel(),
        arquivos: p
            .arquivos()
            .into_iter()
            .map(|a| {
                let r = p.ler(&a).map_err(|e| e.to_string());
                (a, r)
            })
            .collect(),
    })
}

/// Roda numa thread e devolve por canal.
fn em_segundo_plano<T: Send + 'static>(
    ctx: Option<&egui::Context>,
    f: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = channel();
    let ctx = ctx.cloned();
    let r = std::thread::Builder::new()
        .name("evengia-programas-ia".into())
        .spawn(move || {
            let _ = tx.send(f());
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    if let Err(e) = r {
        tracing::error!("programas de IA: {e}");
    }
    rx
}

impl Default for ProgramasIa {
    fn default() -> Self {
        Self {
            linhas: Default::default(),
            lendo: Some(em_segundo_plano(None, ler)),
            http: false,
            perfil: None,
        }
    }
}

impl ProgramasIa {
    /// Lê tudo de novo.
    pub fn atualizar(&mut self, ctx: &egui::Context) {
        self.lendo = Some(em_segundo_plano(Some(ctx), ler));
    }

    fn receber(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.lendo {
            match rx.try_recv() {
                Ok(v) => {
                    for (l, s) in self.linhas.iter_mut().zip(v) {
                        l.escolhido = l.escolhido.min(s.arquivos.len().saturating_sub(1));
                        l.situacao = s;
                    }
                    self.lendo = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.lendo = None,
            }
        }
        let mut mudou = false;
        for l in &mut self.linhas {
            let Some(rx) = &l.trabalho else { continue };
            match rx.try_recv() {
                Ok(r) => {
                    l.retorno = Some(r);
                    l.trabalho = None;
                    mudou = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => l.trabalho = None,
            }
        }
        if mudou {
            self.atualizar(ctx);
        }
    }

    /// Desenha a seção. `comando` é o `evengia-mcp`; `url`, o endereço HTTP do editor.
    pub fn ui(&mut self, ui: &mut egui::Ui, comando: Option<PathBuf>, url: &str) {
        self.receber(ui.ctx());
        ui.label(
            "Registre a Evengia uma vez em cada programa: ele passa a comandar o projeto aberto no \
             editor, e acompanha quando você troca de projeto. Só a parte da Evengia muda no arquivo de \
             configuração dele, e uma cópia do anterior fica ao lado.",
        );
        ui.horizontal_wrapped(|ui| {
            ui.label("Ligação:");
            ui.radio_value(&mut self.http, false, "por processo (recomendada)")
                .on_hover_text("O programa abre o evengia-mcp, que encontra o editor sozinho.");
            ui.radio_value(&mut self.http, true, "HTTP do editor")
                .on_hover_text(
                    "Direto no editor: ele precisa estar aberto antes do programa, na mesma porta.",
                );
        });
        ui.horizontal(|ui| {
            ui.label("Ferramentas na lista:");
            let nome = |p: Option<Perfil>| p.map_or("automático", Perfil::nome);
            egui::ComboBox::from_id_salt("perfil")
                .selected_text(nome(self.perfil))
                .show_ui(ui, |ui| {
                    for p in [None].into_iter().chain(Perfil::TODOS.map(Some)) {
                        ui.selectable_value(&mut self.perfil, p, nome(p));
                    }
                })
                .response
                .on_hover_text(
                    "A lista inteira ocupa contexto do modelo. Com um perfil, as outras ferramentas continuam \
                     ao alcance por `ferramenta_usar`.",
                );
        });
        let desejada = |p: Programa| {
            let perfis = self.perfil.map_or_else(|| p.perfis(), Perfis::um);
            if !self.http {
                return comando
                    .as_ref()
                    .map(|c| Ligacao::do_editor(c.display().to_string(), &perfis));
            }
            let url = if perfis.completo() {
                url.to_string()
            } else {
                format!("{url}?perfil={perfis}")
            };
            Some(Ligacao::Http { url })
        };
        if !self.http && comando.is_none() {
            ui.colored_label(
                ATENCAO,
                "O evengia-mcp não foi encontrado ao lado do editor: informe o caminho abaixo.",
            );
        }
        let desejadas = Programa::TODOS.map(desejada);
        for ((p, l), d) in Programa::TODOS
            .into_iter()
            .zip(&mut self.linhas)
            .zip(&desejadas)
        {
            ui.push_id(p.chave(), |ui| {
                ui.add_space(6.0);
                linha(ui, p, l, d.as_ref());
            });
        }
    }
}

fn linha(ui: &mut egui::Ui, p: Programa, l: &mut Linha, desejada: Option<&Ligacao>) {
    let instalado = l.situacao.executavel.is_some();
    let atual = l.situacao.arquivos.get(l.escolhido).cloned();
    ui.horizontal(|ui| {
        ui.strong(p.nome());
        if !instalado {
            ui.colored_label(ATENCAO, "não encontrado");
        }
        match atual.as_ref().map(|a| &a.1) {
            Some(Ok(Some(x))) if !x.existe() => {
                ui.colored_label(RUIM, "registrado, mas o executável não existe mais");
            }
            Some(Ok(Some(x))) if Some(x) == desejada => {
                ui.colored_label(BOM, "registrado");
            }
            Some(Ok(Some(_))) => {
                ui.colored_label(ATENCAO, "registrado com outra ligação");
            }
            Some(Ok(None)) => {
                ui.label("não registrado");
            }
            Some(Err(_)) => {
                ui.colored_label(RUIM, "configuração ilegível");
            }
            None => {
                ui.spinner();
            }
        }
    });
    let Some((arquivo, registro)) = atual else {
        return;
    };
    if l.situacao.arquivos.len() > 1 {
        egui::ComboBox::from_id_salt("arquivo")
            .width(ui.available_width().min(520.0))
            .selected_text(arquivo.display().to_string())
            .show_ui(ui, |ui| {
                for (i, (a, _)) in l.situacao.arquivos.iter().enumerate() {
                    ui.selectable_value(&mut l.escolhido, i, a.display().to_string());
                }
            })
            .response
            .on_hover_text("Cada conta ou perfil do programa tem a sua configuração.");
    } else {
        ui.label(
            egui::RichText::new(arquivo.display().to_string())
                .small()
                .weak(),
        );
    }
    match &registro {
        Ok(Some(x)) => {
            ui.add(egui::Label::new(egui::RichText::new(x.to_string()).small().monospace()).wrap());
        }
        Err(e) => {
            ui.colored_label(RUIM, e);
        }
        Ok(None) => {}
    }
    ui.horizontal(|ui| {
        let livre = l.trabalho.is_none();
        let registrada = registro.as_ref().ok().and_then(Option::as_ref);
        let ctx = ui.ctx().clone();
        let texto = if registrada.is_some() {
            "Atualizar registro"
        } else {
            "Registrar"
        };
        let pode = livre && registro.is_ok() && desejada.is_some() && registrada != desejada;
        if ui.add_enabled(pode, egui::Button::new(texto)).clicked()
            && let Some(d) = desejada.cloned()
        {
            let a = arquivo.clone();
            l.trabalho = Some(em_segundo_plano(Some(&ctx), move || {
                match p.registrar(&a, &d) {
                    Ok(Some(c)) => (
                        true,
                        format!("Registrado. Cópia do anterior: {}", c.display()),
                    ),
                    Ok(None) => (true, "Registrado.".into()),
                    Err(e) => (false, e.to_string()),
                }
            }));
        }
        if ui
            .add_enabled(livre && registrada.is_some(), egui::Button::new("Remover"))
            .clicked()
        {
            let a = arquivo.clone();
            l.trabalho = Some(em_segundo_plano(Some(&ctx), move || match p.remover(&a) {
                Ok(_) => (true, "Retirado.".into()),
                Err(e) => (false, e.to_string()),
            }));
        }
        if ui
            .add_enabled(
                livre && registrada.is_some(),
                egui::Button::new("Testar ligação"),
            )
            .on_hover_text(
                "Abre o servidor registrado e pede ao programa para conferir. Não usa modelo.",
            )
            .clicked()
            && let Some(r) = registrada.cloned()
        {
            let (a, tem) = (arquivo.clone(), instalado);
            l.trabalho = Some(em_segundo_plano(Some(&ctx), move || testar(p, &a, &r, tem)));
        }
        if let Some(d) = desejada
            && ui
                .button("Copiar comando")
                .on_hover_text(p.comando_manual(d))
                .clicked()
        {
            ui.ctx().copy_text(p.comando_manual(d));
        }
        if !livre {
            ui.spinner();
        }
    });
    if let Some((ok, t)) = &l.retorno {
        ui.add(egui::Label::new(egui::RichText::new(t).color(if *ok { BOM } else { RUIM })).wrap());
    }
}

/// O servidor responde, e o programa o vê.
fn testar(p: Programa, arquivo: &std::path::Path, l: &Ligacao, instalado: bool) -> Retorno {
    let (servidor_ok, mut t) = match (l, conferir(l)) {
        (_, Ok(n)) => (true, format!("O servidor responde, com {n} ferramentas.")),
        // sem um processo para abrir, quem confere é o programa
        (Ligacao::Http { .. }, Err(_)) if instalado => (true, String::new()),
        (_, Err(e)) => (false, format!("O servidor não responde: {e}")),
    };
    if !instalado {
        t.push_str(&format!(
            " {} não está instalado: falta conferir por ele.",
            p.nome()
        ));
        return (servidor_ok, t);
    }
    match p.testar(arquivo) {
        Ok((ok, texto)) => (servidor_ok && ok, format!("{t}\n{}: {texto}", p.nome())),
        Err(e) => (false, format!("{t}\n{}: {e}", p.nome())),
    }
}
