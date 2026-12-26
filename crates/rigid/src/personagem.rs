//! Personagem cinemático: cápsula com a origem nos pés, em 3D ou 2D.

use crate::mundo::MundoRigido;
use crate::tipos::*;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Folga entre a cápsula e as superfícies, m. A cápsula é encurtada nela, então a origem encosta
/// no chão.
const FOLGA: f32 = 0.02;
/// Fração da altura quando agachado.
const FRACAO_AGACHADO: f32 = 0.55;
/// Quanto antes de tocar o chão um pulo pedido ainda vale, s.
const PULO_ADIANTADO_S: f32 = 0.1;
/// Velocidade máxima de queda, m/s.
const QUEDA_MAX: f32 = 55.0;

/// Medidas e regras do personagem.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamsPersonagem {
    /// Altura em pé, m.
    pub altura: f32,
    /// Raio, m.
    pub raio: f32,
    /// Massa, kg.
    pub massa: f32,
    /// Velocidade andando, m/s.
    pub velocidade: f32,
    /// Velocidade correndo, m/s.
    pub corrida: f32,
    /// Velocidade agachado, m/s.
    pub agachado: f32,
    /// Aceleração no chão, m/s².
    pub aceleracao: f32,
    /// Fração da aceleração no ar.
    pub controle_no_ar: f32,
    /// Altura do pulo, m.
    pub pulo: f32,
    /// Pulos extras no ar.
    pub pulos_extras: u32,
    /// Tolerância para pular depois de sair do chão, s.
    pub tolerancia_pulo: f32,
    /// Tempo no chão entre o pedido e o salto, s (0 = salta na hora). Já no ar, salta na hora.
    pub preparo_pulo: f32,
    /// Multiplica a gravidade.
    pub gravidade: f32,
    /// Maior rampa, rad.
    pub rampa_max: f32,
    /// Maior degrau, m.
    pub degrau: f32,
    /// Nada quando a fração submersa passa disto.
    pub nada_acima: f32,
}

/// O que se pede ao personagem num passo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EntradaPersonagem {
    /// Direção no mundo; o comprimento (0..1) é a fração da velocidade.
    pub direcao: Vec3,
    /// Corre.
    pub correr: bool,
    /// Agacha.
    pub agachar: bool,
    /// Pediu um pulo agora (só no passo do aperto).
    pub pular: bool,
    /// Nadando: sobe (1) ou desce (-1).
    pub subir: f32,
    /// Fração da altura dentro de líquido, 0..1.
    pub submerso: f32,
    /// Velocidade do líquido, m/s.
    pub correnteza: Vec3,
}

/// O que aconteceu num passo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventosPersonagem {
    /// Pulou.
    pub pulou: bool,
    /// Pousou, com esta velocidade de queda, m/s.
    pub pousou: Option<f32>,
}

/// Estado do personagem.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Personagem {
    /// Corpo cinemático.
    pub corpo: CorpoId,
    /// Velocidade própria, sem a da plataforma, m/s.
    pub velocidade: Vec3,
    /// No chão.
    pub no_chao: bool,
    /// Nadando.
    pub nadando: bool,
    /// Agachado.
    pub agachado: bool,
    /// Tempo desde que saiu do chão, s.
    pub no_ar_s: f32,
    /// Corpo em que pisa.
    pub apoio: Option<CorpoId>,
    /// Normal do chão.
    pub normal: Vec3,
    pulos: u32,
    pulo_pedido_s: f32,
    /// Há quanto tempo se prepara para saltar, s. Quem salva o personagem guarda à parte: os estados antigos não o têm.
    #[serde(skip)]
    pub preparo: Option<f32>,
}

fn capsula(p: &ParamsPersonagem, agachado: bool) -> (Forma, Vec3) {
    let raio = p.raio.max(0.02);
    let altura = if agachado {
        p.altura * FRACAO_AGACHADO
    } else {
        p.altura
    }
    .max(2.0 * raio + FOLGA);
    (
        Forma::Capsula {
            meia_altura: ((altura - FOLGA) * 0.5 - raio).max(0.0),
            raio,
        },
        Vec3::Y * ((altura + FOLGA) * 0.5),
    )
}

fn aproximar(de: Vec3, para: Vec3, passo: f32) -> Vec3 {
    let d = para - de;
    let l = d.length();
    if l <= passo || l < 1e-6 {
        para
    } else {
        de + d * (passo / l)
    }
}

impl Personagem {
    /// Segue de onde outro parou: velocidade, pulos, nado. Começa em pé.
    pub fn continuar(&mut self, antes: &Personagem) {
        *self = Self {
            corpo: self.corpo,
            agachado: false,
            ..*antes
        };
    }

    /// Cria o corpo do personagem com os pés em `pes`.
    pub fn criar(
        m: &mut MundoRigido,
        p: &ParamsPersonagem,
        pes: Vec3,
        rotacao: Quat,
        camadas: Camadas,
    ) -> Resultado<Self> {
        let (forma, centro) = capsula(p, false);
        let corpo = m.criar(&CorpoDesc {
            movimento: Movimento::Cinematico,
            forma,
            centro,
            posicao: pes,
            rotacao,
            massa: Some(p.massa),
            atrito: 0.0,
            sem_rotacao: true,
            camadas,
            ..CorpoDesc::default()
        })?;
        Ok(Self {
            corpo,
            velocidade: Vec3::ZERO,
            no_chao: false,
            nadando: false,
            agachado: false,
            no_ar_s: 0.0,
            apoio: None,
            normal: Vec3::Y,
            pulos: 0,
            pulo_pedido_s: f32::INFINITY,
            preparo: None,
        })
    }

    /// Altura atual, m.
    pub fn altura(&self, p: &ParamsPersonagem) -> f32 {
        if self.agachado {
            (p.altura * FRACAO_AGACHADO).max(2.0 * p.raio + FOLGA)
        } else {
            p.altura
        }
    }

    /// Esquece velocidade e apoio (depois de um teleporte).
    pub fn reiniciar(&mut self) {
        self.velocidade = Vec3::ZERO;
        self.no_chao = false;
        self.apoio = None;
        self.no_ar_s = f32::INFINITY;
        self.pulo_pedido_s = f32::INFINITY;
        self.preparo = None;
    }

    fn agachar(&mut self, m: &mut MundoRigido, p: &ParamsPersonagem, quer: bool) -> Resultado<()> {
        if quer == self.agachado {
            return Ok(());
        }
        let Some(e) = m.estado(self.corpo) else {
            return Err(ErroRigido::CorpoInexistente(self.corpo));
        };
        let (forma, centro) = capsula(p, quer);
        if !quer {
            // só levanta se couber: testa o que a cápsula em pé acrescenta por cima
            m.sincronizar();
            let raio = (p.raio - FOLGA).max(0.01);
            let (de, ate) = (p.altura * FRACAO_AGACHADO, p.altura);
            let teste = Forma::Capsula {
                meia_altura: ((ate - de) * 0.5).max(0.0),
                raio,
            };
            let c = e.posicao + Vec3::Y * ((de + ate) * 0.5 - raio);
            let f = Filtro::sem(self.corpo);
            if !m.sobreposicao(&teste, c, Quat::IDENTITY, &f)?.is_empty() {
                return Ok(());
            }
        }
        m.trocar_forma(self.corpo, &forma, centro)?;
        self.agachado = quer;
        Ok(())
    }

    /// Calcula o movimento de um passo de `dt` segundos; o corpo anda no
    /// [`MundoRigido::passo`] seguinte, de mesmo `dt`.
    pub fn atualizar(
        &mut self,
        m: &mut MundoRigido,
        p: &ParamsPersonagem,
        e: &EntradaPersonagem,
        dt: f32,
    ) -> Resultado<EventosPersonagem> {
        let mut ev = EventosPersonagem::default();
        if dt <= 0.0 {
            return Ok(ev);
        }
        // histerese: sai do nado um pouco abaixo de onde entrou
        let limite = p.nada_acima - if self.nadando { 0.08 } else { 0.0 };
        self.nadando = e.submerso > limite.max(0.05);
        self.agachar(m, p, e.agachar && !self.nadando)?;

        self.pulo_pedido_s = if e.pular {
            0.0
        } else {
            self.pulo_pedido_s + dt
        };
        let g = -m.gravidade().y * p.gravidade;
        let dir = Vec3::new(e.direcao.x, 0.0, e.direcao.z).clamp_length_max(1.0);
        let vmax = if self.agachado {
            p.agachado
        } else if e.correr {
            p.corrida
        } else {
            p.velocidade
        };
        let mut h = Vec3::new(self.velocidade.x, 0.0, self.velocidade.z);
        let mut vy = self.velocidade.y;
        let era_chao = self.no_chao;
        let mut pulando = false;

        let desejado = if self.nadando {
            self.pulos = 0;
            self.preparo = None;
            let corrente = Vec3::new(e.correnteza.x, 0.0, e.correnteza.z);
            h = aproximar(h, dir * vmax * 0.6 + corrente, p.aceleracao * 0.3 * dt);
            // sem comando, boia até a linha de nado; perto da superfície, um pulo tira da água
            let boiar = ((e.submerso - p.nada_acima) * 3.0).clamp(-0.6, 1.0);
            let alvo = if e.subir.abs() > 0.05 {
                e.subir.clamp(-1.0, 1.0) * p.velocidade * 0.6
            } else {
                boiar
            };
            if e.pular && e.submerso < 0.95 {
                vy = (2.0 * g.max(0.0) * p.pulo).sqrt() * 0.8;
                pulando = true;
                ev.pulou = true;
                self.nadando = false;
                self.pulo_pedido_s = f32::INFINITY;
            } else {
                vy += (alvo - vy) * (1.0 - 1.0 / (1.0 + 6.0 * dt));
            }
            (h + Vec3::Y * vy) * dt
        } else {
            let a = p.aceleracao * if era_chao { 1.0 } else { p.controle_no_ar };
            // no ar, soltar o comando conserva o embalo
            if era_chao || dir != Vec3::ZERO {
                h = aproximar(h, dir * vmax, a * dt);
            }
            let pronto = match &mut self.preparo {
                Some(t) => {
                    *t += dt;
                    *t >= p.preparo_pulo - 1e-4
                }
                None => false,
            };
            let do_chao =
                pronto || era_chao || (self.pulos == 0 && self.no_ar_s <= p.tolerancia_pulo);
            // preparando, outro pedido não conta
            let pediu = self.preparo.is_none()
                && self.pulo_pedido_s <= PULO_ADIANTADO_S
                && (do_chao || self.pulos <= p.pulos_extras);
            let pode = p.pulo > 0.0 && g > 0.0;
            if pode && pediu && era_chao && p.preparo_pulo > 0.0 {
                self.preparo = Some(0.0);
            } else if !pode {
                self.preparo = None;
            } else if pronto || pediu {
                self.preparo = None;
                if let (true, Some(apoio), Some(s)) = (era_chao, self.apoio, m.estado(self.corpo)) {
                    // leva junto a velocidade da plataforma
                    let v = m.velocidade_no_ponto(apoio, s.posicao);
                    h += Vec3::new(v.x, 0.0, v.z);
                }
                // um pulo no ar sem ter pulado antes gasta o primeiro
                self.pulos = if do_chao { 1 } else { self.pulos.max(1) + 1 };
                vy = (2.0 * g * p.pulo).sqrt();
                pulando = true;
                ev.pulou = true;
                self.pulo_pedido_s = f32::INFINITY;
            }
            if era_chao && !pulando {
                vy = 0.0;
                h * dt
            } else {
                // integração exata da queda: a altura do pulo não depende do passo
                let d = Vec3::Y * (vy * dt - 0.5 * g * dt * dt);
                vy = (vy - g * dt).max(-QUEDA_MAX);
                h * dt + d
            }
        };

        let arrasto = match (self.apoio, m.estado(self.corpo)) {
            (Some(a), Some(s)) if era_chao && !pulando => m.arrasto(a, s.posicao, dt),
            _ => Vec3::ZERO,
        };
        let r = m.deslizar(
            self.corpo,
            desejado,
            &Deslize {
                rampa_max: p.rampa_max,
                degrau: if self.nadando || pulando {
                    0.0
                } else {
                    p.degrau
                },
                colar: if era_chao && !pulando && !self.nadando {
                    p.degrau.max(0.05)
                } else {
                    0.0
                },
                folga: FOLGA,
                massa: p.massa,
                apoio: self.apoio,
                arrasto,
            },
            dt,
        )?;

        for t in &r.toques {
            if t.normal.y.abs() < 0.3 {
                let n = Vec3::new(t.normal.x, 0.0, t.normal.z).normalize_or_zero();
                h -= n * h.dot(n).min(0.0);
            } else if t.normal.y < -0.3 && vy > 0.0 {
                vy = 0.0;
            }
        }
        self.no_chao = r.no_chao && !pulando && vy <= 1e-3 && !self.nadando;
        if self.no_chao {
            if !era_chao {
                ev.pousou = Some(-vy);
            }
            vy = 0.0;
            self.no_ar_s = 0.0;
            self.pulos = 0;
        } else {
            self.no_ar_s += dt;
            if !r.toques.is_empty() && vy < 0.0 {
                // escorregando por rampa íngreme: a queda não acumula velocidade que não existe
                vy = vy.max(r.deslocamento.y / dt).min(0.0);
            }
        }
        self.apoio = r.apoio.filter(|_| self.no_chao);
        self.normal = r.normal;
        self.velocidade = h + Vec3::Y * vy;
        Ok(ev)
    }
}
