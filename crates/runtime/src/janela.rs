//! Tamanho exato da janela: `--janela LARGURAxALTURA` é a área de desenho em pixels da tela, em
//! qualquer escala do Windows. A janela só sabe a escala, o monitor e a moldura depois de nascer;
//! os primeiros quadros acertam o tamanho.

/// Quadros entre um pedido de tamanho e o seguinte (o sistema responde depois).
const ESPERA: u32 = 5;
/// Pedidos antes de aceitar o que o sistema deu.
const PEDIDOS_MAX: u32 = 6;

/// Como abrir a área pedida num monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plano {
    /// Tira a moldura (com ela, a área pedida não cabe).
    pub sem_moldura: bool,
    /// Nem sem moldura cabe.
    pub maior_que_o_monitor: bool,
    /// Canto da janela em relação ao do monitor: centralizada, sem sair pelo topo ou pela esquerda.
    pub canto: (i32, i32),
}

/// Decide a partir da área pedida, do monitor e do que a moldura soma (largura, altura), px.
pub fn planejar(area: (u32, u32), monitor: (u32, u32), moldura: (u32, u32)) -> Plano {
    let cabe = |extra: (u32, u32)| area.0 + extra.0 <= monitor.0 && area.1 + extra.1 <= monitor.1;
    let sem_moldura = !cabe(moldura);
    let extra = if sem_moldura { (0, 0) } else { moldura };
    let meio = |m: u32, a: u32| (m.saturating_sub(a) / 2) as i32;
    Plano {
        sem_moldura,
        maior_que_o_monitor: !cabe((0, 0)),
        canto: (
            meio(monitor.0, area.0 + extra.0),
            meio(monitor.1, area.1 + extra.1),
        ),
    }
}

/// O que fazer num quadro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passo {
    /// Pedir o tamanho (de novo).
    Pedir,
    /// Esperar o sistema.
    Esperar,
    /// Ficou do tamanho pedido.
    Pronta,
    /// O sistema não deu o tamanho pedido.
    Desistir,
}

/// Ajuste em andamento.
#[derive(Clone, Copy, Debug)]
pub struct Ajuste {
    /// Área pedida, px.
    pub area: (u32, u32),
    quadros: u32,
}

impl Ajuste {
    /// Ajuste para a área pedida.
    pub fn new(area: (u32, u32)) -> Self {
        Self { area, quadros: 0 }
    }

    /// Um quadro com a janela na área `atual`.
    pub fn quadro(&mut self, atual: (u32, u32)) -> Passo {
        let n = self.quadros;
        self.quadros += 1;
        // o primeiro pedido sai sempre: a moldura e o canto dependem dele
        if n > 0 && atual == self.area {
            Passo::Pronta
        } else if n >= ESPERA * PEDIDOS_MAX {
            Passo::Desistir
        } else if n.is_multiple_of(ESPERA) {
            Passo::Pedir
        } else {
            Passo::Esperar
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const MOLDURA: (u32, u32) = (16, 39);

    #[test]
    fn com_folga_fica_com_moldura_e_no_centro() {
        let p = planejar((1280, 720), (1920, 1080), MOLDURA);
        assert!(!p.sem_moldura && !p.maior_que_o_monitor);
        assert_eq!(p.canto, (312, 160));
    }

    #[test]
    fn full_hd_num_monitor_full_hd_perde_a_moldura() {
        let p = planejar((1920, 1080), (1920, 1080), MOLDURA);
        assert!(p.sem_moldura && !p.maior_que_o_monitor);
        assert_eq!(p.canto, (0, 0));
        // num 4K a mesma área cabe com moldura, qualquer que seja a escala
        assert!(!planejar((1920, 1080), (3840, 2160), (24, 58)).sem_moldura);
    }

    #[test]
    fn maior_que_o_monitor_nao_sai_pelo_topo() {
        let p = planejar((3840, 2160), (1920, 1080), MOLDURA);
        assert!(p.sem_moldura && p.maior_que_o_monitor);
        assert_eq!(p.canto, (0, 0));
    }

    #[test]
    fn insiste_ate_o_tamanho_sair_e_desiste_no_fim() {
        let mut a = Ajuste::new((1920, 1080));
        assert_eq!(a.quadro((2880, 1620)), Passo::Pedir);
        assert_eq!(a.quadro((2880, 1620)), Passo::Esperar);
        assert_eq!(a.quadro((1920, 1080)), Passo::Pronta);

        let mut a = Ajuste::new((9000, 9000));
        let passos: Vec<Passo> = (0..=ESPERA * PEDIDOS_MAX)
            .map(|_| a.quadro((1920, 1080)))
            .collect();
        assert_eq!(passos.last(), Some(&Passo::Desistir));
        let pedidos = passos.iter().filter(|p| **p == Passo::Pedir).count();
        assert_eq!(pedidos as u32, PEDIDOS_MAX);
    }
}
