//! Medidas do quadro: o resumo da execução inteira (terminal e painel F3) e a janela que o canal
//! de controle lê e zera.

use runtime::controle::{DesempenhoJogo, EtapaTempo};
use std::collections::BTreeMap;

pub use api::medidas::percentil;

/// Tempo de uma etapa num quadro: nome, CPU e GPU, ms.
pub type Etapa = (&'static str, f64, Option<f64>);

/// Quadros guardados para os percentis (uma hora a 60 por segundo).
const QUADROS_MAX: usize = 216_000;

#[derive(Clone, Copy, Debug, Default)]
struct SomaEtapa {
    cpu: f64,
    gpu: f64,
    com_gpu: u64,
}

/// Janela de medida do canal de controle.
#[derive(Clone, Debug, Default)]
pub struct JanelaMedida {
    quadros: Vec<f64>,
    proximo: usize,
    total: u64,
    soma: f64,
    pior: f64,
    ocultos: u64,
    etapas: BTreeMap<&'static str, SomaEtapa>,
}

impl JanelaMedida {
    /// Conta um quadro de `ms` com as suas etapas. `oculto` = janela minimizada (o sistema
    /// segura a taxa de quadros).
    pub fn quadro(&mut self, ms: f64, oculto: bool, etapas: &[Etapa]) {
        if self.quadros.len() < QUADROS_MAX {
            self.quadros.push(ms);
        } else {
            self.quadros[self.proximo] = ms;
            self.proximo = (self.proximo + 1) % QUADROS_MAX;
        }
        self.total += 1;
        self.soma += ms;
        self.pior = self.pior.max(ms);
        self.ocultos += u64::from(oculto);
        for (nome, cpu, gpu) in etapas {
            let e = self.etapas.entry(nome).or_default();
            e.cpu += cpu;
            if let Some(g) = gpu {
                e.gpu += g;
                e.com_gpu += 1;
            }
        }
    }

    /// Resumo da janela (os campos da simulação ficam para quem chama).
    pub fn resumo(&self) -> DesempenhoJogo {
        let n = self.total.max(1) as f64;
        let q = self.quadros.len().max(1) as f64;
        let media = self.quadros.iter().sum::<f64>() / q;
        let variancia = self
            .quadros
            .iter()
            .map(|x| (x - media).powi(2))
            .sum::<f64>()
            / q;
        let resumo = api::medidas::ResumoQuadros::de(&self.quadros);
        let mediana = percentil(&mut self.quadros.clone(), 0.5);
        let irregulares = self.quadros.iter().filter(|x| **x > mediana * 1.5).count();
        DesempenhoJogo {
            desvio_ms: variancia.sqrt() as f32,
            irregulares_pct: (irregulares as f64 / q * 100.0) as f32,
            quadros: self.total,
            segundos: self.soma / 1000.0,
            fps: if self.soma > 0.0 {
                (self.total as f64 * 1000.0 / self.soma) as f32
            } else {
                0.0
            },
            quadro_ms: (self.soma / n) as f32,
            p99_ms: resumo.p99_ms as f32,
            low_1_fps: resumo.low_1().map(|v| v as f32),
            low_01_fps: resumo.low_01().map(|v| v as f32),
            pior_ms: self.pior as f32,
            quadros_ocultos: self.ocultos,
            etapas: self
                .etapas
                .iter()
                .map(|(nome, e)| EtapaTempo {
                    nome: (*nome).to_string(),
                    cpu_ms: (e.cpu / n) as f32,
                    gpu_ms: (e.com_gpu > 0).then(|| (e.gpu / e.com_gpu as f64) as f32),
                })
                .collect(),
            ..DesempenhoJogo::default()
        }
    }

    /// Zera.
    pub fn reiniciar(&mut self) {
        *self = Self::default();
    }
}

/// Medidas acumuladas (relatório e painel de desempenho).
#[derive(Clone, Debug, Default)]
pub struct Medidas {
    /// Quadros.
    pub quadros: u64,
    /// Soma dos quadros, s.
    pub soma_dt: f64,
    /// Pior quadro, s.
    pub max_dt: f64,
    /// CPU, ms.
    pub soma_cpu: f64,
    /// Leitura do mundo, ms.
    pub soma_extracao: f64,
    /// Desenho, ms.
    pub soma_desenho: f64,
    /// Últimos quadros, s.
    pub janela_dt: Vec<f64>,
    /// Quadros com o mundo desenhado (jogo rodando, sem tela opaca por cima).
    pub jogo_quadros: u64,
    pub jogo_soma_dt: f64,
    pub jogo_max_dt: f64,
    pub jogo_soma_cpu: f64,
    pub jogo_soma_extracao: f64,
    pub jogo_soma_desenho: f64,
    /// Quadros em jogo com a simulação tocando em tempo real (`alpha` < 1) e, desses, os
    /// desenhados entre dois passos (interpolação visual).
    pub tocando_quadros: u64,
    pub interpolados: u64,
    pub soma_alpha: f64,
    /// Malhas das peças nos quadros em jogo: soma do tempo das peças e das malhas, ms, e o
    /// maior número de peças desenhadas.
    pub jogo_soma_pecas_ms: f64,
    pub jogo_soma_malhas_ms: f64,
    pub jogo_max_pecas: usize,
}

impl Medidas {
    /// Quadros por segundo, média dos últimos 60 quadros.
    pub fn fps_recente(&self) -> f64 {
        if self.janela_dt.is_empty() {
            return 0.0;
        }
        let m: f64 = self.janela_dt.iter().sum::<f64>() / self.janela_dt.len() as f64;
        if m > 0.0 { 1.0 / m } else { 0.0 }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn um_quadro_ruim_em_mil_nao_muda_o_p99() {
        let mut j = JanelaMedida::default();
        for _ in 0..999 {
            j.quadro(10.0, false, &[("desenho", 2.0, Some(4.0))]);
        }
        j.quadro(500.0, true, &[("desenho", 2.0, None)]);
        let r = j.resumo();
        assert_eq!((r.quadros, r.p99_ms, r.pior_ms), (1000, 10.0, 500.0));
        assert_eq!(r.quadros_ocultos, 1);
        assert_eq!(r.etapas[0].cpu_ms, 2.0);
        assert_eq!(r.etapas[0].gpu_ms, Some(4.0));
        j.reiniciar();
        assert_eq!(j.resumo().quadros, 0);
        assert_eq!(j.resumo().fps, 0.0);
    }
}
