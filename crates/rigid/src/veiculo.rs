//! Veículo: chassi dinâmico e rodas por raios. Em 3D a frente é -Z; em 2D, +X.

use crate::mundo::MundoRigido;
use crate::tipos::*;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Fração da velocidade lateral corrigida por passo: com quatro rodas nas pontas, passa disso e a
/// guinada oscila.
const CORRECAO: f32 = 0.4;
/// Quanto o ponto de aplicação do atrito sobe em direção ao centro de massa (menos tombo).
const ANTIRROLAGEM: f32 = 0.7;
/// Tempo tombado, com o acelerador pressionado, até desvirar sozinho, s.
const DESVIRAR_S: f32 = 2.0;

/// Roda.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamsRoda {
    /// Fixação da suspensão no espaço do chassi.
    pub posicao: Vec3,
    /// Raio, m.
    pub raio: f32,
    /// Recebe a direção.
    pub direcao: bool,
    /// Recebe o motor.
    pub tracao: bool,
    /// Multiplica [`ParamsVeiculo::aderencia`] nesta roda: pneu enlameado, piso molhado. 1 = normal.
    pub aderencia: f32,
}

/// Regras do veículo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamsVeiculo {
    /// Rodas.
    pub rodas: Vec<ParamsRoda>,
    /// Força do motor, N (total).
    pub forca_motor: f32,
    /// Força de freio, N (total).
    pub forca_freio: f32,
    /// Ângulo máximo da direção, rad.
    pub angulo_max: f32,
    /// Velocidade máxima, m/s.
    pub velocidade_max: f32,
    /// Curso da suspensão, m.
    pub suspensao: f32,
    /// Rigidez por roda, 1/s² (força = rigidez × massa × compressão).
    pub rigidez: f32,
    /// Amortecimento, fração do crítico.
    pub amortecimento: f32,
    /// Aderência dos pneus.
    pub aderencia: f32,
}

/// Comandos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EntradaVeiculo {
    /// Acelerador, -1..1 (negativo = ré, ou freio se ainda anda para a frente).
    pub acelerar: f32,
    /// Direção, -1..1 (positivo = direita).
    pub virar: f32,
    /// Freio, 0..1.
    pub frear: f32,
}

/// Estado de uma roda, para desenho e som.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstadoRoda {
    /// Comprimento atual da suspensão, m.
    pub comprimento: f32,
    /// Giro acumulado, rad (0..2π).
    pub giro: f32,
    /// Ângulo da direção, rad (positivo = direita).
    pub direcao: f32,
    /// Toca o chão.
    pub no_chao: bool,
    /// O pneu passou do limite de aderência.
    pub derrapando: bool,
    /// Ponto de contato.
    pub contato: Vec3,
    /// Normal do chão no último contato.
    pub normal: Vec3,
    /// Corpo tocado.
    pub apoio: Option<CorpoId>,
}

/// Veículo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Veiculo {
    /// Chassi (corpo dinâmico).
    pub corpo: CorpoId,
    /// Rodas.
    pub rodas: Vec<EstadoRoda>,
    /// Velocidade para a frente, m/s.
    pub velocidade: f32,
    direcao: f32,
    virado_s: f32,
}

impl Veiculo {
    /// Um veículo lido de um estado salvo antigo, sem as rodas.
    pub fn restaurado(corpo: CorpoId, velocidade: f32, direcao: f32, virado_s: f32) -> Self {
        Self {
            corpo,
            rodas: Vec::new(),
            velocidade,
            direcao,
            virado_s,
        }
    }

    /// Veículo sobre um chassi já criado.
    pub fn novo(corpo: CorpoId, p: &ParamsVeiculo) -> Self {
        Self {
            corpo,
            rodas: vec![
                EstadoRoda {
                    comprimento: p.suspensao,
                    giro: 0.0,
                    direcao: 0.0,
                    no_chao: false,
                    derrapando: false,
                    contato: Vec3::ZERO,
                    normal: Vec3::Y,
                    apoio: None,
                };
                p.rodas.len()
            ],
            velocidade: 0.0,
            direcao: 0.0,
            virado_s: 0.0,
        }
    }

    /// Está tombado.
    pub fn virado(&self) -> bool {
        self.virado_s > 0.0
    }

    /// Põe o veículo em pé no lugar, mantendo o rumo.
    pub fn desvirar(&mut self, m: &mut MundoRigido) -> Resultado<()> {
        let e = m
            .estado(self.corpo)
            .ok_or(ErroRigido::CorpoInexistente(self.corpo))?;
        let rotacao = if m.dimensao() == Dimensao::D2 {
            Quat::IDENTITY
        } else {
            let f = e.rotacao * Vec3::NEG_Z;
            // de bico para baixo ou para cima, o rumo está no teto do carro
            let f = if f.x.hypot(f.z) > 0.1 {
                f
            } else {
                e.rotacao * Vec3::Y * -f.y.signum()
            };
            // giro só em Y: um arco entre direções opostas poderia passar por cima do carro
            Quat::from_rotation_y((-f.x).atan2(-f.z))
        };
        // sobe o bastante para o chassi não nascer dentro do chão
        let altura = m.limites(self.corpo).map_or(1.0, |b| {
            let s = b.size();
            (s.x.max(s.y).max(s.z) * 0.5).clamp(0.3, 3.0)
        });
        m.teleportar(self.corpo, e.posicao + Vec3::Y * altura, rotacao)?;
        m.definir_velocidade(self.corpo, Vec3::ZERO, Vec3::ZERO)?;
        self.virado_s = 0.0;
        Ok(())
    }

    /// Aplica as forças de um passo de `dt` segundos (antes do [`MundoRigido::passo`]). `true` se
    /// desvirou sozinho.
    pub fn atualizar(
        &mut self,
        m: &mut MundoRigido,
        p: &ParamsVeiculo,
        e: &EntradaVeiculo,
        dt: f32,
    ) -> Resultado<bool> {
        let s = m
            .estado(self.corpo)
            .ok_or(ErroRigido::CorpoInexistente(self.corpo))?;
        if dt <= 0.0 || p.rodas.is_empty() || p.rodas.len() != self.rodas.len() {
            return Ok(false);
        }
        let acelerar = e.acelerar.clamp(-1.0, 1.0);
        let parado = acelerar.abs() < 0.01 && e.virar.abs() < 0.01;
        if s.dormindo {
            if parado {
                return Ok(false);
            }
            m.acordar(self.corpo);
        }
        let d2 = m.dimensao() == Dimensao::D2;
        let cima = s.rotacao * Vec3::Y;
        let frente = s.rotacao * if d2 { Vec3::X } else { Vec3::NEG_Z };
        self.velocidade = s.velocidade.dot(frente);

        if cima.y < 0.3 && s.velocidade.length() < 1.5 {
            self.virado_s += dt;
            if self.virado_s >= DESVIRAR_S && !parado {
                self.desvirar(m)?;
                return Ok(true);
            }
        } else {
            self.virado_s = 0.0;
        }

        // direção mais curta em alta velocidade, com volante que leva tempo para girar
        let rapidez = (self.velocidade.abs() / p.velocidade_max.max(1.0)).min(1.0);
        let alvo = e.virar.clamp(-1.0, 1.0) * p.angulo_max * (1.0 - 0.65 * rapidez);
        let giro_max = 3.0 * dt;
        self.direcao += (alvo - self.direcao).clamp(-giro_max, giro_max);

        // acelerar contra o movimento freia
        let contra = acelerar * self.velocidade < 0.0 && self.velocidade.abs() > 0.5;
        let motor = if contra || self.velocidade * acelerar.signum() >= p.velocidade_max {
            0.0
        } else {
            acelerar * p.forca_motor
        };
        let freio = if contra {
            acelerar.abs().max(e.frear)
        } else {
            e.frear.clamp(0.0, 1.0)
        } * p.forca_freio;

        let n = p.rodas.len() as f32;
        let tracao = p.rodas.iter().filter(|r| r.tracao).count().max(1) as f32;
        let filtro = Filtro {
            camadas: Camadas::TODAS & !Camadas::DESTROCO,
            ..Filtro::sem(self.corpo)
        };
        let parte = s.massa / n;
        m.sincronizar();
        for (r, w) in p.rodas.iter().zip(&mut self.rodas) {
            w.direcao = if r.direcao { self.direcao } else { 0.0 };
            let rumo = Quat::from_axis_angle(cima, -w.direcao) * frente;
            let Some(t) = tocar_chao(m, &s, r, p.suspensao, cima, rumo, &filtro) else {
                w.comprimento = p.suspensao;
                w.no_chao = false;
                w.derrapando = false;
                w.apoio = None;
                w.giro = (w.giro + self.velocidade / r.raio.max(0.01) * dt)
                    .rem_euclid(std::f32::consts::TAU);
                continue;
            };
            let a = Acerto {
                // meia normal do passo anterior: a quina entre duas chapas da pista não dá um tranco
                normal: if w.no_chao && w.normal.dot(t.acerto.normal) > 0.5 {
                    (w.normal + t.acerto.normal).normalize_or(cima)
                } else {
                    t.acerto.normal
                },
                ..t.acerto
            };
            w.normal = t.acerto.normal;
            w.comprimento = t.comprimento.clamp(0.0, p.suspensao);
            w.no_chao = true;
            w.contato = a.ponto;
            w.apoio = Some(a.corpo);

            // a velocidade é a do começo do passo para todas as rodas: ler a que as anteriores já
            // mudaram faria a ordem delas puxar o carro para um lado
            let v = s.velocidade + s.angular.cross(a.ponto - s.centro_de_massa)
                - m.velocidade_no_ponto(a.corpo, a.ponto);
            let vn = v.dot(a.normal);
            // passar do curso conta como mola mais dura (batente)
            let x = p.suspensao - t.comprimento;
            let extra = (x - p.suspensao).max(0.0);
            let amortece = 2.0 * p.amortecimento * p.rigidez.max(0.0).sqrt();
            let mola = (p.rigidez * (x + 4.0 * extra) - amortece * vn).max(0.0);
            let normal = (mola * s.massa * dt).min(s.massa * 4.0 * dt * 9.81);

            let ao_longo = (rumo - a.normal * rumo.dot(a.normal)).normalize_or_zero();
            let lado = if d2 {
                Vec3::ZERO
            } else {
                ao_longo.cross(a.normal).normalize_or_zero()
            };
            // parado, segura também o que a gravidade vai dar neste passo: cancelar só a velocidade que já existe deixaria
            // o carro descer a ladeira devagar para sempre
            let devagar = v.dot(ao_longo).hypot(v.dot(lado)) < 0.3;
            let preso = parado && motor == 0.0 && devagar;
            let freia = if preso { v + m.gravidade() * dt } else { v };
            let vl = v.dot(ao_longo);
            let mut longo = if r.tracao { motor / tracao * dt } else { 0.0 };
            // freio, resistência ao rolamento e carro parado seguro no lugar
            let segura = if preso {
                parte * 9.81 * p.aderencia * r.aderencia * dt
            } else {
                parte * 0.15 * dt
            };
            let trava = freio / n * dt + if motor == 0.0 { segura } else { 0.0 };
            longo += (-freia.dot(ao_longo) * parte).clamp(-trava, trava);
            let lateral = -freia.dot(lado) * parte * if preso { 1.0 } else { CORRECAO };

            let mut atrito = ao_longo * longo + lado * lateral;
            let limite = p.aderencia * r.aderencia.max(0.0) * normal;
            w.derrapando = atrito.length() > limite;
            atrito = atrito.clamp_length_max(limite);

            let sobe = cima * ((s.centro_de_massa - a.ponto).dot(cima) * ANTIRROLAGEM);
            let acorda = !parado || self.velocidade.abs() > 0.3;
            m.impulso_com(self.corpo, a.normal * normal, Some(a.ponto), acorda)?;
            m.impulso_com(self.corpo, atrito, Some(a.ponto + sobe), acorda)?;
            // reação no que está embaixo (ponte, jangada)
            m.impulso_com(
                a.corpo,
                -(a.normal * normal + atrito),
                Some(a.ponto),
                acorda,
            )?;
            w.giro = (w.giro + vl / r.raio.max(0.01) * dt).rem_euclid(std::f32::consts::TAU);
        }
        Ok(false)
    }

    /// Segue de onde outro parou: giro das rodas, volante e velocidade. Para trocar o carro em movimento.
    pub fn continuar(&mut self, antes: &Veiculo) {
        if self.rodas.len() == antes.rodas.len() {
            self.rodas.clone_from(&antes.rodas);
        }
        self.velocidade = antes.velocidade;
        self.direcao = antes.direcao;
        self.virado_s = antes.virado_s;
    }

    /// Encosta as rodas no chão de agora. Chame depois do [`MundoRigido::passo`]: o chassi andou, e a roda
    /// mostrada com o comprimento de antes do passo tremeria contra o chão.
    pub fn assentar(&mut self, m: &mut MundoRigido, p: &ParamsVeiculo) {
        let Some(s) = m.estado(self.corpo).filter(|s| !s.dormindo) else {
            return;
        };
        let d2 = m.dimensao() == Dimensao::D2;
        let cima = s.rotacao * Vec3::Y;
        let frente = s.rotacao * if d2 { Vec3::X } else { Vec3::NEG_Z };
        let filtro = Filtro {
            camadas: Camadas::TODAS & !Camadas::DESTROCO,
            ..Filtro::sem(self.corpo)
        };
        for (r, w) in p.rodas.iter().zip(&mut self.rodas) {
            let rumo = Quat::from_axis_angle(cima, -w.direcao) * frente;
            let t = tocar_chao(m, &s, r, p.suspensao, cima, rumo, &filtro);
            w.comprimento = t.map_or(p.suspensao, |t| t.comprimento.clamp(0.0, p.suspensao));
        }
    }
}

/// Onde a roda encosta.
struct Toque {
    /// Comprimento da suspensão com a roda encostada (negativo = passou do batente).
    comprimento: f32,
    acerto: Acerto,
}

/// Encosta o círculo da roda no chão com três raios: embaixo do eixo e a 30° para a frente e para trás. Um
/// raio só sobe degraus de uma vez; com três, a roda rola sobre eles. Se o do meio cai na fresta entre duas
/// peças da pista, valem os vizinhos a 5°: os de 30° sozinhos baixariam a roda uns 5 cm por um passo.
fn tocar_chao(
    m: &MundoRigido,
    s: &EstadoCorpo,
    r: &ParamsRoda,
    suspensao: f32,
    cima: Vec3,
    rumo: Vec3,
    filtro: &Filtro,
) -> Option<Toque> {
    /// Seno e cosseno do ângulo de cada raio.
    const MEIO: (f32, f32) = (0.0, 1.0);
    const PERTO: (f32, f32) = (0.087_155_74, 0.996_194_7);
    const LONGE: (f32, f32) = (0.5, 0.866_025_4);
    let fixo = s.posicao + s.rotacao * r.posicao;
    let mut melhor: Option<Toque> = None;
    let mut normal = Vec3::ZERO;
    let mut meio = false;
    for (k, (lado, altura)) in [MEIO, PERTO, (-PERTO.0, PERTO.1), LONGE, (-LONGE.0, LONGE.1)]
        .into_iter()
        .enumerate()
    {
        if meio && (k == 1 || k == 2) {
            continue;
        }
        // começa um raio de roda acima, para achar o chão mesmo com a suspensão no fim
        let origem = fixo + cima * r.raio + rumo * (lado * r.raio);
        let alcance = suspensao + (1.0 + altura) * r.raio;
        let Some(a) = m
            .raio(origem, -cima, alcance, filtro)
            .filter(|a| a.normal.dot(cima) > 0.1)
        else {
            continue;
        };
        meio |= k == 0;
        normal += a.normal;
        let comprimento = a.distancia - (1.0 + altura) * r.raio;
        if melhor.as_ref().is_none_or(|x| comprimento < x.comprimento) {
            melhor = Some(Toque {
                comprimento,
                acerto: a,
            });
        }
    }
    let mut t = melhor?;
    t.acerto.normal = normal.normalize_or(cima);
    Some(t)
}
