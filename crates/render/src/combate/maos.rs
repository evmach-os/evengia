//! Mãos e arma em 1ª pessoa: escolhe e mistura os clipes pelo que o jogador faz e soma balanço, atraso ao
//! virar, recuo e a passagem para a mira.

use crate::extract::{ClipeNaMao, ExtractCache, NaMao};
use crate::pose::CameraPose;
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

/// Campo de visão vertical das mãos, rad: menor que o do mundo, para a arma não esticar na borda.
const CAMPO: f32 = 55.0 * PI / 180.0;
/// O mesmo, mirando.
const CAMPO_NA_MIRA: f32 = 46.0 * PI / 180.0;
/// Tempo para levar a arma à mira, s.
const TEMPO_DA_MIRA: f32 = 0.16;
/// Distância de um ciclo de passos (dois pés), m.
const CICLO: f32 = 1.5;
/// Rapidez com que o recuo e o atraso voltam, 1/s.
const VOLTA_RECUO: f32 = 20.0;
const VOLTA_GIRO: f32 = 14.0;

/// Como a arma aparece em 1ª pessoa (o mesmo que `VisaoArma` nas regras do jogo).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisaoNaMao {
    /// Modelo com braços e arma (frente em +Z no arquivo, como os outros).
    pub modelo: String,
    /// Lugar no referencial da câmera (x = direita, y = cima, z = frente), m.
    pub encaixe: Vec3,
    /// O mesmo, mirando.
    pub encaixe_mirando: Vec3,
    /// Papel → clipe.
    pub clipes: BTreeMap<String, String>,
    /// Balanço ao andar e ao virar (1 = normal).
    pub balanco: f32,
    /// Recuo de cada tiro: para trás, m, e para cima, graus.
    pub recuo: (f32, f32),
    /// Nó do clarão.
    pub no_clarao: String,
    /// Nó da cápsula.
    pub no_capsula: String,
}

/// O jogador neste quadro.
#[derive(Clone, Copy, Debug, Default)]
pub struct SituacaoMaos<'a> {
    /// Quem é visto por dentro; `None` = a câmera não é a dos olhos dele, e as mãos não aparecem.
    pub jogador: Option<&'a str>,
    /// Arma empunhada (id).
    pub arma: &'a str,
    /// Andamento da recarga, 0..1.
    pub recarga: Option<f32>,
    /// Velocidade do corpo, m/s.
    pub velocidade: Vec3,
    /// Pediu para mirar.
    pub mirando: bool,
    /// Pediu para correr.
    pub correndo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Papel {
    Trocar,
    Recarregar,
    Golpe,
    Atirar,
}

impl Papel {
    fn nome(self) -> &'static str {
        match self {
            Self::Trocar => "trocar",
            Self::Recarregar => "recarregar",
            Self::Golpe => "golpe",
            Self::Atirar => "atirar",
        }
    }
}

/// Valor que volta sozinho ao alvo sem passar dele, igual em qualquer taxa de quadros.
#[derive(Clone, Copy, Debug, Default)]
struct Mola {
    x: Vec3,
    v: Vec3,
}

impl Mola {
    fn andar(&mut self, alvo: Vec3, w: f32, dt: f32) {
        let d = self.x - alvo;
        let k = (self.v + d * w) * dt;
        let e = (-w * dt).exp();
        self.x = alvo + (d + k) * e;
        self.v = (self.v - k * w) * e;
    }

    /// Empurrão que leva até `pico` e volta.
    fn empurrar(&mut self, pico: Vec3, w: f32) {
        self.v += pico * w * std::f32::consts::E;
    }
}

fn suave(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Aproxima `x` de `alvo` com a constante de tempo `t`, s.
fn seguir(x: &mut f32, alvo: f32, t: f32, dt: f32) {
    *x += (alvo - *x) * (1.0 - (-dt / t).exp());
}

#[derive(Debug, Default)]
pub(super) struct Maos {
    arma: String,
    acao: Option<(Papel, f32)>,
    /// Um ataque chegou e o recuo dele ainda não foi somado.
    disparos: u32,
    mira: f32,
    andar: f32,
    correr: f32,
    /// Ciclos de passo andados.
    passos: f32,
    tempo: f32,
    recuo: Mola,
    giro: Mola,
    queda: Mola,
    olhar: Option<Quat>,
    altura: f32,
}

impl Maos {
    pub(super) fn mira(&self) -> f32 {
        suave(self.mira)
    }

    pub(super) fn atacar(&mut self, golpe: bool) {
        self.acao = Some((if golpe { Papel::Golpe } else { Papel::Atirar }, 0.0));
        self.disparos += u32::from(!golpe);
    }

    /// `passou` é tempo simulado (para na pausa), s; `dt`, o da tela.
    pub(super) fn quadro(
        &mut self,
        visao: Option<&VisaoNaMao>,
        s: &SituacaoMaos<'_>,
        pose: &CameraPose,
        passou: f32,
        dt: f32,
        cache: &mut ExtractCache,
    ) -> Option<NaMao> {
        let dt = dt.clamp(0.0, 0.1);
        let antes = self.olhar.replace(pose.rotation);
        let (Some(visao), Some(_)) = (visao, s.jogador) else {
            // a arma volta a subir quando a câmera voltar aos olhos
            self.arma.clear();
            self.acao = None;
            self.disparos = 0;
            self.mira = 0.0;
            return None;
        };
        if self.arma != s.arma {
            s.arma.clone_into(&mut self.arma);
            self.acao = Some((Papel::Trocar, 0.0));
            self.disparos = 0;
            self.mira = 0.0;
        } else if let Some((_, t)) = &mut self.acao {
            *t += passou;
        }
        self.tempo += passou;
        let duracoes = cache.clipes_do_modelo(&visao.modelo);
        let clipe = |papel: &str| {
            let nome = visao.clipes.get(papel)?;
            let d = duracoes.iter().find(|d| d.0.eq_ignore_ascii_case(nome))?;
            Some((nome.clone(), d.1.max(1e-3)))
        };
        // a recarga manda na ação, com o andamento das regras; tiro e golpe só voltam depois dela
        match (s.recarga, self.acao) {
            (Some(_), Some((Papel::Trocar, _))) => {}
            (Some(_), Some((Papel::Recarregar, _))) => {}
            (Some(_), _) => self.acao = Some((Papel::Recarregar, 0.0)),
            (None, Some((Papel::Recarregar, _))) => self.acao = None,
            _ => {}
        }
        let mut por_cima = None;
        if let Some((papel, t)) = self.acao {
            match clipe(papel.nome()) {
                Some((nome, dura)) => {
                    let t = match (papel, s.recarga) {
                        (Papel::Recarregar, Some(r)) => r * dura,
                        _ => t,
                    };
                    if t >= dura && papel != Papel::Recarregar {
                        self.acao = None;
                    } else {
                        // a troca já começa com a arma embaixo: sem entrada gradual
                        let entra = match papel {
                            Papel::Trocar => 1.0,
                            Papel::Recarregar => suave(t / 0.10),
                            Papel::Golpe | Papel::Atirar => suave(t / 0.03),
                        };
                        let sai = suave((dura - t) / 0.08);
                        por_cima = Some(ClipeNaMao {
                            nome,
                            t,
                            repetir: false,
                            peso: entra.min(sai),
                        });
                    }
                }
                None => self.acao = None,
            }
        }
        let ocupado = matches!(
            self.acao,
            Some((Papel::Trocar | Papel::Recarregar | Papel::Golpe, _))
        );
        // movimento
        let plano = Vec3::new(s.velocidade.x, 0.0, s.velocidade.z).length();
        let mirando = s.mirando && !ocupado;
        let corre = s.correndo && plano > 2.2 && !s.mirando && self.acao.is_none();
        let passo = if mirando { 1.0 } else { -1.0 } * passou / TEMPO_DA_MIRA;
        self.mira = (self.mira + passo).clamp(0.0, 1.0);
        let mira = suave(self.mira);
        seguir(&mut self.andar, (plano / 1.6).clamp(0.0, 1.0), 0.10, passou);
        seguir(&mut self.correr, f32::from(corre), 0.09, passou);
        self.passos += plano * passou / CICLO;
        // atraso ao virar, no tempo da tela: o mouse gira a câmera mesmo entre dois passos
        if let Some(a) = antes
            && dt > 1e-5
        {
            let mut d = a.inverse() * pose.rotation;
            if d.w < 0.0 {
                d = -d;
            }
            let v = d.to_scaled_axis() / dt;
            // um corte de câmera não é giro
            let v = if v.length() > 40.0 { Vec3::ZERO } else { v };
            let limite = 0.075;
            let alvo = (-v * 0.018).clamp(Vec3::splat(-limite), Vec3::splat(limite));
            self.giro.andar(alvo, VOLTA_GIRO, dt);
        }
        // pulo e queda empurram a arma na vertical
        let alvo = Vec3::Y * (-s.velocidade.y * 0.006).clamp(-0.03, 0.03);
        self.queda.andar(alvo, 12.0, passou);
        self.altura = self.queda.x.y;
        for _ in 0..self.disparos.min(4) {
            // mirando, o ombro segura mais
            let k = 1.0 - 0.45 * mira;
            let pico = Vec3::new(visao.recuo.1.to_radians(), 0.0, visao.recuo.0) * k;
            self.recuo.empurrar(pico, VOLTA_RECUO);
        }
        self.disparos = 0;
        self.recuo.andar(Vec3::ZERO, VOLTA_RECUO, passou);

        let mut clipes = Vec::with_capacity(5);
        let mut por = |papel: &str, t: f32, peso: f32| {
            if peso > 1e-3
                && let Some((nome, dura)) = clipe(papel)
            {
                // andar e correr seguem os passos, não o relógio
                let t = if matches!(papel, "andar" | "correr") {
                    t * dura
                } else {
                    t
                };
                clipes.push(ClipeNaMao {
                    nome,
                    t: t.rem_euclid(dura),
                    repetir: true,
                    peso,
                });
            }
        };
        por("parado", self.tempo, 1.0);
        por("andar", self.passos, self.andar * (1.0 - 0.8 * mira));
        por("correr", self.passos, self.correr);
        por("mirar", self.tempo, mira);
        clipes.extend(por_cima);

        // balanço calculado, por cima do clipe
        let b = visao.balanco.max(0.0) * (1.0 - 0.85 * mira);
        let f = self.passos * TAU;
        let anda = self.andar * (1.0 + 0.8 * self.correr);
        let passada = Vec3::new(f.sin() * 0.004, -(f.cos().abs()) * 0.004, 0.0) * anda * b;
        let g = self.giro.x * b;
        let desloca =
            passada + Vec3::new(g.y * 0.28, -g.x * 0.22 + self.altura * b, self.recuo.x.z);
        let encaixe = visao.encaixe.lerp(visao.encaixe_mirando, mira);
        let lugar = Vec3::new(encaixe.x, encaixe.y, -encaixe.z) + desloca;
        let gira = Quat::from_euler(
            EulerRot::YXZ,
            g.y,
            g.x + self.recuo.x.x,
            g.y * 0.6 - f.sin() * 0.006 * anda * b,
        );
        Some(NaMao {
            modelo: visao.modelo.clone(),
            // o importador já deixa a frente do modelo em −Z, a da câmera
            local: Mat4::from_rotation_translation(gira, lugar),
            campo: CAMPO + (CAMPO_NA_MIRA - CAMPO) * mira,
            clipes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mola_nao_depende_da_taxa_de_quadros() {
        let rodar = |n: u32| {
            let mut m = Mola::default();
            m.empurrar(Vec3::X, VOLTA_RECUO);
            let mut pico = 0.0f32;
            for _ in 0..n {
                m.andar(Vec3::ZERO, VOLTA_RECUO, 0.2 / n as f32);
                pico = pico.max(m.x.x);
            }
            (m.x.x, pico)
        };
        let ((a, _), (b, pico)) = (rodar(12), rodar(240));
        assert!((a - b).abs() < 1e-4, "{a} {b}");
        assert!((pico - 1.0).abs() < 0.01, "o pico é o pedido: {pico}");
    }

    #[test]
    fn sem_visao_ou_fora_dos_olhos_nao_ha_maos() {
        let mut m = Maos::default();
        let mut c = ExtractCache::new();
        let p = CameraPose::default();
        let v = VisaoNaMao::default();
        let s = SituacaoMaos {
            arma: "pistola",
            ..Default::default()
        };
        assert!(m.quadro(Some(&v), &s, &p, 0.016, 0.016, &mut c).is_none());
        let s = SituacaoMaos {
            jogador: Some("lia"),
            ..s
        };
        assert!(m.quadro(None, &s, &p, 0.016, 0.016, &mut c).is_none());
        assert!(m.quadro(Some(&v), &s, &p, 0.016, 0.016, &mut c).is_some());
    }

    #[test]
    fn mirar_leva_a_arma_ao_centro() {
        let mut m = Maos::default();
        let mut c = ExtractCache::new();
        let p = CameraPose::default();
        let v = VisaoNaMao {
            encaixe: Vec3::new(0.1, -0.1, 0.4),
            encaixe_mirando: Vec3::new(0.0, -0.08, 0.38),
            balanco: 1.0,
            ..Default::default()
        };
        let s = SituacaoMaos {
            jogador: Some("lia"),
            arma: "pistola",
            mirando: true,
            ..Default::default()
        };
        let mut n = None;
        for _ in 0..40 {
            n = m.quadro(Some(&v), &s, &p, 0.016, 0.016, &mut c);
        }
        let lugar = n.expect("mãos").local.w_axis.truncate();
        assert!(
            (lugar - Vec3::new(0.0, -0.08, -0.38)).length() < 1e-3,
            "{lugar}"
        );
        assert!((m.mira() - 1.0).abs() < 1e-6);
        // parada, a frente do modelo (−Z depois de lido) é a da câmera
        let frente = m
            .quadro(Some(&v), &s, &p, 0.016, 0.016, &mut c)
            .expect("mãos")
            .local
            .transform_vector3(Vec3::NEG_Z);
        assert!(frente.dot(Vec3::NEG_Z) > 0.999, "{frente}");
    }
}
