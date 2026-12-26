//! Eras: avanço do mundo por anos ou séculos sem simular cada partícula.
//!
//! [`World::fast_forward_era`] anda em blocos de `passo_dias` (o clima em passos de horas, o
//! mundo agregado dos níveis de detalhe com o clima de cada bloco). Na primeira chamada a
//! extensão `lod` leva todas as regiões ao agregado; durante a era as trocas de nível pelos
//! focos ficam suspensas. De tempos em tempos (`amostrar_a_cada_anos`) uma região sobe para o
//! nível ativo e é simulada de verdade por `passos_por_amostra` passos — partículas, corpos,
//! transições, clima — para recalibrar o modelo agregado ([`crate::ext::lod::Calibration`]).
//! Com uma [`Timeline`], o mundo grava um snapshot nomeado por era (`gravar_a_cada_anos`),
//! que o editor reabre em qualquer ponto da história. No fim, o próximo passo normal traz o
//! detalhe de volta perto dos focos.
//!
//! Tudo é determinístico: mesmo mundo e mesmas opções dão a mesma história.

use crate::error::WorldResult;
use crate::ext::lod::{Calibration, LodExtension, LodMetrics};
use crate::scene::SceneGame;
use crate::timeline::Timeline;
use crate::world::{World, WorldEvent};
use serde::{Deserialize, Serialize};

/// Opções de uma era.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EraOptions {
    /// Anos do mundo a avançar.
    pub anos: f64,
    /// Bloco de avanço, dias (clima e agregado andam juntos por bloco).
    pub passo_dias: f64,
    /// Passo máximo do clima dentro do bloco, horas.
    pub passo_clima_horas: f64,
    /// A cada quantos anos uma região é amostrada no nível ativo (`None` = nunca).
    pub amostrar_a_cada_anos: Option<f64>,
    /// Passos de física por amostra.
    pub passos_por_amostra: u32,
    /// A cada quantos anos gravar um snapshot de era na linha do tempo (`None` = só o fim).
    pub gravar_a_cada_anos: Option<f64>,
    /// Grava também o estado antes de começar (era "0").
    pub gravar_inicio: bool,
    /// Prefixo dos nomes das eras (`<prefixo>_<ano>`).
    pub prefixo: String,
}

impl Default for EraOptions {
    fn default() -> Self {
        Self {
            anos: 1.0,
            passo_dias: 30.0,
            passo_clima_horas: 6.0,
            amostrar_a_cada_anos: Some(10.0),
            passos_por_amostra: 60,
            gravar_a_cada_anos: None,
            gravar_inicio: false,
            prefixo: "era".into(),
        }
    }
}

impl EraOptions {
    /// Opções padrão para `anos`.
    pub fn years(anos: f64) -> Self {
        Self {
            anos,
            ..Self::default()
        }
    }
}

/// Relatório de uma era.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EraReport {
    /// Anos avançados.
    pub anos: f64,
    /// Blocos de avanço.
    pub blocos: u64,
    /// Ano do calendário no fim.
    pub ano_final: i64,
    /// Relógio legível no fim.
    pub relogio: String,
    /// Amostragens no nível ativo (recalibração).
    pub amostras: Vec<Calibration>,
    /// Eras gravadas na linha do tempo (nomes).
    pub eras: Vec<String>,
    /// Métricas dos níveis de detalhe no fim.
    pub lod: Option<LodMetrics>,
    /// Passos de física dados nas amostras.
    pub passos_fisica: u64,
}

impl<G: SceneGame> World<G> {
    /// Avança o mundo por uma era (ver o módulo [`crate::eras`]). Com `timeline`, grava os
    /// snapshots de era pedidos e um no fim.
    pub fn fast_forward_era(
        &mut self,
        opts: &EraOptions,
        mut timeline: Option<&mut Timeline>,
    ) -> WorldResult<EraReport> {
        let ano_s = self.clock.dias_por_ano * 86_400.0;
        let total = opts.anos.max(0.0) * ano_s;
        let bloco = (opts.passo_dias.max(1.0) * 86_400.0).min(total.max(1.0));
        let passo_clima = opts.passo_clima_horas.clamp(1.0, 48.0) * 3600.0;
        let mut rel = EraReport {
            anos: opts.anos,
            ..EraReport::default()
        };
        let nome_era = |anos: f64| format!("{}_{:.0}", opts.prefixo, anos.round());
        if opts.gravar_inicio
            && let Some(tl) = timeline.as_deref_mut()
        {
            let nome = nome_era(self.clock.world_years());
            tl.record_era(self, &nome, "início da era")?;
            rel.eras.push(nome);
        }
        self.with_extension::<LodExtension, _>(|l, w| {
            l.aggregate_all(w);
            l.set_era_mode(true);
        });
        self.emit(WorldEvent::new("world.era_start", "mundo", "").with("anos", opts.anos));
        let anos0 = self.clock.world_years();
        let mut t = 0.0;
        let mut proxima_amostra = opts.amostrar_a_cada_anos.map(|a| a.max(1e-3) * ano_s);
        let mut proxima_gravacao = opts.gravar_a_cada_anos.map(|a| a.max(1e-3) * ano_s);
        let mut k = 0usize;
        let mut resultado = Ok(());
        while t < total - 1e-6 {
            let h = bloco.min(total - t);
            self.fast_forward_stepped(h, passo_clima);
            t += h;
            rel.blocos += 1;
            if let Some(p) = proxima_amostra
                && t + 1e-6 >= p
            {
                let regiao = self
                    .with_extension::<LodExtension, _>(|l, w| l.begin_sample(w, k))
                    .flatten();
                if regiao.is_some() {
                    self.step_n(opts.passos_por_amostra);
                    rel.passos_fisica += opts.passos_por_amostra as u64;
                    if let Some(Some(c)) =
                        self.with_extension::<LodExtension, _>(|l, w| l.end_sample(w))
                    {
                        rel.amostras.push(c);
                    }
                    k += 1;
                }
                proxima_amostra = opts.amostrar_a_cada_anos.map(|a| p + a.max(1e-3) * ano_s);
            }
            if let Some(p) = proxima_gravacao
                && t + 1e-6 >= p
            {
                if let Some(tl) = timeline.as_deref_mut() {
                    let nome = nome_era(anos0 + t / ano_s);
                    match tl.record_era(self, &nome, &format!("{:.0} anos depois", t / ano_s)) {
                        Ok(_) => rel.eras.push(nome),
                        Err(e) => {
                            resultado = Err(e);
                            break;
                        }
                    }
                }
                proxima_gravacao = opts.gravar_a_cada_anos.map(|a| p + a.max(1e-3) * ano_s);
            }
        }
        // fim da era: as regiões em volta dos focos voltam já (terra, corpos, construções),
        // sem esperar a simulação tocar
        self.with_extension::<LodExtension, _>(|l, w| {
            l.set_era_mode(false);
            l.settle(w, 16);
        });
        resultado?;
        if let Some(tl) = timeline {
            let nome = nome_era(self.clock.world_years());
            if !rel.eras.contains(&nome) {
                tl.record_era(self, &nome, "fim da era")?;
                rel.eras.push(nome);
            }
        }
        rel.ano_final = self.clock.year();
        rel.relogio = self.clock.label();
        rel.lod = self.lod_metrics();
        self.emit(
            WorldEvent::new("world.era_end", "mundo", "")
                .with("anos", opts.anos)
                .with("amostras", rel.amostras.len() as i64),
        );
        Ok(rel)
    }
}
