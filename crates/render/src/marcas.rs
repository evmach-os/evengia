//! Marcas em superfícies: bala, lasca, amassado, estilhaço, queimado, respingo, poça, pegada e pneu.
//!
//! Quem registra dá o ponto, a normal e o tipo; a marca fica presa à entidade (e ao nó dela mais perto,
//! então acompanha o braço de um personagem), desbota e some. O teto apaga as mais velhas aos poucos.
//! É só apresentação: não entra em snapshot nem em replay.

use crate::combate::guardadas::{Guardada, IMPACTOS, MANCHAS};
use crate::extract::Sangue;
use glam::{Mat4, Vec3};
use std::collections::VecDeque;
use world::quadro::{CorpoQuadro, InstanciaModelo, QuadroMundo, QuadroPar};

/// Tipo de uma marca.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TipoMarca {
    /// Buraco de bala em pedra, concreto, tijolo, terra.
    #[default]
    Bala,
    /// Madeira rasgada.
    Lasca,
    /// Cratera rasa em metal.
    Amassado,
    /// Vidro trincado em volta de um furo.
    Estilhaco,
    /// Fuligem de fogo ou explosão.
    Queimado,
    /// Respingo de sangue, lama ou tinta, alongado em [`Marca::direcao`].
    Respingo,
    /// Poça que cresce e seca.
    Poca,
    /// Sola de sapato, com a ponta em [`Marca::direcao`].
    Pegada,
    /// Trecho de borracha de pneu, ao longo de [`Marca::direcao`].
    Pneu,
    /// Cova em terra, areia ou neve, com torrões em volta.
    Cova,
}

impl TipoMarca {
    /// Marca de tiro no material atingido.
    pub fn de_impacto(material: &str) -> Self {
        let n = material.to_lowercase();
        let tem = |v: &[&str]| v.iter().any(|x| n.contains(x));
        if tem(&["madeira", "pinho", "carvalho", "tabua", "bambu", "tronco"]) {
            Self::Lasca
        } else if tem(&[
            "ferro", "aco", "aço", "metal", "aluminio", "cobre", "lataria",
        ]) {
            Self::Amassado
        } else if tem(&["vidro"]) {
            Self::Estilhaco
        } else if tem(&["terra", "areia", "solo", "grama", "neve", "cinza", "folha"]) {
            Self::Cova
        } else if tem(&["carne", "pele", "musculo"]) {
            Self::Respingo
        } else {
            Self::Bala
        }
    }

    /// (duração, s; secagem, s; crescimento, s; razão comprimento/largura)
    fn tempos(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Bala | Self::Lasca | Self::Amassado | Self::Estilhaco => (180.0, 0.0, 0.0, 1.0),
            Self::Cova => (120.0, 0.0, 0.0, 1.0),
            Self::Queimado => (180.0, 0.0, 0.25, 1.0),
            Self::Respingo => (120.0, 25.0, 0.06, 1.0),
            Self::Poca => (75.0, 60.0, 7.0, 1.0),
            Self::Pegada => (60.0, 30.0, 0.0, 2.6),
            Self::Pneu => (90.0, 0.0, 0.0, 1.0),
        }
    }

    /// Só o sangue usa estes dois.
    fn sangue(self) -> bool {
        matches!(self, Self::Respingo | Self::Poca)
    }

    fn do_codigo(c: u8) -> Option<Self> {
        const TODOS: [TipoMarca; 10] = [
            TipoMarca::Bala,
            TipoMarca::Lasca,
            TipoMarca::Amassado,
            TipoMarca::Estilhaco,
            TipoMarca::Queimado,
            TipoMarca::Respingo,
            TipoMarca::Poca,
            TipoMarca::Pegada,
            TipoMarca::Pneu,
            TipoMarca::Cova,
        ];
        TODOS.into_iter().find(|t| t.code() as u8 == c)
    }

    pub(crate) fn code(self) -> f32 {
        match self {
            Self::Bala => 0.0,
            Self::Lasca => 1.0,
            Self::Amassado => 2.0,
            Self::Estilhaco => 3.0,
            Self::Queimado => 4.0,
            Self::Respingo => 5.0,
            Self::Poca => 6.0,
            Self::Pegada => 7.0,
            Self::Pneu => 8.0,
            Self::Cova => 9.0,
        }
    }
}

/// Pedido de marca.
#[derive(Clone, Debug, PartialEq)]
pub struct Marca {
    /// Tipo.
    pub tipo: TipoMarca,
    /// Ponto na superfície, no mundo, m.
    pub ponto: Vec3,
    /// Normal da superfície, para fora.
    pub normal: Vec3,
    /// Rumo do desenho (golpe, passo, carro). Zero = giro sorteado.
    pub direcao: Vec3,
    /// Raio (metade da largura), m.
    pub raio: f32,
    /// Cor linear do material exposto, do sangue, da lama ou da borracha.
    pub cor: Vec3,
    /// Entidade em que fica presa (vazio = mundo).
    pub presa: String,
    /// Comprimento no rumo do desenho, m (0 = o do tipo).
    pub comprimento: f32,
    /// Até onde ela alcança para dentro e para fora do ponto, m (0 = pelo raio). Num personagem o ponto é o
    /// da cápsula, e a pele fica alguns centímetros atrás.
    pub fundo: f32,
    /// Força, 0..1.
    pub forca: f32,
}

impl Default for Marca {
    fn default() -> Self {
        Self {
            tipo: TipoMarca::default(),
            ponto: Vec3::ZERO,
            normal: Vec3::Y,
            direcao: Vec3::ZERO,
            raio: 0.05,
            cor: Vec3::splat(0.4),
            presa: String::new(),
            comprimento: 0.0,
            fundo: 0.0,
            forca: 1.0,
        }
    }
}

/// Marca viva.
#[derive(Clone, Debug)]
struct Viva {
    m: Marca,
    nasceu: f64,
    semente: f32,
    /// Lugar no referencial de quem a segura; `None` até o primeiro quadro.
    local: Option<Local>,
    /// Começou a sair por causa do teto.
    saindo: Option<f64>,
    /// Veio de um save e está no mundo: só fica se ainda houver superfície ali.
    conferir: bool,
}

#[derive(Clone, Copy, Debug)]
struct Local {
    /// Nó do modelo (`None` = a entidade).
    no: Option<u32>,
    m: Mat4,
}

/// Marca pronta para desenhar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarcaCena {
    /// Da caixa unitária (z para fora) para o mundo.
    pub m: Mat4,
    /// Cor linear.
    pub cor: Vec3,
    /// Tipo.
    pub tipo: TipoMarca,
    /// Força, 0..1 (desbotamento).
    pub forca: f32,
    /// Idade, s.
    pub idade: f32,
    /// Sorteio fixo, 0..1.
    pub semente: f32,
    /// Quanto secou, 0..1.
    pub seco: f32,
}

/// Teto padrão de marcas ao mesmo tempo.
pub const TETO: usize = 400;

/// Teto das marcas de rodas e de pés, à parte: um carro andando não apaga os tiros.
pub const TETO_RASTROS: usize = 240;

/// Uma marca que sai por causa do teto leva este tempo, s.
const SAIDA: f64 = 0.6;

/// Marcas vivas.
#[derive(Clone, Debug)]
pub struct Marcas {
    vivas: VecDeque<Viva>,
    teto: usize,
}

impl Default for Marcas {
    fn default() -> Self {
        Self {
            vivas: VecDeque::new(),
            teto: TETO,
        }
    }
}

impl Marcas {
    /// Muda o teto (0 = nenhuma marca).
    pub fn set_teto(&mut self, teto: usize) {
        self.teto = teto;
    }

    /// Marcas vivas.
    pub fn len(&self) -> usize {
        self.vivas.len()
    }

    /// Nenhuma marca.
    pub fn is_empty(&self) -> bool {
        self.vivas.is_empty()
    }

    /// Apaga todas (troca de fase).
    pub fn limpar(&mut self) {
        self.vivas.clear();
    }

    /// Registra uma marca no instante `agora` (tempo simulado, s).
    pub fn registrar(&mut self, m: Marca, agora: f64) {
        let bom = m.ponto.is_finite()
            && m.normal.is_finite()
            && m.normal.length_squared() > 1e-6
            && m.raio.is_finite()
            && m.raio > 0.0;
        if self.teto == 0 || !bom {
            return;
        }
        self.vivas.push_back(Viva {
            nasceu: agora,
            semente: semente_do_lugar(m.ponto),
            m,
            local: None,
            saindo: None,
            conferir: false,
        });
    }

    /// As mais novas, para o save. Rastro de roda e de pé não vai.
    pub(crate) fn guardar(&self, agora: f64) -> Vec<Guardada> {
        let (mut impactos, mut manchas) = (IMPACTOS, MANCHAS);
        let mut out: Vec<Guardada> = Vec::new();
        for v in self.vivas.iter().rev().filter(|v| v.saindo.is_none()) {
            let Some(l) = v.local else {
                continue;
            };
            let vagas = match v.m.tipo {
                TipoMarca::Pegada | TipoMarca::Pneu => continue,
                t if t.sangue() => &mut manchas,
                _ => &mut impactos,
            };
            if *vagas == 0 {
                continue;
            }
            *vagas -= 1;
            out.push(Guardada {
                tipo: v.m.tipo.code() as u8,
                idade: (agora - v.nasceu).max(0.0) as f32,
                semente: v.semente,
                raio: v.m.raio,
                comprimento: v.m.comprimento,
                fundo: v.m.fundo,
                forca: v.m.forca,
                cor: v.m.cor,
                lugar: l.m,
                no: l.no,
                presa: v.m.presa.clone(),
            });
        }
        // da mais velha para a mais nova, como na lista viva
        out.reverse();
        out
    }

    /// Troca as marcas pelas de um save.
    pub(crate) fn restaurar(&mut self, guardadas: Vec<Guardada>, agora: f64) {
        self.vivas.clear();
        for g in guardadas {
            let Some(tipo) = TipoMarca::do_codigo(g.tipo) else {
                continue;
            };
            let m = Marca {
                tipo,
                ponto: g.lugar.w_axis.truncate(),
                normal: g.lugar.z_axis.truncate(),
                direcao: Vec3::ZERO,
                raio: g.raio,
                cor: g.cor,
                presa: g.presa,
                comprimento: g.comprimento,
                fundo: g.fundo,
                forca: g.forca,
            };
            self.vivas.push_back(Viva {
                conferir: m.presa.is_empty(),
                m,
                nasceu: agora - f64::from(g.idade),
                semente: g.semente,
                local: Some(Local {
                    no: g.no,
                    m: g.lugar,
                }),
                saindo: None,
            });
        }
    }

    /// O mundo voltou ao que era em `ate`: some o que foi marcado depois.
    pub(crate) fn voltar(&mut self, ate: f64) {
        self.vivas.retain(|v| v.nasceu <= ate);
    }

    /// Falta conferir marca que veio de um save.
    pub(crate) fn a_conferir(&self) -> bool {
        self.vivas.iter().any(|v| v.conferir)
    }

    /// Tira as recarregadas que ficaram sem superfície: a parede saiu dali.
    pub(crate) fn conferir(&mut self, ha_superficie: impl Fn(Vec3, Vec3) -> bool) {
        self.vivas.retain_mut(|v| {
            !std::mem::take(&mut v.conferir) || ha_superficie(v.m.ponto, v.m.normal)
        });
    }

    /// Prende as novas, envelhece, apaga as vencidas e devolve as que se desenham.
    ///
    /// O sangue que a escolha do jogador não deixa ver continua guardado: volta se ele mudar de ideia.
    pub(crate) fn quadro(
        &mut self,
        par: &QuadroPar,
        alpha: f32,
        sangue: Sangue,
        out: &mut Vec<MarcaCena>,
    ) {
        let q = &*par.atual;
        let agora = q.tempo_s;
        // o tempo voltou (outro mundo na tela). A folga é a do relógio da tela
        self.vivas.retain(|v| v.nasceu <= agora + 0.25);
        for (rastro, teto) in [(false, self.teto), (true, self.teto.min(TETO_RASTROS))] {
            let deste = |v: &Viva| {
                v.saindo.is_none()
                    && rastro == matches!(v.m.tipo, TipoMarca::Pegada | TipoMarca::Pneu)
            };
            let excesso = self
                .vivas
                .iter()
                .filter(|v| deste(v))
                .count()
                .saturating_sub(teto);
            for v in self.vivas.iter_mut().filter(|v| deste(v)).take(excesso) {
                v.saindo = Some(agora);
            }
        }
        out.clear();
        self.vivas.retain_mut(|v| {
            let (dura, seca, cresce, longo) = v.m.tipo.tempos();
            let idade = (agora - v.nasceu).max(0.0) as f32;
            let saida = v
                .saindo
                .map_or(1.0, |t| 1.0 - ((agora - t) / SAIDA).clamp(0.0, 1.0) as f32);
            let forca = ((dura - idade) / (dura * 0.25)).clamp(0.0, 1.0)
                * saida
                * v.m.forca.clamp(0.0, 1.0);
            if forca <= 0.0 {
                return false;
            }
            let suporte = |no: Option<u32>, a: f32| suporte(par, &v.m.presa, no, a);
            if v.local.is_none() {
                let Some((no, m)) = prender(par, v) else {
                    // a entidade ainda não está no quadro, ou já saiu
                    return idade < 1.0;
                };
                v.local = Some(Local { no, m });
            }
            let Some(l) = v.local else {
                return false;
            };
            let Some(base) = suporte(l.no, alpha) else {
                return false;
            };
            let tam = if cresce > 0.0 {
                // depressa no começo, cada vez mais devagar
                let t = (idade / cresce).clamp(0.0, 1.0);
                0.25 + 0.75 * (1.0 - (1.0 - t) * (1.0 - t))
            } else {
                1.0
            };
            let no_corpo = v.m.fundo > 0.0;
            let aparece = match sangue {
                Sangue::Desligado => !v.m.tipo.sangue(),
                Sangue::Reduzido => !v.m.tipo.sangue() || no_corpo,
                Sangue::Normal => true,
            };
            if !aparece {
                return true;
            }
            let r = v.m.raio * 2.0 * tam;
            let longo = if v.m.comprimento > 0.0 {
                v.m.comprimento / (v.m.raio * 2.0)
            } else {
                longo
            };
            // funda o bastante para curvas e degraus pequenos
            let fundo = if v.m.fundo > 0.0 {
                v.m.fundo * 2.0
            } else {
                (v.m.raio * 0.8).clamp(0.03, 0.25)
            };
            out.push(MarcaCena {
                m: base * l.m * Mat4::from_scale(Vec3::new(r, r * longo, fundo)),
                cor: v.m.cor,
                tipo: v.m.tipo,
                forca,
                idade,
                semente: v.semente,
                seco: if seca > 0.0 {
                    (idade / seca).clamp(0.0, 1.0)
                } else {
                    1.0
                },
            });
            true
        });
    }
}

/// Sorteio de uma marca, 0..1, pelo lugar do impacto ao milímetro: o mesmo tiro dá sempre o mesmo desenho, e
/// dois vizinhos saem diferentes.
pub(crate) fn semente_do_lugar(p: Vec3) -> f32 {
    let h = p.to_array().iter().fold(0x811c_9dc5u32, |h, x| {
        let mm = (f64::from(*x) * 1000.0).round() as i64 as u32;
        let h = (h ^ mm).wrapping_mul(0x9e37_79b9);
        h ^ (h >> 15)
    });
    (h.wrapping_mul(0x85eb_ca6b) >> 8) as f32 / (1u32 << 24) as f32
}

fn modelo_de<'a>(q: &'a QuadroMundo, id: &str) -> Option<&'a InstanciaModelo> {
    let i = q.entidades.indice(id)?;
    q.modelos.iter().find(|m| m.entidade == i)
}

/// Corpo vestido por um modelo: nele a marca prende no osso, e não na entidade.
fn corpo_vestido<'a>(q: &'a QuadroMundo, id: &str) -> Option<&'a CorpoQuadro> {
    let e = q.entidades.lista.get(q.entidades.indice(id)? as usize)?;
    e.articulado.as_deref().filter(|c| c.aparencia.is_some())
}

/// Referencial de quem segura a marca.
fn suporte(par: &QuadroPar, id: &str, no: Option<u32>, alpha: f32) -> Option<Mat4> {
    if id.is_empty() {
        return Some(Mat4::IDENTITY);
    }
    let q = &*par.atual;
    let i = q.entidades.indice(id)?;
    if let (Some(osso), Some(c)) = (no, corpo_vestido(q, id)) {
        let inst = &c.instancia;
        inst.bones.get(osso as usize)?;
        let f = inst.bone_frame_with(osso as usize, |p| par.particula(p, alpha));
        return Some(Mat4::from_rotation_translation(f.rotation, f.centroid));
    }
    let base = par.pose(i, alpha)?.matrix();
    let Some(no) = no else {
        return Some(base);
    };
    let no_de = |q: &QuadroMundo| -> Option<Mat4> {
        let m = modelo_de(q, id)?;
        m.nos.de(&q.matrizes).get(no as usize).copied()
    };
    let agora = no_de(q)?;
    // entre os passos como o modelo, senão a marca escorregaria no braço
    let local = match no_de(&par.anterior) {
        Some(antes) if alpha != 1.0 && par.interpolavel() => {
            crate::extract::misturar_no(antes, agora, alpha)
        }
        _ => agora,
    };
    Some(base * local)
}

/// Escolhe o nó mais perto e guarda a marca no referencial dele.
fn prender(par: &QuadroPar, v: &Viva) -> Option<(Option<u32>, Mat4)> {
    let n = v.m.normal.normalize();
    let giro = v.semente * std::f32::consts::TAU;
    let base = if n.y.abs() > 0.9 { Vec3::Z } else { Vec3::Y };
    let solto = {
        let x = base.cross(n).normalize();
        x * giro.cos() + n.cross(x) * giro.sin()
    };
    let rumo = (v.m.direcao - n * n.dot(v.m.direcao)).normalize_or(solto);
    // respingo corre no x da caixa; pegada e pneu, no y
    let (x, y) = if matches!(v.m.tipo, TipoMarca::Pegada | TipoMarca::Pneu) {
        (rumo.cross(n), rumo)
    } else {
        (rumo, n.cross(rumo))
    };
    let mundo = Mat4::from_cols(
        x.extend(0.0),
        y.extend(0.0),
        n.extend(0.0),
        v.m.ponto.extend(1.0),
    );
    if v.m.presa.is_empty() {
        return Some((None, mundo));
    }
    let q = &*par.atual;
    if let Some(c) = corpo_vestido(q, &v.m.presa) {
        // o osso da partícula mais perto do ferimento
        let osso = (c.instancia.bones.iter().enumerate())
            .flat_map(|(k, b)| b.particles.iter().map(move |&p| (k as u32, p)))
            .map(|(k, p)| (k, par.particula(p, 1.0).distance_squared(v.m.ponto)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?
            .0;
        let s = suporte(par, &v.m.presa, Some(osso), 1.0)?;
        return Some((Some(osso), s.inverse() * mundo));
    }
    let corpo = suporte(par, &v.m.presa, None, 1.0)?;
    let no = modelo_de(q, &v.m.presa).and_then(|m| {
        let nos = m.nos.de(&q.matrizes);
        nos.iter()
            .enumerate()
            .map(|(k, x)| {
                let p = (corpo * *x).w_axis.truncate();
                (k as u32, p.distance_squared(v.m.ponto))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|x| x.0)
    });
    let s = suporte(par, &v.m.presa, no, 1.0)?;
    Some((no, s.inverse() * mundo))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn par(t: f64) -> QuadroPar {
        let q = QuadroMundo {
            tempo_s: t,
            ..QuadroMundo::default()
        };
        QuadroPar {
            atual: std::sync::Arc::new(q),
            ..QuadroPar::default()
        }
    }

    fn marca(tipo: TipoMarca) -> Marca {
        Marca {
            tipo,
            ponto: Vec3::new(1.0, 0.0, 2.0),
            normal: Vec3::Y,
            direcao: Vec3::X,
            raio: 0.1,
            cor: Vec3::splat(0.3),
            ..Marca::default()
        }
    }

    #[test]
    fn desbota_seca_e_some() {
        let mut m = Marcas::default();
        m.registrar(marca(TipoMarca::Poca), 0.0);
        let mut out = Vec::new();
        let mut em = |m: &mut Marcas, t: f64| {
            m.quadro(&par(t), 1.0, Sangue::Normal, &mut out);
            out.first().copied()
        };
        let nova = em(&mut m, 0.1).expect("viva");
        let cheia = em(&mut m, 20.0).expect("viva");
        assert!(cheia.m.x_axis.length() > 2.0 * nova.m.x_axis.length());
        assert!(cheia.seco > 0.3 && cheia.forca == 1.0);
        assert!(em(&mut m, 70.0).expect("viva").forca < 0.5);
        assert!(em(&mut m, 80.0).is_none() && m.is_empty());
    }

    #[test]
    fn teto_apaga_as_mais_velhas_aos_poucos() {
        let mut m = Marcas::default();
        m.set_teto(3);
        for k in 0..5 {
            m.registrar(marca(TipoMarca::Bala), f64::from(k) * 0.01);
        }
        let mut out = Vec::new();
        m.quadro(&par(1.0), 1.0, Sangue::Normal, &mut out);
        assert_eq!(out.len(), 5);
        m.quadro(&par(1.3), 1.0, Sangue::Normal, &mut out);
        assert_eq!(out.iter().filter(|x| x.forca < 0.9).count(), 2);
        m.quadro(&par(2.0), 1.0, Sangue::Normal, &mut out);
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn caixa_olha_para_fora_e_segue_o_rumo() {
        let mut m = Marcas::default();
        m.registrar(marca(TipoMarca::Pneu), 0.0);
        let mut out = Vec::new();
        m.quadro(&par(0.0), 1.0, Sangue::Normal, &mut out);
        let c = out[0].m;
        assert!(c.z_axis.truncate().normalize().dot(Vec3::Y) > 0.999);
        assert!(c.y_axis.truncate().normalize().dot(Vec3::X) > 0.999);
        assert!(c.determinant() > 0.0);
        assert_eq!(TipoMarca::de_impacto("carvalho"), TipoMarca::Lasca);
        assert_eq!(TipoMarca::de_impacto("concreto"), TipoMarca::Bala);
    }

    #[test]
    fn rastro_nao_apaga_tiro() {
        let par = QuadroPar::default();
        let mut m = Marcas::default();
        m.registrar(marca(TipoMarca::Bala), 0.0);
        for _ in 0..TETO_RASTROS * 2 {
            m.registrar(marca(TipoMarca::Pneu), 0.0);
        }
        let mut out = Vec::new();
        m.quadro(&par, 1.0, Sangue::Normal, &mut out);
        let saindo = m.vivas.iter().filter(|v| v.saindo.is_some());
        assert_eq!(saindo.clone().count(), TETO_RASTROS);
        assert!(saindo.clone().all(|v| v.m.tipo == TipoMarca::Pneu));
    }

    #[test]
    fn marcas_vizinhas_saem_diferentes_e_a_mesma_sai_igual() {
        let p = Vec3::new(1.2, 1.5, -7.0);
        assert_eq!(semente_do_lugar(p), semente_do_lugar(p));
        let mut vistas: Vec<f32> = (0..64)
            .map(|i| semente_do_lugar(p + Vec3::X * 0.02 * i as f32))
            .collect();
        assert!(vistas.iter().all(|s| (0.0..1.0).contains(s)));
        vistas.sort_by(f32::total_cmp);
        assert!(vistas.windows(2).all(|v| v[1] - v[0] > 1e-5));
        // e se espalham: não caem todas no mesmo canto
        assert!(vistas[0] < 0.15 && vistas[63] > 0.85);
    }

    #[test]
    fn save_devolve_as_mais_novas_com_a_idade_que_tinham() {
        let par = QuadroPar::default();
        let (mut m, mut out) = (Marcas::default(), Vec::new());
        for i in 0..IMPACTOS + 40 {
            let mut x = marca(TipoMarca::Bala);
            x.ponto.x = i as f32;
            m.registrar(x, -5.0);
        }
        for _ in 0..MANCHAS + 10 {
            m.registrar(marca(TipoMarca::Respingo), -2.0);
        }
        m.registrar(marca(TipoMarca::Pneu), 0.0);
        m.quadro(&par, 1.0, Sangue::Normal, &mut out);
        let g = m.guardar(0.0);
        assert_eq!(g.len(), IMPACTOS + MANCHAS, "sem o rastro do pneu");
        assert_eq!(g[0].lugar.w_axis.x, 40.0, "as mais velhas ficam de fora");
        let mut volta = Marcas::default();
        volta.restaurar(g.clone(), 100.0);
        assert_eq!(volta.guardar(100.0), g);
    }

    #[test]
    fn sangue_do_save_obedece_a_escolha_de_agora() {
        let par = QuadroPar::default();
        let mut m = Marcas::default();
        m.registrar(marca(TipoMarca::Bala), 0.0);
        m.registrar(marca(TipoMarca::Respingo), 0.0);
        m.registrar(marca(TipoMarca::Poca), 0.0);
        let mut corpo = marca(TipoMarca::Respingo);
        corpo.fundo = 0.26;
        m.registrar(corpo, 0.0);
        let mut quantas = |s| {
            let mut out = Vec::new();
            m.quadro(&par, 1.0, s, &mut out);
            out.len()
        };
        assert_eq!(quantas(Sangue::Desligado), 1);
        assert_eq!(quantas(Sangue::Reduzido), 2);
        assert_eq!(quantas(Sangue::Normal), 4, "nada se perdeu ao esconder");
    }

    #[test]
    fn marca_sem_parede_ou_sem_dono_nao_volta() {
        let par = QuadroPar::default();
        let (mut m, mut out) = (Marcas::default(), Vec::new());
        for x in [1.0, 9.0] {
            let mut y = marca(TipoMarca::Bala);
            y.ponto.x = x;
            m.registrar(y, 0.0);
        }
        m.quadro(&par, 1.0, Sangue::Normal, &mut out);
        let mut g = m.guardar(0.0);
        // esta estava presa a uma caixa que não existe mais
        g.push(Guardada {
            presa: "caixa".into(),
            ..g[0].clone()
        });
        let mut volta = Marcas::default();
        volta.restaurar(g, 0.0);
        assert!(volta.a_conferir());
        volta.conferir(|p, _| p.x < 5.0);
        assert!(!volta.a_conferir());
        volta.quadro(&par, 1.0, Sangue::Normal, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(volta.len(), 1);
    }
}
