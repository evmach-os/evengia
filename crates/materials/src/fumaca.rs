//! Onde a fumaça da queima aparece.
//!
//! Dentro de um fardo ela empurraria os grãos com um empuxo que é do ar em volta, e a palha leve, já
//! queimada, subia com a própria fumaça. Por isso nasce na superfície mais perto do grão que queima, para cima
//! ou para os lados, passando só pelo que arde com ele: parede, teto e tampa seguram.

use sim_core::grid::SpatialGrid;
use sim_core::query::ESPESSURA_RAIO;
use sim_core::{
    CampoPosto, Collider, Dim, MaterialTable, ParticleFlags, Particles, Phase, Sim, Vec3,
};

/// Até onde a fumaça procura a superfície, m.
const SAIDA_MAX: f32 = 1.2;

/// Monta em `grade` o que cerca as fontes, até onde a busca da saída alcança.
pub(crate) fn vizinhanca(grade: &mut SpatialGrid, cell: f32, p: &Particles, fontes: &[(u32, u16)]) {
    grade.set_cell(cell);
    let (mut a, mut b) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for &(i, _) in fontes {
        let x = p.pos[i as usize];
        (a, b) = (a.min(x), b.max(x));
    }
    // a fumaça sai a até uma célula da fonte, e a busca olha as células em volta
    let margem = Vec3::splat(SAIDA_MAX + 3.0 * cell);
    let (a, b) = (a - margem, b + margem);
    let dentro = |i: &u32| {
        let x = p.pos[*i as usize];
        x.cmpge(a).all() && x.cmple(b).all()
    };
    if fontes.is_empty() {
        grade.build(&p.pos, std::iter::empty());
    } else {
        grade.build(&p.pos, p.alive().filter(dentro));
    }
}

enum Parede<'a> {
    Forma(&'a Collider),
    Campo(&'a CampoPosto),
}

impl Parede<'_> {
    fn distancia(&self, x: Vec3) -> f32 {
        match self {
            Parede::Forma(c) if c.out_of_reach(x) => f32::INFINITY,
            Parede::Forma(c) => c.signed_distance(x).0,
            Parede::Campo(c) => c.signed_distance(x).0,
        }
    }
}

/// Colisores ao alcance do que queima, colhidos uma vez por passo.
pub(crate) struct Saida<'a> {
    grade: &'a SpatialGrid,
    p: &'a Particles,
    mats: &'a MaterialTable,
    paredes: Vec<Parede<'a>>,
    lados: &'static [Vec3],
}

const LADOS: [Vec3; 5] = [Vec3::Y, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];

impl<'a> Saida<'a> {
    /// `fontes` = grãos que soltam fumaça neste passo.
    pub(crate) fn nova(sim: &'a Sim, grade: &'a SpatialGrid, fontes: &[(u32, u16)]) -> Self {
        let p = &sim.particles;
        let (mut a, mut b) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for &(i, _) in fontes {
            let x = p.pos[i as usize];
            (a, b) = (a.min(x), b.max(x));
        }
        let (centro, alcance) = ((a + b) * 0.5, (b - a).length() * 0.5 + 2.0 * SAIDA_MAX);
        // a distância com sinal muda no máximo 1 m por metro; o terreno só conta na vertical e entra sempre
        let perto = |x: &Parede<'_>| {
            matches!(x, Parede::Forma(Collider::Heightfield(_))) || x.distancia(centro) <= alcance
        };
        let fixas = sim.colliders.iter().map(|c| Parede::Forma(&c.shape));
        let moveis = sim.moveis.iter().map(|m| match &m.campo {
            Some(c) => Parede::Campo(c),
            None => Parede::Forma(&m.shape),
        });
        Self {
            grade,
            p,
            mats: &sim.materials,
            paredes: if fontes.is_empty() {
                Vec::new()
            } else {
                fixas.chain(moveis).filter(perto).collect()
            },
            lados: if sim.config.dim == Dim::D3 {
                &LADOS
            } else {
                &LADOS[..3]
            },
        }
    }

    /// Onde nasce a fumaça de `fonte` que sairia em `x`: em `x` mesmo se ali é livre, na superfície mais
    /// perto, ou no próprio grão se está tudo fechado.
    pub(crate) fn da_fonte(&self, fonte: usize, x: Vec3, raio: f32) -> Vec3 {
        let x0 = self.p.pos[fonte];
        let x = if self.passa(fonte, x0, x) { x } else { x0 };
        (self.lados.iter())
            .filter_map(|&d| self.andar(fonte, x, d, raio))
            .min_by(|a, b| a.distance_squared(x).total_cmp(&b.distance_squared(x)))
            .unwrap_or(x)
    }

    fn solida(&self, fonte: usize, j: usize) -> bool {
        j != fonte && self.p.phase[j] == Phase::Solid && self.p.is_alive(j as u32)
    }

    /// Palha, monte ou peça que arde com a fonte: a fumaça passa por entre os grãos.
    fn poroso(&self, fonte: usize, j: usize) -> bool {
        let p = self.p;
        if p.body[j].is_some() {
            return p.body[j] == p.body[fonte];
        }
        p.material[j] == p.material[fonte]
            || p.flags[j].contains(ParticleFlags::BURNING)
            || self.mats.get(p.material[j]).granular
    }

    fn andar(&self, fonte: usize, x: Vec3, d: Vec3, raio: f32) -> Option<Vec3> {
        let p = self.p;
        // também fora dos vãos que o grão encolhido deixa na rede
        let cell = self.grade.cell;
        let folga = (0.5 * cell).min(0.25);
        let mut y = x;
        loop {
            let mut anda = 0f32;
            self.grade.for_each_near(y, |j| {
                let j = j as usize;
                if !self.solida(fonte, j) || !self.poroso(fonte, j) {
                    return;
                }
                let soma = (raio + p.radius[j] + folga).min(0.95 * cell);
                let v = y - p.pos[j];
                let (b, c) = (v.dot(d), v.length_squared() - soma * soma);
                if c < 0.0 {
                    anda = anda.max((b * b - c).sqrt() - b);
                }
            });
            if anda <= 0.0 {
                return Some(y);
            }
            let z = y + d * (anda + 1e-3);
            if (z - x).length_squared() > SAIDA_MAX * SAIDA_MAX || !self.passa(fonte, y, z) {
                return None;
            }
            y = z;
        }
    }

    /// Nada fecha o caminho de `a` a `b`: nem colisor, nem peça de outro corpo.
    fn passa(&self, fonte: usize, a: Vec3, b: Vec3) -> bool {
        let caminho = b - a;
        let l = caminho.length();
        let livre = self.paredes.iter().all(|c| {
            // marcha pela distância: o passo nunca passa da superfície
            let mut t = 0f32;
            loop {
                let d = c.distancia(a + caminho * (t / l.max(1e-9)));
                if d <= 1e-3 {
                    return false;
                }
                if t >= l {
                    return true;
                }
                t = (t + (0.5 * d).max(2e-3)).min(l);
            }
        });
        if !livre {
            return false;
        }
        let mut bate = false;
        for q in [a, b] {
            self.grade.for_each_near(q, |j| {
                let j = j as usize;
                if bate || !self.solida(fonte, j) || self.poroso(fonte, j) {
                    return;
                }
                // a mesma espessura do raio das consultas: não passa pela fresta entre os grãos da parede
                let x = self.p.pos[j];
                let t = ((x - a).dot(caminho) / (l * l).max(1e-12)).clamp(0.0, 1.0);
                let r = self.p.radius[j] * ESPESSURA_RAIO;
                bate = (a + caminho * t).distance_squared(x) < r * r;
            });
        }
        !bate
    }
}
