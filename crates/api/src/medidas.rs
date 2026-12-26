//! Contas de desempenho, uma só para o painel do jogo, o canal de controle (`jogo_desempenho`) e o
//! `perfil_quadro`: dois programas que mediram a mesma coisa têm de dizer o mesmo número.

use std::collections::VecDeque;

/// Amostras mínimas para o "1% mais lento" dizer algo: com menos, seria um quadro só.
pub const MINIMO_1: usize = 100;
/// O mesmo para o 0,1%.
pub const MINIMO_01: usize = 1000;

/// Percentil pelo posto mais próximo (`q` de 0 a 1): o menor valor com pelo menos `q` das
/// amostras até ele. Ordena `v`; vazio = 0.
pub fn percentil(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let posto = (q.clamp(0.0, 1.0) * v.len() as f64).ceil() as usize;
    v[posto.clamp(1, v.len()) - 1]
}

/// Média dos piores `fracao` de `v`, ms: ordena do mais lento ao mais rápido e tira a média dos
/// primeiros `fracao × quantidade` (arredondado para cima). `None` com menos de `1 / fracao` amostras.
pub fn piores(v: &[f64], fracao: f64) -> Option<f64> {
    let n = v.len();
    if fracao <= 0.0 || (n as f64) * fracao < 1.0 - 1e-9 {
        return None;
    }
    let k = ((n as f64 * fracao) - 1e-9).ceil() as usize;
    let mut o = v.to_vec();
    if k < n {
        o.select_nth_unstable_by(k - 1, |a, b| b.total_cmp(a));
    }
    Some(o[..k].iter().sum::<f64>() / k as f64)
}

/// Quadros por segundo de um tempo de quadro, ms.
pub fn fps(ms: f64) -> f64 {
    if ms > 0.0 { 1000.0 / ms } else { 0.0 }
}

/// Resumo de uma janela de quadros.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResumoQuadros {
    /// Quadros na janela.
    pub quadros: usize,
    /// Quadros por segundo: quantidade dividida pelo tempo.
    pub fps: f64,
    /// Quadro médio, ms.
    pub media_ms: f64,
    /// 99% ficam abaixo, ms.
    pub p99_ms: f64,
    /// Média do 1% mais lento, ms.
    pub piores_1_ms: Option<f64>,
    /// Média do 0,1% mais lento, ms.
    pub piores_01_ms: Option<f64>,
}

impl ResumoQuadros {
    /// De tempos de quadro, ms.
    pub fn de(ms: &[f64]) -> Self {
        let soma: f64 = ms.iter().sum();
        let n = ms.len();
        Self {
            quadros: n,
            fps: if soma > 0.0 {
                n as f64 * 1000.0 / soma
            } else {
                0.0
            },
            media_ms: soma / n.max(1) as f64,
            p99_ms: percentil(&mut ms.to_vec(), 0.99),
            piores_1_ms: piores(ms, 0.01),
            piores_01_ms: piores(ms, 0.001),
        }
    }

    /// 1% low: os quadros por segundo do 1% mais lento.
    pub fn low_1(&self) -> Option<f64> {
        self.piores_1_ms.map(fps)
    }

    /// 0,1% low.
    pub fn low_01(&self) -> Option<f64> {
        self.piores_01_ms.map(fps)
    }
}

/// Valores dos últimos segundos (tempos de quadro, de processador, de placa).
#[derive(Clone, Debug)]
pub struct JanelaMovel {
    v: VecDeque<(f64, f64)>,
    segundos: f64,
}

impl JanelaMovel {
    /// Guarda os últimos `segundos`.
    pub fn nova(segundos: f64) -> Self {
        Self {
            v: VecDeque::new(),
            segundos,
        }
    }

    /// Acrescenta o valor do instante `t`, s, e larga os que saíram da janela.
    pub fn por(&mut self, t: f64, valor: f64) {
        self.v.push_back((t, valor));
        while self.v.front().is_some_and(|(x, _)| t - x > self.segundos) {
            self.v.pop_front();
        }
    }

    /// Valores, do mais velho ao mais novo.
    pub fn valores(&self) -> Vec<f64> {
        self.v.iter().map(|x| x.1).collect()
    }

    /// Instantes e valores.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (f64, f64)> + '_ {
        self.v.iter().copied()
    }

    /// Média; `None` = vazia.
    pub fn media(&self) -> Option<f64> {
        (!self.v.is_empty()).then(|| self.v.iter().map(|x| x.1).sum::<f64>() / self.v.len() as f64)
    }

    /// Esvazia.
    pub fn limpar(&mut self) {
        self.v.clear();
    }
}

/// Partes do passo da simulação, na ordem em que o painel as mostra.
pub const PARTES_DO_PASSO: [&str; 6] = [
    "partículas e líquidos",
    "corpos rígidos",
    "personagens e navegação",
    "calor e transições",
    "regras do jogo",
    "eventos e o resto",
];

/// A parte (índice em [`PARTES_DO_PASSO`]) de uma fase de [`world::perfil::StepProfile`].
fn parte_da_fase(fase: &str) -> usize {
    let (gancho, nome) = fase.split_once(':').unwrap_or((fase, ""));
    match (gancho, nome) {
        ("clima", _) | ("sim", "Thermal") | (_, "materiais") => 3,
        (_, "corpos" | "nav") | ("sim", "Muscles") => 2,
        ("sim", _) | (_, "lod" | "assets") => 0,
        (_, "rigidos") => 1,
        (_, "jogo") => 4,
        _ => 5,
    }
}

/// Média de cada parte do passo, ms, na ordem de [`PARTES_DO_PASSO`].
pub fn partes_do_passo(fases: &[(String, f64)]) -> [f64; PARTES_DO_PASSO.len()] {
    let mut v = [0.0; PARTES_DO_PASSO.len()];
    for (f, ms) in fases {
        v[parte_da_fase(f)] += ms;
    }
    v
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn fases_do_passo_vao_para_a_parte_certa() {
        let f = |n: &str, ms: f64| (n.to_string(), ms);
        let v = partes_do_passo(&[
            f("sim:Fluid", 2.0),
            f("sim:Thermal", 0.5),
            f("antes_da_fisica:rigidos", 1.0),
            f("on_step:nav", 0.25),
            f("on_step:jogo", 0.125),
            f("on_step:extensao_nova", 4.0),
            f("eventos", 1.0),
        ]);
        assert_eq!(v, [2.0, 1.0, 0.25, 0.5, 0.125, 5.0]);
    }

    #[test]
    fn percentil_pelo_posto() {
        let mut v: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        assert_eq!(percentil(&mut v, 0.99), 99.0);
        assert_eq!(percentil(&mut v, 0.5), 50.0);
        assert_eq!(percentil(&mut [], 0.99), 0.0);
    }

    #[test]
    fn low_e_a_media_dos_mais_lentos() {
        // 990 quadros de 10 ms, 9 de 50 e 1 de 100
        let mut v = vec![10.0; 990];
        v.extend([50.0; 9]);
        v.insert(300, 100.0);
        let r = ResumoQuadros::de(&v);
        assert_eq!(r.piores_1_ms, Some(55.0));
        assert_eq!(r.piores_01_ms, Some(100.0));
        assert_eq!(r.low_01(), Some(10.0));
        // cem por segundo menos os quadros ruins, pela soma do tempo
        assert!((r.fps - 1000.0 * 1000.0 / (9900.0 + 450.0 + 100.0)).abs() < 1e-9);
    }

    #[test]
    fn sem_amostras_bastantes_nao_ha_numero() {
        assert_eq!(piores(&vec![10.0; MINIMO_1 - 1], 0.01), None);
        assert_eq!(piores(&vec![10.0; MINIMO_1], 0.01), Some(10.0));
        assert_eq!(piores(&vec![10.0; MINIMO_01 - 1], 0.001), None);
        assert_eq!(piores(&vec![10.0; MINIMO_01], 0.001), Some(10.0));
        assert_eq!(ResumoQuadros::de(&[]), ResumoQuadros::default());
    }

    #[test]
    fn janela_anda_com_o_tempo() {
        let mut j = JanelaMovel::nova(1.0);
        for i in 0..30 {
            j.por(f64::from(i) * 0.25, f64::from(i));
        }
        assert_eq!(j.valores(), [25.0, 26.0, 27.0, 28.0, 29.0]);
    }
}
