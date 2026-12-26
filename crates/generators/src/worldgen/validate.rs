//! Conferência automática dos critérios de aceite da geração de mundo:
//!
//! - **2 — rios**: o nível da água nunca sobe da cabeceira à foz, o leito fica abaixo da água
//!   e o rio termina no mar, num lago ou na célula de outro rio.
//! - **3 — estradas**: todas as vilas e cidades ficam no mesmo componente do grafo de
//!   estradas, e nenhuma amostra do traçado cai em mar ou lago, nem em rio fora de uma ponte da
//!   própria estrada.
//! - **4 — biomas**: cada célula tem bioma compatível com temperatura, umidade, altitude e
//!   inclinação ([`Biome::compatible`]); mar e lago batem com as máscaras de água.

use super::{Biome, NONE, RiverEnd, WorldPlan};
use glam::{Vec2, Vec3};

/// Máximo de violações detalhadas guardadas por critério.
const MAX_DETAIL: usize = 200;

/// Uma violação, com a posição no mundo.
#[derive(Clone, Debug, PartialEq)]
pub struct Violacao {
    /// Critério (2, 3 ou 4).
    pub criterio: u8,
    /// Descrição.
    pub descricao: String,
    /// Onde.
    pub pos: Vec3,
}

/// Resultado da conferência.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelatorioCriterios {
    /// Rios conferidos.
    pub rios: usize,
    /// Pontos de rio conferidos.
    pub pontos_de_rio: usize,
    /// Vilas e cidades.
    pub assentamentos: usize,
    /// Estradas conferidas.
    pub estradas: usize,
    /// Amostras de estrada conferidas.
    pub amostras_estrada: usize,
    /// Pontes.
    pub pontes: usize,
    /// Células de bioma conferidas.
    pub celulas_bioma: usize,
    /// Total de violações por critério (índices 0, 1, 2 = critérios 2, 3, 4).
    pub total: [usize; 3],
    /// Violações detalhadas (até 200 por critério).
    pub violacoes: Vec<Violacao>,
}

impl RelatorioCriterios {
    /// Nenhuma violação.
    pub fn ok(&self) -> bool {
        self.total.iter().all(|t| *t == 0)
    }

    /// Violações de um critério (2, 3 ou 4).
    pub fn count(&self, criterio: u8) -> usize {
        match criterio {
            2 => self.total[0],
            3 => self.total[1],
            4 => self.total[2],
            _ => 0,
        }
    }

    fn push(&mut self, criterio: u8, descricao: String, pos: Vec3) {
        let slot = (criterio as usize).saturating_sub(2).min(2);
        self.total[slot] += 1;
        if self.total[slot] <= MAX_DETAIL {
            self.violacoes.push(Violacao {
                criterio,
                descricao,
                pos,
            });
        }
    }

    /// Resumo em uma linha por critério.
    pub fn resumo(&self) -> String {
        format!(
            "critério 2 (rios): {} rios, {} pontos, {} violações\n\
             critério 3 (estradas): {} vilas/cidades, {} estradas, {} pontes, {} amostras, {} violações\n\
             critério 4 (biomas): {} células, {} violações",
            self.rios,
            self.pontos_de_rio,
            self.total[0],
            self.assentamentos,
            self.estradas,
            self.pontes,
            self.amostras_estrada,
            self.total[1],
            self.celulas_bioma,
            self.total[2]
        )
    }
}

fn dist_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    super::geom::dist_point_segment_xz(p, a, b).0
}

/// Confere o plano.
pub(crate) fn validate(plan: &WorldPlan) -> RelatorioCriterios {
    let g = &plan.grade;
    let mut rep = RelatorioCriterios::default();

    // critério 2: rios
    for r in &plan.rios {
        rep.rios += 1;
        rep.pontos_de_rio += r.pontos.len();
        if r.pontos.len() < 2 || r.pontos.len() != r.celulas.len() {
            let pos = r.pontos.first().copied().unwrap_or(Vec3::ZERO);
            rep.push(2, format!("rio {} com traçado inválido", r.id), pos);
            continue;
        }
        for i in 1..r.pontos.len() {
            let (a, b) = (r.pontos[i - 1], r.pontos[i]);
            if b.y > a.y + 1e-3 {
                rep.push(
                    2,
                    format!("rio {} sobe {:.3} m no ponto {i}", r.id, b.y - a.y),
                    b,
                );
            }
        }
        for (i, &c) in r.celulas.iter().enumerate().take(r.celulas.len() - 1) {
            let h = plan.alturas[c as usize];
            if h > r.pontos[i].y + 0.01 {
                rep.push(
                    2,
                    format!(
                        "rio {}: leito {:.2} m acima da água ({:.2} m)",
                        r.id, h, r.pontos[i].y
                    ),
                    r.pontos[i],
                );
            }
        }
        let last = *r.celulas.last().unwrap_or(&0) as usize;
        let end_pos = *r.pontos.last().unwrap_or(&Vec3::ZERO);
        let ok = match r.fim {
            RiverEnd::Mar => plan.mar[last],
            RiverEnd::Lago(id) => plan.lago_em[last] == id as u32,
            RiverEnd::Confluencia(rid) => {
                rid != r.id
                    && plan
                        .rios
                        .get(rid)
                        .is_some_and(|o| o.celulas.contains(&(last as u32)))
            }
        };
        if !ok {
            rep.push(
                2,
                format!("rio {} termina mal ({:?})", r.id, r.fim),
                end_pos,
            );
        }
    }

    // critério 3: estradas
    let n = plan.assentamentos.len();
    rep.assentamentos = n;
    rep.pontes = plan.pontes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        r
    }
    for r in &plan.estradas {
        rep.estradas += 1;
        if r.a < n && r.b < n {
            let (ra, rb) = (find(&mut parent, r.a), find(&mut parent, r.b));
            if ra != rb {
                parent[ra.max(rb)] = ra.min(rb);
            }
        }
        let bridges: Vec<(Vec2, Vec2)> = r
            .pontes
            .iter()
            .filter_map(|&b| plan.pontes.get(b))
            .map(|b| {
                (
                    Vec2::new(b.inicio.x, b.inicio.z),
                    Vec2::new(b.fim.x, b.fim.z),
                )
            })
            .collect();
        for w in r.pontos.windows(2) {
            let (p0, p1) = (w[0], w[1]);
            let d = Vec2::new(p1.x - p0.x, p1.z - p0.z).length();
            let steps = (d / (g.celula / 3.0)).ceil().max(1.0) as usize;
            for t in 0..=steps {
                let q = p0.lerp(p1, t as f32 / steps as f32);
                rep.amostras_estrada += 1;
                let k = g.nearest(q.x, q.z);
                if plan.mar[k] || plan.lago_em[k] != NONE {
                    rep.push(
                        3,
                        format!(
                            "estrada {} passa sobre {}",
                            r.id,
                            if plan.mar[k] { "o mar" } else { "um lago" }
                        ),
                        q,
                    );
                } else if plan.rio_em[k] != NONE {
                    let q2 = Vec2::new(q.x, q.z);
                    let on_bridge = bridges
                        .iter()
                        .any(|(a, b)| dist_segment(q2, *a, *b) <= g.celula * 1.5);
                    if !on_bridge {
                        rep.push(
                            3,
                            format!(
                                "estrada {} atravessa o rio {} sem ponte",
                                r.id, plan.rio_em[k]
                            ),
                            q,
                        );
                    }
                }
            }
        }
    }
    if n >= 2 {
        let root = find(&mut parent, 0);
        for i in 1..n {
            if find(&mut parent, i) != root {
                let s = &plan.assentamentos[i];
                rep.push(
                    3,
                    format!("{} não está ligada às demais por estrada", s.nome),
                    s.centro,
                );
            }
        }
    }

    // critério 4: biomas
    for k in 0..g.len() {
        rep.celulas_bioma += 1;
        let b = plan.biomas[k];
        let q = g.pos_k(k);
        let pos = Vec3::new(q.x, plan.alturas[k], q.y);
        let is_sea = plan.mar[k];
        let is_lake = plan.lago_em[k] != NONE;
        match b {
            Biome::Mar if !is_sea => {
                rep.push(4, "bioma mar fora do mar".into(), pos);
            }
            Biome::Lago if !is_lake => {
                rep.push(4, "bioma lago fora de lago".into(), pos);
            }
            Biome::Mar | Biome::Lago => {}
            _ if is_sea || is_lake => {
                rep.push(4, format!("bioma {} sobre água", b.name()), pos);
            }
            _ => {
                let t = plan.temperatura[k];
                let u = plan.umidade[k];
                let alt = plan.alturas[k] - plan.params.nivel_do_mar;
                if !b.compatible(t, u, alt, plan.inclinacao[k]) {
                    rep.push(
                        4,
                        format!(
                            "bioma {} incompatível: {t:.1} °C, umidade {u:.2}, altitude {alt:.0} m",
                            b.name()
                        ),
                        pos,
                    );
                }
            }
        }
    }
    rep
}
