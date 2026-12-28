//! Postura de um corpo simulado ao longo do tempo: quanto andou, se ficou em pé e quando caiu.
//! Não depende do evento `body.fell`, que só sai para corpos no equilíbrio ou na marcha animada.

use glam::{Quat, Vec2, Vec3};
use std::fmt;
use world::{BodyInfo, SceneGame, World};

/// Tronco mais inclinado que isto (componente vertical do "para cima" de partida): caído.
const CIMA_MIN: f32 = 0.5;
/// Centro de massa abaixo desta fração da altura de partida sobre o ponto mais baixo: caído.
const ALTURA_MIN: f32 = 0.55;

/// Cabeça abaixo desta fração da altura de partida sobre o ponto mais baixo: dobrado, conta como caído.
/// A bacia sozinha não basta: um corpo dobrado na cintura fica com ela no lugar.
const CABECA_MIN: f32 = 0.8;

/// Acompanha um corpo desde a pose de partida.
#[derive(Clone, Debug)]
pub struct Postura {
    /// Entidade.
    pub entidade: String,
    /// Centro de massa de partida, m.
    pub inicio: Vec3,
    /// Último centro de massa visto, m.
    pub centro: Vec3,
    /// Componente vertical do "para cima" do tronco (1 = como partiu).
    pub cima: f32,
    /// Altura do centro de massa sobre o ponto mais baixo do esqueleto, relativa à de partida.
    pub altura: f32,
    /// Altura da cabeça sobre o ponto mais baixo do esqueleto, relativa à de partida.
    pub cabeca: f32,
    /// Instante da primeira queda, s.
    pub caiu_em: Option<f64>,
    /// Quantas vezes passou de em pé a caído.
    pub quedas: u32,
    /// Caído agora.
    pub caido: bool,
    /// O corpo continua no nível ativo.
    pub ativo: bool,
    raiz: Quat,
    altura0: f32,
    cabeca0: f32,
}

/// Alturas do centro de massa e da cabeça sobre o ponto mais baixo do esqueleto, m.
fn alturas(i: &BodyInfo) -> (f32, f32) {
    let ys = || i.ossos.iter().map(|o| o.1.y);
    let baixo = ys().fold(f32::INFINITY, f32::min);
    let cabeca = (i.ossos.iter())
        .find(|o| matches!(o.0.as_str(), "head" | "skull" | "cabeca"))
        .map_or_else(|| ys().fold(f32::NEG_INFINITY, f32::max), |o| o.1.y);
    (i.centro_massa.y - baixo, cabeca - baixo)
}

impl Postura {
    /// Começa a acompanhar o corpo na pose em que está.
    pub fn nova(i: &BodyInfo) -> Self {
        let (altura0, cabeca0) = alturas(i);
        Self {
            entidade: i.entidade.clone(),
            inicio: i.centro_massa,
            centro: i.centro_massa,
            cima: 1.0,
            altura: 1.0,
            cabeca: 1.0,
            caiu_em: None,
            quedas: 0,
            caido: false,
            ativo: true,
            raiz: i.ossos.first().map_or(Quat::IDENTITY, |o| o.2),
            altura0: altura0.max(1e-3),
            cabeca0: cabeca0.max(1e-3),
        }
    }

    /// Lê o corpo de novo (chame algumas vezes por segundo simulado).
    pub fn olhar<G: SceneGame>(&mut self, w: &World<G>) {
        let Some(i) = w.body_info(&self.entidade) else {
            self.ativo = false;
            return;
        };
        self.ativo = i.ativo;
        if !i.ativo {
            return;
        }
        self.centro = i.centro_massa;
        let giro = i.ossos.first().map_or(Quat::IDENTITY, |o| o.2) * self.raiz.inverse();
        self.cima = (giro * Vec3::Y).y;
        let (altura, cabeca) = alturas(&i);
        self.altura = altura / self.altura0;
        self.cabeca = cabeca / self.cabeca0;
        let caido = !self.centro.is_finite()
            || self.cima < CIMA_MIN
            || self.altura < ALTURA_MIN
            || self.cabeca < CABECA_MIN;
        if caido && !self.caido {
            self.quedas += 1;
            self.caiu_em.get_or_insert(w.sim.time);
        }
        self.caido = caido;
    }

    /// Distância no plano horizontal desde a partida, m.
    pub fn andou(&self) -> f32 {
        let d = self.centro - self.inicio;
        Vec2::new(d.x, d.z).length()
    }
}

impl fmt::Display for Postura {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: andou {:.2} m, em ({:.2}, {:.2}, {:.2}), tronco {:.2}, altura {:.0}%, cabeça {:.0}%, {}",
            self.entidade,
            self.andou(),
            self.centro.x,
            self.centro.y,
            self.centro.z,
            self.cima,
            self.altura * 100.0,
            self.cabeca * 100.0,
            match (self.ativo, self.caido, self.caiu_em) {
                (false, ..) => "fora do nível ativo".to_string(),
                (_, true, Some(t)) => format!("CAÍDO (desde {t:.1} s, {} queda(s))", self.quedas),
                (_, _, Some(t)) => format!("em pé ({} queda(s), a 1ª aos {t:.1} s)", self.quedas),
                _ => "em pé".to_string(),
            }
        )
    }
}
