//! A tela de carregamento por cima do jogo: entra em toda troca de fase e só sai quando a imagem está completa.
//! Enquanto cobre, a simulação fica parada e o desenho do mundo segue por baixo.

/// Escurecer a cena antiga, s.
const ESCURECER: f32 = 0.15;
/// Abrir a nova, s.
const ABRIR: f32 = 0.25;
/// Abaixo disto a troca é só um escurecer e clarear, sem barra nem texto, s.
const MOSTRAR: f32 = 0.35;
/// Quanto a tela espera por uma imagem que não termina, depois de o mundo estar pronto, s.
const PRAZO: f32 = 20.0;
/// Quadros que a imagem tem de seguir completa depois dos primeiros passos da fase: é neles que o roteiro de abertura
/// toma a câmera, e o lugar novo pode ter o que montar.
const DEPOIS_DOS_PASSOS: u32 = 4;
/// Parte da barra que cabe à troca do mundo; o resto é da imagem.
const DO_MUNDO: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fase {
    Escurecendo,
    Coberta,
    Abrindo,
}

/// O que falta neste quadro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Falta {
    /// O mundo ainda está sendo trocado.
    Mundo,
    /// O mundo está pronto, e da imagem faltam `.0` de `.1` partes.
    Imagem(u32, u32),
}

/// O que aconteceu neste quadro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Aconteceu {
    Nada,
    /// A imagem está completa e a fase nunca andou: dê os primeiros passos dela ainda por baixo. Uma vez.
    PrimeirosPassos,
    /// O mundo passou do prazo e ainda não ficou pronto: não há o que mostrar no lugar, só avisar. Uma vez.
    Demora,
    /// Começou a abrir: o jogo passa a valer. `.0` = o prazo venceu com a imagem incompleta.
    Abriu(bool),
    /// Saiu de todo.
    Acabou,
}

#[derive(Clone, Debug)]
pub(super) struct Cobertura {
    fase: Fase,
    na_fase: f32,
    /// Desde o pedido, s.
    total: f32,
    /// Esperando o mundo, s.
    mundo: f32,
    /// Esperando só a imagem, s.
    imagem: f32,
    /// Quadros completos desde os primeiros passos; `None` = ainda não pedidos.
    depois: Option<u32>,
    /// Maior fração já mostrada: a barra não anda para trás.
    fracao: f32,
}

impl Cobertura {
    /// A troca começa agora, com a cena antiga ainda na tela.
    pub(super) fn nova() -> Self {
        Self {
            fase: Fase::Escurecendo,
            na_fase: 0.0,
            total: 0.0,
            mundo: 0.0,
            imagem: 0.0,
            depois: None,
            fracao: 0.0,
        }
    }

    /// Continua a tela que cobria a abertura do programa, há `segundos` na frente do jogador.
    pub(super) fn da_abertura(segundos: f32) -> Self {
        Self {
            fase: Fase::Coberta,
            total: segundos.max(MOSTRAR),
            fracao: DO_MUNDO,
            ..Self::nova()
        }
    }

    /// O jogador voltou a um lugar cuja imagem falta montar: tapa já, sem escurecer.
    pub(super) fn ja_tapada() -> Self {
        Self {
            fase: Fase::Coberta,
            ..Self::nova()
        }
    }

    /// O mundo mudou antes de a tela acabar de escurecer: tapa tudo já.
    pub(super) fn tapar_ja(&mut self) {
        if self.fase == Fase::Escurecendo {
            self.fase = Fase::Coberta;
            self.na_fase = 0.0;
        }
    }

    /// Outra troca pedida com esta ainda na tela.
    pub(super) fn cobrir_de_novo(&mut self) {
        if self.fase == Fase::Abrindo {
            let escuro = self.opacidade();
            *self = Self::nova();
            self.na_fase = escuro * ESCURECER;
        }
    }

    /// Tapa tudo: o mundo por baixo pode mudar.
    pub(super) fn tapa(&self) -> bool {
        self.fase == Fase::Coberta
    }

    /// O jogo ainda não vale.
    pub(super) fn segura(&self) -> bool {
        self.fase != Fase::Abrindo
    }

    /// 0 = não se vê, 1 = tapa tudo.
    pub(super) fn opacidade(&self) -> f32 {
        match self.fase {
            Fase::Escurecendo => (self.na_fase / ESCURECER).min(1.0),
            Fase::Coberta => 1.0,
            Fase::Abrindo => 1.0 - (self.na_fase / ABRIR).min(1.0),
        }
    }

    /// Mostra nome, barra e dica: só em troca que demora.
    pub(super) fn com_texto(&self) -> bool {
        self.total >= MOSTRAR && self.fase != Fase::Escurecendo
    }

    pub(super) fn fracao(&self) -> f32 {
        self.fracao
    }

    pub(super) fn segundos(&self) -> f32 {
        self.total
    }

    /// Quanto foi do mundo e quanto foi da imagem, s.
    pub(super) fn partes(&self) -> (f32, f32) {
        (self.mundo, self.imagem)
    }

    /// Anda `dt` segundos de relógio. `no_zero` = a fase é jogada desde o começo e não deu passo nenhum.
    pub(super) fn andar(&mut self, dt: f32, falta: Falta, no_zero: bool) -> Aconteceu {
        // um quadro longo não pula o esmaecer
        self.na_fase += dt.min(0.05);
        self.total += dt;
        match self.fase {
            Fase::Escurecendo => {
                if self.na_fase >= ESCURECER {
                    self.fase = Fase::Coberta;
                    self.na_fase = 0.0;
                }
                Aconteceu::Nada
            }
            Fase::Coberta => {
                let (feito, pronta) = match falta {
                    // sem fração de verdade: chega perto sem encostar
                    Falta::Mundo => (DO_MUNDO * self.total / (self.total + 2.0), false),
                    Falta::Imagem(faltam, total) => {
                        self.imagem += dt;
                        let f = 1.0 - faltam as f32 / total.max(faltam).max(1) as f32;
                        (DO_MUNDO + (1.0 - DO_MUNDO) * f, faltam == 0)
                    }
                };
                self.fracao = self.fracao.max(feito);
                if falta == Falta::Mundo {
                    self.mundo += dt;
                    if (self.mundo - dt..self.mundo).contains(&PRAZO) {
                        return Aconteceu::Demora;
                    }
                }
                let venceu = self.imagem >= PRAZO && (!pronta || no_zero && self.depois.is_some());
                if pronta && !venceu {
                    match &mut self.depois {
                        None if no_zero => {
                            self.depois = Some(0);
                            return Aconteceu::PrimeirosPassos;
                        }
                        // os passos pedidos ainda não chegaram à tela
                        Some(_) if no_zero => return Aconteceu::Nada,
                        Some(n) if *n < DEPOIS_DOS_PASSOS => {
                            *n += 1;
                            return Aconteceu::Nada;
                        }
                        _ => {}
                    }
                } else if let Some(n) = &mut self.depois {
                    *n = 0;
                }
                if pronta || venceu {
                    self.fase = Fase::Abrindo;
                    self.na_fase = 0.0;
                    return Aconteceu::Abriu(venceu);
                }
                Aconteceu::Nada
            }
            Fase::Abrindo if self.na_fase >= ABRIR => Aconteceu::Acabou,
            Fase::Abrindo => Aconteceu::Nada,
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn andar_ate(c: &mut Cobertura, falta: Falta, que: Aconteceu, limite: f32) -> f32 {
        let mut t = 0.0;
        while c.andar(DT, falta, false) != que {
            t += DT;
            assert!(t < limite, "{c:?}");
        }
        t
    }

    #[test]
    fn so_abre_com_a_imagem_completa_e_a_barra_nao_volta() {
        let mut c = Cobertura::nova();
        let mut antes = 0.0;
        // o total cresce no começo, quando os arquivos revelam o que mais há para ler
        for falta in [
            Falta::Mundo,
            Falta::Imagem(5, 10),
            Falta::Imagem(30, 40),
            Falta::Imagem(1, 40),
        ] {
            for _ in 0..30 {
                assert_eq!(c.andar(DT, falta, false), Aconteceu::Nada);
                assert!(c.segura() && c.fracao() >= antes);
                antes = c.fracao();
            }
            assert!(c.tapa() && c.opacidade() == 1.0);
        }
        assert_eq!(
            c.andar(DT, Falta::Imagem(0, 40), false),
            Aconteceu::Abriu(false)
        );
        assert!(!c.segura());
        andar_ate(&mut c, Falta::Imagem(0, 0), Aconteceu::Acabou, 0.5);
        assert_eq!(c.opacidade(), 0.0);
    }

    #[test]
    fn os_primeiros_passos_da_fase_ficam_por_baixo() {
        let pronta = Falta::Imagem(0, 9);
        let mut c = Cobertura::da_abertura(1.0);
        assert_eq!(c.andar(DT, pronta, true), Aconteceu::PrimeirosPassos);
        for _ in 0..5 {
            assert_eq!(c.andar(DT, pronta, true), Aconteceu::Nada);
        }
        // a câmera foi para outro lugar, e lá falta coisa
        assert_eq!(c.andar(DT, pronta, false), Aconteceu::Nada);
        assert_eq!(c.andar(DT, Falta::Imagem(2, 9), false), Aconteceu::Nada);
        for _ in 0..DEPOIS_DOS_PASSOS {
            assert_eq!(c.andar(DT, pronta, false), Aconteceu::Nada);
            assert!(c.tapa());
        }
        assert_eq!(c.andar(DT, pronta, false), Aconteceu::Abriu(false));
        // passos que nunca chegam não prendem o jogador
        let mut c = Cobertura::da_abertura(1.0);
        c.andar(DT, pronta, true);
        let mut t = 0.0;
        while c.andar(DT, pronta, true) != Aconteceu::Abriu(true) {
            t += DT;
            assert!(t < PRAZO + 1.0);
        }
    }

    #[test]
    fn troca_curta_nao_mostra_texto() {
        let mut c = Cobertura::nova();
        for _ in 0..12 {
            c.andar(DT, Falta::Mundo, false);
            assert!(!c.com_texto());
        }
        assert!(c.tapa());
        assert_eq!(
            c.andar(DT, Falta::Imagem(0, 3), false),
            Aconteceu::Abriu(false)
        );
    }

    #[test]
    fn imagem_que_nunca_termina_vence_o_prazo_mas_mundo_demorado_nao() {
        let mut c = Cobertura::nova();
        let mut avisos = 0;
        for _ in 0..60 * 60 {
            avisos += match c.andar(DT, Falta::Mundo, false) {
                Aconteceu::Demora => 1,
                a => {
                    assert_eq!(a, Aconteceu::Nada);
                    0
                }
            };
        }
        assert_eq!(avisos, 1);
        let t = andar_ate(&mut c, Falta::Imagem(1, 9), Aconteceu::Abriu(true), 30.0);
        assert!((PRAZO - 0.5..PRAZO + 0.5).contains(&t), "{t}");
    }

    #[test]
    fn mundo_novo_no_meio_do_escurecer_tapa_na_hora() {
        let mut c = Cobertura::nova();
        c.andar(DT, Falta::Mundo, false);
        assert!(c.opacidade() < 1.0);
        c.tapar_ja();
        assert!(c.tapa() && c.opacidade() == 1.0);
        assert_eq!(
            c.andar(DT, Falta::Imagem(0, 1), false),
            Aconteceu::Abriu(false)
        );
        // já abrindo, não fecha de novo
        c.tapar_ja();
        assert!(!c.tapa());
    }

    #[test]
    fn pedido_no_meio_da_abertura_escurece_de_onde_estava() {
        let mut c = Cobertura::da_abertura(3.0);
        assert!(c.tapa() && c.com_texto());
        assert_eq!(
            c.andar(DT, Falta::Imagem(0, 0), false),
            Aconteceu::Abriu(false)
        );
        c.andar(DT, Falta::Imagem(0, 0), false);
        let antes = c.opacidade();
        assert!(antes < 1.0);
        c.cobrir_de_novo();
        assert!(c.segura() && (c.opacidade() - antes).abs() < 0.01);
    }
}
