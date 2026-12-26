//! Dois relógios: o jogo e os corpos rígidos em todo passo, as partículas a cada `divisor` passos, em
//! voo, sem que o jogo espere por elas (`docs/CONTRATO-PRIORIDADES.md`).
//!
//! Aqui ficam a agenda ([`Ciclo`]) e a entrega do impulso do intervalo ([`Parcelas`]). Nenhuma das duas
//! lê o relógio da máquina: se o resultado está pronto vem de fora, e a resposta ([`Resolucao`]) é gravada
//! como entrada para o replay repetir.

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Quem sofre primeiro quando falta tempo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Camada {
    /// Jogador, o que ele usa e o que o toca: todo passo, sempre.
    Principal,
    /// Corpos rígidos, personagens e regras: todo passo.
    Necessaria,
    /// Partículas do `Sim` principal.
    Normal,
    /// Regiões reduzidas, clima, navegação, streaming.
    Pesada,
}

/// Passos do jogo por passo das partículas, do mais fiel ao mais barato.
pub const DIVISORES: [u32; 5] = [1, 2, 3, 4, 8];

/// Adiamentos seguidos que sobem o divisor.
const ADIAMENTOS_MAX: u32 = 2;

/// Ciclos em que a força retida some depois do passo marcado.
const CICLOS_DE_QUEDA: f32 = 2.0;

/// O divisor permitido igual ou logo acima do pedido.
pub fn divisor_valido(pedido: u32) -> u32 {
    let ultimo = DIVISORES[DIVISORES.len() - 1];
    DIVISORES
        .into_iter()
        .find(|d| *d >= pedido)
        .unwrap_or(ultimo)
}

/// O que fazer com as partículas no começo de um passo do jogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acao {
    /// Nada: o voo continua.
    Seguir,
    /// Não havia voo: lançar um passo de `passos` passos do jogo.
    Lancar {
        /// Duração.
        passos: u32,
    },
    /// Aplicar o resultado (esperando por ele, no replay) e lançar o seguinte.
    AplicarELancar {
        /// Duração do próximo.
        passos: u32,
    },
    /// Era o passo marcado e o resultado não chegou: o jogo segue.
    Adiar,
}

/// O que aconteceu num passo marcado: entrada gravada do replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolucao {
    /// O resultado foi aplicado.
    Aplicado,
    /// Foi adiado.
    Adiado,
}

/// Agenda dos passos de um conjunto de partículas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ciclo {
    divisor: u32,
    /// Vale no próximo lançamento.
    pedido: u32,
    /// Passo do jogo em que o resultado deve entrar.
    marcado: Option<u64>,
    /// Primeiro passo marcado do voo (sem os adiamentos): a força retida vale inteira até ele.
    devido: u64,
    adiamentos: u32,
    antecipado: bool,
}

impl Default for Ciclo {
    fn default() -> Self {
        Self {
            divisor: 1,
            pedido: 1,
            marcado: None,
            devido: 0,
            adiamentos: 0,
            antecipado: false,
        }
    }
}

impl Ciclo {
    /// Divisor do voo atual.
    pub fn divisor(&self) -> u32 {
        self.divisor
    }

    /// Troca o divisor a partir do próximo lançamento.
    pub fn pedir_divisor(&mut self, divisor: u32) {
        self.pedido = divisor_valido(divisor);
    }

    /// Contato novo e forte com o jogador: aplica no primeiro passo em que estiver pronto.
    pub fn antecipar(&mut self) {
        self.antecipado = self.marcado.is_some();
    }

    /// Este passo pede uma resolução (é o marcado, ou houve antecipação)?
    pub fn decide(&self, passo: u64) -> bool {
        self.marcado.is_some_and(|m| passo >= m || self.antecipado)
    }

    /// Começo de um passo do jogo. `pronto`: o resultado pode ser aplicado sem esperar.
    pub fn no_passo(&mut self, passo: u64, pronto: bool) -> Acao {
        let Some(marcado) = self.marcado else {
            return Acao::Lancar {
                passos: self.lancar(passo),
            };
        };
        if !self.decide(passo) {
            return Acao::Seguir;
        }
        if pronto {
            return Acao::AplicarELancar {
                passos: self.lancar(passo),
            };
        }
        if passo < marcado {
            // antecipado, mas ainda não chegou: continua valendo o passo marcado
            return Acao::Seguir;
        }
        self.adiar(marcado);
        Acao::Adiar
    }

    /// Como [`Self::no_passo`], repetindo o que foi gravado (o resultado é esperado se preciso).
    pub fn repetir(&mut self, passo: u64, gravado: Option<Resolucao>) -> Acao {
        match (self.marcado, gravado) {
            (None, _) => Acao::Lancar {
                passos: self.lancar(passo),
            },
            (Some(_), Some(Resolucao::Aplicado)) => Acao::AplicarELancar {
                passos: self.lancar(passo),
            },
            (Some(m), Some(Resolucao::Adiado)) => {
                self.adiar(m);
                Acao::Adiar
            }
            (Some(_), None) => Acao::Seguir,
        }
    }

    /// Quanto da força retida ainda vale (1 até o passo devido; depois cai até 0 em dois ciclos).
    pub fn validade(&self, passo: u64) -> f32 {
        if self.marcado.is_none() {
            return 0.0;
        }
        let atraso = passo.saturating_sub(self.devido) as f32;
        (1.0 - atraso / (CICLOS_DE_QUEDA * self.divisor as f32)).max(0.0)
    }

    fn lancar(&mut self, passo: u64) -> u32 {
        self.divisor = self.pedido;
        self.devido = passo + u64::from(self.divisor);
        self.marcado = Some(self.devido);
        self.adiamentos = 0;
        self.antecipado = false;
        self.divisor
    }

    fn adiar(&mut self, marcado: u64) {
        self.adiamentos += 1;
        self.marcado = Some(marcado + u64::from(self.divisor));
        if self.adiamentos.is_multiple_of(ADIAMENTOS_MAX) {
            self.pedir_divisor(self.pedido.max(self.divisor) + 1);
        }
    }
}

/// Impulso de um intervalo das partículas, entregue ao corpo em parcelas iguais: a soma é o que ele
/// recebeu. Para sólidos sem apoio; empuxo e arrasto são recalculados a cada passo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Parcelas {
    impulso: Vec3,
    torque: Vec3,
    restam: u32,
}

impl Parcelas {
    /// Chegou o impulso de um intervalo, a entregar em `passos` passos. O que faltava do anterior vai
    /// junto.
    pub fn receber(&mut self, impulso: Vec3, torque: Vec3, passos: u32) {
        self.impulso += impulso;
        self.torque += torque;
        self.restam = passos.max(1);
    }

    /// Impulso e torque deste passo.
    pub fn entregar(&mut self) -> (Vec3, Vec3) {
        if self.restam == 0 {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        if self.restam == 1 {
            return {
                self.restam = 0;
                (
                    std::mem::take(&mut self.impulso),
                    std::mem::take(&mut self.torque),
                )
            };
        }
        let k = 1.0 / self.restam as f32;
        let (i, t) = (self.impulso * k, self.torque * k);
        self.impulso -= i;
        self.torque -= t;
        self.restam -= 1;
        (i, t)
    }
}
