//! Apertos e solturas na ordem em que aconteceram. Quem olha só o estado das teclas no começo do quadro perde
//! os apertos quando o quadro demora: soltar e apertar de novo dentro dele parece uma tecla segurada.
//! Aqui cada entrada muda no máximo uma vez por quadro, e o que sobrou vale nos seguintes.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Mudanças guardadas por entrada. Além disso, some um par (soltar e apertar) dos mais novos: a ação não pode
/// continuar segundos depois de a pessoa parar.
const GUARDADAS: usize = 8;

/// Estado das entradas de um dispositivo (teclado, mouse ou controle).
#[derive(Clone, Debug, Default)]
pub struct Apertos {
    apertadas: BTreeSet<String>,
    pendentes: BTreeMap<String, VecDeque<bool>>,
}

impl Apertos {
    /// Anda um quadro. `mudancas` = (nome, apertou) deste quadro, na ordem, repetições incluídas;
    /// `segurando` = o que está apertado no fim dele, que vale quando não há mudança guardada (a janela
    /// perde o foco sem avisar cada tecla). Devolve o que conta como apertado neste quadro.
    pub fn quadro(
        &mut self,
        mudancas: impl IntoIterator<Item = (String, bool)>,
        segurando: &BTreeSet<String>,
    ) -> &BTreeSet<String> {
        for (nome, apertou) in mudancas {
            let atual = self.apertadas.contains(&nome);
            let fila = self.pendentes.entry(nome).or_default();
            if fila.back().copied().unwrap_or(atual) == apertou {
                continue;
            }
            fila.push_back(apertou);
            if fila.len() > GUARDADAS {
                fila.truncate(GUARDADAS - 1);
            }
        }
        self.pendentes.retain(|_, f| !f.is_empty());
        let mut agora: BTreeSet<String> = segurando
            .iter()
            .filter(|n| !self.pendentes.contains_key(*n))
            .cloned()
            .collect();
        for (nome, fila) in &mut self.pendentes {
            if fila.pop_front() == Some(true) {
                agora.insert(nome.clone());
            }
        }
        self.apertadas = agora;
        &self.apertadas
    }

    /// Esquece o que estava guardado (a janela perdeu o foco).
    pub fn esquecer(&mut self) {
        self.pendentes.clear();
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn e(x: &[bool]) -> Vec<(String, bool)> {
        x.iter().map(|a| ("e".to_string(), *a)).collect()
    }

    /// Apertos que o jogo vê em vários quadros: (mudanças, segurando no fim).
    fn contar(a: &mut Apertos, quadros: &[(&[bool], bool)]) -> usize {
        let mut antes = a.apertadas.contains("e");
        let mut n = 0;
        for (m, seg) in quadros {
            let seg: BTreeSet<String> = seg.then(|| "e".to_string()).into_iter().collect();
            let agora = a.quadro(e(m), &seg).contains("e");
            n += usize::from(agora && !antes);
            antes = agora;
        }
        n
    }

    #[test]
    fn quadro_longo_nao_engole_apertos() {
        // soltou e apertou de novo dentro do mesmo quadro
        let q: [(&[bool], bool); 4] = [
            (&[true], true),
            (&[false, true], true),
            (&[], true),
            (&[false], false),
        ];
        assert_eq!(contar(&mut Apertos::default(), &q), 2);
        // dois toques inteiros num quadro só
        let q: [(&[bool], bool); 5] = [
            (&[true, false, true, false], false),
            (&[], false),
            (&[], false),
            (&[], false),
            (&[], false),
        ];
        let mut a = Apertos::default();
        assert_eq!(contar(&mut a, &q), 2);
        assert!(a.apertadas.is_empty() && a.pendentes.is_empty());
        // um toque em cada um de dois quadros seguidos
        let q: [(&[bool], bool); 4] = [
            (&[true, false], false),
            (&[true, false], false),
            (&[], false),
            (&[], false),
        ];
        assert_eq!(contar(&mut Apertos::default(), &q), 2);
    }

    #[test]
    fn segurar_e_um_aperto_e_a_fila_tem_limite() {
        // a repetição do teclado não conta
        let q: [(&[bool], bool); 3] = [(&[true], true), (&[true, true], true), (&[true], true)];
        let mut a = Apertos::default();
        assert_eq!(contar(&mut a, &q), 1);
        // perdeu o foco sem evento de soltura
        assert!(a.quadro([], &BTreeSet::new()).is_empty());
        let muitos: Vec<bool> = (0..100).map(|i| i % 2 == 0).collect();
        let mut q: Vec<(&[bool], bool)> = vec![(&muitos, false)];
        q.resize(40, (&[], false));
        assert_eq!(contar(&mut a, &q), GUARDADAS / 2);
        assert!(a.apertadas.is_empty());
    }
}
