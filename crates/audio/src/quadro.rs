//! Ligação entre o quadro publicado do mundo e o áudio.
//!
//! [`SomDoQuadro`] recebe, uma vez por passo novo, os [`WorldEvent`] já copiados e o ouvinte. Nunca
//! abre o `World` nem espera por ele. Eventos tratados:
//!
//! | Evento | Efeito | Dados lidos |
//! | --- | --- | --- |
//! | `audio.play` | toca arquivo, receita ou laço | `som`, `arquivo`, `sintese`, `pos`, `volume`, `tom`, `canal`, `repetir`, `chave` |
//! | `audio.stop` | para pela chave, com fade | `chave` |
//! | `music.state` | troca a trilha | `estado`, `transicao_s` |
//! | `dialog.line` | fala com áudio, no ponto certo | `audio`, `dialogo` |
//! | `dialog.end`, `respawn` | encerra falas | |
//! | `body.step` | passo pelo material | `pos`, `material`, `massa`, `umidade` ou `liquido` (opcionais) |
//! | `contato.inicio` | batida entre corpos rígidos | `pos`, `velocidade`, `impulso`, `material`, `material_alvo` |
//! | `contato.mantido` | raspagem, enquanto o par repete o evento | `pos`, `velocidade`, `forca`, `material`, `material_alvo` |
//! | `modelo.trincou`, `modelo.quebrou` | vidro | `pos`, ou onde está a origem |
//! | físicos (`WorldEvent::fisica`) | impactos, quebras, respingos, fogo | |
//!
//! `alcance`, em `audio.play`, é até onde os inimigos escutam; não muda a mixagem.
//!
//! Material líquido vale como líquido nos passos e respingos: os de fase líquida (água, lama) e os
//! granulares cuja reologia escoa na umidade informada (areia encharcada). Sem umidade no evento,
//! um granular conta como líquido onde a simulação acabou de registrar respingo dele.

use crate::buffer::SampleBuffer;
use crate::compartilhado::Canal;
use crate::engine::{AudioEngine, BackendAtivo, hash_nome};
use crate::erro::AudioError;
use crate::espacial::Listener;
use crate::evento::{
    AudioEvent, CategoriaMaterial, ConversorEventos, FonteId, OrigemVento, normalizar,
    velocidade_de_impulso,
};
use crate::musica::{EstadoMusica, MusicRules, Transicao};
use crate::receitas;
use crate::sintese::impulso_de_nivel;
use crate::som::{FADE_PARADA_S, PedidoSom};
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use glam::Vec3;
use sim_core::{DetRng, FLUIDITY_LIQUID, MaterialId, MaterialParams, Phase, SimEvent};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use world::{ProjectPaths, Value, WorldEvent};

/// Tempo de jogo que precisa voltar para um passo menor contar como retorno a um checkpoint, e não
/// como um quadro antigo repetido, s.
const VOLTA_NO_TEMPO_S: f64 = 0.25;
/// Quanto dura a marca de "aqui o granular está escoando" deixada por um respingo, s.
const MOLHADO_S: f64 = 1.5;
/// Rampas de um som contínuo tocado uma vez só, s.
const PONTAS_CONTINUO_S: f32 = 0.15;
/// Um laço acompanha a entidade de origem se começou a até esta distância dela, m.
const DISTANCIA_SEGUIR: f32 = 1.0;

/// Batida mais fraca que isto não soa, J.
const BATIDA_MIN_J: f32 = 2.0;
/// Silêncio de um par depois de uma batida: o corpo que treme no lugar não vira metralhadora, s.
const BATIDA_ESPERA_S: f64 = 0.08;
/// A física avisa a cada 0,1 s que o par ainda raspa; sem aviso por este tempo, acabou, s.
const RASPA_FIM_S: f64 = 0.25;
/// Potência do atrito em que a raspagem está a meio volume, W.
const RASPA_MEIA_W: f32 = 1500.0;
/// Atrito suposto na conta da potência.
const RASPA_ATRITO: f32 = 0.4;

/// Configuração de [`SomDoQuadro`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfigSomDoQuadro {
    /// Semente das receitas, trilhas e variações de passo.
    pub semente: u64,
    /// Usa as trilhas de [`receitas::musica()`] quando o projeto não traz regras de música.
    pub trilhas_sintetizadas: bool,
    /// Som instantâneo mais velho que isto (passos acumulados num engasgo) não toca, s.
    pub atraso_maximo_s: f64,
}

impl Default for ConfigSomDoQuadro {
    fn default() -> Self {
        Self {
            semente: 0x50AD_0000_51E5,
            trilhas_sintetizadas: true,
            atraso_maximo_s: 0.5,
        }
    }
}

/// O que o áudio precisa saber de um material.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialSonoro {
    /// Nome do material.
    pub nome: String,
    /// Timbre.
    pub categoria: CategoriaMaterial,
    /// Parâmetros físicos (decidem quando ele escoa).
    pub fisica: MaterialParams,
}

impl MaterialSonoro {
    /// Material com a categoria tirada do campo `sound` ou, se ela não disser nada, do nome.
    pub fn novo(nome: &str, som: &str, fisica: MaterialParams) -> Self {
        let mut categoria = CategoriaMaterial::de_nome(som);
        if categoria == CategoriaMaterial::Generico {
            categoria = CategoriaMaterial::de_nome(nome);
        }
        Self {
            nome: nome.to_string(),
            categoria,
            fisica,
        }
    }

    /// Se o material escoa como líquido com esta umidade (sem umidade, vale o material seco).
    pub fn liquido(&self, umidade: Option<f32>) -> bool {
        match self.fisica.default_phase {
            Phase::Liquid => true,
            Phase::Gas => false,
            Phase::Solid => {
                self.fisica.granular
                    && umidade.is_some_and(|u| {
                        self.fisica.rheology_at(u.max(0.0)).fluidity >= FLUIDITY_LIQUID
                    })
            }
        }
    }

    /// Categoria usada nos eventos físicos.
    fn categoria_fisica(&self) -> CategoriaMaterial {
        if self.liquido(None) {
            CategoriaMaterial::Agua
        } else {
            self.categoria
        }
    }
}

impl From<&materials::MaterialDef> for MaterialSonoro {
    fn from(d: &materials::MaterialDef) -> Self {
        Self::novo(&d.name, &d.sound, d.physics)
    }
}

/// Som de passo de um material, tirado das regras do jogo.
#[derive(Clone, Debug, PartialEq)]
pub struct SomDePasso {
    /// Arquivos relativos ao projeto; com vários, um é sorteado a cada passo.
    pub arquivos: Vec<String>,
    /// Receita de [`receitas`], usada quando não há arquivo.
    pub sintese: String,
    /// Volume, 0..4.
    pub volume: f32,
    /// Variação sorteada do tom (0,1 = ±10%).
    pub variacao_tom: f32,
}

impl Default for SomDePasso {
    fn default() -> Self {
        Self {
            arquivos: Vec::new(),
            sintese: String::new(),
            volume: 0.8,
            variacao_tom: 0.05,
        }
    }
}

/// Um passo novo do mundo, visto pelo áudio.
#[derive(Clone, Copy)]
pub struct EntradaSom<'a> {
    /// Número do passo.
    pub passo: u64,
    /// Tempo de jogo, s.
    pub tempo_s: f64,
    /// Eventos do passo. Se o chamador pulou passos, pode juntar aqui os eventos de todos eles, em
    /// ordem: cada um é tocado uma única vez, pelo próprio número de passo.
    pub eventos: &'a [WorldEvent],
    /// Ouvinte (câmera).
    pub ouvinte: Listener,
    /// Vento perto do ouvinte, m/s (`None` = não mudar).
    pub vento: Option<f32>,
    /// Posição atual de uma entidade no quadro publicado, para falas e laços que acompanham quem
    /// os toca.
    pub posicao_de: Option<&'a dyn Fn(&str) -> Option<Vec3>>,
}

impl std::fmt::Debug for EntradaSom<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EntradaSom")
            .field("passo", &self.passo)
            .field("tempo_s", &self.tempo_s)
            .field("eventos", &self.eventos.len())
            .finish()
    }
}

/// Contagem do que foi tocado, para relatórios e painéis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContagemSom {
    /// Sons de efeito enviados ao mixer.
    pub sons: u64,
    /// Falas tocadas.
    pub falas: u64,
    /// Trocas de trilha.
    pub trocas_musica: u64,
    /// Sons instantâneos ignorados por chegarem tarde.
    pub atrasados: u64,
    /// Passos sem quadro próprio (os eventos deles podem ter vindo juntos no seguinte).
    pub passos_pulados: u64,
}

/// Laço pedido pelo jogo, guardado para sobreviver à pausa.
#[derive(Clone, Debug)]
struct LacoAtivo {
    pedido: PedidoSom,
    origem: String,
    inicio_s: f64,
    segue: bool,
}

/// Fala em andamento, guardada para retomar no ponto certo.
#[derive(Clone, Debug)]
struct FalaAtiva {
    buffer: Arc<SampleBuffer>,
    inicio_s: f64,
    pos: Option<Vec3>,
    dialogo: String,
}

impl FalaAtiva {
    fn acabou(&self, tempo_s: f64) -> bool {
        tempo_s - self.inicio_s >= self.buffer.duracao_s() as f64
    }
}

type Trilhas = BTreeMap<EstadoMusica, Arc<SampleBuffer>>;

/// De onde vem a música.
enum Musica {
    /// O projeto não tem regras e as trilhas sintetizadas estão desligadas (ou falharam).
    Nenhuma,
    /// Trilhas sendo sintetizadas em outra thread; guarda o último estado pedido.
    Preparando(Receiver<Trilhas>, Option<(EstadoMusica, Option<f32>)>),
    /// Regras do projeto ou trilhas carregadas no diretor.
    Pronta,
}

/// Áudio do jogo a partir dos eventos publicados a cada passo.
pub struct SomDoQuadro {
    motor: AudioEngine,
    cfg: ConfigSomDoQuadro,
    caminhos: ProjectPaths,
    conversor: ConversorEventos,
    materiais: Vec<MaterialSonoro>,
    material_por_nome: BTreeMap<String, usize>,
    passos: BTreeMap<String, SomDePasso>,
    musica: Musica,
    /// `(último passo, tempo)` tratados.
    ultimo: Option<(u64, f64)>,
    pausado: bool,
    vento: f32,
    lacos: BTreeMap<String, LacoAtivo>,
    falas: BTreeMap<String, FalaAtiva>,
    /// Células de 1 m onde um granular escoava há pouco → tempo do respingo.
    molhado: BTreeMap<(i32, i32, i32), f64>,
    /// Par que bateu há pouco → quando.
    batidas: BTreeMap<u64, f64>,
    /// Par raspando → último aviso.
    raspando: BTreeMap<u64, f64>,
    receitas: BTreeMap<String, Arc<SampleBuffer>>,
    arquivos: BTreeMap<(String, bool), Arc<SampleBuffer>>,
    /// Sons que falharam (avisa uma vez só e não tenta de novo).
    falhas: BTreeSet<String>,
    contagem: ContagemSom,
}

impl std::fmt::Debug for SomDoQuadro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SomDoQuadro")
            .field("motor", &self.motor)
            .field("ultimo", &self.ultimo)
            .field("pausado", &self.pausado)
            .field("lacos", &self.lacos.keys())
            .field("falas", &self.falas.keys())
            .finish()
    }
}

fn texto<'a>(ev: &'a WorldEvent, chave: &str) -> &'a str {
    ev.dados.get(chave).and_then(Value::as_str).unwrap_or("")
}

fn numero(ev: &WorldEvent, chave: &str) -> Option<f32> {
    ev.dados
        .get(chave)
        .and_then(Value::as_f32)
        .filter(|v| v.is_finite())
}

fn ponto(ev: &WorldEvent) -> Option<Vec3> {
    ev.dados
        .get("pos")
        .and_then(Value::as_vec3)
        .filter(|p| p.is_finite())
}

fn canal_de(nome: &str) -> Canal {
    match normalizar(nome).as_str() {
        "interface" => Canal::Interface,
        "vozes" => Canal::Vozes,
        "musica" => Canal::Musica,
        _ => Canal::Efeitos,
    }
}

fn celula(p: Vec3) -> (i32, i32, i32) {
    let c = p.floor();
    (c.x as i32, c.y as i32, c.z as i32)
}

/// O mesmo par dá o mesmo número, venha de que lado vier.
fn par_do_contato(ev: &WorldEvent) -> u64 {
    let (a, b) = if ev.origem <= ev.alvo {
        (&ev.origem, &ev.alvo)
    } else {
        (&ev.alvo, &ev.origem)
    };
    hash_nome(&format!("contato|{a}|{b}"))
}

fn id_fala(origem: &str) -> String {
    format!("fala:{origem}")
}

impl SomDoQuadro {
    /// Liga o motor ao projeto em `raiz`: carrega as regras de música (ou prepara as trilhas
    /// sintetizadas) e os sons de `audio/interface/`.
    pub fn novo(motor: AudioEngine, raiz: &Path, cfg: ConfigSomDoQuadro) -> Self {
        let mut s = Self {
            motor,
            cfg,
            caminhos: ProjectPaths::new(raiz),
            conversor: ConversorEventos::new(),
            materiais: Vec::new(),
            material_por_nome: BTreeMap::new(),
            passos: BTreeMap::new(),
            musica: Musica::Nenhuma,
            ultimo: None,
            pausado: false,
            vento: -1.0,
            lacos: BTreeMap::new(),
            falas: BTreeMap::new(),
            molhado: BTreeMap::new(),
            batidas: BTreeMap::new(),
            raspando: BTreeMap::new(),
            receitas: BTreeMap::new(),
            arquivos: BTreeMap::new(),
            falhas: BTreeSet::new(),
            contagem: ContagemSom::default(),
        };
        s.carregar_musica();
        s.carregar_interface();
        s
    }

    /// Motor de áudio (volumes, níveis, renderização offline).
    pub fn motor(&self) -> &AudioEngine {
        &self.motor
    }

    /// Motor de áudio, para alterar.
    pub fn motor_mut(&mut self) -> &mut AudioEngine {
        &mut self.motor
    }

    /// O que já foi tocado.
    pub fn contagem(&self) -> ContagemSom {
        self.contagem
    }

    /// Informa os materiais, em ordem de [`MaterialId`]. Chame quando a revisão deles mudar.
    pub fn definir_materiais(&mut self, materiais: impl IntoIterator<Item = MaterialSonoro>) {
        self.materiais = materiais.into_iter().collect();
        self.material_por_nome = self
            .materiais
            .iter()
            .enumerate()
            .map(|(i, m)| (normalizar(&m.nome), i))
            .collect();
    }

    /// Informa o som de passo de cada material (regras do jogo). Os materiais fora do mapa usam a
    /// síntese da própria categoria; os que estiverem escoando usam `lama` ou `agua`, se houver.
    pub fn definir_passos(&mut self, passos: impl IntoIterator<Item = (String, SomDePasso)>) {
        self.passos = passos
            .into_iter()
            .map(|(k, v)| (normalizar(&k), v))
            .collect();
    }

    /// Carrega antes da hora arquivos e receitas citados pelo jogo, para o primeiro toque não
    /// custar leitura de disco. Devolve quantos ficaram prontos.
    pub fn preparar<'a>(&mut self, sons: impl IntoIterator<Item = &'a str>) -> usize {
        sons.into_iter()
            .filter(|s| {
                if receitas::nomes().contains(&normalizar(s).as_str()) {
                    self.receita(s).is_some()
                } else {
                    self.arquivo(s, false).is_some()
                }
            })
            .count()
    }

    /// Esquece arquivos carregados e falhas anteriores (recarga a quente do projeto).
    pub fn recarregar_arquivos(&mut self) {
        self.arquivos.clear();
        self.falhas.clear();
        self.motor.limpar_cache();
        self.carregar_interface();
    }

    // ---- música ----------------------------------------------------------------------------

    fn carregar_musica(&mut self) {
        match self.regras_do_projeto() {
            Some((regras, base)) => match self.motor.musica().usar_regras(regras, &base) {
                Ok(()) => {
                    self.musica = Musica::Pronta;
                    return;
                }
                Err(e) => tracing::warn!("música do projeto: {e}"),
            },
            None => tracing::debug!("o projeto não tem regras de música"),
        }
        if !self.cfg.trilhas_sintetizadas {
            return;
        }
        let (taxa, semente) = (self.motor.taxa(), self.cfg.semente);
        let sintetizar = move || -> Trilhas {
            EstadoMusica::COM_MUSICA
                .into_iter()
                .filter_map(|e| Some((e, Arc::new(receitas::musica(e, taxa, semente)?))))
                .collect()
        };
        // Offline precisa ser determinístico: a trilha entra já no primeiro quadro.
        if matches!(self.motor.backend(), BackendAtivo::Offline { .. }) {
            self.usar_trilhas(sintetizar());
            return;
        }
        let (tx, rx) = bounded(1);
        let r = std::thread::Builder::new()
            .name("evengia-trilhas".into())
            .spawn(move || {
                // Só falha se o áudio já foi encerrado, e aí ninguém mais quer as trilhas.
                let _ = tx.send(sintetizar());
            });
        match r {
            Ok(_) => self.musica = Musica::Preparando(rx, None),
            Err(e) => tracing::warn!("trilhas sintetizadas: não foi possível criar a thread: {e}"),
        }
    }

    fn usar_trilhas(&mut self, trilhas: Trilhas) {
        match self.motor.musica().usar_trilhas(trilhas) {
            Ok(()) => self.musica = Musica::Pronta,
            Err(e) => {
                tracing::warn!("trilhas sintetizadas: {e}");
                self.musica = Musica::Nenhuma;
            }
        }
    }

    fn receber_trilhas(&mut self) {
        let Musica::Preparando(rx, pedido) = &self.musica else {
            return;
        };
        let pedido = *pedido;
        match rx.try_recv() {
            Ok(t) => {
                self.usar_trilhas(t);
                if let Some((estado, transicao)) = pedido {
                    self.trocar_musica(estado, transicao);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                tracing::warn!("trilhas sintetizadas: a síntese parou no meio");
                self.musica = Musica::Nenhuma;
            }
        }
    }

    /// Regras em `audio/` (`*.music.ron`, `musica.ron` ou `*.rules.ron` com `faixas` e `estados`),
    /// com todas as faixas dentro da pasta do projeto.
    fn regras_do_projeto(&self) -> Option<(MusicRules, PathBuf)> {
        let mut achados = Vec::new();
        listar(&self.caminhos.root().join("audio"), 2, &mut achados);
        let ordem = |p: &PathBuf| {
            let n = nome_minusculo(p);
            if n.ends_with(".music.ron") {
                Some(0)
            } else if n == "musica.ron" {
                Some(1)
            } else if n.ends_with(".rules.ron") {
                Some(2)
            } else {
                None
            }
        };
        let mut regras: Vec<(i32, PathBuf)> = achados
            .into_iter()
            .filter_map(|p| Some((ordem(&p)?, p)))
            .collect();
        regras.sort();
        for (_, p) in regras {
            let Ok(texto) = std::fs::read_to_string(&p) else {
                continue;
            };
            // `*.rules.ron` também é o nome das transições de material.
            if !(texto.contains("faixas") && texto.contains("estados")) {
                continue;
            }
            let base = p.parent().unwrap_or(self.caminhos.root()).to_path_buf();
            match MusicRules::de_ron(&texto, &p) {
                Ok(r) => {
                    let fora = r
                        .faixas
                        .values()
                        .find(|f| !self.caminhos.contains(&base.join(&f.arquivo)));
                    if let Some(f) = fora {
                        tracing::warn!(
                            "música {}: a faixa '{}' sai da pasta do projeto; regras ignoradas",
                            p.display(),
                            f.arquivo
                        );
                        continue;
                    }
                    return Some((r, base));
                }
                Err(e) => tracing::warn!("música: {e}"),
            }
        }
        None
    }

    /// Troca a trilha pelo nome do estado (`exploracao`, `combate`, `silencio`...).
    /// `transicao_s` > 0 define o crossfade.
    pub fn musica(&mut self, estado: &str, transicao_s: Option<f32>) {
        match EstadoMusica::de_nome(estado) {
            Some(e) => self.trocar_musica(e, transicao_s),
            None => {
                if self.falhas.insert(format!("musica:{estado}")) {
                    tracing::warn!("música: estado '{estado}' desconhecido");
                }
            }
        }
    }

    fn trocar_musica(&mut self, estado: EstadoMusica, transicao_s: Option<f32>) {
        match &mut self.musica {
            Musica::Nenhuma => return,
            Musica::Preparando(_, pedido) => {
                *pedido = Some((estado, transicao_s));
                return;
            }
            Musica::Pronta => {}
        }
        let diretor = self.motor.musica();
        if diretor.state() == estado {
            return;
        }
        let regra = diretor.regras().and_then(|r| r.estados.get(&estado));
        if regra.is_none() && estado != EstadoMusica::Silencio {
            tracing::debug!("música: sem trilha para o estado '{}'", estado.nome());
            return;
        }
        let no_compasso = regra.and_then(|r| r.entrar_no_compasso).unwrap_or(false);
        let r = match transicao_s.filter(|t| *t > 0.0) {
            Some(crossfade_s) => diretor.set_state_com(
                estado,
                Transicao {
                    crossfade_s,
                    no_compasso,
                },
            ),
            None => diretor.set_state(estado),
        };
        match r {
            Ok(()) => self.contagem.trocas_musica += 1,
            Err(e) => tracing::warn!("música: {e}"),
        }
    }

    // ---- interface -------------------------------------------------------------------------

    /// Registra `audio/interface/*.{wav,ogg}` pelo nome do arquivo, com e sem o prefixo `ui_`.
    fn carregar_interface(&mut self) {
        let mut achados = Vec::new();
        listar(
            &self.caminhos.root().join("audio/interface"),
            0,
            &mut achados,
        );
        for p in achados {
            let n = nome_minusculo(&p);
            if !(n.ends_with(".wav") || n.ends_with(".ogg")) || !self.caminhos.contains(&p) {
                continue;
            }
            let Some(nome) = p.file_stem().map(|s| s.to_string_lossy().to_string()) else {
                continue;
            };
            match self.motor.carregar(&p) {
                Ok(b) => {
                    if let Some(curto) = nome.strip_prefix("ui_") {
                        self.motor.registrar_som_interface(curto, b.clone());
                    }
                    self.motor.registrar_som_interface(&nome, b);
                }
                Err(e) => tracing::warn!("som de interface: {e}"),
            }
        }
    }

    /// Som de interface pelo nome (`clique`, `confirmar`, `erro`...); toca mesmo em pausa.
    pub fn interface(&mut self, nome: &str) {
        self.emitir(AudioEvent::Interface {
            nome: nome.to_string(),
        });
    }

    // ---- quadro ----------------------------------------------------------------------------

    /// Trata um passo publicado. Devolve `false` se ele já tinha sido tratado (só o ouvinte e as
    /// posições são atualizados), então pode ser chamado a cada quadro da tela.
    ///
    /// Um passo menor com o tempo de jogo também para trás é uma volta a um checkpoint: falas,
    /// fogos e efeitos param, e só continuam os laços que já soavam naquele tempo.
    pub fn quadro(&mut self, e: &EntradaSom<'_>) -> bool {
        if let Err(erro) = self.motor.definir_ouvinte(e.ouvinte) {
            tracing::debug!("ouvinte: {erro}");
        }
        self.receber_trilhas();
        if let Some((passo, tempo)) = self.ultimo
            && e.passo < passo
            && tempo - e.tempo_s > VOLTA_NO_TEMPO_S
        {
            self.voltar_para(e.tempo_s);
        }
        let anterior = self.ultimo.map(|(p, _)| p);
        let novo = anterior.is_none_or(|p| e.passo > p);
        if novo {
            if let Some(p) = anterior {
                self.contagem.passos_pulados += e.passo - p - 1;
            }
            self.ultimo = Some((e.passo, e.tempo_s));
            self.tratar_eventos(e, anterior);
            self.falas.retain(|_, f| !f.acabou(e.tempo_s));
            self.encerrar_raspagens(e.tempo_s);
        }
        self.acompanhar_origens(e);
        self.soprar(e.vento);
        novo
    }

    fn tratar_eventos(&mut self, e: &EntradaSom<'_>, anterior: Option<u64>) {
        let passo_de = |ev: &WorldEvent| if ev.passo == 0 { e.passo } else { ev.passo };
        let tempo_de = |ev: &WorldEvent| if ev.passo == 0 { e.tempo_s } else { ev.tempo_s };
        let limite = self.cfg.atraso_maximo_s;
        let ineditos = || {
            e.eventos
                .iter()
                .filter(move |ev| anterior.is_none_or(|p| passo_de(ev) > p))
                .map(move |ev| (ev, tempo_de(ev), e.tempo_s - tempo_de(ev) > limite))
        };

        // Os físicos primeiro: os respingos dizem onde o chão está escoando neste passo.
        self.molhado
            .retain(|_, t| (0.0..=MOLHADO_S).contains(&(e.tempo_s - *t)));
        let mut fisicos = Vec::new();
        for (ev, tempo, tarde) in ineditos() {
            let Some(f) = &ev.fisica else {
                continue;
            };
            if let SimEvent::Splash { pos, material, .. } = f
                && self.granular(*material)
            {
                self.molhado.insert(celula(*pos), tempo);
            }
            // Fogo tem estado: acender e apagar valem mesmo atrasados.
            if tarde && !matches!(f, SimEvent::Ignition { .. } | SimEvent::Extinguish { .. }) {
                self.contagem.atrasados += 1;
                continue;
            }
            fisicos.push(f);
        }
        self.tocar_fisicos(&fisicos);

        for (ev, tempo, tarde) in ineditos().filter(|(ev, ..)| ev.fisica.is_none()) {
            match ev.tipo.as_str() {
                "audio.play" => self.tocar(ev, tempo, tarde, e),
                "audio.stop" => self.parar(texto(ev, "chave")),
                "music.state" => {
                    self.musica(texto(ev, "estado"), numero(ev, "transicao_s"));
                }
                "dialog.line" => self.falar(ev, tempo, e),
                "dialog.end" => self.encerrar_dialogo(&ev.origem),
                "respawn" => self.parar_falas(),
                "body.step" => {
                    if tarde {
                        self.contagem.atrasados += 1;
                    } else {
                        self.passo(ev, tempo);
                    }
                }
                "contato.inicio" | "contato.mantido" | "modelo.trincou" | "modelo.quebrou"
                    if tarde =>
                {
                    self.contagem.atrasados += 1;
                }
                "contato.inicio" => self.bater(ev, tempo),
                "contato.mantido" => self.raspar(ev, tempo),
                "modelo.trincou" | "modelo.quebrou" if !self.pausado => {
                    let onde = ponto(ev).or_else(|| e.posicao_de.and_then(|f| f(&ev.origem)));
                    if let Some(pos) = onde.filter(|p| p.is_finite()) {
                        let categoria = CategoriaMaterial::Vidro;
                        self.emitir(AudioEvent::Quebra { pos, categoria });
                    }
                }
                _ => {}
            }
        }
    }

    /// O mais duro dos dois materiais do contato dá o timbre.
    fn categoria_do_par(&self, ev: &WorldEvent) -> CategoriaMaterial {
        ["material", "material_alvo"]
            .into_iter()
            .map(|k| normalizar(texto(ev, k)))
            .filter(|n| !n.is_empty())
            .map(|n| match self.material_por_nome.get(&n) {
                Some(i) => self.materiais[*i].categoria_fisica(),
                None => CategoriaMaterial::de_nome(&n),
            })
            .max_by_key(|c| c.dureza())
            .unwrap_or_default()
    }

    /// Batida entre dois corpos: o volume segue a energia, e não o impulso, para um caixote pesado
    /// pousando devagar não soar como uma pancada.
    fn bater(&mut self, ev: &WorldEvent, tempo: f64) {
        let (Some(pos), Some(v), Some(j)) =
            (ponto(ev), numero(ev, "velocidade"), numero(ev, "impulso"))
        else {
            return;
        };
        let energia = 0.5 * v.abs() * j.abs();
        if self.pausado || !energia.is_finite() || energia < BATIDA_MIN_J {
            return;
        }
        self.batidas
            .retain(|_, t| (0.0..BATIDA_ESPERA_S).contains(&(tempo - *t)));
        let par = par_do_contato(ev);
        if self.batidas.contains_key(&par) {
            return;
        }
        self.batidas.insert(par, tempo);
        self.emitir(AudioEvent::Impacto {
            pos,
            impulso: impulso_de_nivel(0.25 * energia.log10()),
            categoria: self.categoria_do_par(ev),
        });
    }

    fn raspar(&mut self, ev: &WorldEvent, tempo: f64) {
        let (Some(pos), Some(v), Some(f)) =
            (ponto(ev), numero(ev, "velocidade"), numero(ev, "forca"))
        else {
            return;
        };
        let potencia = RASPA_ATRITO * f.abs() * v.abs();
        if self.pausado || !potencia.is_finite() {
            return;
        }
        let intensidade = potencia / (potencia + RASPA_MEIA_W);
        let par = par_do_contato(ev);
        if intensidade < 0.01 {
            // fraco demais: o som que houver acaba pela falta de aviso
            return;
        }
        self.raspando.insert(par, tempo);
        self.emitir(AudioEvent::Raspagem {
            fonte: FonteId(par),
            pos,
            categoria: self.categoria_do_par(ev),
            intensidade,
        });
    }

    fn encerrar_raspagens(&mut self, agora: f64) {
        let fim: Vec<u64> = self
            .raspando
            .iter()
            .filter(|(_, t)| !(0.0..=RASPA_FIM_S).contains(&(agora - **t)))
            .map(|(par, _)| *par)
            .collect();
        for par in fim {
            self.raspando.remove(&par);
            self.emitir(AudioEvent::Raspagem {
                fonte: FonteId(par),
                pos: Vec3::ZERO,
                categoria: CategoriaMaterial::Generico,
                intensidade: 0.0,
            });
        }
    }

    fn granular(&self, m: MaterialId) -> bool {
        self.materiais
            .get(m.0 as usize)
            .is_some_and(|m| m.fisica.granular)
    }

    fn esta_molhado(&self, p: Vec3) -> bool {
        // O pé fica logo acima do chão que respingou.
        [p, p - Vec3::Y * 0.4]
            .iter()
            .any(|p| self.molhado.contains_key(&celula(*p)))
    }

    fn tocar_fisicos(&mut self, eventos: &[&SimEvent]) {
        if eventos.is_empty() {
            return;
        }
        let lote: Vec<SimEvent> = eventos
            .iter()
            .map(|ev| match ev {
                // Granular escoando batendo em granular é líquido em líquido.
                SimEvent::Impact {
                    pos,
                    impulse,
                    material,
                    other,
                } if self.granular(*material)
                    && self.granular(*other)
                    && self.esta_molhado(*pos) =>
                {
                    SimEvent::Splash {
                        pos: *pos,
                        speed: velocidade_de_impulso(*impulse),
                        material: *material,
                    }
                }
                outro => (*outro).clone(),
            })
            .collect();
        let materiais = &self.materiais;
        let mut sons = Vec::new();
        self.conversor.converter(
            &lote,
            |m| {
                materiais
                    .get(m.0 as usize)
                    .map(MaterialSonoro::categoria_fisica)
                    .unwrap_or_default()
            },
            &mut sons,
        );
        // Em pausa o conversor segue contando os fogos; eles voltam em `retomar`.
        if !self.pausado {
            for s in sons {
                self.emitir(s);
            }
        }
    }

    fn emitir(&mut self, ev: AudioEvent) {
        match self.motor.emitir(ev) {
            Ok(()) => self.contagem.sons += 1,
            Err(e) => tracing::debug!("som descartado: {e}"),
        }
    }

    fn tocar_pedido(&mut self, p: PedidoSom) {
        match self.motor.tocar_som(p) {
            Ok(()) => self.contagem.sons += 1,
            Err(e) => tracing::debug!("som descartado: {e}"),
        }
    }

    // ---- audio.play / audio.stop -----------------------------------------------------------

    fn tocar(&mut self, ev: &WorldEvent, tempo: f64, tarde: bool, e: &EntradaSom<'_>) {
        let repetir = ev
            .dados
            .get("repetir")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let canal = canal_de(texto(ev, "canal"));
        if !repetir {
            if tarde {
                self.contagem.atrasados += 1;
                return;
            }
            if self.pausado && canal != Canal::Interface {
                return;
            }
        }
        let (som, arquivo, sintese) =
            (texto(ev, "som"), texto(ev, "arquivo"), texto(ev, "sintese"));
        let Some((buffer, continuo)) = self.buffer_do_som(som, arquivo, sintese, repetir) else {
            return;
        };
        let chave = match texto(ev, "chave") {
            "" => format!("{}|{som}", ev.origem),
            c => c.to_string(),
        };
        let mut p = PedidoSom::novo(buffer);
        p.chave = Some(chave.clone());
        p.posicao = ponto(ev).filter(|_| canal != Canal::Interface);
        p.volume = numero(ev, "volume").unwrap_or(1.0).clamp(0.0, 4.0);
        p.tom = numero(ev, "tom").unwrap_or(1.0).clamp(0.1, 8.0);
        p.canal = canal;
        p.repetir = repetir;
        if continuo && !repetir {
            p.entrada_s = PONTAS_CONTINUO_S;
            p.saida_s = PONTAS_CONTINUO_S;
        }
        if !repetir {
            self.tocar_pedido(p);
            return;
        }
        let entidade = e.posicao_de.and_then(|f| f(&ev.origem));
        let segue = matches!((p.posicao, entidade), (Some(a), Some(b))
            if a.distance(b) <= DISTANCIA_SEGUIR);
        self.lacos.insert(
            chave,
            LacoAtivo {
                pedido: p.clone(),
                origem: ev.origem.clone(),
                inicio_s: tempo,
                segue,
            },
        );
        if !self.pausado {
            self.tocar_pedido(p);
        }
    }

    fn parar(&mut self, chave: &str) {
        if chave.is_empty() {
            return;
        }
        self.lacos.remove(chave);
        if let Err(e) = self.motor.parar_som(chave, FADE_PARADA_S) {
            tracing::warn!("parar o som '{chave}': {e}");
        }
    }

    fn acompanhar_origens(&mut self, e: &EntradaSom<'_>) {
        let Some(posicao_de) = e.posicao_de else {
            return;
        };
        for (chave, l) in self.lacos.iter_mut().filter(|(_, l)| l.segue) {
            let Some(p) = posicao_de(&l.origem).filter(|p| p.is_finite()) else {
                continue;
            };
            if l.pedido.posicao == Some(p) {
                continue;
            }
            l.pedido.posicao = Some(p);
            if !self.pausado
                && let Err(erro) = self.motor.mover_som(chave, p)
            {
                tracing::debug!("mover o som '{chave}': {erro}");
            }
        }
    }

    /// Buffer do som pedido e se ele é uma receita contínua. O arquivo tem preferência; se faltar
    /// ou falhar, vale a receita (`sintese` ou o próprio nome do som).
    fn buffer_do_som(
        &mut self,
        som: &str,
        arquivo: &str,
        sintese: &str,
        ciclico: bool,
    ) -> Option<(Arc<SampleBuffer>, bool)> {
        if !arquivo.is_empty()
            && let Some(b) = self.arquivo(arquivo, ciclico)
        {
            return Some((b, false));
        }
        let nome = if sintese.is_empty() { som } else { sintese };
        if let Some(b) = self.receita(nome) {
            return Some((b, receitas::continua(nome)));
        }
        if arquivo.is_empty() && self.falhas.insert(format!("som:{nome}")) {
            tracing::warn!("som '{nome}': não é arquivo nem receita de síntese conhecida");
        }
        None
    }

    fn receita(&mut self, nome: &str) -> Option<Arc<SampleBuffer>> {
        let nome = normalizar(nome);
        if let Some(b) = self.receitas.get(&nome) {
            return Some(b.clone());
        }
        let b = receitas::gerar(&nome, self.motor.taxa(), self.cfg.semente)?;
        let b = Arc::new(b);
        self.receitas.insert(nome, b.clone());
        Some(b)
    }

    fn arquivo(&mut self, caminho: &str, ciclico: bool) -> Option<Arc<SampleBuffer>> {
        let chave = (caminho.to_string(), ciclico);
        if let Some(b) = self.arquivos.get(&chave) {
            return Some(b.clone());
        }
        let falha = format!("arquivo:{caminho}");
        if self.falhas.contains(&falha) {
            return None;
        }
        let r = self.resolver(caminho).and_then(|p| {
            if ciclico {
                self.motor.carregar_ciclico(p)
            } else {
                self.motor.carregar(p)
            }
        });
        match r {
            Ok(b) => {
                self.arquivos.insert(chave, b.clone());
                Some(b)
            }
            Err(e) => {
                tracing::warn!("{e}");
                self.falhas.insert(falha);
                None
            }
        }
    }

    /// Caminho de um arquivo de som dentro do projeto: relativo à raiz ou à pasta `audio/`. Recusa
    /// qualquer saída da pasta (`..`, caminho absoluto, link).
    fn resolver(&self, caminho: &str) -> Result<PathBuf, AudioError> {
        let erro = |detalhe: String| AudioError::Caminho {
            caminho: caminho.to_string(),
            detalhe,
        };
        let direto = self
            .caminhos
            .resolve(caminho)
            .map_err(|e| erro(e.to_string()))?;
        if direto.is_file() {
            return Ok(direto);
        }
        self.caminhos
            .resolve(&format!("audio/{caminho}"))
            .ok()
            .filter(|p| p.is_file())
            .ok_or_else(|| erro("não encontrado no projeto".into()))
    }

    // ---- passos ----------------------------------------------------------------------------

    fn passo(&mut self, ev: &WorldEvent, tempo: f64) {
        if self.pausado {
            return;
        }
        let Some(pos) = ponto(ev) else {
            return;
        };
        let nome = normalizar(texto(ev, "material"));
        let material = self
            .material_por_nome
            .get(&nome)
            .and_then(|i| self.materiais.get(*i));
        let informado = ev.dados.get("liquido").and_then(Value::as_bool);
        let umidade = numero(ev, "umidade");
        let liquido = informado.unwrap_or_else(|| match material {
            Some(m) => {
                m.liquido(umidade)
                    || (umidade.is_none() && m.fisica.granular && self.esta_molhado(pos))
            }
            None => CategoriaMaterial::de_nome(&nome) == CategoriaMaterial::Agua,
        });
        let categoria = if liquido {
            CategoriaMaterial::Agua
        } else {
            material.map_or_else(|| CategoriaMaterial::de_nome(&nome), |m| m.categoria)
        };
        let intensidade = (numero(ev, "massa").unwrap_or(70.0) / 140.0).clamp(0.25, 1.0);

        // Um granular que escoa não soa como ele mesmo seco.
        let escoa = liquido && material.is_some_and(|m| m.fisica.granular);
        let def = if escoa {
            self.passos.get("lama").or_else(|| self.passos.get("agua"))
        } else {
            self.passos.get(&nome)
        };
        if let Some(def) = def.cloned() {
            let passo = if ev.passo == 0 {
                tempo.to_bits()
            } else {
                ev.passo
            };
            let mut rng = DetRng::new(
                self.cfg.semente
                    ^ hash_nome(&ev.origem)
                    ^ passo.wrapping_mul(0x9E37_79B9_7F4A_7C15),
            );
            let arquivo = if def.arquivos.is_empty() {
                String::new()
            } else {
                def.arquivos[rng.below(def.arquivos.len() as u32) as usize].clone()
            };
            if let Some((buffer, _)) = self.buffer_do_som("", &arquivo, &def.sintese, false) {
                let mut p = PedidoSom::novo(buffer);
                p.posicao = Some(pos);
                p.volume = (def.volume * (0.5 + intensidade)).clamp(0.0, 4.0);
                p.tom = (1.0 + def.variacao_tom * rng.range_f32(-1.0, 1.0)).clamp(0.1, 8.0);
                p.prioridade = 1.0;
                self.tocar_pedido(p);
                return;
            }
        }
        self.emitir(AudioEvent::Passo {
            pos,
            categoria,
            intensidade,
        });
    }

    // ---- falas -----------------------------------------------------------------------------

    fn falar(&mut self, ev: &WorldEvent, tempo: f64, e: &EntradaSom<'_>) {
        let dialogo = texto(ev, "dialogo").to_string();
        // Linha nova: cala a anterior de quem fala e as do mesmo diálogo.
        let caladas: Vec<String> = self
            .falas
            .iter()
            .filter(|(quem, f)| {
                **quem == ev.origem || (!dialogo.is_empty() && f.dialogo == dialogo)
            })
            .map(|(quem, _)| quem.clone())
            .collect();
        for quem in caladas {
            self.parar_fala(&quem);
        }
        let audio = texto(ev, "audio");
        if audio.is_empty() {
            return;
        }
        let Some(buffer) = self.arquivo(audio, false) else {
            return;
        };
        let fala = FalaAtiva {
            buffer,
            inicio_s: tempo,
            pos: ponto(ev).or_else(|| e.posicao_de.and_then(|f| f(&ev.origem))),
            dialogo,
        };
        if fala.acabou(e.tempo_s) {
            return;
        }
        if !self.pausado {
            self.tocar_fala(&ev.origem, &fala, e.tempo_s);
        }
        self.contagem.falas += 1;
        self.falas.insert(ev.origem.clone(), fala);
    }

    fn tocar_fala(&mut self, origem: &str, f: &FalaAtiva, tempo_s: f64) {
        let inicio = (tempo_s - f.inicio_s).max(0.0) as f32;
        let r = self.motor.vozes().play_line_com(
            &id_fala(origem),
            f.buffer.clone(),
            inicio,
            f.pos,
            1.0,
        );
        if let Err(e) = r {
            tracing::warn!("fala de '{origem}': {e}");
        }
    }

    /// Para a fala de uma entidade (linha pulada).
    pub fn parar_fala(&mut self, origem: &str) {
        self.falas.remove(origem);
        self.motor.vozes().stop_line(&id_fala(origem));
    }

    /// Para todas as falas.
    pub fn parar_falas(&mut self) {
        self.falas.clear();
        self.motor.vozes().stop_all();
    }

    fn encerrar_dialogo(&mut self, dialogo: &str) {
        let quem: Vec<String> = self
            .falas
            .iter()
            .filter(|(_, f)| f.dialogo == dialogo)
            .map(|(q, _)| q.clone())
            .collect();
        for q in quem {
            self.parar_fala(&q);
        }
    }

    /// Se a fala da entidade está tocando.
    pub fn falando(&self, origem: &str) -> bool {
        self.motor.vozes_ref().is_playing(&id_fala(origem))
    }

    /// Amplitude atual da fala da entidade (0..1), para a sincronia labial.
    pub fn amplitude_fala(&self, origem: &str) -> f32 {
        self.motor.vozes_ref().amplitude(&id_fala(origem))
    }

    // ---- pausa e recomeço ------------------------------------------------------------------

    fn soprar(&mut self, vento: Option<f32>) {
        let Some(v) = vento.filter(|v| v.is_finite()) else {
            return;
        };
        let v = v.max(0.0);
        if self.pausado || (v - self.vento).abs() <= 0.25 {
            return;
        }
        self.vento = v;
        self.emitir(AudioEvent::Vento {
            velocidade: v,
            rajadas: 0.4,
            origem: OrigemVento::Global,
        });
    }

    fn parar_efeitos(&mut self) {
        if let Err(e) = self.motor.parar_efeitos() {
            tracing::warn!("parar os efeitos: {e}");
        }
        self.batidas.clear();
        self.raspando.clear();
        // Força o vento a ser pedido de novo.
        self.vento = -1.0;
    }

    /// Está em pausa.
    pub fn pausado(&self) -> bool {
        self.pausado
    }

    /// Pausa os sons do mundo e as falas; música e interface continuam.
    pub fn pausar(&mut self) {
        if self.pausado {
            return;
        }
        self.pausado = true;
        self.motor.vozes().stop_all();
        self.parar_efeitos();
    }

    /// Retoma: laços, fogos e falas voltam, estas no ponto do tempo de jogo `tempo_s`.
    pub fn retomar(&mut self, tempo_s: f64) {
        if !self.pausado {
            return;
        }
        self.pausado = false;
        self.falas.retain(|_, f| !f.acabou(tempo_s));
        for (origem, f) in self.falas.clone() {
            self.tocar_fala(&origem, &f, tempo_s);
        }
        self.religar_lacos();
        let mut fogos = Vec::new();
        self.conversor.reemitir(&mut fogos);
        for f in fogos {
            self.emitir(f);
        }
    }

    fn religar_lacos(&mut self) {
        let pedidos: Vec<PedidoSom> = self.lacos.values().map(|l| l.pedido.clone()).collect();
        for p in pedidos {
            self.tocar_pedido(p);
        }
    }

    /// Volta a um tempo de jogo anterior na mesma cena (checkpoint).
    fn voltar_para(&mut self, tempo_s: f64) {
        let mut lacos = std::mem::take(&mut self.lacos);
        self.reiniciar();
        lacos.retain(|_, l| l.inicio_s <= tempo_s);
        self.lacos = lacos;
        if !self.pausado {
            self.religar_lacos();
        }
    }

    /// Recomeça do zero (save carregado, troca de cena): esquece o passo, os laços, os fogos e as
    /// falas, e para os efeitos. A música segue até o próximo `music.state` (ou
    /// [`SomDoQuadro::musica`]) e a pausa é mantida.
    pub fn reiniciar(&mut self) {
        self.ultimo = None;
        self.conversor = ConversorEventos::new();
        self.lacos.clear();
        self.molhado.clear();
        self.parar_falas();
        self.parar_efeitos();
    }
}

fn nome_minusculo(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Arquivos de uma pasta e das subpastas até `prof` níveis, em ordem de nome.
fn listar(pasta: &Path, prof: u32, saida: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(pasta) else {
        return;
    };
    let mut itens: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
    itens.sort();
    for p in itens {
        if !p.is_dir() {
            saida.push(p);
        } else if prof > 0 {
            listar(&p, prof - 1, saida);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::buffer::FormatoWav;
    use crate::engine::ConfigAudio;
    use sim_core::{Rheology, RheologyPoint};

    /// Pasta de projeto temporária, apagada no fim do teste.
    struct Pasta(PathBuf);

    impl Pasta {
        fn nova(nome: &str) -> Self {
            let p = std::env::temp_dir().join(format!("evengia-som-{nome}-{}", std::process::id()));
            std::fs::create_dir_all(p.join("projeto/audio")).expect("pasta temporária");
            Self(p)
        }

        fn projeto(&self) -> PathBuf {
            self.0.join("projeto")
        }

        /// Grava um seno de `segundos` em `caminho` (relativo à pasta temporária).
        fn wav(&self, caminho: &str, segundos: f32) {
            let n = (segundos * 8000.0) as usize;
            let d = (0..n).map(|i| (i as f32 * 0.3).sin() * 0.5).collect();
            SampleBuffer::mono(8000, d)
                .and_then(|b| b.salvar_wav(self.0.join(caminho), FormatoWav::Pcm16))
                .expect("gravar WAV");
        }
    }

    impl Drop for Pasta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn som_em(raiz: &Path) -> SomDoQuadro {
        let cfg = ConfigSomDoQuadro {
            trilhas_sintetizadas: false,
            ..Default::default()
        };
        SomDoQuadro::novo(AudioEngine::novo(ConfigAudio::offline(8000)), raiz, cfg)
    }

    fn quadro(s: &mut SomDoQuadro, passo: u64, eventos: &[WorldEvent]) -> bool {
        s.quadro(&EntradaSom {
            passo,
            tempo_s: passo as f64 / 60.0,
            eventos,
            ouvinte: Listener::default(),
            vento: None,
            posicao_de: None,
        })
    }

    fn no_passo(mut ev: WorldEvent, passo: u64) -> WorldEvent {
        ev.passo = passo;
        ev.tempo_s = passo as f64 / 60.0;
        ev
    }

    fn play(som: &str, repetir: bool) -> WorldEvent {
        WorldEvent::new("audio.play", "heroi", "")
            .with("som", som)
            .with("sintese", som)
            .with("volume", 0.8f32)
            .with("canal", "efeitos")
            .with("repetir", repetir)
            .with("chave", format!("heroi|{som}"))
    }

    fn ativas(s: &mut SomDoQuadro) -> u32 {
        s.motor_mut().renderizar(0.2).expect("offline");
        s.motor().niveis().vozes_ativas
    }

    fn granular() -> MaterialSonoro {
        let ponto = |saturation, fluidity| RheologyPoint {
            saturation,
            fluidity,
            ..Default::default()
        };
        MaterialSonoro::novo(
            "areia",
            "areia",
            MaterialParams {
                granular: true,
                water_absorption: 0.3,
                rheology: Rheology::new(&[ponto(0.0, 0.0), ponto(1.0, 0.6)]),
                ..Default::default()
            },
        )
    }

    #[test]
    fn passo_repetido_e_ignorado_e_pulado_e_contado() {
        let p = Pasta::nova("repetido");
        let mut s = som_em(&p.projeto());
        let ev = [no_passo(play("tiro", false), 5)];
        assert!(quadro(&mut s, 5, &ev));
        assert!(!quadro(&mut s, 5, &ev));
        assert!(!quadro(&mut s, 4, &ev));
        assert_eq!(s.contagem().sons, 1);
        // Pulou de 5 para 8 e recebeu tudo junto, com um evento já tocado no meio.
        let varios = [
            no_passo(play("tiro", false), 5),
            no_passo(play("tiro", false), 6),
            no_passo(play("tiro", false), 8),
        ];
        assert!(quadro(&mut s, 8, &varios));
        assert_eq!(s.contagem().sons, 3);
        assert_eq!(s.contagem().passos_pulados, 2);
    }

    #[test]
    fn som_atrasado_nao_toca_mas_laco_sim() {
        let p = Pasta::nova("atrasado");
        let mut s = som_em(&p.projeto());
        quadro(&mut s, 1, &[]);
        let ev = [
            no_passo(play("tiro", false), 2),
            no_passo(play("motor", true), 2),
        ];
        quadro(&mut s, 300, &ev);
        assert_eq!(s.contagem().atrasados, 1);
        assert_eq!(ativas(&mut s), 1);
    }

    #[test]
    fn laco_para_pela_chave_e_sobrevive_a_pausa() {
        let p = Pasta::nova("laco");
        let mut s = som_em(&p.projeto());
        quadro(&mut s, 1, &[play("motor", true)]);
        assert_eq!(ativas(&mut s), 1);
        s.pausar();
        assert_eq!(ativas(&mut s), 0);
        s.retomar(0.1);
        assert_eq!(ativas(&mut s), 1);
        let para = WorldEvent::new("audio.stop", "heroi", "").with("chave", "heroi|motor");
        quadro(&mut s, 2, &[para]);
        assert_eq!(ativas(&mut s), 0);
        s.pausar();
        s.retomar(0.2);
        assert_eq!(ativas(&mut s), 0);
    }

    #[test]
    fn save_carregado_e_checkpoint_recomecam() {
        let p = Pasta::nova("save");
        let mut s = som_em(&p.projeto());
        quadro(&mut s, 60, &[no_passo(play("motor", true), 60)]);
        quadro(&mut s, 600, &[no_passo(play("fogo", true), 600)]);
        assert_eq!(ativas(&mut s), 2);
        // Volta ao passo 300: só o motor já soava.
        assert!(quadro(&mut s, 300, &[]));
        assert_eq!(ativas(&mut s), 1);
        s.reiniciar();
        assert!(quadro(&mut s, 300, &[]));
        assert_eq!(ativas(&mut s), 0);
    }

    #[test]
    fn arquivo_so_dentro_do_projeto() {
        let p = Pasta::nova("caminho");
        p.wav("fora.wav", 0.1);
        p.wav("projeto/audio/dentro.wav", 0.1);
        let mut s = som_em(&p.projeto());
        assert!(s.resolver("audio/dentro.wav").is_ok());
        assert!(s.resolver("dentro.wav").is_ok());
        let absoluto = p.0.join("fora.wav").display().to_string();
        for ruim in ["../fora.wav", "audio/../../fora.wav", &absoluto, "nada.wav"] {
            let r = s.resolver(ruim);
            assert!(matches!(r, Err(AudioError::Caminho { .. })), "{ruim}");
        }
        let ev = |a: &str| WorldEvent::new("audio.play", "x", "").with("arquivo", a);
        quadro(&mut s, 1, &[ev("../fora.wav"), ev("audio/dentro.wav")]);
        assert_eq!(s.contagem().sons, 1);
    }

    #[test]
    fn fala_comeca_no_ponto_certo_e_acaba_com_o_dialogo() {
        let p = Pasta::nova("fala");
        p.wav("projeto/audio/oi.wav", 2.0);
        let mut s = som_em(&p.projeto());
        let linha = no_passo(
            WorldEvent::new("dialog.line", "ana", "heroi")
                .with("audio", "audio/oi.wav")
                .with("dialogo", "conversa"),
            30,
        );
        // O quadro chega 0,5 s depois da linha.
        quadro(&mut s, 60, &[linha]);
        s.motor_mut().renderizar(0.1).expect("offline");
        let pos = s.motor().vozes_ref().position_s("fala:ana");
        assert!(pos.is_some_and(|t| (t - 0.6).abs() < 0.05), "{pos:?}");
        s.pausar();
        s.motor_mut().renderizar(0.1).expect("offline");
        assert!(!s.falando("ana"));
        s.retomar(1.5);
        s.motor_mut().renderizar(0.1).expect("offline");
        let pos = s.motor().vozes_ref().position_s("fala:ana");
        assert!(pos.is_some_and(|t| (t - 1.1).abs() < 0.05), "{pos:?}");
        quadro(
            &mut s,
            91,
            &[WorldEvent::new("dialog.end", "conversa", "ana")],
        );
        assert!(!s.falando("ana"));
    }

    #[test]
    fn granular_encharcado_vale_como_liquido() {
        let areia = granular();
        assert!(!areia.liquido(None));
        assert!(!areia.liquido(Some(0.1)));
        assert!(areia.liquido(Some(0.3)));
        let lama = MaterialSonoro::novo(
            "lama",
            "lama",
            MaterialParams {
                default_phase: Phase::Liquid,
                ..Default::default()
            },
        );
        assert!(lama.liquido(None));
        assert_eq!(lama.categoria_fisica(), CategoriaMaterial::Agua);
        assert_eq!(areia.categoria_fisica(), CategoriaMaterial::Terra);
    }

    #[test]
    fn respingo_de_granular_marca_o_chao_por_um_tempo() {
        let p = Pasta::nova("molhado");
        let mut s = som_em(&p.projeto());
        s.definir_materiais([granular()]);
        let mut ev = no_passo(WorldEvent::new("physics.splash", "sim", ""), 1);
        ev.fisica = Some(SimEvent::Splash {
            pos: Vec3::new(0.5, 0.5, 0.5),
            speed: 2.0,
            material: MaterialId(0),
        });
        quadro(&mut s, 1, &[ev]);
        assert!(s.esta_molhado(Vec3::new(0.2, 1.1, 0.8)));
        assert!(!s.esta_molhado(Vec3::new(3.0, 0.5, 0.5)));
        quadro(&mut s, 200, &[]);
        assert!(!s.esta_molhado(Vec3::new(0.5, 0.5, 0.5)));
    }

    fn contato(tipo: &str, velocidade: f32, impulso: f32) -> WorldEvent {
        WorldEvent::new(tipo, "carro", "muro")
            .with("pos", Vec3::new(1.0, 0.0, -1.0))
            .with("velocidade", velocidade)
            .with("impulso", impulso)
            .with("forca", impulso * 60.0)
            .with("material", "lataria")
            .with("material_alvo", "pedra")
    }

    #[test]
    fn batida_soa_pela_energia_e_uma_vez_por_par() {
        let p = Pasta::nova("batida");
        let mut s = som_em(&p.projeto());
        // pousar devagar é mudo
        quadro(
            &mut s,
            1,
            &[no_passo(contato("contato.inicio", 0.1, 20.0), 1)],
        );
        assert_eq!(s.contagem().sons, 0);
        let bate = contato("contato.inicio", 6.0, 5000.0);
        quadro(&mut s, 2, &[no_passo(bate.clone(), 2)]);
        assert_eq!(s.contagem().sons, 1);
        assert_eq!(ativas(&mut s), 1);
        // tremendo no lugar, não repete; mais tarde, sim
        quadro(&mut s, 3, &[no_passo(bate.clone(), 3)]);
        assert_eq!(s.contagem().sons, 1);
        quadro(&mut s, 20, &[no_passo(bate, 20)]);
        assert_eq!(s.contagem().sons, 2);
    }

    #[test]
    fn raspagem_dura_enquanto_ha_aviso() {
        let p = Pasta::nova("raspagem");
        let mut s = som_em(&p.projeto());
        for passo in [6, 12, 18] {
            let r = no_passo(contato("contato.mantido", 5.0, 40.0), passo);
            quadro(&mut s, passo, &[r]);
        }
        assert_eq!(ativas(&mut s), 1, "o par é uma fonte só");
        assert!(s.motor().niveis().vozes_ativas == 1 && s.raspando.len() == 1);
        quadro(&mut s, 60, &[]);
        assert!(s.raspando.is_empty());
        for _ in 0..5 {
            ativas(&mut s);
        }
        assert_eq!(ativas(&mut s), 0, "sem aviso, acaba");
    }

    #[test]
    fn passo_usa_o_som_do_material_ou_a_sintese() {
        let p = Pasta::nova("passo");
        let mut s = som_em(&p.projeto());
        s.definir_materiais([granular()]);
        let def = |r: &str| SomDePasso {
            sintese: r.into(),
            ..Default::default()
        };
        s.definir_passos([
            ("Areia".into(), def("pouso")),
            ("lama".into(), def("beber")),
        ]);
        let passo = |material: &str| {
            WorldEvent::new("body.step", "heroi", "")
                .with("pos", Vec3::ZERO)
                .with("material", material)
                .with("massa", 70.0f32)
        };
        quadro(&mut s, 1, &[passo("areia")]);
        assert!(s.receitas.contains_key("pouso") && !s.receitas.contains_key("beber"));
        quadro(&mut s, 2, &[passo("areia").with("umidade", 0.3f32)]);
        assert!(s.receitas.contains_key("beber"));
        quadro(&mut s, 3, &[passo("granito")]);
        assert_eq!(s.contagem().sons, 3);
    }

    #[test]
    fn fogo_volta_depois_da_pausa() {
        let p = Pasta::nova("fogo");
        let mut s = som_em(&p.projeto());
        let mut ev = no_passo(WorldEvent::new("physics.ignition", "sim", ""), 1);
        ev.fisica = Some(SimEvent::Ignition {
            particle: 3,
            pos: Vec3::ZERO,
            material: MaterialId(0),
        });
        quadro(&mut s, 1, &[ev]);
        assert_eq!(ativas(&mut s), 1);
        s.pausar();
        assert_eq!(ativas(&mut s), 0);
        s.retomar(0.1);
        assert_eq!(ativas(&mut s), 1);
    }

    #[test]
    fn laco_acompanha_a_entidade() {
        let p = Pasta::nova("segue");
        let mut s = som_em(&p.projeto());
        let toca = [play("motor", true).with("pos", Vec3::ZERO)];
        for (passo, x) in [(1u64, 0.0f32), (2, 4.0)] {
            let onde = move |id: &str| (id == "heroi").then_some(Vec3::X * x);
            s.quadro(&EntradaSom {
                passo,
                tempo_s: passo as f64 / 60.0,
                eventos: if passo == 1 { &toca } else { &[] },
                ouvinte: Listener::default(),
                vento: None,
                posicao_de: Some(&onde),
            });
        }
        assert_eq!(s.lacos["heroi|motor"].pedido.posicao, Some(Vec3::X * 4.0));
    }

    #[test]
    fn sem_regras_usa_as_trilhas_sintetizadas() {
        let p = Pasta::nova("trilhas");
        let motor = AudioEngine::novo(ConfigAudio::offline(8000));
        let mut s = SomDoQuadro::novo(motor, &p.projeto(), ConfigSomDoQuadro::default());
        let ev = WorldEvent::new("music.state", "padrao", "")
            .with("estado", "exploração")
            .with("transicao_s", 0.1f32);
        quadro(&mut s, 1, &[ev]);
        s.motor_mut().renderizar(1.0).expect("offline");
        assert_eq!(s.contagem().trocas_musica, 1);
        assert!(s.motor().niveis().musica.pico > 0.01);
    }
}
