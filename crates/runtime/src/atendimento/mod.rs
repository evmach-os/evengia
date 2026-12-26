//! Atende o canal de controle ([`runtime::controle`]) uma vez por quadro, no laço da janela.
//!
//! O atendimento fala com o jogo só por [`JogoControlado`]: o jogo de verdade
//! (`crate::app`), a tela de carregamento e o jogo simulado dos testes. Pedidos que levam mais de
//! um quadro (entradas, menu, print, roteiro) ficam guardados aqui; soltar o atendimento
//! responde a todos com erro.

mod entradas;
mod registro;
mod roteiro;
#[cfg(test)]
mod testes;

pub use entradas::{EntradaQuadro, TocadorEntradas};

use crate::sequencia::Sequencia;
use crossbeam_channel::{Receiver, Sender, TryRecvError};
use registro::Registro;
use roteiro::Roteiro;
use runtime::controle::{
    AcaoMenu, DesempenhoJogo, EntradaJogo, EstadoInterface, EstadoJogo, EstadoRoteiro,
    MedidaForaDaTela, MundoJogo, Pedido, PedidoPendente, PrintJogo, Servidor,
};
use std::collections::VecDeque;
use std::sync::Arc;

/// Print em andamento: chega uma vez; canal fechado = a janela não entregou o quadro.
pub type PrintEmCurso = Receiver<Result<PrintJogo, String>>;

/// Para onde vão os quadros de uma sequência: o número e os pixels.
pub type DestinoDeQuadros = Sender<(u64, Arc<egui::ColorImage>)>;

/// Tempo para a janela entregar um print, s.
const PRAZO_PRINT_S: f64 = 10.0;
/// Quadros entre uma ação de menu e a resposta (a ação vale num quadro e a tela muda no outro).
const QUADROS_MENU: u64 = 2;
/// Tempo para a simulação dar vez a uma leitura do mundo, s.
const PRAZO_MUNDO_S: f64 = 5.0;
/// Expressões num pedido.
const EXPRESSOES_MAX: usize = 64;
/// Quadros entre leituras do log durante um roteiro.
const QUADROS_LOG: u64 = 15;

/// O que o canal de controle usa do jogo.
pub trait JogoControlado {
    /// Relógio de parede, s.
    fn agora(&self) -> f64;
    /// Quadro atual.
    fn quadro(&self) -> u64;
    /// Já dá para jogar (`Err` diz por que não).
    fn pronto(&self) -> Result<(), String>;
    /// Situação.
    fn estado(&self) -> EstadoJogo;
    /// Interface na tela.
    fn interface(&self) -> EstadoInterface;
    /// Aperta entradas neste quadro.
    fn apertar(&mut self, e: EntradaQuadro);
    /// Navega a interface neste quadro.
    fn menu(&mut self, a: &AcaoMenu) -> Result<(), String>;
    /// Pede o quadro final da janela.
    fn pedir_print(&mut self) -> PrintEmCurso;
    /// Pede os pixels do quadro final da janela, sem compactar.
    fn pedir_quadro(&mut self, destino: DestinoDeQuadros);
    /// Mede o quadro sem apresentar.
    fn fora_da_tela(&mut self, quadros: u32) -> Result<MedidaForaDaTela, String>;
    /// Medidas da janela.
    fn desempenho(&mut self, reiniciar: bool) -> DesempenhoJogo;
    /// Situação dos scripts C#.
    fn scripts(&self) -> api::ScriptStatus;
    /// Linhas de log do processo.
    fn linhas_log(&self) -> Vec<api::LogLine>;
    /// Número da última leitura do mundo (sobe quando o estado e as condições são refeitos).
    fn leitura(&self) -> u64;
    /// Valor de uma condição pedida em [`Atendimento::condicoes`], se já foi avaliada.
    fn condicao(&self, texto: &str) -> Option<Result<bool, String>>;
    /// Lê o mundo sem esperar: `None` = a simulação está no meio de um passo.
    fn mundo(
        &self,
        _expressoes: &[String],
        _inventario_de: Option<&str>,
    ) -> Option<Result<MundoJogo, String>> {
        Some(Err("nenhuma fase aberta".into()))
    }
    /// O jogo define como se vence.
    fn tem_regra_de_vitoria(&self) -> bool;
    /// A ação nomeada existe e aceita um valor só (`Err` diz o que usar).
    fn conferir_acao(&self, nome: &str) -> Result<(), String>;
    /// Fecha a janela.
    fn fechar(&mut self);
}

enum Espera {
    Interface(PedidoPendente, u64),
    Print(PedidoPendente, PrintEmCurso, f64),
    Mundo(PedidoPendente, Vec<String>, Option<String>, f64),
}

/// Atendimento do canal. A ordem dos campos importa: ao soltar, os pedidos guardados são
/// respondidos antes de o servidor fechar.
pub struct Atendimento {
    esperas: Vec<Espera>,
    entradas: Option<(TocadorEntradas, PedidoPendente)>,
    fila: VecDeque<(TocadorEntradas, PedidoPendente)>,
    sequencia: Option<(PedidoPendente, Sequencia)>,
    roteiro: Option<Roteiro>,
    ultimo_roteiro: EstadoRoteiro,
    registro: Registro,
    servidor: Servidor,
}

impl std::fmt::Debug for Atendimento {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Atendimento")
            .field("porta", &self.servidor.porta())
            .field("roteiro", &self.ultimo_roteiro.fase)
            .finish_non_exhaustive()
    }
}

impl Atendimento {
    /// Sobre um servidor aberto.
    pub fn new(servidor: Servidor) -> Self {
        Self {
            esperas: Vec::new(),
            entradas: None,
            fila: VecDeque::new(),
            sequencia: None,
            roteiro: None,
            ultimo_roteiro: EstadoRoteiro::default(),
            registro: Registro::default(),
            servidor,
        }
    }

    /// Condições que a próxima leitura do mundo precisa avaliar.
    pub fn condicoes(&self) -> Vec<String> {
        self.roteiro
            .as_ref()
            .map(Roteiro::condicoes)
            .unwrap_or_default()
    }

    /// Há entradas ou roteiro mandando no jogo agora.
    pub fn comandando(&self) -> bool {
        self.entradas.is_some() || self.roteiro.is_some()
    }

    /// Um quadro: recebe os pedidos novos e adianta os que estão em andamento.
    pub fn quadro(&mut self, jogo: &mut dyn JogoControlado) {
        self.resolver_esperas(jogo);
        while let Some(p) = self.servidor.proximo() {
            self.atender(p, jogo);
        }
        self.andar_sequencia(jogo);
        self.andar_entradas(jogo);
        self.andar_roteiro(jogo);
    }

    fn andar_sequencia(&mut self, jogo: &mut dyn JogoControlado) {
        let Some((p, mut s)) = self.sequencia.take() else {
            return;
        };
        if let Some(destino) = s.proximo() {
            jogo.pedir_quadro(destino);
        }
        match s.resultado(jogo.agora()) {
            None => self.sequencia = Some((p, s)),
            Some(Ok(r)) => p.responder(&r),
            Some(Err(m)) => p.recusar(m),
        }
    }

    fn resolver_esperas(&mut self, jogo: &mut dyn JogoControlado) {
        for e in std::mem::take(&mut self.esperas) {
            match e {
                Espera::Interface(p, ate) if jogo.quadro() >= ate => {
                    p.responder(&jogo.interface());
                }
                Espera::Interface(..) => self.esperas.push(e),
                Espera::Mundo(p, expressoes, de, prazo) => {
                    match jogo.mundo(&expressoes, de.as_deref()) {
                        Some(Ok(m)) => p.responder(&m),
                        Some(Err(m)) => p.recusar(m),
                        None if jogo.agora() >= prazo => {
                            p.recusar("a simulação não deu vez à leitura: tente de novo");
                        }
                        None => self.esperas.push(Espera::Mundo(p, expressoes, de, prazo)),
                    }
                }
                Espera::Print(p, rx, prazo) => match rx.try_recv() {
                    Ok(Ok(img)) => p.responder(&img),
                    Ok(Err(m)) => p.recusar(m),
                    Err(TryRecvError::Disconnected) => p.recusar(SEM_PRINT),
                    Err(TryRecvError::Empty) if jogo.agora() >= prazo => p.recusar(SEM_PRINT),
                    Err(TryRecvError::Empty) => self.esperas.push(Espera::Print(p, rx, prazo)),
                },
            }
        }
    }

    fn atender(&mut self, p: PedidoPendente, jogo: &mut dyn JogoControlado) {
        match p.pedido.clone() {
            Pedido::Estado => p.responder(&jogo.estado()),
            Pedido::Entrada { passos } => match self.preparar_entradas(&passos, jogo) {
                Ok(t) => self.fila.push_back((t, p)),
                Err(m) => p.recusar(m),
            },
            Pedido::Menu {
                acao: AcaoMenu::Ver,
            } => p.responder(&jogo.interface()),
            Pedido::Menu { acao } => {
                let r = self.livre(jogo).and_then(|()| jogo.menu(&acao));
                match r {
                    Ok(()) => self
                        .esperas
                        .push(Espera::Interface(p, jogo.quadro() + QUADROS_MENU)),
                    Err(m) => p.recusar(m),
                }
            }
            Pedido::Avaliar {
                expressoes,
                inventario_de,
            } => {
                if expressoes.len() > EXPRESSOES_MAX {
                    p.recusar(format!("até {EXPRESSOES_MAX} expressões por pedido"));
                    return;
                }
                if let Err(m) = jogo.pronto() {
                    p.recusar(m);
                    return;
                }
                let prazo = jogo.agora() + PRAZO_MUNDO_S;
                self.esperas
                    .push(Espera::Mundo(p, expressoes, inventario_de, prazo));
            }
            Pedido::Print => {
                let rx = jogo.pedir_print();
                self.esperas
                    .push(Espera::Print(p, rx, jogo.agora() + PRAZO_PRINT_S));
            }
            Pedido::Erros => {
                self.registro.atualizar(&jogo.linhas_log());
                p.responder(&self.registro.erros(&jogo.scripts()));
            }
            Pedido::Log {
                desde,
                nivel,
                limite,
            } => {
                self.registro.atualizar(&jogo.linhas_log());
                match self.registro.linhas(desde, &nivel, limite) {
                    Ok(l) => p.responder(&l),
                    Err(m) => p.recusar(m),
                }
            }
            Pedido::ForaDaTela { quadros } => {
                let r = jogo.pronto().and_then(|()| {
                    if (1..=2000).contains(&quadros) {
                        jogo.fora_da_tela(quadros)
                    } else {
                        Err("`quadros` vai de 1 a 2000".into())
                    }
                });
                match r {
                    Ok(m) => p.responder(&m),
                    Err(m) => p.recusar(m),
                }
            }
            Pedido::Sequencia { quadros, arquivo } => {
                if self.sequencia.is_some() {
                    p.recusar("há uma sequência em andamento");
                    return;
                }
                match Sequencia::nova(quadros, arquivo.as_ref(), jogo.agora()) {
                    Ok(s) => self.sequencia = Some((p, s)),
                    Err(m) => p.recusar(m),
                }
            }
            Pedido::Desempenho { reiniciar } => p.responder(&jogo.desempenho(reiniciar)),
            Pedido::RoteiroIniciar { roteiro } => {
                let r = self.livre(jogo).and_then(|()| {
                    if self.entradas.is_some() || !self.fila.is_empty() {
                        return Err("há entradas em andamento: espere a resposta delas".into());
                    }
                    Roteiro::new(roteiro, jogo.agora(), jogo.leitura())
                });
                match r {
                    Ok(mut r) => {
                        self.registro.atualizar(&jogo.linhas_log());
                        r.marcar_log(self.registro.ultimo());
                        self.ultimo_roteiro = r.estado(jogo.agora());
                        self.roteiro = Some(r);
                        p.responder(&self.ultimo_roteiro);
                    }
                    Err(m) => p.recusar(m),
                }
            }
            Pedido::RoteiroEstado => {
                if let Some(r) = self.roteiro.take() {
                    self.ultimo_roteiro = self.retratar(&r, jogo);
                    self.roteiro = Some(r);
                }
                p.responder(&self.ultimo_roteiro);
            }
            Pedido::RoteiroCancelar => {
                if let Some(mut r) = self.roteiro.take() {
                    r.cancelar();
                    self.ultimo_roteiro = self.retratar(&r, jogo);
                }
                p.responder(&self.ultimo_roteiro);
            }
            Pedido::Fechar => {
                p.responder(&jogo.estado());
                jogo.fechar();
            }
        }
    }

    /// O jogo está pronto e nenhum roteiro está rodando.
    fn livre(&self, jogo: &dyn JogoControlado) -> Result<(), String> {
        jogo.pronto()?;
        if self.roteiro.is_some() {
            return Err("há um roteiro rodando: espere o fim ou cancele".into());
        }
        Ok(())
    }

    fn preparar_entradas(
        &self,
        passos: &[EntradaJogo],
        jogo: &dyn JogoControlado,
    ) -> Result<TocadorEntradas, String> {
        self.livre(jogo)?;
        for a in passos.iter().flat_map(|p| p.acoes.keys()) {
            jogo.conferir_acao(a)?;
        }
        TocadorEntradas::new(passos)
    }

    fn andar_entradas(&mut self, jogo: &mut dyn JogoControlado) {
        if self.entradas.is_none() {
            self.entradas = self.fila.pop_front();
        }
        if let Some((t, _)) = &mut self.entradas {
            if let Some(e) = t.proximo() {
                jogo.apertar(e);
            } else if let Some((_, p)) = self.entradas.take() {
                p.responder(&jogo.estado());
            }
        }
    }

    /// Andamento do roteiro com os erros surgidos até agora.
    fn retratar(&mut self, r: &Roteiro, jogo: &dyn JogoControlado) -> EstadoRoteiro {
        self.registro.atualizar(&jogo.linhas_log());
        EstadoRoteiro {
            erros: self.registro.erros_depois(r.log_desde(), &jogo.scripts()),
            ..r.estado(jogo.agora())
        }
    }

    fn andar_roteiro(&mut self, jogo: &mut dyn JogoControlado) {
        let Some(mut r) = self.roteiro.take() else {
            return;
        };
        let erro = if r.quer_erros() && jogo.quadro().is_multiple_of(QUADROS_LOG) {
            self.registro.atualizar(&jogo.linhas_log());
            self.registro
                .erros_depois(r.log_desde(), &jogo.scripts())
                .into_iter()
                .next()
        } else {
            None
        };
        if !r.quadro(jogo, erro) {
            self.roteiro = Some(r);
            return;
        }
        self.ultimo_roteiro = self.retratar(&r, jogo);
        tracing::info!(
            "roteiro do canal de controle: {:?} ({})",
            self.ultimo_roteiro.fase,
            self.ultimo_roteiro.motivo
        );
    }
}

/// Resposta quando a janela não entrega o quadro.
const SEM_PRINT: &str =
    "a janela não entregou o quadro (sem superfície de desenho: sessão bloqueada ou placa parada?)";
