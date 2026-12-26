//! Relógio de exibição: que instante da simulação cada quadro da tela mostra.
//!
//! A simulação publica passos em horas irregulares (o custo do passo varia) e a tela troca de quadro
//! em horas regulares. Para o movimento sair uniforme, o instante mostrado anda pelo intervalo entre
//! quadros **apresentados**, nunca pela hora em que um passo ficou pronto:
//!
//! - **Linha do tempo:** o tempo de simulação devido cresce com o relógio de parede, sem depender do
//!   custo de cada passo ([`RitmoQuadro`]). A tela mostra essa linha com atraso de 1 passo mais a
//!   folga da [`Vitrine`], que cobre o maior atraso recente e só encolhe devagar. Com os atrasos
//!   variando, a folga ganha 0,7 passo; com ritmo estável, não.
//! - **Correções:** o relógio persegue a linha mudando a velocidade em no máximo 1,5%; só um desvio
//!   de quase dois passos (máquina que não acompanha, pausa longa) corrige mais depressa.
//! - **Passo atrasado:** passa do último quadro por até meio passo, freando no fim, e continua dali
//!   sem recuar. Quem acabou de bater não é prolongado ([`QuadroPar::pose`]).
//! - **Passo que não cabe no orçamento:** a engine desacelera o tempo aos poucos
//!   ([`RitmoQuadro::velocidade`]) e a linha continua sem saltos.
//!
//! Um relógio por janela, usado uma vez por quadro: o par devolvido leva o `alpha` pronto, o mesmo
//! para entidades, câmera, rodas, partículas e efeitos. Nada disto entra na simulação nem no replay.

use crate::quadro::{QuadroMundo, QuadroPar, RitmoQuadro, Vitrine};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Quanto a tela passa do último passo publicado, em passos.
pub const EXTRAPOLACAO: f64 = 0.5;
/// Maior mudança de velocidade em regime.
const AJUSTE: f64 = 0.015;
/// Tempo em que uma mudança de velocidade se completa, s.
const SUAVE_S: f64 = 0.3;
/// Passos de atraso a mais por fração de velocidade perdida.
const ATRASO_LENTA: f64 = 1.3;
/// Quadros da medida do intervalo da tela.
const JANELA: usize = 64;
/// Sem quadro por mais que isto (janela escondida, carga), a contagem recomeça.
const PAUSA_S: f64 = 0.25;

/// Segundos de `b` até `a`, com sinal.
fn segundos(a: Instant, b: Instant) -> f64 {
    match a.checked_duration_since(b) {
        Some(d) => d.as_secs_f64(),
        None => -b.duration_since(a).as_secs_f64(),
    }
}

/// Intervalo regular da tela, tirado das horas (irregulares) em que a CPU pede cada quadro.
#[derive(Clone, Debug, Default)]
struct Cadencia {
    /// Hora de cada pedido e quantos intervalos da tela desde o anterior.
    pedidos: VecDeque<(Instant, f64)>,
    /// Hora filtrada do quadro atual.
    tela: Option<Instant>,
    /// Quadros seguidos fora da cadência.
    fora: u32,
}

impl Cadencia {
    /// Tempo entre o quadro anterior e este, s. `None` = recomeçou.
    fn avancar(&mut self, agora: Instant, monitor: Option<f64>) -> Option<f64> {
        let anteriores = self.tela.zip(self.pedidos.back().copied());
        let Some((tela, (ultimo, _))) = anteriores else {
            self.recomecar(agora);
            return None;
        };
        let d = segundos(agora, ultimo).max(0.0);
        if d > PAUSA_S {
            self.recomecar(agora);
            return None;
        }
        let medio = monitor.or_else(|| {
            let (inicio, _) = *self.pedidos.front()?;
            let n: f64 = self.pedidos.iter().skip(1).map(|p| p.1).sum();
            (n > 0.0).then(|| segundos(ultimo, inicio) / n)
        });
        let (mut anda, mut n) = (d, 1.0);
        if let Some(m) = medio.filter(|m| *m > 1e-5) {
            // quadro perdido vale mais de um intervalo
            let inteiros = (d / m).round().max(1.0);
            if monitor.is_some() || (d - inteiros * m).abs() < 0.35 * m {
                (anda, n) = (inteiros * m, inteiros);
                self.fora = 0;
            } else {
                // um quadro longo vale pelo tempo dele; vários seguidos, a tela mudou de cadência e a
                // medida antiga não vale
                n = d / m;
                self.fora += 1;
                if self.fora >= 3 {
                    self.pedidos.clear();
                }
            }
        }
        self.pedidos.push_back((agora, n));
        while self.pedidos.len() > JANELA {
            self.pedidos.pop_front();
        }
        let prevista = tela + Duration::from_secs_f64(anda);
        let erro = segundos(agora, prevista);
        self.tela = Some(if erro.abs() > (1.5 * anda).max(0.02) {
            agora
        } else {
            let c = (0.05 * erro).clamp(-0.01 * anda, 0.01 * anda);
            anda += c;
            tela + Duration::from_secs_f64(anda.max(0.0))
        });
        Some(anda)
    }

    fn recomecar(&mut self, agora: Instant) {
        self.pedidos.clear();
        self.pedidos.push_back((agora, 1.0));
        self.tela = Some(agora);
    }
}

/// Relógio de exibição de uma janela (ver o módulo).
#[derive(Clone, Debug, Default)]
pub struct RelogioExibicao {
    cadencia: Cadencia,
    /// Sessão e tempo de simulação na tela.
    mostrado: Option<(u64, f64)>,
    /// Fração da velocidade somada para perseguir a linha.
    ajuste: f64,
}

impl RelogioExibicao {
    /// Relógio parado: começa no primeiro quadro.
    pub fn new() -> Self {
        Self::default()
    }

    /// Tempo de simulação na tela, s.
    pub fn mostrado_s(&self) -> Option<f64> {
        self.mostrado.map(|m| m.1)
    }

    /// O par de passos a desenhar neste quadro, com o `alpha` fixado. Chame uma vez por quadro, com a
    /// hora tomada uma só vez. `monitor` = intervalo do monitor quando a apresentação está presa à
    /// sincronia vertical; sem ela, `None` (o intervalo é medido).
    pub fn quadro(
        &mut self,
        vitrine: &Vitrine,
        agora: Instant,
        monitor: Option<Duration>,
    ) -> QuadroPar {
        let anda = self
            .cadencia
            .avancar(agora, monitor.map(|m| m.as_secs_f64()));
        let tela = self.cadencia.tela.unwrap_or(agora);
        let (historico, ritmo, folga_s) = vitrine.linha();
        let (Some(primeiro), Some(ultimo)) = (historico.first(), historico.last()) else {
            return vitrine.par();
        };
        if !ritmo.tocando || historico.len() < 2 {
            // parado mostra o último passo; ao tocar, o movimento sai dele sem recuar
            self.mostrado = Some((ultimo.sessao, ultimo.tempo_s));
            self.ajuste = 0.0;
            let mut par = vitrine.par();
            par.fixo = Some(1.0);
            return par;
        }
        let dt = f64::from(ultimo.dt).max(1e-6);
        let v = f64::from(ritmo.velocidade);
        let devido = ultimo.tempo_s + ritmo.acumulado_s + segundos(tela, ritmo.base) * v;
        let alvo = devido - dt - folga_s;
        let teto = ultimo.tempo_s + EXTRAPOLACAO * dt;
        let t = match (self.mostrado, anda) {
            (Some((s, antes)), Some(anda)) if s == ultimo.sessao => {
                let anda = anda * v;
                // máquina que não acompanha: mais atraso, para não bater no teto a cada passo
                let erro =
                    alvo - (antes + anda) - ATRASO_LENTA * (-self.ajuste - 0.02).max(0.0) * dt;
                if erro > PAUSA_S.max(8.0 * dt) || anda <= 0.0 {
                    self.ajuste = 0.0;
                    alvo.clamp(antes, teto.max(antes))
                } else {
                    let passos = erro / dt.max(1.0 / 60.0);
                    let limite = if erro >= 0.0 {
                        AJUSTE + 0.5 * ((passos - 2.0) / 4.0).clamp(0.0, 1.0)
                    } else {
                        AJUSTE + 0.6 * ((-passos - 1.7) / 0.6).clamp(0.0, 1.0)
                    };
                    let pedido = (0.2 * erro / anda).clamp(-limite, limite);
                    self.ajuste += (pedido - self.ajuste) * (anda / SUAVE_S).min(1.0);
                    let mut livre = antes + anda * (1.0 + self.ajuste);
                    if livre > ultimo.tempo_s && antes < teto {
                        let meio = EXTRAPOLACAO * dt;
                        let de = antes.max(ultimo.tempo_s);
                        let u = (de - ultimo.tempo_s) / meio;
                        livre = ultimo.tempo_s + meio * frear(u, (livre - de) / meio);
                    }
                    // nunca recua
                    livre.min(teto).max(antes)
                }
            }
            _ => {
                self.ajuste = 0.0;
                alvo.min(teto)
            }
        };
        let t = t.max(primeiro.tempo_s);
        self.mostrado = Some((ultimo.sessao, t));
        par_em(&historico, t, ritmo)
    }
}

/// Fração da extrapolação percorrida sem freio.
const SEM_FREIO: f64 = 0.6;

/// Anda `resto` a partir de `u` (0 = último passo, 1 = teto): livre até [`SEM_FREIO`], onde cai um
/// passo perdido, e depois freando sem nunca parar de vez, porque o teto só é alcançado no limite.
fn frear(u: f64, resto: f64) -> f64 {
    let cauda = 1.0 - SEM_FREIO;
    let percurso = if u <= SEM_FREIO {
        u
    } else {
        SEM_FREIO - cauda * ((1.0 - u) / cauda).max(1e-9).ln()
    } + resto;
    if percurso <= SEM_FREIO {
        percurso
    } else {
        1.0 - cauda * (-(percurso - SEM_FREIO) / cauda).exp()
    }
}

/// O par que cerca o instante `t`, ou o último, passando dele.
fn par_em(historico: &[Arc<QuadroMundo>], t: f64, ritmo: RitmoQuadro) -> QuadroPar {
    let n = historico.len();
    let k = historico[1..n - 1]
        .iter()
        .position(|q| t < q.tempo_s)
        .unwrap_or(n - 2);
    let (a, b) = (&historico[k], &historico[k + 1]);
    let dt = (b.tempo_s - a.tempo_s).max(1e-6);
    QuadroPar {
        anterior: a.clone(),
        atual: b.clone(),
        ritmo,
        fixo: Some(((t - a.tempo_s) / dt).clamp(0.0, 1.0 + EXTRAPOLACAO) as f32),
        // a placa guarda o passo visível e os dois anteriores
        na_placa: k + 3 >= n,
    }
}
