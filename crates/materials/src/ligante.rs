//! Ligantes: o "cimento" entre as peças de uma construção.
//!
//! Um ligante é um material comum (`*.material.ron`) com a seção opcional `ligante`, que diz
//! como ele une duas peças e quanto aguenta:
//!
//! ```ron
//! Material(
//!     version: 1,
//!     name: "argamassa",
//!     physics: (density: 1800.0, ...),
//!     ligante: Some((
//!         tipo: Junta,              // Junta (pela área), Pontual (prego), Amarracao (corda)
//!         tracao: 150000.0,         // Pa na junta; N por ponto no pontual/amarração
//!         compressao: 2500000.0,    // idem
//!         cisalhamento: 250000.0,   // idem
//!         deformacao_ruptura: 0.03, // deformação relativa da ligação ao romper por tração
//!         amolece_c: 600.0,         // °C em que começa a perder resistência
//!         perde_c: 1000.0,          // °C em que a ligação se perde de vez
//!         queima_da_peca_s: inf,    // s de queima da peça em volta até soltar (inf = não depende)
//!         umidade_residual: 0.7,    // fração da resistência com as peças encharcadas
//!     )),
//! )
//! ```
//!
//! Na simulação cada ligação vira uma `DistanceConstraint` de papel
//! [`DistanceKind::Ligante`](sim_core::DistanceKind::Ligante) com o id do material do ligante. O
//! solver só a quebra por tração (`break_strain`); [`aplicar_ligantes`] (chamado pelo
//! [`crate::TransitionEngine::apply`] depois de cada passo) cuida do resto:
//!
//! - **calor**: entre `amolece_c` e `perde_c` (maior temperatura das duas pontas) a resistência
//!   cai linearmente até zero; em `perde_c` a ligação se solta (cola e corda queimam, argamassa
//!   aguenta o fogo de madeira). O amolecimento é reversível (cola termoplástica endurece de
//!   novo ao esfriar); a perda não.
//! - **peça queimando** (`queima_da_peca_s`): prego, parafuso, cavilha e cola soltam quando a
//!   madeira em volta queima. Cada segundo de queima de uma ponta soma `1 / queima_da_peca_s` ao
//!   dano dessa partícula (o dano é permanente e também enfraquece as outras ligações dela no
//!   solver), e a resistência cai com `1 - dano`.
//! - **umidade**: a resistência vai de 100% (peças secas) a `umidade_residual` (encharcadas, a
//!   umidade relativa à absorção do material da peça); o barro amolece na chuva.
//! - **esmagamento**: comprimida além de `deformacao_ruptura × compressao / tracao` (com os
//!   fatores acima), a ligação esmaga e se solta.
//!
//! Toda ligação que se solta aqui passa por `Sim::break_distances`: emite `SimEvent::Break`
//! (papel `Ligante`), acorda as pontas e divide na hora o corpo rígido composto (peças unidas por
//! ligante) que ficou em partes.

use crate::diag::{Diagnostic, Severity, locate_any};
use crate::registry::MaterialRegistry;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{DistanceConstraint, DistanceKind, MaterialId, ParticleFlags, Sim};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

/// Como o ligante une as peças.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TipoLigante {
    /// Junta contínua pela área de contato (argamassa, cimento, cola, barro): resistências em
    /// pascal, repartidas entre as ligações da área.
    #[default]
    Junta,
    /// Ligação concentrada em pontos (prego, parafuso, cavilha): resistências em newtons por
    /// ponto.
    Pontual,
    /// Amarração (corda, cipó): newtons por amarração; trabalha à tração, o resto é atrito.
    Amarracao,
}

impl TipoLigante {
    /// Unidade das resistências (`Pa` ou `N`).
    pub fn unidade(self) -> &'static str {
        match self {
            TipoLigante::Junta => "Pa",
            TipoLigante::Pontual | TipoLigante::Amarracao => "N",
        }
    }
}

/// Propriedades de ligação de um material ligante (seção `ligante` do `*.material.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LiganteDef {
    /// Como une as peças.
    pub tipo: TipoLigante,
    /// Resistência à tração: Pa (junta) ou N por ponto (pontual, amarração).
    pub tracao: f32,
    /// Resistência à compressão (esmagamento): Pa ou N por ponto.
    pub compressao: f32,
    /// Resistência ao cisalhamento: Pa ou N por ponto.
    pub cisalhamento: f32,
    /// Deformação relativa da ligação ao romper por tração (escala das ligações da simulação:
    /// abertura na ruptura = deformação × distância entre os centros das partículas ligadas).
    /// A rigidez de cada ligação sai daqui: `k = força de ruptura / (deformação × comprimento)`.
    pub deformacao_ruptura: f32,
    /// Temperatura em que o ligante começa a perder resistência, °C (`inf` = nunca).
    pub amolece_c: f32,
    /// Temperatura em que a ligação se perde de vez, °C (`inf` = nunca).
    pub perde_c: f32,
    /// Segundos de queima da peça em volta até a ligação soltar (`inf` = não depende).
    pub queima_da_peca_s: f32,
    /// Fração da resistência com as peças encharcadas (0..1; 1 = a água não muda nada).
    pub umidade_residual: f32,
}

impl Default for LiganteDef {
    fn default() -> Self {
        Self {
            tipo: TipoLigante::Junta,
            tracao: 150_000.0,
            compressao: 2_500_000.0,
            cisalhamento: 250_000.0,
            deformacao_ruptura: 0.03,
            amolece_c: f32::INFINITY,
            perde_c: f32::INFINITY,
            queima_da_peca_s: f32::INFINITY,
            umidade_residual: 1.0,
        }
    }
}

impl LiganteDef {
    /// Fator de resistência pela temperatura (1 = íntegro, 0 = perdido).
    pub fn fator_calor(&self, t: f32) -> f32 {
        if !self.perde_c.is_finite() && !self.amolece_c.is_finite() {
            return 1.0;
        }
        if t >= self.perde_c {
            return 0.0;
        }
        if t.is_nan() || t <= self.amolece_c {
            return 1.0;
        }
        let faixa = (self.perde_c - self.amolece_c).max(1e-3);
        if !faixa.is_finite() {
            return 1.0;
        }
        (1.0 - (t - self.amolece_c) / faixa).clamp(0.0, 1.0)
    }

    /// Fator de resistência pela umidade relativa `u` (0 seco .. 1 encharcado).
    pub fn fator_umidade(&self, u: f32) -> f32 {
        let r = self.umidade_residual.clamp(0.0, 1.0);
        1.0 - (1.0 - r) * u.clamp(0.0, 1.0)
    }

    /// Fator de resistência pelo dano da peça em volta (só se depende da queima da peça).
    pub fn fator_peca(&self, dano: f32) -> f32 {
        if self.queima_da_peca_s.is_finite() {
            (1.0 - dano).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Razão compressão/tração (limite de esmagamento em múltiplos da deformação de ruptura).
    pub fn razao_compressao(&self) -> f32 {
        if self.tracao > 0.0 {
            (self.compressao / self.tracao).max(0.0)
        } else {
            f32::INFINITY
        }
    }
}

/// Confere as faixas de uma seção `ligante` (acrescenta em `out`).
pub fn check_ligante(l: &LiganteDef, text: &str, path: &Path, out: &mut Vec<Diagnostic>) {
    let after = Some("ligante");
    let mut push = |names: &[&str], sev: Severity, msg: String| {
        let (li, c) = locate_any(text, names, after);
        out.push(Diagnostic::new(path, li, c, sev, msg));
    };
    let un = l.tipo.unidade();
    for (name, v) in [
        ("tracao", l.tracao),
        ("compressao", l.compressao),
        ("cisalhamento", l.cisalhamento),
    ] {
        if !(v > 0.0 && v.is_finite()) {
            push(
                &[name],
                Severity::Error,
                format!("`{name}` do ligante deve ser > 0 e finita ({un}), encontrou {v}"),
            );
        }
    }
    if !(l.deformacao_ruptura > 0.0 && l.deformacao_ruptura <= 1.0) {
        push(
            &["deformacao_ruptura"],
            Severity::Error,
            format!(
                "`deformacao_ruptura` deve estar em (0, 1], encontrou {}",
                l.deformacao_ruptura
            ),
        );
    } else if l.deformacao_ruptura < 0.005 {
        push(
            &["deformacao_ruptura"],
            Severity::Warning,
            format!(
                "`deformacao_ruptura` {} é menor que o erro típico do solver: a ligação pode \
                 romper sozinha (use ≥ 0,01)",
                l.deformacao_ruptura
            ),
        );
    }
    for (name, v) in [
        ("amolece_c", l.amolece_c),
        ("perde_c", l.perde_c),
        ("queima_da_peca_s", l.queima_da_peca_s),
    ] {
        if v.is_nan() {
            push(
                &[name],
                Severity::Error,
                format!("`{name}` não pode ser NaN"),
            );
        }
    }
    if l.amolece_c.is_finite() && l.perde_c.is_finite() && l.amolece_c >= l.perde_c {
        push(
            &["amolece_c", "perde_c"],
            Severity::Error,
            format!(
                "`amolece_c` ({} °C) deve ser menor que `perde_c` ({} °C)",
                l.amolece_c, l.perde_c
            ),
        );
    }
    if l.amolece_c.is_finite() && !l.perde_c.is_finite() {
        push(
            &["perde_c"],
            Severity::Warning,
            "`amolece_c` definido mas `perde_c` infinito: o ligante amolece sem nunca soltar"
                .to_string(),
        );
    }
    if l.queima_da_peca_s <= 0.0 {
        push(
            &["queima_da_peca_s"],
            Severity::Error,
            format!(
                "`queima_da_peca_s` deve ser > 0 (ou inf), encontrou {}",
                l.queima_da_peca_s
            ),
        );
    }
    if !(0.0..=1.0).contains(&l.umidade_residual) {
        push(
            &["umidade_residual"],
            Severity::Error,
            format!(
                "`umidade_residual` deve estar entre 0 e 1, encontrou {}",
                l.umidade_residual
            ),
        );
    }
    if l.compressao < l.tracao {
        push(
            &["compressao"],
            Severity::Warning,
            format!(
                "compressão ({} {un}) menor que a tração ({} {un}): o ligante esmaga antes de \
                 descolar, raro em ligantes reais",
                l.compressao, l.tracao
            ),
        );
    }
}

/// Ligantes da biblioteca embutida, por nome (lidos uma vez dos arquivos embutidos).
pub fn builtin_ligantes() -> &'static BTreeMap<String, LiganteDef> {
    static TABELA: OnceLock<BTreeMap<String, LiganteDef>> = OnceLock::new();
    TABELA.get_or_init(|| {
        let mut m = BTreeMap::new();
        for (rel, text) in crate::builtin::BUILTIN_SOURCES {
            if !rel.ends_with(".material.ron") {
                continue;
            }
            let path = Path::new(rel);
            if let Some((def, Some(l))) = crate::format::parse_material_full(text, path).value {
                m.insert(def.name, l);
            }
        }
        m
    })
}

/// Ligante embutido pelo nome (aceita `mb:`).
pub fn builtin_ligante(name: &str) -> Option<LiganteDef> {
    builtin_ligantes()
        .get(crate::strip_mb_prefix(name))
        .copied()
}

/// Contadores de uma passada de [`aplicar_ligantes`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LiganteStats {
    /// Ligações de ligante intactas examinadas.
    pub ligacoes: u32,
    /// Ligações enfraquecidas (fator < 1) neste passo.
    pub enfraquecidas: u32,
    /// Soltas pelo calor (ligante perdido).
    pub soltas_calor: u32,
    /// Soltas pela queima da peça em volta.
    pub soltas_queima: u32,
    /// Rompidas por tração com a resistência reduzida (calor, umidade, queima).
    pub rompidas_tracao: u32,
    /// Esmagadas por compressão.
    pub esmagadas: u32,
}

impl LiganteStats {
    /// Total de ligações soltas nesta passada.
    pub fn soltas(&self) -> u32 {
        self.soltas_calor + self.soltas_queima + self.rompidas_tracao + self.esmagadas
    }
}

/// Ligações por trecho paralelo.
const TRECHO: usize = 4096;

/// Abaixo deste fator de resistência a ligação é dada como perdida.
const FATOR_MINIMO: f32 = 0.02;

/// Por que uma ligação se soltou.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Motivo {
    Calor,
    Queima,
    Tracao,
    Esmagamento,
}

/// Passada dos ligantes depois de um passo de `dt` segundos: calor, queima da peça em volta,
/// umidade e esmagamento (veja o módulo). Determinística: ligações visitadas em ordem de índice,
/// dano somado uma vez por partícula em ordem crescente.
pub fn aplicar_ligantes(sim: &mut Sim, registry: &MaterialRegistry, dt: f32) -> LiganteStats {
    let mut st = LiganteStats::default();
    if !(dt > 0.0 && dt.is_finite()) {
        return st;
    }
    // definição de cada ligante em uso, por id
    let mut defs: BTreeMap<MaterialId, Option<LiganteDef>> = BTreeMap::new();
    let mut ultimo = None;
    for d in &sim.constraints.distance {
        if let DistanceKind::Ligante(m) = d.kind
            && ultimo != Some(m)
        {
            ultimo = Some(m);
            defs.entry(m).or_insert_with(|| registry.ligante(m));
        }
    }
    if defs.is_empty() {
        return st;
    }
    let n = sim.particles.len();
    let mut queimando_marcada = vec![false; 0];
    let mut soltas: Vec<(usize, Motivo)> = Vec::new();
    {
        let p = &sim.particles;
        let mats = &sim.materials;
        let umidade_rel = |i: usize| -> f32 {
            let abs = mats.get(p.material[i]).water_absorption;
            if abs > 1e-6 {
                (p.moisture[i] / abs).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        // cada ligação só lê: em trechos paralelos, juntados na ordem do índice
        let trecho = |(t0, ligacoes): (usize, &[DistanceConstraint])| {
            let mut st = LiganteStats::default();
            let mut soltas: Vec<(usize, Motivo)> = Vec::new();
            let mut queimando: Vec<u32> = Vec::new();
            for (k, d) in ligacoes.iter().enumerate() {
                let k = t0 * TRECHO + k;
                let DistanceKind::Ligante(m) = d.kind else {
                    continue;
                };
                if d.broken {
                    continue;
                }
                let (a, b) = (d.a as usize, d.b as usize);
                if a >= n || b >= n || !p.is_alive(d.a) || !p.is_alive(d.b) {
                    continue;
                }
                let Some(Some(def)) = defs.get(&m) else {
                    continue;
                };
                st.ligacoes += 1;
                let t = p.temperature[a].max(p.temperature[b]);
                let f_calor = def.fator_calor(t);
                if f_calor <= 0.0 {
                    soltas.push((k, Motivo::Calor));
                    continue;
                }
                if def.queima_da_peca_s.is_finite() {
                    for i in [a, b] {
                        if p.flags[i].contains(ParticleFlags::BURNING) {
                            queimando.push(i as u32);
                        }
                    }
                }
                let f_peca = def.fator_peca(p.damage[a].max(p.damage[b]));
                let f_umid = def.fator_umidade(umidade_rel(a).max(umidade_rel(b)));
                let f = f_calor * f_peca * f_umid;
                if f < 1.0 {
                    st.enfraquecidas += 1;
                }
                if f_peca <= FATOR_MINIMO {
                    soltas.push((k, Motivo::Queima));
                    continue;
                }
                if f <= FATOR_MINIMO {
                    soltas.push((k, Motivo::Calor));
                    continue;
                }
                let l = (p.pos[a] - p.pos[b]).length();
                let rest = d.rest.max(1e-6);
                let strain = (l - d.rest) / rest;
                if d.break_strain.is_finite() && strain > d.break_strain * f {
                    soltas.push((k, Motivo::Tracao));
                    continue;
                }
                let limite_c = d.break_strain * def.razao_compressao() * f;
                if limite_c.is_finite() && -strain > limite_c {
                    soltas.push((k, Motivo::Esmagamento));
                }
            }
            (st, soltas, queimando)
        };
        let lista = &sim.constraints.distance;
        let partes: Vec<_> = if lista.len() <= TRECHO {
            lista.chunks(TRECHO).enumerate().map(trecho).collect()
        } else {
            lista.par_chunks(TRECHO).enumerate().map(trecho).collect()
        };
        for (s, v, q) in partes {
            st.ligacoes += s.ligacoes;
            st.enfraquecidas += s.enfraquecidas;
            soltas.extend(v);
            if !q.is_empty() && queimando_marcada.is_empty() {
                queimando_marcada = vec![false; n];
            }
            for i in q {
                queimando_marcada[i as usize] = true;
            }
        }
    }
    // dano da queima: uma vez por partícula, por segundo de queima (o menor tempo dos ligantes
    // que dependem dela manda)
    if !queimando_marcada.is_empty() {
        let mut taxa = vec![0.0f32; n];
        for d in &sim.constraints.distance {
            let DistanceKind::Ligante(m) = d.kind else {
                continue;
            };
            if d.broken {
                continue;
            }
            let Some(Some(def)) = defs.get(&m) else {
                continue;
            };
            if !def.queima_da_peca_s.is_finite() {
                continue;
            }
            let r = 1.0 / def.queima_da_peca_s.max(1e-3);
            for i in [d.a as usize, d.b as usize] {
                if i < n && queimando_marcada[i] {
                    taxa[i] = taxa[i].max(r);
                }
            }
        }
        for (i, &r) in taxa.iter().enumerate() {
            if r > 0.0 {
                let dmg = &mut sim.particles.damage[i];
                *dmg = (*dmg + r * dt).min(1.0);
            }
        }
    }
    let mut ks = Vec::with_capacity(soltas.len());
    for (k, motivo) in soltas {
        match motivo {
            Motivo::Calor => st.soltas_calor += 1,
            Motivo::Queima => st.soltas_queima += 1,
            Motivo::Tracao => st.rompidas_tracao += 1,
            Motivo::Esmagamento => st.esmagadas += 1,
        }
        ks.push(k);
    }
    // quebra, emite os eventos, acorda as pontas e divide os corpos compostos na hora
    sim.break_distances(&ks);
    st
}
