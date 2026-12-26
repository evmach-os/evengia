//! Rastros: a roda ou o pé sujo marca o chão por onde passa. Aqui só sai o evento `superficie.rastro`; quem
//! desenha e apaga a marca é o tradutor de eventos do render.
//!
//! Origem: quem deixou. Alvo: a entidade que se move em que a marca fica; vazio no cenário. Dados: `tipo`
//! (`pneu`, `pegada`), `pos` (meio do trecho), `normal`, `direcao` (do começo para o fim), `raio` (metade da
//! largura, m), `comprimento` (m), `canal`, `forca` (0..1), `parte` e, no canal `extra`, `cor` (sRGB).

use super::super::Estado;
use super::{Canal, Grupo, MapaSuperficie, Superficie};
use crate::world::WorldEvent;
use glam::Vec3;
use rigid::CorpoId;
use serde::{Deserialize, Serialize};

/// Menor e maior trecho de pneu, m: devagar a curva sai lisa, depressa não chovem eventos.
const TRECHO: (f32, f32) = (0.5, 2.0);
/// Trecho mais curto que isto não se vê, m.
const MINIMO: f32 = 0.15;
/// Curva que corta o trecho antes (cosseno de 8 graus).
const CURVA: f32 = 0.990_268;
/// Sujeira a partir da qual marca, 0..1.
pub(super) const MARCA: f32 = 0.08;
/// Sola: metade da largura, comprimento e afastamento do meio do corpo, m.
const SOLA: (f32, f32, f32) = (0.055, 0.28, 0.1);

/// Trecho de pneu em andamento.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(in super::super) struct Trecho {
    inicio: Vec3,
    rumo: Vec3,
    fim: Vec3,
    canal: Canal,
    forca: f32,
}

/// O que se lembra de um passo para o outro.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(in super::super) struct Rastro {
    rodas: Vec<Option<Trecho>>,
    /// Metros desde a última pegada, e qual pé vem agora.
    andou: f32,
    direito: bool,
}

/// Uma roda no chão.
pub(super) struct NoChao<'a> {
    pub(super) indice: usize,
    pub(super) nome: &'a str,
    pub(super) grupo: Grupo,
    pub(super) contato: Vec3,
    pub(super) normal: Vec3,
    pub(super) raio: f32,
    /// O próprio chão é a sujeira: não há rastro a deixar nele.
    pub(super) na_sujeira: bool,
}

/// Do que mais marca ao que menos marca: lama cobre o resto.
pub(super) const ORDEM: [Canal; 6] = [
    Canal::Lama,
    Canal::Extra,
    Canal::Neve,
    Canal::Fuligem,
    Canal::Molhado,
    Canal::Poeira,
];

/// Canal que mais marca e quanto.
fn do_grupo(s: &Superficie, mapa: &MapaSuperficie, g: Grupo) -> Option<(Canal, f32)> {
    ORDEM
        .into_iter()
        .map(|c| (c, s.media_do_grupo(mapa, g, c)))
        .find(|(_, x)| *x > MARCA)
}

fn evento(id: &str, tipo: &str, alvo: &str, canal: Canal, forca: f32, cor: [u8; 3]) -> WorldEvent {
    let mut ev = WorldEvent::new("superficie.rastro", id, alvo)
        .with("tipo", tipo)
        .with("canal", canal.nome())
        .with("forca", forca.clamp(0.0, 1.0));
    if canal == Canal::Extra {
        ev = ev.with("cor", Vec3::from_array(cor.map(|x| f32::from(x) / 255.0)));
    }
    ev
}

/// Entidade em que a marca fica, se ela se move.
pub(super) fn alvo(est: &Estado, c: Option<CorpoId>) -> String {
    c.and_then(|c| est.donos.get(&c))
        .filter(|id| est.entes.get(*id).is_some_and(super::super::Ente::movel))
        .cloned()
        .unwrap_or_default()
}

impl Rastro {
    /// Rodas de um veículo a `rapidez` m/s. `alvos` acompanha `rodas`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pneus(
        &mut self,
        id: &str,
        s: &Superficie,
        mapa: &MapaSuperficie,
        rodas: &[NoChao<'_>],
        alvos: &[String],
        rapidez: f32,
        sair: &mut Vec<WorldEvent>,
    ) {
        let n = rodas.iter().map(|r| r.indice + 1).max().unwrap_or(0);
        self.rodas.resize(n.max(self.rodas.len()), None);
        for (r, alvo) in rodas.iter().zip(alvos) {
            let marca = do_grupo(s, mapa, r.grupo).filter(|_| !r.na_sujeira);
            let vaga = &mut self.rodas[r.indice];
            if let Some(t) = vaga {
                let passo = r.contato - t.fim;
                let ate = r.contato - t.inicio;
                let salto = passo.length() > rapidez.max(1.0) * 0.5;
                let virou = t.rumo != Vec3::ZERO
                    && passo.length() > 0.02
                    && passo.normalize_or_zero().dot(t.rumo) < CURVA;
                let cheio = ate.length() >= (rapidez * 0.1).clamp(TRECHO.0, TRECHO.1);
                let mudou = marca.is_none_or(|(c, _)| c != t.canal);
                if !salto && !mudou && !virou {
                    t.fim = r.contato;
                }
                if t.rumo == Vec3::ZERO && passo.length() > 0.02 {
                    t.rumo = passo.normalize_or_zero();
                }
                if salto || virou || cheio || mudou {
                    let v = t.fim - t.inicio;
                    if v.length() >= MINIMO {
                        let cor = cor_do_grupo(s, mapa, r.grupo);
                        sair.push(
                            evento(id, "pneu", alvo, t.canal, t.forca, cor)
                                .with("pos", (t.inicio + t.fim) * 0.5)
                                .with("normal", r.normal)
                                .with("direcao", v.normalize_or_zero())
                                .with("raio", r.raio * 0.33)
                                .with("comprimento", v.length())
                                .with("parte", r.nome),
                        );
                    }
                    let de = if salto { r.contato } else { t.fim };
                    *vaga = marca.map(|(canal, forca)| Trecho {
                        inicio: de,
                        rumo: Vec3::ZERO,
                        fim: r.contato,
                        canal,
                        forca,
                    });
                }
            } else {
                *vaga = marca.map(|(canal, forca)| Trecho {
                    inicio: r.contato,
                    rumo: Vec3::ZERO,
                    fim: r.contato,
                    canal,
                    forca,
                });
            }
        }
        // roda no ar recomeça onde pousar
        for (k, v) in self.rodas.iter_mut().enumerate() {
            if !rodas.iter().any(|r| r.indice == k) {
                *v = None;
            }
        }
    }

    /// Um passo de quem anda: `sola` é o canal e a força do que há na sola.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pegada(
        &mut self,
        id: &str,
        alvo: &str,
        pes: Vec3,
        normal: Vec3,
        velocidade: Vec3,
        andou: f32,
        sola: Option<(Canal, f32, [u8; 3])>,
        sair: &mut Vec<WorldEvent>,
    ) {
        let rumo = Vec3::new(velocidade.x, 0.0, velocidade.z);
        self.andou += andou;
        let passada = if rumo.length() > 3.0 { 1.1 } else { 0.7 };
        if self.andou < passada {
            return;
        }
        self.andou = 0.0;
        self.direito = !self.direito;
        let (Some((canal, forca, cor)), Some(d)) = (sola, rumo.try_normalize()) else {
            return;
        };
        let lado = d.cross(Vec3::Y) * if self.direito { SOLA.2 } else { -SOLA.2 };
        sair.push(
            evento(id, "pegada", alvo, canal, forca, cor)
                .with("pos", pes + lado)
                .with("normal", normal)
                .with("direcao", d)
                .with("raio", SOLA.0)
                .with("comprimento", SOLA.1)
                .with("parte", if self.direito { "direito" } else { "esquerdo" }),
        );
    }
}

fn cor_do_grupo(s: &Superficie, mapa: &MapaSuperficie, g: Grupo) -> [u8; 3] {
    let (a, b) = mapa.faixa(g);
    s.celulas
        .get(a..b)
        .and_then(|v| v.iter().max_by_key(|c| c.canais[Canal::Extra as usize]))
        .map_or([0; 3], |c| c.cor)
}
