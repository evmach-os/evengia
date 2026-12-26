//! Contador de quadros: média, percentis e pior quadro da janela recente.

/// Quadros guardados (10 s a 60 fps).
const JANELA: usize = 600;

/// Resumo dos quadros recentes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResumoRitmo {
    /// Quadros por segundo pela média.
    pub fps: f32,
    /// Média, ms.
    pub media_ms: f32,
    /// Metade dos quadros levou até isto, ms.
    pub p50_ms: f32,
    /// 95% dos quadros levaram até isto, ms (o que `EngineHandle::informar_quadro` pede).
    pub p95_ms: f32,
    /// 99% dos quadros levaram até isto, ms.
    pub p99_ms: f32,
    /// Pior quadro, ms.
    pub pior_ms: f32,
    /// Quadros medidos.
    pub quadros: usize,
}

/// Tempos dos últimos quadros. Registre o intervalo entre apresentações, não o tempo de CPU.
#[derive(Clone, Debug, Default)]
pub struct ContadorQuadros {
    tempos: Vec<f32>,
    proximo: usize,
}

impl ContadorQuadros {
    /// Registra um quadro, ms.
    pub fn registrar(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        if self.tempos.len() < JANELA {
            self.tempos.push(ms);
        } else {
            self.tempos[self.proximo] = ms;
        }
        self.proximo = (self.proximo + 1) % JANELA;
    }

    /// Esquece os quadros (troca de cena).
    pub fn limpar(&mut self) {
        self.tempos.clear();
        self.proximo = 0;
    }

    /// Resumo da janela.
    pub fn resumo(&self) -> ResumoRitmo {
        let n = self.tempos.len();
        if n == 0 {
            return ResumoRitmo::default();
        }
        let mut v = self.tempos.clone();
        v.sort_by(f32::total_cmp);
        let p = |q: f32| v[((q * n as f32).ceil() as usize).clamp(1, n) - 1];
        let media = v.iter().sum::<f32>() / n as f32;
        ResumoRitmo {
            fps: if media > 0.0 { 1000.0 / media } else { 0.0 },
            media_ms: media,
            p50_ms: p(0.5),
            p95_ms: p(0.95),
            p99_ms: p(0.99),
            pior_ms: v[n - 1],
            quadros: n,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentis_da_janela() {
        let mut c = ContadorQuadros::default();
        assert_eq!(c.resumo(), ResumoRitmo::default());
        for _ in 0..98 {
            c.registrar(10.0);
        }
        c.registrar(20.0);
        c.registrar(50.0);
        let r = c.resumo();
        assert_eq!(
            (r.p50_ms, r.p99_ms, r.pior_ms, r.quadros),
            (10.0, 20.0, 50.0, 100)
        );
        for _ in 0..JANELA {
            c.registrar(5.0);
        }
        assert_eq!(c.resumo().pior_ms, 5.0);
        assert_eq!(c.resumo().fps, 200.0);
    }
}
