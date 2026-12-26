//! Histórico de edição com autor (você, Claude, script, IA), filtro por autor e
//! desfazer/refazer (Ctrl+Z / Ctrl+Y valem para qualquer autor, inclusive o Claude). Edições de
//! cena e de arquivos aparecem juntas, na ordem em que foram feitas.

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::paineis::selo_autor;
use world::Author;

/// Linha do histórico.
struct Linha {
    /// `#3` da cena ou `arq 3` dos arquivos.
    numero: String,
    /// Autor; nos arquivos, também pode ser um nome livre.
    autor: Option<Author>,
    nome: String,
    descricao: String,
    dica: String,
    horario_ms: i64,
    desfeita: bool,
}

fn autor_de(nome: &str) -> Option<Author> {
    match nome.to_lowercase().as_str() {
        "usuario" | "você" => Some(Author::User),
        "claude" => Some(Author::Claude),
        "script" => Some(Author::Script),
        _ => None,
    }
}

fn linhas(cena: &[world::HistoryEntry], arquivos: &[mcp::EdicaoArquivos]) -> Vec<Linha> {
    let da_cena = cena.iter().map(|e| Linha {
        numero: format!("#{}", e.indice),
        autor: Some(e.autor),
        nome: String::new(),
        descricao: e.descricao.clone(),
        dica: String::new(),
        horario_ms: e.horario_ms,
        desfeita: e.desfeita,
    });
    let dos_arquivos = arquivos.iter().map(|e| Linha {
        numero: format!("arq {}", e.indice),
        autor: autor_de(&e.autor),
        nome: e.autor.clone(),
        descricao: e.descricao.clone(),
        dica: format!("\n{}", e.caminhos.join("\n")),
        horario_ms: e.horario_ms,
        desfeita: e.desfeita,
    });
    let mut v: Vec<Linha> = da_cena.chain(dos_arquivos).collect();
    v.sort_by_key(|l| l.horario_ms);
    v
}

fn horario(ms: i64) -> String {
    let s = (ms / 1000).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02} UTC", s / 3600, (s / 60) % 60, s % 60)
}

impl EditorApp {
    /// Painel do histórico.
    pub(crate) fn painel_historico(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.dados else {
            return;
        };
        let arquivos = self
            .desfazer_arquivos()
            .map(|x| x.listar())
            .unwrap_or_default();
        let h = linhas(&d.historico, &arquivos);
        let (desf, ref_) = self.pode_desfazer_refazer();
        let filtro_id = ui.scope_id().with("filtro-autor");
        let mut filtro: Option<Author> = ui.data(|x| x.get_temp(filtro_id)).unwrap_or(None);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(desf, egui::Button::new("Desfazer (Ctrl+Z)"))
                .clicked()
            {
                self.fila.push(Comando::Desfazer);
            }
            if ui
                .add_enabled(ref_, egui::Button::new("Refazer (Ctrl+Y)"))
                .clicked()
            {
                self.fila.push(Comando::Refazer);
            }
            ui.separator();
            ui.label("autor:");
            for (a, n) in [
                (None, "todos"),
                (Some(Author::User), "você"),
                (Some(Author::Claude), "Claude"),
                (Some(Author::Script), "script"),
                (Some(Author::AiBuilder), "IA"),
            ] {
                if ui.selectable_label(filtro == a, n).clicked() {
                    filtro = a;
                }
            }
            let claude = h.iter().filter(|e| e.autor == Some(Author::Claude)).count();
            ui.label(format!("{} edições ({claude} do Claude)", h.len()));
        });
        ui.data_mut(|x| x.insert_temp(filtro_id, filtro));
        if h.is_empty() {
            ui.label("Nenhuma edição ainda.");
            return;
        }
        egui::Grid::new("historico")
            .striped(true)
            .num_columns(4)
            .show(ui, |ui| {
                for e in h.iter().rev() {
                    if filtro.is_some() && filtro != e.autor {
                        continue;
                    }
                    ui.label(&e.numero);
                    match e.autor {
                        Some(a) => selo_autor(ui, a),
                        None => {
                            ui.label(egui::RichText::new(&e.nome).small());
                        }
                    }
                    let t = egui::RichText::new(&e.descricao);
                    let t = if e.desfeita {
                        t.strikethrough().weak()
                    } else {
                        t
                    };
                    let estado = if e.desfeita {
                        "desfeita (Ctrl+Y refaz)"
                    } else {
                        "aplicada"
                    };
                    ui.label(t).on_hover_text(format!("{estado}{}", e.dica));
                    ui.label(egui::RichText::new(horario(e.horario_ms)).small().weak());
                    ui.end_row();
                }
            });
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cena_e_arquivos_ficam_em_ordem_de_horario() {
        let cena = |indice, horario_ms| world::HistoryEntry {
            indice,
            autor: Author::User,
            descricao: String::new(),
            horario_ms,
            desfeita: false,
        };
        let arq = mcp::EdicaoArquivos {
            indice: 1,
            autor: "Claude".into(),
            descricao: "escrever".into(),
            horario_ms: 15,
            desfeita: false,
            caminhos: vec!["a.cs".into()],
        };
        let v = linhas(&[cena(1, 10), cena(2, 20)], &[arq]);
        let n: Vec<&str> = v.iter().map(|l| l.numero.as_str()).collect();
        assert_eq!(n, ["#1", "arq 1", "#2"]);
        assert_eq!(v[1].autor, Some(Author::Claude));
    }
}
