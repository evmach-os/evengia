//! Ritmo dos quadros na tela. A sincronia vertical entrega o ritmo a quem compõe a área de trabalho, e é o
//! que dá o movimento mais regular. Mas nem sempre a composição anda: numa sessão de Área de Trabalho
//! Remota ela vai a 66 por segundo com o cliente ativo e cai a 16 quando ele não acompanha, e o jogo
//! inteiro, entrada incluída, cairia junto. Enquanto ela está lenta, os quadros seguem o relógio.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Quadros por segundo quando o ritmo é o do relógio.
pub const TAXA_DO_RELOGIO: f64 = 60.0;
/// Abaixo disto a composição está lenta demais para marcar o ritmo.
const LENTA_HZ: f32 = 40.0;
/// Acima disto ela serve de novo. A folga evita trocar a toda hora.
const BOA_HZ: f32 = 47.0;
/// Medidas seguidas iguais antes de trocar.
const CONFIRMAR: u32 = 2;

/// Mede, numa thread, quantas vezes por segundo a área de trabalho é composta.
#[derive(Clone, Debug)]
pub struct VigiaDaTela {
    /// Bits de um `f32`; zero = ainda sem medida.
    hz: Arc<AtomicU32>,
    /// Quantas medidas já houve.
    medidas: Arc<AtomicU32>,
}

impl VigiaDaTela {
    /// Começa a medir; para quando a última cópia some.
    pub fn nova() -> Self {
        let v = Self {
            hz: Arc::default(),
            medidas: Arc::default(),
        };
        #[cfg(windows)]
        {
            let (hz, medidas) = (Arc::downgrade(&v.hz), v.medidas.clone());
            // sem a thread não há medida, e o ritmo fica com a tela
            let _ = std::thread::Builder::new()
                .name("evengia-tela".into())
                .spawn(move || {
                    while hz.strong_count() > 0 {
                        let Some(x) = composicoes_por_segundo() else {
                            return;
                        };
                        let Some(hz) = hz.upgrade() else { return };
                        hz.store(x.to_bits(), Ordering::Relaxed);
                        drop(hz);
                        medidas.fetch_add(1, Ordering::Release);
                        std::thread::sleep(Duration::from_millis(1500));
                    }
                });
        }
        v
    }

    /// Última medida: número dela e composições por segundo.
    pub fn ultima(&self) -> Option<(u32, f32)> {
        let n = self.medidas.load(Ordering::Acquire);
        (n > 0).then(|| (n, f32::from_bits(self.hz.load(Ordering::Relaxed))))
    }
}

/// Composições por segundo, medidas por algumas delas. `None` = sem composição para medir.
#[cfg(windows)]
fn composicoes_por_segundo() -> Option<f32> {
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmFlush() -> i32;
    }
    const VOLTAS: u32 = 8;
    // SAFETY: sem argumentos; só espera a próxima composição.
    let esperar = || unsafe { DwmFlush() == 0 };
    if !esperar() {
        return None;
    }
    let t = Instant::now();
    for _ in 0..VOLTAS {
        if !esperar() {
            return None;
        }
    }
    Some((f64::from(VOLTAS) / t.elapsed().as_secs_f64().max(1e-6)) as f32)
}

/// Quem marca o ritmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ritmo {
    /// A tela (sincronia vertical).
    Tela,
    /// O relógio, em [`TAXA_DO_RELOGIO`], sem esperar a tela.
    Relogio,
    /// Ninguém: o mais rápido possível.
    Livre,
}

/// Decide e mantém o ritmo.
#[derive(Clone, Debug)]
pub struct Cadencia {
    sincronia: bool,
    tela_lenta: bool,
    proximo: Option<Instant>,
    /// Última medida contada e quantas seguidas pediram a troca.
    vista: u32,
    contra: u32,
    /// Composições por segundo, sem o ruído de cada medida.
    hz: Option<f64>,
}

impl Cadencia {
    /// `sincronia` = a escolha do jogador.
    pub fn nova(sincronia: bool) -> Self {
        Self {
            sincronia,
            tela_lenta: false,
            proximo: None,
            vista: 0,
            contra: 0,
            hz: None,
        }
    }

    /// Ritmo atual.
    pub fn ritmo(&self) -> Ritmo {
        match (self.sincronia, self.tela_lenta) {
            (false, _) => Ritmo::Livre,
            (true, false) => Ritmo::Tela,
            (true, true) => Ritmo::Relogio,
        }
    }

    /// A superfície deve esperar a tela.
    pub fn espera_a_tela(&self) -> bool {
        self.ritmo() == Ritmo::Tela
    }

    /// Intervalo do monitor, para o relógio de exibição. `None` = os quadros não esperam a tela (ou ela
    /// ainda não foi medida), e quem desenha mede o próprio intervalo.
    pub fn monitor(&self) -> Option<Duration> {
        self.hz
            .filter(|_| self.espera_a_tela())
            .map(|hz| Duration::from_secs_f64(1.0 / hz))
    }

    /// Tempo que este quadro fica depois do anterior na tela, s. Presos à tela, os quadros saem em
    /// múltiplos do intervalo dela, por mais que a CPU os comece fora de hora.
    pub fn na_tela(&self, medido: f64) -> f64 {
        match self.monitor() {
            Some(m) if medido > 0.0 => {
                let m = m.as_secs_f64();
                (medido / m).round().max(1.0) * m
            }
            _ => medido,
        }
    }

    /// O jogador ligou ou desligou a sincronia.
    pub fn escolher(&mut self, sincronia: bool) {
        self.sincronia = sincronia;
        self.proximo = None;
    }

    /// Chame no começo de cada quadro, antes de ler a entrada: dorme o que falta para a hora dele.
    pub fn esperar(&mut self) {
        if let Some(d) = self.falta(Instant::now()) {
            std::thread::sleep(d);
        }
    }

    fn falta(&mut self, agora: Instant) -> Option<Duration> {
        if self.ritmo() != Ritmo::Relogio {
            return None;
        }
        let periodo = Duration::from_secs_f64(1.0 / TAXA_DO_RELOGIO);
        let hora = match self.proximo {
            // atrasado mais de um quadro: recomeça daqui, sem correr atrás do prejuízo
            Some(h) if h + periodo >= agora => h,
            _ => agora,
        };
        self.proximo = Some(hora + periodo);
        hora.checked_duration_since(agora).filter(|d| !d.is_zero())
    }

    /// Conta a última medida do [`VigiaDaTela`]. `true` = o ritmo mudou: troque o modo de apresentação.
    pub fn observar(&mut self, medida: Option<(u32, f32)>) -> bool {
        let Some((n, hz)) = medida.filter(|m| m.0 != self.vista) else {
            return false;
        };
        self.vista = n;
        if hz.is_finite() && hz > 1.0 {
            let hz = f64::from(hz);
            // o monitor não muda de taxa aos poucos: diferença grande é outra taxa
            self.hz = Some(match self.hz {
                Some(h) if (hz / h - 1.0).abs() < 0.05 => h + 0.1 * (hz - h),
                _ => hz,
            });
        }
        let trocar = if self.tela_lenta {
            hz > BOA_HZ
        } else {
            hz < LENTA_HZ
        };
        self.contra = if trocar { self.contra + 1 } else { 0 };
        if self.contra < CONFIRMAR {
            return false;
        }
        self.contra = 0;
        self.tela_lenta = !self.tela_lenta;
        self.proximo = None;
        self.sincronia
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn lenta() -> Cadencia {
        let mut c = Cadencia::nova(true);
        assert!(!c.observar(Some((1, 16.5))));
        // a mesma medida não conta duas vezes
        assert!(!c.observar(Some((1, 16.5))));
        assert!(c.observar(Some((2, 16.5))));
        c
    }

    #[test]
    fn troca_quando_a_composicao_fica_lenta_e_volta_quando_melhora() {
        let mut c = lenta();
        assert_eq!(c.ritmo(), Ritmo::Relogio);
        assert!(!c.observar(Some((3, 66.0))));
        // uma medida boa no meio das ruins não basta
        assert!(!c.observar(Some((4, 20.0))));
        assert!(!c.observar(Some((5, 66.0))));
        assert!(c.observar(Some((6, 66.0))));
        assert_eq!(c.ritmo(), Ritmo::Tela);
        assert!(!c.observar(None));
    }

    #[test]
    fn intervalo_do_monitor_so_com_sincronia() {
        let mut c = Cadencia::nova(true);
        assert_eq!(c.monitor(), None);
        assert_eq!(c.na_tela(0.013), 0.013);
        c.observar(Some((1, 60.0)));
        c.observar(Some((2, 61.0)));
        let m = c.monitor().unwrap().as_secs_f64();
        assert!((m - 1.0 / 60.1).abs() < 1e-6);
        // a CPU começou cedo ou tarde; a tela mostra um intervalo, ou dois quando um se perdeu
        assert_eq!(c.na_tela(0.012), m);
        assert_eq!(c.na_tela(0.021), m);
        assert_eq!(c.na_tela(0.031), 2.0 * m);
        c.escolher(false);
        assert_eq!(c.monitor(), None);
        assert_eq!(lenta().monitor(), None);
    }

    #[test]
    fn a_escolha_do_jogador_vale() {
        let mut c = Cadencia::nova(false);
        assert_eq!(c.ritmo(), Ritmo::Livre);
        // sem sincronia não há o que trocar na superfície
        assert!(!c.observar(Some((1, 16.0))) && !c.observar(Some((2, 16.0))));
        assert_eq!(c.ritmo(), Ritmo::Livre);
        c.escolher(true);
        assert_eq!(c.ritmo(), Ritmo::Relogio);
    }

    #[test]
    fn relogio_mantem_a_taxa_e_nao_acumula_atraso() {
        let mut c = lenta();
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(c.falta(t), None);
        // 5 ms de trabalho: dorme até completar o quadro
        let d = c.falta(t + ms(5)).unwrap();
        assert!((d.as_secs_f64() - (1.0 / 60.0 - 0.005)).abs() < 1e-6);
        // travou meio segundo: não dorme e não tenta recuperar trinta quadros
        assert_eq!(c.falta(t + ms(500)), None);
        assert!(c.falta(t + ms(505)).is_some());
        assert_eq!(Cadencia::nova(true).falta(t), None);
    }
}
