//! Log numerado e erros do jogo para o canal de controle. O [`api::LogBuffer`] guarda só as
//! últimas linhas, sem número; aqui cada linha nova ganha uma sequência.

use api::{LogLevel, LogLine, ScriptStatus};
use runtime::controle::{ErroJogo, ErrosJogo, LinhaLog, LogJogo};
use std::collections::VecDeque;

/// Linhas guardadas.
const LINHAS_MAX: usize = 5000;
/// Erros e avisos do log devolvidos (os mais novos).
const ERROS_MAX: usize = 200;
/// Linhas do fim comparadas para achar onde a leitura anterior parou.
const EMENDA: usize = 16;

/// Log numerado.
#[derive(Clone, Debug, Default)]
pub struct Registro {
    linhas: VecDeque<(u64, LogLine)>,
    ultimo: u64,
    emenda: Vec<LogLine>,
}

/// Quantas linhas do começo de `novas` já tinham sido lidas (`emenda` = o fim da leitura
/// anterior). Se o buffer deu a volta inteira, todas são novas.
fn ja_lidas(emenda: &[LogLine], novas: &[LogLine]) -> usize {
    if emenda.is_empty() {
        return 0;
    }
    (1..=novas.len())
        .rev()
        .find(|&fim| {
            let n = emenda.len().min(fim);
            // emenda parcial só no começo do buffer (as linhas antes dela já saíram)
            (n == emenda.len() || n == fim) && emenda[emenda.len() - n..] == novas[fim - n..fim]
        })
        .unwrap_or(0)
}

/// De quem é a linha, pelo alvo do log.
fn origem(alvo: &str) -> &'static str {
    let raiz = alvo.split("::").next().unwrap_or_default();
    if matches!(raiz, "evengia_runtime" | "runtime") {
        "runtime"
    } else if alvo.contains("::")
        || matches!(
            raiz,
            "api"
                | "world"
                | "game"
                | "render"
                | "audio"
                | "agents"
                | "ui"
                | "nav"
                | "bodies"
                | "materials"
                | "sim_core"
                | "sim_lod"
                | "generators"
                | "import"
                | "cliente"
        )
        || raiz.starts_with("wgpu")
        || matches!(
            raiz,
            "naga" | "eframe" | "egui" | "egui_wgpu" | "gilrs" | "winit"
        )
    {
        "engine"
    } else {
        // o host e os scripts registram com o próprio nome
        "script"
    }
}

impl Registro {
    /// Junta as linhas novas do buffer (`linhas` = todas as que ele tem).
    pub fn atualizar(&mut self, linhas: &[LogLine]) {
        let i = ja_lidas(&self.emenda, linhas);
        for l in &linhas[i..] {
            self.ultimo += 1;
            self.linhas.push_back((self.ultimo, l.clone()));
        }
        while self.linhas.len() > LINHAS_MAX {
            self.linhas.pop_front();
        }
        if !linhas.is_empty() {
            self.emenda = linhas[linhas.len().saturating_sub(EMENDA)..].to_vec();
        }
    }

    /// Sequência da última linha.
    pub fn ultimo(&self) -> u64 {
        self.ultimo
    }

    /// Linhas depois de `desde`. Com `desde` = 0, as mais novas; senão, as primeiras depois
    /// dele, para quem lê em páginas não perder nenhuma.
    pub fn linhas(&self, desde: u64, nivel: &str, limite: u32) -> Result<LogJogo, String> {
        let minimo = LogLevel::parse(nivel).ok_or_else(|| {
            format!("nível '{nivel}' desconhecido: use trace, debug, info, warn ou error")
        })?;
        let limite = if limite == 0 { 200 } else { limite as usize };
        let mut v: Vec<LinhaLog> = self
            .linhas
            .iter()
            .filter(|(s, l)| *s > desde && l.nivel >= minimo)
            .map(|(s, l)| LinhaLog {
                seq: *s,
                nivel: l.nivel.as_str().into(),
                alvo: l.origem.clone(),
                texto: l.mensagem.clone(),
            })
            .collect();
        let mut ultimo = self.ultimo;
        if v.len() > limite {
            if desde == 0 {
                v.drain(..v.len() - limite);
            } else {
                v.truncate(limite);
                ultimo = v.last().map_or(ultimo, |l| l.seq);
            }
        }
        Ok(LogJogo { linhas: v, ultimo })
    }

    /// Diagnósticos de C# e os erros e avisos do log (repetidos uma vez só).
    pub fn erros(&self, scripts: &ScriptStatus) -> ErrosJogo {
        let mut erros: Vec<ErroJogo> = scripts
            .diagnosticos
            .iter()
            .map(|d| ErroJogo {
                origem: "script".into(),
                severidade: d.severidade.clone(),
                arquivo: d.arquivo.clone(),
                linha: d.linha,
                coluna: d.coluna,
                codigo: d.codigo.clone(),
                mensagem: d.mensagem.clone(),
            })
            .collect();
        let mut do_log: Vec<ErroJogo> = Vec::new();
        for (_, l) in self.linhas.iter().rev() {
            if do_log.len() >= ERROS_MAX {
                break;
            }
            if l.nivel < LogLevel::Warn {
                continue;
            }
            let e = ErroJogo {
                origem: origem(&l.origem).into(),
                severidade: if l.nivel == LogLevel::Error {
                    "error"
                } else {
                    "warning"
                }
                .into(),
                mensagem: l.mensagem.clone(),
                ..ErroJogo::default()
            };
            if !do_log.contains(&e) {
                do_log.push(e);
            }
        }
        do_log.reverse();
        erros.append(&mut do_log);
        ErrosJogo {
            scripts: scripts.estado.clone(),
            erros,
        }
    }

    /// Textos dos erros de C# (os de agora) e do log depois de `desde`, sem repetir.
    pub fn erros_depois(&self, desde: u64, scripts: &ScriptStatus) -> Vec<String> {
        let mut v: Vec<String> = scripts
            .diagnosticos
            .iter()
            .filter(|d| d.severidade == "error")
            .map(ToString::to_string)
            .collect();
        if v.is_empty() && scripts.has_errors() {
            v.push("os scripts C# estão com erro".into());
        }
        for (s, l) in &self.linhas {
            if v.len() >= ERROS_MAX {
                break;
            }
            if *s > desde && l.nivel == LogLevel::Error && !v.contains(&l.mensagem) {
                v.push(l.mensagem.clone());
            }
        }
        v
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn l(i: i64, nivel: LogLevel, alvo: &str) -> LogLine {
        LogLine {
            horario_ms: i,
            nivel,
            origem: alvo.into(),
            mensagem: format!("linha {i}"),
        }
    }

    fn faixa(a: i64, b: i64) -> Vec<LogLine> {
        (a..b).map(|i| l(i, LogLevel::Info, "api::x")).collect()
    }

    #[test]
    fn numera_sem_repetir_nem_pular() {
        let mut r = Registro::default();
        r.atualizar(&faixa(0, 50));
        r.atualizar(&faixa(0, 50));
        assert_eq!(r.ultimo(), 50);
        // o buffer andou: perdeu as antigas e ganhou novas
        r.atualizar(&faixa(45, 60));
        assert_eq!(r.ultimo(), 60);
        // deu a volta inteira
        r.atualizar(&faixa(100, 110));
        assert_eq!(r.ultimo(), 70);
    }

    #[test]
    fn le_em_paginas() {
        let mut r = Registro::default();
        r.atualizar(&faixa(0, 30));
        let a = r.linhas(0, "info", 10).unwrap();
        assert_eq!((a.linhas[0].seq, a.ultimo), (21, 30));
        let b = r.linhas(5, "", 10).unwrap();
        assert_eq!((b.linhas[0].seq, b.ultimo), (6, 15));
        assert!(r.linhas(0, "error", 0).unwrap().linhas.is_empty());
        assert!(r.linhas(0, "alto", 0).is_err());
    }

    #[test]
    fn separa_a_origem_dos_erros() {
        let mut r = Registro::default();
        r.atualizar(&[
            l(1, LogLevel::Error, "evengia_runtime::app"),
            l(2, LogLevel::Warn, "world::scene"),
            l(3, LogLevel::Error, "Porta"),
            l(4, LogLevel::Info, "api"),
        ]);
        let e = r.erros(&ScriptStatus::default());
        let v: Vec<(&str, &str)> = e
            .erros
            .iter()
            .map(|x| (x.origem.as_str(), x.severidade.as_str()))
            .collect();
        assert_eq!(
            v,
            [
                ("runtime", "error"),
                ("engine", "warning"),
                ("script", "error")
            ]
        );
        let s = ScriptStatus::default();
        assert_eq!(r.erros_depois(1, &s), ["linha 3"]);
        assert!(r.erros_depois(3, &s).is_empty());
    }
}
