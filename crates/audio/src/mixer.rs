//! Núcleo da mixagem, executado na thread de áudio (ou pelo renderizador offline).
//!
//! Regras de tempo real: nada aqui aloca, trava ou faz E/S depois da construção. Comandos
//! chegam por um canal limitado (`crossbeam_channel::bounded`, sem alocação em `try_recv`);
//! buffers que deixam de ser usados voltam à thread principal por outro canal limitado, para
//! que a desalocação nunca aconteça no callback.

use crate::buffer::SampleBuffer;
use crate::compartilhado::{
    Canal, Compartilhado, FALA_ESPERANDO, FALA_TERMINADA, FALA_TOCANDO, MAX_FALAS, MED_MASTER,
    MED_PRE, N_MEDIDORES,
};
use crate::dsp::{BLOCO, UmPolo, pan_potencia_constante};
use crate::erro::AudioError;
use crate::espacial::{ConfigEspacial, Listener};
use crate::evento::{AudioEvent, CategoriaMaterial, FonteId, OrigemVento};
use crate::master::{ConfigMaster, Master};
use crate::musica::{ComandoMusica, MusicaCore};
use crate::sintese::{
    Bip, Corrente, Fogo, Gerador, Impacto, Passo, Quebra, Raspagem, Respingo, TipoBip,
    TocadorAmostra, TocadorSom, Vento, nivel_impulso,
};
use crossbeam_channel::{Receiver, Sender, TrySendError};
use glam::Vec3;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Vozes do pool de interface.
const VOZES_INTERFACE: usize = 8;
/// Fontes contínuas registradas ao mesmo tempo.
pub(crate) const MAX_FONTES: usize = 128;
/// Sons em laço registrados ao mesmo tempo.
pub(crate) const MAX_LACOS: usize = 64;
/// Rampa de entrada de um laço que ganha (ou recupera) uma voz, s.
const ENTRADA_LACO_S: f32 = 0.01;
/// Máximo de comandos tratados por bloco (limita o trabalho do callback).
const COMANDOS_POR_BLOCO: usize = 256;
/// Tentativas de dar voz a fontes contínuas por bloco.
const ALOCACOES_FONTE_POR_BLOCO: usize = 2;

const PRIORIDADE_IMPACTO: f32 = 2.0;
const PRIORIDADE_QUEBRA: f32 = 3.0;
const PRIORIDADE_RESPINGO: f32 = 2.0;
const PRIORIDADE_PASSO: f32 = 1.0;
const PRIORIDADE_CONTINUA: f32 = 4.0;

/// Comando da thread principal para a thread de áudio.
pub(crate) enum Comando {
    /// Evento físico (nunca `AudioEvent::Interface`, tratado antes na thread principal).
    Fisico {
        evento: AudioEvent,
        semente: u64,
        oclusao: f32,
    },
    Interface {
        amostra: Option<Arc<SampleBuffer>>,
        tipo: TipoBip,
        hash: u64,
        ganho: f32,
    },
    Ouvinte(Listener),
    Oclusao {
        fonte: FonteId,
        fator: f32,
    },
    Musica(ComandoMusica),
    FalaTocar {
        slot: usize,
        geracao: u32,
        buffer: Arc<SampleBuffer>,
        inicio: i64,
        pos: Option<Vec3>,
        ganho: f32,
    },
    FalaParar {
        slot: usize,
        geracao: u32,
    },
    Duck {
        ganho: f32,
    },
    PararEfeitos,
    /// Som por amostra (o buffer já está na taxa de saída).
    SomTocar(SomNucleo),
    /// Para todo som da chave, com fade em quadros.
    SomParar {
        chave: u64,
        fade: f32,
    },
    /// Nova posição e/ou oclusão dos sons da chave.
    SomAtualizar {
        chave: u64,
        pos: Option<Vec3>,
        oclusao: Option<f32>,
    },
}

/// Pedido de som por amostra, já conferido e convertido pela thread principal.
pub(crate) struct SomNucleo {
    pub(crate) buffer: Arc<SampleBuffer>,
    /// 0 = sem chave.
    pub(crate) chave: u64,
    pub(crate) pos: Option<Vec3>,
    pub(crate) oclusao: f32,
    pub(crate) ganho: f32,
    pub(crate) tom: f32,
    pub(crate) canal: Canal,
    pub(crate) repetir: bool,
    /// Rampas, em quadros.
    pub(crate) entrada: f32,
    pub(crate) saida: f32,
    pub(crate) prioridade: f32,
}

/// Lado emissor da fila de comandos (clonável entre motor, diretor de música e falas).
#[derive(Clone)]
pub(crate) struct Enviador {
    tx: Sender<Comando>,
}

impl Enviador {
    pub(crate) fn novo(tx: Sender<Comando>) -> Self {
        Self { tx }
    }

    pub(crate) fn enviar(&self, c: Comando) -> Result<(), AudioError> {
        match self.tx.try_send(c) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(AudioError::FilaCheia(self.tx.len())),
            Err(TrySendError::Disconnected(_)) => Err(AudioError::Desconectado),
        }
    }
}

/// Devolve buffers à thread principal sem desalocar no callback.
struct Retorno {
    tx: Sender<Arc<SampleBuffer>>,
    lixo: Vec<Arc<SampleBuffer>>,
}

impl Retorno {
    fn devolver(&mut self, b: Arc<SampleBuffer>) {
        match self.tx.try_send(b) {
            Ok(()) => {}
            Err(TrySendError::Full(b)) | Err(TrySendError::Disconnected(b)) => {
                if self.lixo.len() < self.lixo.capacity() {
                    self.lixo.push(b);
                }
                // Último recurso (fila e reserva cheias): solta aqui mesmo.
            }
        }
    }

    fn escoar(&mut self) {
        while let Some(b) = self.lixo.pop() {
            if let Err(TrySendError::Full(b) | TrySendError::Disconnected(b)) = self.tx.try_send(b)
            {
                self.lixo.push(b);
                break;
            }
        }
    }
}

/// Pedido de início de uma voz.
struct InicioVoz {
    gerador: Gerador,
    canal: Canal,
    pos: Option<Vec3>,
    oclusao: f32,
    prioridade: f32,
    ganho: f32,
    fonte: Option<FonteId>,
    chave: u64,
    nivel: f32,
}

impl InicioVoz {
    fn descartar(self, ret: &mut Retorno) {
        if let Some(b) = self.gerador.em_buffer() {
            ret.devolver(b);
        }
    }
}

/// Uma voz do mixer.
struct Voz {
    gerador: Option<Gerador>,
    canal: Canal,
    pos: Option<Vec3>,
    oclusao: f32,
    prioridade: f32,
    ganho: f32,
    fonte: Option<FonteId>,
    /// Chave do som por amostra que ocupa (ou vai ocupar) a voz; 0 = nenhuma.
    chave: u64,
    gl: f32,
    gr: f32,
    primeiro: bool,
    filtro: UmPolo,
    nivel: f32,
    /// Saindo em fade de um bloco (roubada ou parada); depois começa `pendente`, se houver.
    saindo: bool,
    pendente: Option<InicioVoz>,
}

impl Voz {
    fn vazia() -> Self {
        Self {
            gerador: None,
            canal: Canal::Efeitos,
            pos: None,
            oclusao: 0.0,
            prioridade: 0.0,
            ganho: 1.0,
            fonte: None,
            chave: 0,
            gl: 0.0,
            gr: 0.0,
            primeiro: true,
            filtro: UmPolo::default(),
            nivel: 0.0,
            saindo: false,
            pendente: None,
        }
    }

    fn livre(&self) -> bool {
        self.gerador.is_none() && self.pendente.is_none()
    }

    fn iniciar(&mut self, i: InicioVoz) {
        self.gerador = Some(i.gerador);
        self.canal = i.canal;
        self.pos = i.pos;
        self.oclusao = i.oclusao;
        self.prioridade = i.prioridade;
        self.ganho = i.ganho;
        self.fonte = i.fonte;
        self.chave = i.chave;
        self.nivel = i.nivel;
        self.primeiro = true;
        self.saindo = false;
        self.filtro = UmPolo::default();
    }

    fn liberar(&mut self, ret: &mut Retorno) {
        if let Some(b) = self.gerador.take().and_then(Gerador::em_buffer) {
            ret.devolver(b);
        }
        self.fonte = None;
        self.chave = 0;
        self.saindo = false;
    }

    fn roubar(&mut self, i: InicioVoz, ret: &mut Retorno) {
        if let Some(antigo) = self.pendente.take() {
            antigo.descartar(ret);
        }
        self.fonte = i.fonte;
        self.chave = i.chave;
        self.saindo = true;
        self.pendente = Some(i);
    }

    /// Para o som por amostra que ocupa a voz, com fade em quadros.
    fn parar_som(&mut self, fade: f32, ret: &mut Retorno) {
        self.chave = 0;
        if self.saindo {
            // Ainda nem começou: basta desistir dele.
            if let Some(p) = self.pendente.take() {
                p.descartar(ret);
            }
        } else if let Some(Gerador::Som(t)) = &mut self.gerador {
            t.parar(fade);
        }
    }

    /// Fim do fade de saída: começa o pendente ou libera.
    fn substituir(&mut self, ret: &mut Retorno) {
        self.liberar(ret);
        if let Some(i) = self.pendente.take() {
            self.iniciar(i);
        }
    }

    fn pontuacao(&self) -> f32 {
        self.prioridade * self.nivel.max(1e-7)
    }
}

/// Aloca uma voz no pool: livre, ou rouba a de menor prioridade × audibilidade se a nova
/// pontuar mais. Devolve o índice; se recusar, descarta o pedido (devolvendo o buffer que ele
/// tiver) e devolve `None`.
fn alocar(
    pool: &mut [Voz],
    inicio: InicioVoz,
    pontuacao: f32,
    roubos: &mut u64,
    ret: &mut Retorno,
) -> Option<usize> {
    if let Some(i) = pool.iter().position(Voz::livre) {
        pool[i].iniciar(inicio);
        return Some(i);
    }
    let mut vitima = None;
    let mut menor = f32::MAX;
    for (i, v) in pool.iter().enumerate() {
        if v.saindo {
            continue;
        }
        let p = v.pontuacao();
        if p < menor {
            menor = p;
            vitima = Some(i);
        }
    }
    match vitima {
        Some(i) if menor < pontuacao => {
            pool[i].roubar(inicio, ret);
            *roubos += 1;
            Some(i)
        }
        _ => {
            inicio.descartar(ret);
            None
        }
    }
}

/// Se [`alocar`] aceitaria um pedido com esta pontuação.
fn ha_vaga(pool: &[Voz], pontuacao: f32) -> bool {
    pool.iter()
        .any(|v| v.livre() || (!v.saindo && v.pontuacao() < pontuacao))
}

/// Som em laço registrado. Como as fontes contínuas, pode ficar sem voz (inaudível ou roubado) e
/// volta a soar quando houver vaga.
struct Laco {
    som: Option<SomNucleo>,
    voz: Option<usize>,
}

impl Laco {
    fn chave(&self) -> u64 {
        self.som.as_ref().map_or(0, |s| s.chave)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TipoFonte {
    Fogo,
    Corrente,
    Vento,
    Raspagem(CategoriaMaterial),
}

/// Fonte contínua registrada (pode estar sem voz quando inaudível ou sem vaga: voz virtual).
#[derive(Clone, Copy, Debug)]
struct FonteContinua {
    id: Option<FonteId>,
    tipo: TipoFonte,
    pos: Vec3,
    /// Intensidade 0..1 (fogo, água, raspagem) ou velocidade m/s (vento).
    parametro: f32,
    rajadas: f32,
    oclusao: f32,
    voz: Option<usize>,
    semente: u64,
}

impl FonteContinua {
    const VAZIA: Self = Self {
        id: None,
        tipo: TipoFonte::Fogo,
        pos: Vec3::ZERO,
        parametro: 0.0,
        rajadas: 0.0,
        oclusao: 0.0,
        voz: None,
        semente: 0,
    };

    fn nivel_estimado(&self) -> f32 {
        match self.tipo {
            TipoFonte::Fogo => 0.15 + 0.5 * self.parametro,
            TipoFonte::Corrente => 0.1 + 0.4 * self.parametro,
            TipoFonte::Raspagem(_) => 0.05 + 0.5 * self.parametro,
            TipoFonte::Vento => Vento::nivel_para(self.parametro) * 3.0,
        }
    }
}

/// Uma fala tocando.
struct FalaCore {
    buffer: Option<Arc<SampleBuffer>>,
    geracao: u32,
    pos: i64,
    ganho: f32,
    espacial: Option<Vec3>,
    gl: f32,
    gr: f32,
    primeiro: bool,
}

impl FalaCore {
    fn vazia() -> Self {
        Self {
            buffer: None,
            geracao: 0,
            pos: 0,
            ganho: 1.0,
            espacial: None,
            gl: 0.0,
            gr: 0.0,
            primeiro: true,
        }
    }
}

/// Parâmetros fixos do núcleo.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConfigNucleo {
    pub(crate) max_vozes: usize,
    pub(crate) espacial: ConfigEspacial,
    pub(crate) master: ConfigMaster,
    pub(crate) duck_ganho: f32,
}

/// Núcleo da mixagem.
pub(crate) struct MixerCore {
    taxa: f32,
    rx: Receiver<Comando>,
    ret: Retorno,
    comp: Arc<Compartilhado>,
    ouvinte: Listener,
    espacial: ConfigEspacial,
    vozes: Vec<Voz>,
    ui: Vec<Voz>,
    fontes: Vec<FonteContinua>,
    lacos: Vec<Laco>,
    vento: Option<Vento>,
    musica: MusicaCore,
    falas: Vec<FalaCore>,
    duck_ganho: f32,
    duck_atual: f32,
    vol_atual: [f32; 5],
    bus_l: [[f32; BLOCO]; 4],
    bus_r: [[f32; BLOCO]; 4],
    tmp_l: [f32; BLOCO],
    tmp_r: [f32; BLOCO],
    saida_l: [f32; BLOCO],
    saida_r: [f32; BLOCO],
    master: Master,
    med_pico: [f32; N_MEDIDORES],
    med_soma: [f64; N_MEDIDORES],
    med_quadros: u64,
    reset_visto: u32,
    roubos: u64,
    descartes: u64,
    quadros: u64,
}

impl MixerCore {
    pub(crate) fn novo(
        taxa: u32,
        cfg: ConfigNucleo,
        rx: Receiver<Comando>,
        retorno: Sender<Arc<SampleBuffer>>,
        comp: Arc<Compartilhado>,
    ) -> Box<Self> {
        let taxa = taxa.max(8000) as f32;
        let vols = comp.volumes();
        let reset_visto = comp.reset.load(Ordering::Acquire);
        Box::new(Self {
            taxa,
            rx,
            ret: Retorno {
                tx: retorno,
                lixo: Vec::with_capacity(256),
            },
            comp,
            ouvinte: Listener::default(),
            espacial: cfg.espacial,
            vozes: (0..cfg.max_vozes.clamp(1, 256))
                .map(|_| Voz::vazia())
                .collect(),
            ui: (0..VOZES_INTERFACE).map(|_| Voz::vazia()).collect(),
            fontes: vec![FonteContinua::VAZIA; MAX_FONTES],
            lacos: (0..MAX_LACOS)
                .map(|_| Laco {
                    som: None,
                    voz: None,
                })
                .collect(),
            vento: None,
            musica: MusicaCore::novo(),
            falas: (0..MAX_FALAS).map(|_| FalaCore::vazia()).collect(),
            duck_ganho: cfg.duck_ganho.clamp(0.0, 1.0),
            duck_atual: 1.0,
            vol_atual: [
                vols.musica,
                vols.efeitos,
                vols.vozes,
                vols.interface,
                vols.master,
            ],
            bus_l: [[0.0; BLOCO]; 4],
            bus_r: [[0.0; BLOCO]; 4],
            tmp_l: [0.0; BLOCO],
            tmp_r: [0.0; BLOCO],
            saida_l: [0.0; BLOCO],
            saida_r: [0.0; BLOCO],
            master: Master::novo(cfg.master, taxa),
            med_pico: [0.0; N_MEDIDORES],
            med_soma: [0.0; N_MEDIDORES],
            med_quadros: 0,
            reset_visto,
            roubos: 0,
            descartes: 0,
            quadros: 0,
        })
    }

    /// Renderiza quadros estéreo intercalados (E, D, ...) em `saida`.
    pub(crate) fn render_intercalado(&mut self, saida: &mut [f32]) {
        let quadros = saida.len() / 2;
        let mut feito = 0;
        while feito < quadros {
            let n = (quadros - feito).min(BLOCO);
            self.processar_bloco(n);
            for i in 0..n {
                saida[(feito + i) * 2] = self.saida_l[i];
                saida[(feito + i) * 2 + 1] = self.saida_r[i];
            }
            feito += n;
        }
    }

    /// Renderiza um bloco de `n` ≤ [`BLOCO`] quadros e devolve (esquerdo, direito).
    pub(crate) fn render_bloco(&mut self, n: usize) -> (&[f32], &[f32]) {
        let n = n.min(BLOCO);
        self.processar_bloco(n);
        (&self.saida_l[..n], &self.saida_r[..n])
    }

    fn processar_comandos(&mut self) {
        for _ in 0..COMANDOS_POR_BLOCO {
            let Ok(c) = self.rx.try_recv() else {
                break;
            };
            match c {
                Comando::Fisico {
                    evento,
                    semente,
                    oclusao,
                } => self.evento_fisico(evento, semente, oclusao),
                Comando::Interface {
                    amostra,
                    tipo,
                    hash,
                    ganho,
                } => {
                    let gerador = match amostra {
                        Some(b) => Gerador::Amostra(TocadorAmostra::novo(b, false, 1.0)),
                        None => Gerador::Bip(Bip::novo(hash, tipo, self.taxa)),
                    };
                    let inicio = InicioVoz {
                        gerador,
                        canal: Canal::Interface,
                        pos: None,
                        oclusao: 0.0,
                        // Interface sempre ganha de sons de interface mais antigos.
                        prioridade: 10.0,
                        ganho: ganho.clamp(0.0, 4.0),
                        fonte: None,
                        chave: 0,
                        nivel: 1.0,
                    };
                    if alocar(&mut self.ui, inicio, 10.0, &mut self.roubos, &mut self.ret).is_none()
                    {
                        self.descartes += 1;
                    }
                }
                Comando::Ouvinte(l) => self.ouvinte = l,
                Comando::Oclusao { fonte, fator } => {
                    let fator = fator.clamp(0.0, 1.0);
                    if let Some(f) = self.fontes.iter_mut().find(|f| f.id == Some(fonte)) {
                        f.oclusao = fator;
                    }
                }
                Comando::Musica(m) => {
                    let ret = &mut self.ret;
                    self.musica.comando(m, &mut |b| ret.devolver(b));
                }
                Comando::FalaTocar {
                    slot,
                    geracao,
                    buffer,
                    inicio,
                    pos,
                    ganho,
                } => {
                    if slot >= MAX_FALAS {
                        self.ret.devolver(buffer);
                        continue;
                    }
                    let f = &mut self.falas[slot];
                    if let Some(b) = f.buffer.take() {
                        self.ret.devolver(b);
                    }
                    f.buffer = Some(buffer);
                    f.geracao = geracao;
                    f.pos = inicio;
                    f.ganho = ganho;
                    f.espacial = pos;
                    f.primeiro = true;
                    let s = &self.comp.falas[slot];
                    s.posicao.store(inicio, Ordering::Relaxed);
                    s.amplitude.store(0, Ordering::Relaxed);
                    s.estado.store(
                        if inicio < 0 {
                            FALA_ESPERANDO
                        } else {
                            FALA_TOCANDO
                        },
                        Ordering::Relaxed,
                    );
                    s.geracao.store(geracao, Ordering::Release);
                }
                Comando::FalaParar { slot, geracao } => {
                    if slot < MAX_FALAS && self.falas[slot].geracao == geracao {
                        if let Some(b) = self.falas[slot].buffer.take() {
                            self.ret.devolver(b);
                        }
                        self.comp.falas[slot]
                            .estado
                            .store(FALA_TERMINADA, Ordering::Release);
                    }
                }
                Comando::Duck { ganho } => self.duck_ganho = ganho.clamp(0.0, 1.0),
                Comando::PararEfeitos => {
                    for v in self.vozes.iter_mut().filter(|v| v.gerador.is_some()) {
                        if let Some(p) = v.pendente.take() {
                            p.descartar(&mut self.ret);
                        }
                        v.saindo = true;
                        v.fonte = None;
                        v.chave = 0;
                    }
                    for l in self.lacos.iter_mut() {
                        l.voz = None;
                        if let Some(som) = l.som.take() {
                            self.ret.devolver(som.buffer);
                        }
                    }
                    for f in self.fontes.iter_mut() {
                        *f = FonteContinua::VAZIA;
                    }
                    if let Some(v) = &mut self.vento {
                        v.liberar();
                    }
                }
                Comando::SomTocar(som) => self.som_tocar(som),
                Comando::SomParar { chave, fade } => self.som_parar(chave, fade),
                Comando::SomAtualizar {
                    chave,
                    pos,
                    oclusao,
                } => self.som_atualizar(chave, pos, oclusao),
            }
        }
    }

    fn som_tocar(&mut self, som: SomNucleo) {
        if som.repetir {
            self.laco_registrar(som);
            return;
        }
        let gd = som.pos.map_or(1.0, |p| self.ganho_distancia(p));
        if som.ganho * gd < 1e-4 {
            self.ret.devolver(som.buffer);
            return;
        }
        let nivel = 0.5 * som.ganho * gd;
        let pontuacao = som.prioridade * nivel;
        let pool = if som.canal == Canal::Interface {
            &mut self.ui
        } else {
            &mut self.vozes
        };
        let inicio = InicioVoz {
            canal: som.canal,
            pos: som.pos,
            oclusao: som.oclusao,
            prioridade: som.prioridade,
            ganho: som.ganho,
            fonte: None,
            chave: som.chave,
            nivel,
            gerador: Gerador::Som(TocadorSom::novo(
                som.buffer,
                som.tom,
                false,
                som.pos.is_some(),
                som.entrada,
                som.saida,
            )),
        };
        if alocar(pool, inicio, pontuacao, &mut self.roubos, &mut self.ret).is_none() {
            self.descartes += 1;
        }
    }

    fn laco_registrar(&mut self, som: SomNucleo) {
        if let Some(k) = self.lacos.iter().position(|l| l.chave() == som.chave) {
            let mesmo = self.lacos[k]
                .som
                .as_ref()
                .is_some_and(|a| Arc::ptr_eq(&a.buffer, &som.buffer));
            if mesmo {
                if let Some(antigo) = self.lacos[k].som.replace(som) {
                    self.ret.devolver(antigo.buffer);
                }
                return;
            }
            let fade = ENTRADA_LACO_S * self.taxa;
            self.som_parar(som.chave, fade);
        }
        match self.lacos.iter_mut().find(|l| l.som.is_none()) {
            Some(l) => {
                l.som = Some(som);
                l.voz = None;
            }
            None => {
                self.ret.devolver(som.buffer);
                self.descartes += 1;
            }
        }
    }

    fn som_parar(&mut self, chave: u64, fade: f32) {
        if chave == 0 {
            return;
        }
        for l in self.lacos.iter_mut().filter(|l| l.chave() == chave) {
            l.voz = None;
            if let Some(som) = l.som.take() {
                self.ret.devolver(som.buffer);
            }
        }
        for v in self.vozes.iter_mut().chain(self.ui.iter_mut()) {
            if v.chave == chave {
                v.parar_som(fade, &mut self.ret);
            }
        }
    }

    fn som_atualizar(&mut self, chave: u64, pos: Option<Vec3>, oclusao: Option<f32>) {
        if chave == 0 {
            return;
        }
        let lacos = self.lacos.iter_mut().filter_map(|l| l.som.as_mut());
        for som in lacos.filter(|s| s.chave == chave) {
            som.pos = pos.or(som.pos);
            som.oclusao = oclusao.unwrap_or(som.oclusao);
        }
        // Sons tocados uma vez (os laços copiam estes valores a cada bloco).
        for v in self.vozes.iter_mut().filter(|v| v.chave == chave) {
            // Um som sem posição continua centralizado.
            if !v.saindo && v.pos.is_some() {
                v.pos = pos.or(v.pos);
                v.oclusao = oclusao.unwrap_or(v.oclusao);
            }
        }
    }

    /// Mantém os laços ligados às suas vozes e dá voz aos que estão sem.
    fn atualizar_lacos(&mut self) {
        let mut tentativas = ALOCACOES_FONTE_POR_BLOCO;
        for k in 0..self.lacos.len() {
            let Laco {
                som: Some(som),
                voz: ligacao,
            } = &mut self.lacos[k]
            else {
                continue;
            };
            *ligacao = ligacao.filter(|v| {
                let voz = &self.vozes[*v];
                voz.chave == som.chave && !voz.livre()
            });
            if let Some(v) = *ligacao {
                let voz = &mut self.vozes[v];
                if !voz.saindo {
                    voz.pos = som.pos;
                    voz.oclusao = som.oclusao;
                    voz.ganho = som.ganho;
                    voz.canal = som.canal;
                    if let Some(Gerador::Som(t)) = &mut voz.gerador {
                        t.definir_tom(som.tom);
                    }
                }
                continue;
            }
            if tentativas == 0 {
                continue;
            }
            let gd = som.pos.map_or(1.0, |p| {
                self.espacial
                    .ganho_distancia((p - self.ouvinte.posicao).length())
            });
            let nivel = 0.5 * som.ganho * gd;
            let pontuacao = som.prioridade * nivel;
            if pontuacao <= 1e-4 || !ha_vaga(&self.vozes, pontuacao) {
                continue;
            }
            tentativas -= 1;
            let inicio = InicioVoz {
                gerador: Gerador::Som(TocadorSom::novo(
                    som.buffer.clone(),
                    som.tom,
                    true,
                    som.pos.is_some(),
                    som.entrada.max(ENTRADA_LACO_S * self.taxa),
                    0.0,
                )),
                canal: som.canal,
                pos: som.pos,
                oclusao: som.oclusao,
                prioridade: som.prioridade,
                ganho: som.ganho,
                fonte: None,
                chave: som.chave,
                nivel,
            };
            *ligacao = alocar(
                &mut self.vozes,
                inicio,
                pontuacao,
                &mut self.roubos,
                &mut self.ret,
            );
        }
    }

    fn ganho_distancia(&self, pos: Vec3) -> f32 {
        self.espacial
            .ganho_distancia((pos - self.ouvinte.posicao).length())
    }

    fn tocar_efeito(
        &mut self,
        gerador: Gerador,
        pos: Vec3,
        oclusao: f32,
        prioridade: f32,
        nivel: f32,
    ) {
        let gd = self.ganho_distancia(pos);
        let inicio = InicioVoz {
            gerador,
            canal: Canal::Efeitos,
            pos: Some(pos),
            oclusao,
            prioridade,
            ganho: 1.0,
            fonte: None,
            chave: 0,
            nivel: nivel * gd,
        };
        let pontuacao = prioridade * nivel * gd;
        if alocar(
            &mut self.vozes,
            inicio,
            pontuacao,
            &mut self.roubos,
            &mut self.ret,
        )
        .is_none()
        {
            self.descartes += 1;
        }
    }

    fn evento_fisico(&mut self, evento: AudioEvent, semente: u64, oclusao: f32) {
        let taxa = self.taxa;
        match evento {
            AudioEvent::Impacto {
                pos,
                impulso,
                categoria,
            } => {
                if categoria == CategoriaMaterial::Agua {
                    let v = (impulso.max(0.0) * 20.0).sqrt().min(15.0);
                    let g = Respingo::novo(v, 1.0, semente, taxa);
                    let n = g.nivel();
                    self.tocar_efeito(Gerador::Respingo(g), pos, oclusao, PRIORIDADE_RESPINGO, n);
                } else {
                    let n = nivel_impulso(impulso);
                    if n * self.ganho_distancia(pos) < 1e-4 {
                        return;
                    }
                    let g = Impacto::novo(categoria, impulso, 1.0, 1.0, semente, taxa);
                    self.tocar_efeito(Gerador::Impacto(g), pos, oclusao, PRIORIDADE_IMPACTO, n);
                }
            }
            AudioEvent::Quebra { pos, categoria } => {
                if self.ganho_distancia(pos) < 1e-4 {
                    return;
                }
                if categoria == CategoriaMaterial::Agua {
                    let g = Respingo::novo(5.0, 1.0, semente, taxa);
                    let n = g.nivel();
                    self.tocar_efeito(Gerador::Respingo(g), pos, oclusao, PRIORIDADE_QUEBRA, n);
                } else {
                    let g = Quebra::novo(categoria, semente, taxa);
                    let n = g.nivel();
                    self.tocar_efeito(Gerador::Quebra(g), pos, oclusao, PRIORIDADE_QUEBRA, n);
                }
            }
            AudioEvent::Respingo { pos, velocidade } => {
                if self.ganho_distancia(pos) < 1e-4 {
                    return;
                }
                let g = Respingo::novo(velocidade, 1.0, semente, taxa);
                let n = g.nivel();
                self.tocar_efeito(Gerador::Respingo(g), pos, oclusao, PRIORIDADE_RESPINGO, n);
            }
            AudioEvent::Passo {
                pos,
                categoria,
                intensidade,
            } => {
                if self.ganho_distancia(pos) < 1e-4 {
                    return;
                }
                let g = Passo::novo(categoria, intensidade, semente, taxa);
                let n = g.nivel();
                self.tocar_efeito(Gerador::Passo(g), pos, oclusao, PRIORIDADE_PASSO, n);
            }
            AudioEvent::FogoInicio {
                fonte,
                pos,
                intensidade,
            } => self.fonte_atualizar(
                fonte,
                TipoFonte::Fogo,
                pos,
                intensidade.clamp(0.0, 1.0),
                0.0,
                oclusao,
                semente,
                true,
            ),
            AudioEvent::FogoIntensidade {
                fonte,
                pos,
                intensidade,
            } => {
                if intensidade <= 0.0 {
                    self.fonte_encerrar(fonte);
                } else {
                    self.fonte_atualizar(
                        fonte,
                        TipoFonte::Fogo,
                        pos,
                        intensidade.clamp(0.0, 1.0),
                        0.0,
                        oclusao,
                        semente,
                        false,
                    );
                }
            }
            AudioEvent::FogoFim { fonte } => self.fonte_encerrar(fonte),
            AudioEvent::Vento {
                velocidade,
                rajadas,
                origem,
            } => match origem {
                OrigemVento::Global => {
                    if velocidade <= 0.0 {
                        if let Some(v) = &mut self.vento {
                            v.liberar();
                        }
                    } else {
                        match &mut self.vento {
                            Some(v) => v.definir(velocidade, rajadas),
                            None => {
                                self.vento =
                                    Some(Vento::novo(true, velocidade, rajadas, semente, taxa));
                            }
                        }
                    }
                }
                OrigemVento::Local { fonte, pos } => {
                    if velocidade <= 0.0 {
                        self.fonte_encerrar(fonte);
                    } else {
                        self.fonte_atualizar(
                            fonte,
                            TipoFonte::Vento,
                            pos,
                            velocidade,
                            rajadas,
                            oclusao,
                            semente,
                            false,
                        );
                    }
                }
            },
            AudioEvent::AguaCorrente { fonte, pos, vazao } => {
                if vazao <= 0.0 {
                    self.fonte_encerrar(fonte);
                } else {
                    let i = vazao / (vazao + 0.05);
                    self.fonte_atualizar(
                        fonte,
                        TipoFonte::Corrente,
                        pos,
                        i,
                        0.0,
                        oclusao,
                        semente,
                        false,
                    );
                }
            }
            AudioEvent::Raspagem {
                fonte,
                pos,
                categoria,
                intensidade,
            } => {
                if intensidade <= 0.0 {
                    self.fonte_encerrar(fonte);
                } else {
                    self.fonte_atualizar(
                        fonte,
                        TipoFonte::Raspagem(categoria),
                        pos,
                        intensidade.clamp(0.0, 1.0),
                        0.0,
                        oclusao,
                        semente,
                        false,
                    );
                }
            }
            // Resolvido na thread principal (o nome vira buffer ou bipe antes de chegar aqui).
            AudioEvent::Interface { .. } => {}
        }
    }

    fn fonte_atualizar(
        &mut self,
        id: FonteId,
        tipo: TipoFonte,
        pos: Vec3,
        parametro: f32,
        rajadas: f32,
        oclusao: f32,
        semente: u64,
        maximo: bool,
    ) {
        if let Some(f) = self.fontes.iter_mut().find(|f| f.id == Some(id)) {
            f.pos = pos;
            f.parametro = if maximo {
                f.parametro.max(parametro)
            } else {
                parametro
            };
            f.rajadas = rajadas;
            f.oclusao = oclusao;
            return;
        }
        match self.fontes.iter_mut().find(|f| f.id.is_none()) {
            Some(f) => {
                *f = FonteContinua {
                    id: Some(id),
                    tipo,
                    pos,
                    parametro,
                    rajadas,
                    oclusao,
                    voz: None,
                    semente,
                };
            }
            None => self.descartes += 1,
        }
    }

    fn fonte_encerrar(&mut self, id: FonteId) {
        let Some(f) = self.fontes.iter_mut().find(|f| f.id == Some(id)) else {
            return;
        };
        if let Some(v) = f.voz {
            let voz = &mut self.vozes[v];
            if voz.fonte == Some(id) {
                if let Some(g) = &mut voz.gerador {
                    g.liberar();
                }
                voz.fonte = None;
            }
        }
        *f = FonteContinua::VAZIA;
    }

    /// Mantém fontes contínuas ligadas às suas vozes e dá voz às que estão virtuais.
    fn atualizar_fontes(&mut self) {
        let mut tentativas = ALOCACOES_FONTE_POR_BLOCO;
        for k in 0..self.fontes.len() {
            let Some(id) = self.fontes[k].id else {
                continue;
            };
            if let Some(v) = self.fontes[k].voz {
                let voz = &self.vozes[v];
                if voz.fonte != Some(id) || voz.gerador.is_none() {
                    self.fontes[k].voz = None;
                }
            }
            let f = self.fontes[k];
            match f.voz {
                Some(v) => {
                    let voz = &mut self.vozes[v];
                    voz.pos = Some(f.pos);
                    voz.oclusao = f.oclusao;
                    if !voz.saindo
                        && let Some(g) = &mut voz.gerador
                    {
                        g.definir(f.parametro, f.rajadas);
                    }
                }
                None if tentativas > 0 => {
                    let gd = self.ganho_distancia(f.pos);
                    let nivel = f.nivel_estimado();
                    let pontuacao = PRIORIDADE_CONTINUA * nivel * gd;
                    if pontuacao <= 1e-4 {
                        continue;
                    }
                    tentativas -= 1;
                    let semente = f.semente.wrapping_add(self.quadros);
                    let gerador = match f.tipo {
                        TipoFonte::Fogo => {
                            Gerador::Fogo(Fogo::novo(f.parametro, semente, self.taxa))
                        }
                        TipoFonte::Corrente => {
                            Gerador::Corrente(Corrente::novo(f.parametro, semente, self.taxa))
                        }
                        TipoFonte::Raspagem(c) => {
                            Gerador::Raspagem(Raspagem::novo(c, f.parametro, semente, self.taxa))
                        }
                        TipoFonte::Vento => Gerador::Vento(Vento::novo(
                            false,
                            f.parametro,
                            f.rajadas,
                            semente,
                            self.taxa,
                        )),
                    };
                    let inicio = InicioVoz {
                        gerador,
                        canal: Canal::Efeitos,
                        pos: Some(f.pos),
                        oclusao: f.oclusao,
                        prioridade: PRIORIDADE_CONTINUA,
                        ganho: 1.0,
                        fonte: Some(id),
                        chave: 0,
                        nivel: nivel * gd,
                    };
                    // Sem vaga, a fonte continua virtual e tenta de novo nos próximos blocos.
                    if let Some(v) = alocar(
                        &mut self.vozes,
                        inicio,
                        pontuacao,
                        &mut self.roubos,
                        &mut self.ret,
                    ) {
                        self.fontes[k].voz = Some(v);
                    }
                }
                None => {}
            }
        }
    }

    fn processar_bloco(&mut self, n: usize) {
        self.ret.escoar();
        let reset = self.comp.reset.load(Ordering::Acquire);
        if reset != self.reset_visto {
            self.reset_visto = reset;
            self.med_pico = [0.0; N_MEDIDORES];
            self.med_soma = [0.0; N_MEDIDORES];
            self.med_quadros = 0;
            self.master.ganho_min = 1.0;
        }
        self.processar_comandos();
        self.atualizar_fontes();
        self.atualizar_lacos();

        for c in 0..4 {
            self.bus_l[c][..n].fill(0.0);
            self.bus_r[c][..n].fill(0.0);
        }

        // Efeitos e interface.
        let ctx = Contexto {
            taxa: self.taxa,
            ouvinte: self.ouvinte,
            espacial: self.espacial,
        };
        let mut ativas = render_vozes(
            &mut self.vozes,
            &ctx,
            &mut self.tmp_l,
            &mut self.tmp_r,
            &mut self.bus_l,
            &mut self.bus_r,
            n,
            &mut self.ret,
        );
        ativas += render_vozes(
            &mut self.ui,
            &ctx,
            &mut self.tmp_l,
            &mut self.tmp_r,
            &mut self.bus_l,
            &mut self.bus_r,
            n,
            &mut self.ret,
        );

        // Vento global (estéreo, sem posição).
        if let Some(v) = &mut self.vento {
            let vivo = v.render(&mut self.tmp_l[..n], &mut self.tmp_r[..n]);
            let e = Canal::Efeitos.indice();
            for i in 0..n {
                self.bus_l[e][i] += self.tmp_l[i];
                self.bus_r[e][i] += self.tmp_r[i];
            }
            if !vivo {
                self.vento = None;
            }
        }

        // Música.
        {
            let m = Canal::Musica.indice();
            let ret = &mut self.ret;
            self.musica
                .render(&mut self.bus_l[m][..n], &mut self.bus_r[m][..n], &mut |b| {
                    ret.devolver(b)
                });
        }

        // Falas.
        let falando = self.render_falas(n);

        // Duck da música enquanto há fala.
        let alvo_duck = if falando { self.duck_ganho } else { 1.0 };
        let tau = if alvo_duck < self.duck_atual {
            0.08
        } else {
            0.5
        };
        let c = 1.0 - (-(n as f32) / (tau * self.taxa)).exp();
        let duck_ini = self.duck_atual;
        let duck_fim = duck_ini + (alvo_duck - duck_ini) * c;
        self.duck_atual = duck_fim;

        // Volumes por canal (suavizados) e soma no master.
        let c_vol = 1.0 - (-(n as f32) / (0.03 * self.taxa)).exp();
        self.saida_l[..n].fill(0.0);
        self.saida_r[..n].fill(0.0);
        let inv_n = 1.0 / n as f32;
        for canal in 0..4 {
            let alvo = self.comp.volume(canal);
            let ini = self.vol_atual[canal];
            let fim = ini + (alvo - ini) * c_vol;
            self.vol_atual[canal] = fim;
            let (dini, dfim) = if canal == Canal::Musica.indice() {
                (duck_ini, duck_fim)
            } else {
                (1.0, 1.0)
            };
            let mut pico = 0.0f32;
            let mut soma = 0.0f64;
            for i in 0..n {
                let t = (i + 1) as f32 * inv_n;
                let g = (ini + (fim - ini) * t) * (dini + (dfim - dini) * t);
                let l = self.bus_l[canal][i] * g;
                let r = self.bus_r[canal][i] * g;
                pico = pico.max(l.abs()).max(r.abs());
                soma += (l * l + r * r) as f64;
                self.saida_l[i] += l;
                self.saida_r[i] += r;
            }
            self.med_pico[canal] = self.med_pico[canal].max(pico);
            self.med_soma[canal] += soma;
        }

        // Dinâmica do master e volume geral.
        let alvo_m = self.comp.volume(4);
        let ini_m = self.vol_atual[4];
        let fim_m = ini_m + (alvo_m - ini_m) * c_vol;
        self.vol_atual[4] = fim_m;
        let (mut pico_pre, mut soma_pre, mut pico_m, mut soma_m) = (0.0f32, 0.0f64, 0.0f32, 0.0f64);
        let teto = self.master.teto();
        for i in 0..n {
            let (l, r) = (self.saida_l[i], self.saida_r[i]);
            pico_pre = pico_pre.max(l.abs()).max(r.abs());
            soma_pre += (l * l + r * r) as f64;
            let (ol, or) = self.master.processar(l, r);
            let g = ini_m + (fim_m - ini_m) * (i + 1) as f32 * inv_n;
            let ol = (ol * g).clamp(-teto, teto);
            let or = (or * g).clamp(-teto, teto);
            pico_m = pico_m.max(ol.abs()).max(or.abs());
            soma_m += (ol * ol + or * or) as f64;
            self.saida_l[i] = ol;
            self.saida_r[i] = or;
        }
        self.med_pico[MED_PRE] = self.med_pico[MED_PRE].max(pico_pre);
        self.med_soma[MED_PRE] += soma_pre;
        self.med_pico[MED_MASTER] = self.med_pico[MED_MASTER].max(pico_m);
        self.med_soma[MED_MASTER] += soma_m;
        self.med_quadros += n as u64;
        self.quadros += n as u64;

        self.publicar(ativas);
    }

    /// Mistura as falas no canal de vozes; devolve se alguma está soando.
    fn render_falas(&mut self, n: usize) -> bool {
        let vz = Canal::Vozes.indice();
        let mut falando = false;
        for (slot, f) in self.falas.iter_mut().enumerate() {
            let Some(buffer) = f.buffer.as_ref() else {
                continue;
            };
            let q = buffer.quadros() as i64;
            let estereo_direto = f.espacial.is_none() && buffer.canais() == 2;
            let (gl_alvo, gr_alvo) = match f.espacial {
                Some(p) => {
                    let e = self.espacial.calcular(&self.ouvinte, p, 0.0);
                    (
                        e.ganho * e.esquerdo * f.ganho,
                        e.ganho * e.direito * f.ganho,
                    )
                }
                None if estereo_direto => (f.ganho, f.ganho),
                None => {
                    let (a, b) = pan_potencia_constante(0.0);
                    (a * f.ganho, b * f.ganho)
                }
            };
            if f.primeiro {
                f.gl = gl_alvo;
                f.gr = gr_alvo;
                f.primeiro = false;
            }
            let dl = (gl_alvo - f.gl) / n as f32;
            let dr = (gr_alvo - f.gr) / n as f32;
            let mut soma = 0.0f32;
            let mut tocadas = 0u32;
            for i in 0..n {
                if f.pos < 0 {
                    f.pos += 1;
                    continue;
                }
                if f.pos >= q {
                    break;
                }
                let gl = f.gl + dl * (i + 1) as f32;
                let gr = f.gr + dr * (i + 1) as f32;
                let (a, b) = buffer.quadro(f.pos as usize);
                if estereo_direto {
                    self.bus_l[vz][i] += a * gl;
                    self.bus_r[vz][i] += b * gr;
                    soma += 0.5 * (a * a + b * b);
                } else {
                    let s = if buffer.canais() == 2 {
                        0.5 * (a + b)
                    } else {
                        a
                    };
                    self.bus_l[vz][i] += s * gl;
                    self.bus_r[vz][i] += s * gr;
                    soma += s * s;
                }
                tocadas += 1;
                f.pos += 1;
            }
            f.gl = gl_alvo;
            f.gr = gr_alvo;
            let s = &self.comp.falas[slot];
            s.posicao.store(f.pos, Ordering::Relaxed);
            let amp = if tocadas > 0 {
                (soma / tocadas as f32).sqrt()
            } else {
                0.0
            };
            s.amplitude.store(amp.to_bits(), Ordering::Relaxed);
            if f.pos >= q {
                s.estado.store(FALA_TERMINADA, Ordering::Release);
                if let Some(b) = f.buffer.take() {
                    self.ret.devolver(b);
                }
            } else if f.pos >= 0 {
                s.estado.store(FALA_TOCANDO, Ordering::Release);
                falando = true;
            } else {
                s.estado.store(FALA_ESPERANDO, Ordering::Release);
            }
        }
        falando
    }

    fn publicar(&mut self, ativas: u32) {
        let c = &self.comp;
        for i in 0..N_MEDIDORES {
            c.medidores[i]
                .pico
                .store(self.med_pico[i].to_bits(), Ordering::Relaxed);
            c.medidores[i]
                .soma_q
                .store(self.med_soma[i].to_bits(), Ordering::Relaxed);
        }
        c.ganho_min
            .store(self.master.ganho_min.to_bits(), Ordering::Relaxed);
        c.vozes_ativas.store(ativas, Ordering::Relaxed);
        let fontes = self.fontes.iter().filter(|f| f.id.is_some()).count() as u32;
        c.fontes.store(fontes, Ordering::Relaxed);
        c.roubos.store(self.roubos, Ordering::Relaxed);
        c.descartes.store(self.descartes, Ordering::Relaxed);
        c.duck.store(self.duck_atual.to_bits(), Ordering::Relaxed);
        c.quadros_total.store(self.quadros, Ordering::Relaxed);
        for (i, (e, g)) in self.musica.decks().iter().enumerate() {
            c.decks_estado[i].store(e.indice(), Ordering::Relaxed);
            c.decks_ganho[i].store(g.to_bits(), Ordering::Relaxed);
        }
        c.quadros_medidos.store(self.med_quadros, Ordering::Release);
    }
}

/// Contexto de espacialização de um bloco.
struct Contexto {
    taxa: f32,
    ouvinte: Listener,
    espacial: ConfigEspacial,
}

/// Renderiza e mistura um pool de vozes nos barramentos; devolve quantas soaram.
#[allow(clippy::too_many_arguments)]
fn render_vozes(
    vozes: &mut [Voz],
    ctx: &Contexto,
    tmp_l: &mut [f32; BLOCO],
    tmp_r: &mut [f32; BLOCO],
    bus_l: &mut [[f32; BLOCO]; 4],
    bus_r: &mut [[f32; BLOCO]; 4],
    n: usize,
    ret: &mut Retorno,
) -> u32 {
    let mut ativas = 0;
    let inv_n = 1.0 / n as f32;
    for voz in vozes.iter_mut() {
        let Some(g) = voz.gerador.as_mut() else {
            continue;
        };
        ativas += 1;
        let estereo = g.estereo();
        let vivo = g.render(&mut tmp_l[..n], &mut tmp_r[..n]);
        let (mut gl_alvo, mut gr_alvo, corte) = match voz.pos {
            Some(p) => {
                let e = ctx.espacial.calcular(&ctx.ouvinte, p, voz.oclusao);
                (
                    e.ganho * e.esquerdo * voz.ganho,
                    e.ganho * e.direito * voz.ganho,
                    e.corte_hz,
                )
            }
            None if estereo => (voz.ganho, voz.ganho, 20_000.0),
            None => {
                let (a, b) = pan_potencia_constante(0.0);
                (a * voz.ganho, b * voz.ganho, 20_000.0)
            }
        };
        if voz.saindo {
            gl_alvo = 0.0;
            gr_alvo = 0.0;
        }
        if voz.primeiro {
            voz.gl = gl_alvo;
            voz.gr = gr_alvo;
            voz.primeiro = false;
        }
        let filtrar = !estereo && corte < 18_000.0;
        if filtrar {
            voz.filtro.ajustar(corte, ctx.taxa);
        }
        let c = voz.canal.indice();
        let (dl, dr) = ((gl_alvo - voz.gl) * inv_n, (gr_alvo - voz.gr) * inv_n);
        let mut soma = 0.0f32;
        for i in 0..n {
            let gl = voz.gl + dl * (i + 1) as f32;
            let gr = voz.gr + dr * (i + 1) as f32;
            if estereo {
                let (a, b) = (tmp_l[i], tmp_r[i]);
                bus_l[c][i] += a * gl;
                bus_r[c][i] += b * gr;
                soma += 0.5 * (a * a + b * b);
            } else {
                let mut s = tmp_l[i];
                if filtrar {
                    s = voz.filtro.passa_baixa(s);
                } else {
                    voz.filtro.definir(s);
                }
                bus_l[c][i] += s * gl;
                bus_r[c][i] += s * gr;
                soma += s * s;
            }
        }
        voz.filtro.limpar_desnormais();
        voz.gl = gl_alvo;
        voz.gr = gr_alvo;
        voz.nivel = (soma * inv_n).sqrt() * gl_alvo.max(gr_alvo);
        if voz.saindo {
            voz.substituir(ret);
        } else if !vivo {
            voz.liberar(ret);
        }
    }
    ativas
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::analise::medir;
    use crate::compartilhado::Volumes;
    use crossbeam_channel::bounded;

    const TAXA: u32 = 48_000;

    struct Banca {
        core: Box<MixerCore>,
        env: Enviador,
        comp: Arc<Compartilhado>,
        /// Mantém o canal de devolução aberto.
        _ret: Receiver<Arc<SampleBuffer>>,
    }

    fn banca(max_vozes: usize) -> Banca {
        let (tx, rx) = bounded(1024);
        let (ret_tx, ret_rx) = bounded(1024);
        let comp = Arc::new(Compartilhado::novo(Volumes::default()));
        let cfg = ConfigNucleo {
            max_vozes,
            espacial: ConfigEspacial::default(),
            master: ConfigMaster::default(),
            duck_ganho: 0.3,
        };
        Banca {
            core: MixerCore::novo(TAXA, cfg, rx, ret_tx, comp.clone()),
            env: Enviador::novo(tx),
            comp,
            _ret: ret_rx,
        }
    }

    impl Banca {
        fn enviar(&self, c: Comando) {
            self.env.enviar(c).expect("fila");
        }

        fn render(&mut self, quadros: usize) -> Vec<f32> {
            let mut v = vec![0.0; quadros * 2];
            self.core.render_intercalado(&mut v);
            v
        }
    }

    /// Buffer de amplitude constante: qualquer descontinuidade aparece como degrau.
    fn constante(segundos: f32) -> Arc<SampleBuffer> {
        let n = (segundos * TAXA as f32) as usize;
        Arc::new(SampleBuffer::mono(TAXA, vec![0.2; n]).expect("buffer"))
    }

    fn som(buffer: Arc<SampleBuffer>, chave: u64, repetir: bool) -> SomNucleo {
        SomNucleo {
            buffer,
            chave,
            pos: None,
            oclusao: 0.0,
            ganho: 1.0,
            tom: 1.0,
            canal: Canal::Efeitos,
            repetir,
            entrada: 0.0,
            saida: 0.0,
            prioridade: 3.0,
        }
    }

    #[test]
    fn laco_toca_ate_parar_pela_chave_sem_degrau() {
        let mut b = banca(8);
        b.enviar(Comando::SomTocar(som(constante(0.05), 7, true)));
        b.render(TAXA as usize / 4);
        assert!(medir(&b.render(4800)).rms > 0.05);
        // Outra chave não para este som.
        b.enviar(Comando::SomParar {
            chave: 8,
            fade: 480.0,
        });
        assert!(medir(&b.render(4800)).rms > 0.05);
        b.enviar(Comando::SomParar {
            chave: 7,
            fade: 480.0,
        });
        let v = b.render(4800);
        assert!(
            v.chunks(2)
                .zip(v.chunks(2).skip(1))
                .all(|(p, q)| (p[0] - q[0]).abs() < 0.01)
        );
        assert!(medir(&b.render(4800)).pico < 1e-4);
        assert_eq!(b.comp.niveis().vozes_ativas, 0);
    }

    #[test]
    fn mesmo_laco_pedido_de_novo_nao_dobra() {
        let mut b = banca(8);
        let buf = constante(0.05);
        for _ in 0..3 {
            b.enviar(Comando::SomTocar(som(buf.clone(), 7, true)));
        }
        b.render(4800);
        assert_eq!(b.comp.niveis().vozes_ativas, 1);
    }

    #[test]
    fn voz_mais_fraca_e_roubada_e_laco_volta() {
        let mut b = banca(1);
        let mut fraco = som(constante(0.05), 1, true);
        fraco.ganho = 0.1;
        b.enviar(Comando::SomTocar(fraco));
        b.render(1280);
        b.enviar(Comando::SomTocar(som(constante(0.1), 2, false)));
        b.render(1280);
        assert_eq!(b.core.vozes[0].chave, 2);
        assert_eq!(b.comp.niveis().vozes_roubadas, 1);
        // Um som ainda mais fraco não tira o forte.
        let mut fraquinho = som(constante(0.1), 3, false);
        fraquinho.ganho = 0.01;
        b.enviar(Comando::SomTocar(fraquinho));
        b.render(128);
        assert_eq!(b.core.vozes[0].chave, 2);
        // Quando o forte acaba, o laço roubado recupera a voz.
        b.render(TAXA as usize / 5);
        assert_eq!(b.core.vozes[0].chave, 1);
    }

    #[test]
    fn laco_longe_ganha_voz_ao_se_aproximar() {
        let mut b = banca(4);
        let mut longe = som(constante(0.05), 5, true);
        longe.pos = Some(Vec3::new(500.0, 0.0, 0.0));
        b.enviar(Comando::SomTocar(longe));
        b.render(1280);
        assert_eq!(b.comp.niveis().vozes_ativas, 0);
        b.enviar(Comando::SomAtualizar {
            chave: 5,
            pos: Some(Vec3::new(1.0, 0.0, 0.0)),
            oclusao: None,
        });
        let v = b.render(4800);
        assert_eq!(b.comp.niveis().vozes_ativas, 1);
        // À direita do ouvinte.
        let e = crate::analise::medir_canal(&v, 2, 0).rms;
        let d = crate::analise::medir_canal(&v, 2, 1).rms;
        assert!(d > e, "direita {d}, esquerda {e}");
    }
}
