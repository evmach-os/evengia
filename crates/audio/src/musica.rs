//! Música dinâmica: regras em RON, estados de jogo → faixa + camadas, crossfade de potência
//! constante e entrada no próximo compasso.
//!
//! Formato (`*.rules.ron`, versão 1):
//!
//! ```ron
//! (
//!     version: 1,
//!     crossfade_s: 2.5,
//!     entrar_no_compasso: false,
//!     faixas: {
//!         "exploracao": (arquivo: "musica/exploracao.wav", bpm: 88.0, batidas_por_compasso: 4),
//!         "combate": (arquivo: "musica/combate.wav", bpm: 140.0),
//!         "tambores": (arquivo: "musica/tambores.wav", bpm: 140.0),
//!     },
//!     estados: {
//!         exploracao: (faixa: "exploracao"),
//!         combate: (faixa: "combate", camadas: [(faixa: "tambores", volume: 0.8)],
//!                   entrar_no_compasso: Some(true)),
//!     },
//! )
//! ```
//!
//! Caminhos de arquivo são relativos à pasta do arquivo de regras.

use crate::buffer::{CacheCompartilhado, SampleBuffer, travar};
use crate::dsp::curva_potencia_constante;
use crate::erro::AudioError;
use crate::evento::normalizar;
use crate::mixer::{Comando, Enviador};
use crate::receitas;
use crate::sintese::TocadorAmostra;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Versão atual do formato das regras de música.
pub const VERSAO_REGRAS_MUSICA: u32 = 1;

/// Faixa principal + até 3 camadas por estado.
pub(crate) const MAX_CAMADAS: usize = 4;
/// Quantos estados podem soar ao mesmo tempo durante transições encadeadas.
pub(crate) const MAX_DECKS: usize = 4;

/// Estado musical do jogo.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum EstadoMusica {
    /// Sem música (só desliga; não precisa de regra).
    #[default]
    Silencio,
    /// Explorando, calmo.
    Exploracao,
    /// Perigo por perto, tensão.
    Perigo,
    /// Em combate.
    Combate,
    /// Vitória.
    Vitoria,
    /// Derrota.
    Derrota,
    /// Menu principal. Só toca se o projeto tiver uma faixa para ele.
    Menu,
}

impl EstadoMusica {
    /// Todos os estados com trilha sintetizada, em ordem estável.
    pub const COM_MUSICA: [EstadoMusica; 5] = [
        EstadoMusica::Exploracao,
        EstadoMusica::Perigo,
        EstadoMusica::Combate,
        EstadoMusica::Vitoria,
        EstadoMusica::Derrota,
    ];

    /// Índice compacto (0 = silêncio).
    pub(crate) fn indice(self) -> u8 {
        match self {
            EstadoMusica::Silencio => 0,
            EstadoMusica::Exploracao => 1,
            EstadoMusica::Perigo => 2,
            EstadoMusica::Combate => 3,
            EstadoMusica::Vitoria => 4,
            EstadoMusica::Derrota => 5,
            EstadoMusica::Menu => 6,
        }
    }

    /// Inverso de [`EstadoMusica::indice`] (valores desconhecidos viram silêncio).
    pub(crate) fn de_indice(i: u8) -> Self {
        match i {
            1 => EstadoMusica::Exploracao,
            2 => EstadoMusica::Perigo,
            3 => EstadoMusica::Combate,
            4 => EstadoMusica::Vitoria,
            5 => EstadoMusica::Derrota,
            6 => EstadoMusica::Menu,
            _ => EstadoMusica::Silencio,
        }
    }

    /// Estado pelo nome usado nas regras do jogo (aceita acentos e alguns sinônimos).
    pub fn de_nome(nome: &str) -> Option<Self> {
        Some(match normalizar(nome).as_str() {
            "silencio" | "nenhum" | "nenhuma" | "off" | "" => EstadoMusica::Silencio,
            "exploracao" | "explorar" | "calmo" => EstadoMusica::Exploracao,
            "perigo" | "tensao" | "alerta" => EstadoMusica::Perigo,
            "combate" | "luta" | "batalha" => EstadoMusica::Combate,
            "vitoria" | "venceu" => EstadoMusica::Vitoria,
            "derrota" | "perdeu" => EstadoMusica::Derrota,
            "menu" => EstadoMusica::Menu,
            _ => return None,
        })
    }

    /// Nome estável (como no RON).
    pub fn nome(self) -> &'static str {
        match self {
            EstadoMusica::Silencio => "silencio",
            EstadoMusica::Exploracao => "exploracao",
            EstadoMusica::Perigo => "perigo",
            EstadoMusica::Combate => "combate",
            EstadoMusica::Vitoria => "vitoria",
            EstadoMusica::Derrota => "derrota",
            EstadoMusica::Menu => "menu",
        }
    }
}

fn um() -> f32 {
    1.0
}
fn verdadeiro() -> bool {
    true
}
fn bpm_padrao() -> f32 {
    120.0
}
fn batidas_padrao() -> u32 {
    4
}
fn crossfade_padrao() -> f32 {
    2.0
}

/// Uma faixa de música (arquivo WAV ou OGG + metadados de andamento).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaixaDef {
    /// Arquivo WAV ou OGG Vorbis, relativo à pasta das regras.
    pub arquivo: String,
    /// Andamento, batidas por minuto.
    #[serde(default = "bpm_padrao")]
    pub bpm: f32,
    /// Batidas por compasso.
    #[serde(default = "batidas_padrao")]
    pub batidas_por_compasso: u32,
    /// Toca em laço.
    #[serde(default = "verdadeiro")]
    pub repetir: bool,
    /// Volume da faixa (0..1).
    #[serde(default = "um")]
    pub volume: f32,
}

/// Camada adicional tocada em sincronia com a faixa principal do estado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CamadaDef {
    /// Nome da faixa.
    pub faixa: String,
    /// Volume da camada (0..1).
    #[serde(default = "um")]
    pub volume: f32,
}

/// Regra de um estado: faixa principal, camadas e transição.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstadoDef {
    /// Faixa principal (o andamento dela define o compasso).
    pub faixa: String,
    /// Camadas extras (até 3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub camadas: Vec<CamadaDef>,
    /// Volume do estado (0..1).
    #[serde(default = "um")]
    pub volume: f32,
    /// Crossfade ao entrar neste estado (s); sem valor usa o global.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossfade_s: Option<f32>,
    /// Entrar no próximo compasso; sem valor usa o global.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrar_no_compasso: Option<bool>,
}

/// Regras de música dinâmica (arquivo `*.rules.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicRules {
    /// Versão do formato.
    pub version: u32,
    /// Crossfade padrão, s.
    #[serde(default = "crossfade_padrao")]
    pub crossfade_s: f32,
    /// Por padrão, as trocas esperam o próximo compasso da música atual.
    #[serde(default)]
    pub entrar_no_compasso: bool,
    /// Faixas por nome.
    pub faixas: BTreeMap<String, FaixaDef>,
    /// Regra de cada estado.
    pub estados: BTreeMap<EstadoMusica, EstadoDef>,
}

/// Como fazer uma troca de estado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transicao {
    /// Duração do crossfade, s (0 = troca imediata, ainda sem estalo: 5 ms mínimos).
    pub crossfade_s: f32,
    /// Espera o próximo compasso da música que está tocando.
    pub no_compasso: bool,
}

impl MusicRules {
    /// Lê regras de um texto RON (`nome` aparece nos erros), migrando versões antigas.
    pub fn de_ron(texto: &str, nome: &Path) -> Result<Self, AudioError> {
        let erro = |e: ron::error::SpannedError| AudioError::RegrasRon {
            caminho: nome.to_path_buf(),
            detalhe: e.to_string(),
        };
        // `Some(..)` é opcional nos campos opcionais (`crossfade_s: 1.0` também vale).
        let opcoes = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        // Lê primeiro só a versão (campos desconhecidos são ignorados), para migrar antes de
        // exigir o formato atual.
        #[derive(Deserialize)]
        struct SoVersao {
            version: u32,
        }
        let versao: SoVersao = opcoes.from_str(texto).map_err(erro)?;
        let texto = Self::migrar(versao.version, texto)?;
        let regras: MusicRules = opcoes.from_str(&texto).map_err(erro)?;
        regras.validar()?;
        Ok(regras)
    }

    /// Migra o texto de uma versão anterior para a atual. A versão 1 é a primeira; versões
    /// futuras acrescentam passos aqui.
    pub fn migrar(versao: u32, texto: &str) -> Result<String, AudioError> {
        match versao {
            VERSAO_REGRAS_MUSICA => Ok(texto.to_owned()),
            v => Err(AudioError::VersaoRegras {
                encontrada: v,
                suportada: VERSAO_REGRAS_MUSICA,
            }),
        }
    }

    /// Lê regras de um arquivo.
    pub fn carregar(caminho: impl AsRef<Path>) -> Result<Self, AudioError> {
        let caminho = caminho.as_ref();
        let texto = std::fs::read_to_string(caminho).map_err(|fonte| AudioError::Io {
            caminho: caminho.to_path_buf(),
            fonte,
        })?;
        Self::de_ron(&texto, caminho)
    }

    /// Serializa em RON legível.
    pub fn para_ron(&self) -> Result<String, AudioError> {
        let cfg = ron::ser::PrettyConfig::new()
            .depth_limit(4)
            .separate_tuple_members(false)
            .enumerate_arrays(false);
        ron::ser::to_string_pretty(self, cfg).map_err(|e| AudioError::RegrasRon {
            caminho: PathBuf::from("<serialização>"),
            detalhe: e.to_string(),
        })
    }

    /// Confere consistência: versão, faixas citadas existem, números em faixa.
    pub fn validar(&self) -> Result<(), AudioError> {
        if self.version != VERSAO_REGRAS_MUSICA {
            return Err(AudioError::VersaoRegras {
                encontrada: self.version,
                suportada: VERSAO_REGRAS_MUSICA,
            });
        }
        if !(0.0..=60.0).contains(&self.crossfade_s) {
            return Err(AudioError::RegrasInvalidas(format!(
                "crossfade_s = {} fora de 0..60",
                self.crossfade_s
            )));
        }
        for (nome, f) in &self.faixas {
            if !(f.bpm > 0.0 && f.bpm <= 400.0) {
                return Err(AudioError::RegrasInvalidas(format!(
                    "faixa \"{nome}\": bpm {} fora de (0, 400]",
                    f.bpm
                )));
            }
            if f.batidas_por_compasso == 0 || f.batidas_por_compasso > 32 {
                return Err(AudioError::RegrasInvalidas(format!(
                    "faixa \"{nome}\": batidas_por_compasso {} fora de 1..32",
                    f.batidas_por_compasso
                )));
            }
            if f.arquivo.trim().is_empty() {
                return Err(AudioError::RegrasInvalidas(format!(
                    "faixa \"{nome}\" sem arquivo"
                )));
            }
        }
        for (estado, e) in &self.estados {
            if *estado == EstadoMusica::Silencio {
                return Err(AudioError::RegrasInvalidas(
                    "o estado `silencio` não leva regra (ele só desliga a música)".into(),
                ));
            }
            if e.camadas.len() > MAX_CAMADAS - 1 {
                return Err(AudioError::RegrasInvalidas(format!(
                    "estado {}: {} camadas (máximo {})",
                    estado.nome(),
                    e.camadas.len(),
                    MAX_CAMADAS - 1
                )));
            }
            for nome in std::iter::once(&e.faixa).chain(e.camadas.iter().map(|c| &c.faixa)) {
                if !self.faixas.contains_key(nome) {
                    return Err(AudioError::RegrasInvalidas(format!(
                        "estado {} usa a faixa \"{nome}\", que não existe em `faixas`",
                        estado.nome()
                    )));
                }
            }
            if let Some(c) = e.crossfade_s
                && !(0.0..=60.0).contains(&c)
            {
                return Err(AudioError::RegrasInvalidas(format!(
                    "estado {}: crossfade_s = {c} fora de 0..60",
                    estado.nome()
                )));
            }
        }
        Ok(())
    }
}

/// Comandos de música enviados à thread de áudio.
pub(crate) enum ComandoMusica {
    Estado {
        estado: EstadoMusica,
        faixas: [Option<(Arc<SampleBuffer>, f32, bool)>; MAX_CAMADAS],
        quadros_por_compasso: f64,
        volume: f32,
        crossfade: u64,
        no_compasso: bool,
    },
    Silencio {
        crossfade: u64,
        no_compasso: bool,
    },
}

/// Diretor de música (lado da thread principal): escolhe faixas pelas regras e manda trocar.
pub struct MusicDirector {
    env: Enviador,
    cache: CacheCompartilhado,
    taxa: u32,
    regras: Option<MusicRules>,
    faixas: BTreeMap<String, Arc<SampleBuffer>>,
    estado: EstadoMusica,
}

impl std::fmt::Debug for MusicDirector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MusicDirector")
            .field("estado", &self.estado)
            .field("faixas", &self.faixas.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl MusicDirector {
    pub(crate) fn novo(env: Enviador, cache: CacheCompartilhado, taxa: u32) -> Self {
        Self {
            env,
            cache,
            taxa,
            regras: None,
            faixas: BTreeMap::new(),
            estado: EstadoMusica::Silencio,
        }
    }

    /// Carrega regras de um arquivo e pré-carrega todas as faixas (reamostradas para a taxa
    /// de saída), para que trocas de estado nunca leiam disco.
    pub fn carregar_regras(&mut self, caminho: impl AsRef<Path>) -> Result<(), AudioError> {
        let caminho = caminho.as_ref();
        let regras = MusicRules::carregar(caminho)?;
        let base = caminho.parent().unwrap_or(Path::new(".")).to_path_buf();
        self.usar_regras(regras, base)
    }

    /// Usa regras já lidas; `pasta_base` resolve os caminhos relativos das faixas.
    pub fn usar_regras(
        &mut self,
        regras: MusicRules,
        pasta_base: impl AsRef<Path>,
    ) -> Result<(), AudioError> {
        regras.validar()?;
        let base = pasta_base.as_ref();
        let mut faixas = BTreeMap::new();
        {
            let mut cache = travar(&self.cache);
            for (nome, f) in &regras.faixas {
                let caminho = base.join(&f.arquivo);
                let b = if f.repetir {
                    cache.carregar_ciclico(&caminho)?
                } else {
                    cache.carregar(&caminho)?
                };
                faixas.insert(nome.clone(), b);
            }
        }
        self.faixas = faixas;
        self.regras = Some(regras);
        Ok(())
    }

    /// Usa trilhas já prontas (as de [`crate::receitas::musica`]) no lugar de regras de projeto:
    /// cada estado do mapa vira uma faixa em laço, com o andamento da receita.
    pub fn usar_trilhas(
        &mut self,
        trilhas: BTreeMap<EstadoMusica, Arc<SampleBuffer>>,
    ) -> Result<(), AudioError> {
        let mut regras = MusicRules {
            version: VERSAO_REGRAS_MUSICA,
            crossfade_s: crossfade_padrao(),
            entrar_no_compasso: false,
            faixas: BTreeMap::new(),
            estados: BTreeMap::new(),
        };
        let mut faixas = BTreeMap::new();
        for (estado, b) in trilhas {
            let Some((bpm, batidas_por_compasso)) = receitas::andamento(estado) else {
                continue;
            };
            let nome = estado.nome().to_string();
            regras.faixas.insert(
                nome.clone(),
                FaixaDef {
                    arquivo: format!("sintese:{nome}"),
                    bpm,
                    batidas_por_compasso,
                    repetir: true,
                    volume: 1.0,
                },
            );
            regras.estados.insert(
                estado,
                EstadoDef {
                    faixa: nome.clone(),
                    camadas: Vec::new(),
                    volume: 0.8,
                    crossfade_s: None,
                    entrar_no_compasso: None,
                },
            );
            let b = if b.taxa() == self.taxa {
                b
            } else {
                Arc::new(b.reamostrar(self.taxa, true))
            };
            faixas.insert(nome, b);
        }
        regras.validar()?;
        self.faixas = faixas;
        self.regras = Some(regras);
        Ok(())
    }

    /// Regras em uso.
    pub fn regras(&self) -> Option<&MusicRules> {
        self.regras.as_ref()
    }

    /// Estado atual (o último pedido).
    pub fn state(&self) -> EstadoMusica {
        self.estado
    }

    /// Troca o estado com a transição das regras (crossfade de potência constante; entra no
    /// próximo compasso se a regra pedir). Pedir o estado atual não faz nada.
    pub fn set_state(&mut self, estado: EstadoMusica) -> Result<(), AudioError> {
        let regras = self.regras.as_ref().ok_or(AudioError::SemRegras)?;
        let t = match regras.estados.get(&estado) {
            Some(e) => Transicao {
                crossfade_s: e.crossfade_s.unwrap_or(regras.crossfade_s),
                no_compasso: e.entrar_no_compasso.unwrap_or(regras.entrar_no_compasso),
            },
            None if estado == EstadoMusica::Silencio => Transicao {
                crossfade_s: regras.crossfade_s,
                no_compasso: false,
            },
            None => return Err(AudioError::EstadoSemRegra(estado)),
        };
        self.set_state_com(estado, t)
    }

    /// Troca o estado com uma transição explícita.
    pub fn set_state_com(
        &mut self,
        estado: EstadoMusica,
        transicao: Transicao,
    ) -> Result<(), AudioError> {
        if estado == self.estado {
            return Ok(());
        }
        let crossfade = ((transicao.crossfade_s.max(0.005)) * self.taxa as f32) as u64;
        if estado == EstadoMusica::Silencio {
            self.env.enviar(Comando::Musica(ComandoMusica::Silencio {
                crossfade,
                no_compasso: transicao.no_compasso,
            }))?;
            self.estado = estado;
            return Ok(());
        }
        let regras = self.regras.as_ref().ok_or(AudioError::SemRegras)?;
        let def = regras
            .estados
            .get(&estado)
            .ok_or(AudioError::EstadoSemRegra(estado))?;
        let principal = regras.faixas.get(&def.faixa).ok_or_else(|| {
            AudioError::RegrasInvalidas(format!("faixa \"{}\" ausente", def.faixa))
        })?;
        let quadros_por_compasso =
            60.0 / principal.bpm as f64 * principal.batidas_por_compasso as f64 * self.taxa as f64;
        let mut faixas: [Option<(Arc<SampleBuffer>, f32, bool)>; MAX_CAMADAS] = Default::default();
        let nomes = std::iter::once((&def.faixa, 1.0f32))
            .chain(def.camadas.iter().map(|c| (&c.faixa, c.volume)));
        for (slot, (nome, vol_camada)) in faixas.iter_mut().zip(nomes) {
            let f = regras
                .faixas
                .get(nome)
                .ok_or_else(|| AudioError::RegrasInvalidas(format!("faixa \"{nome}\" ausente")))?;
            let b = self.faixas.get(nome).cloned().ok_or_else(|| {
                AudioError::RegrasInvalidas(format!("faixa \"{nome}\" não carregada"))
            })?;
            *slot = Some((b, (f.volume * vol_camada).clamp(0.0, 1.0), f.repetir));
        }
        self.env.enviar(Comando::Musica(ComandoMusica::Estado {
            estado,
            faixas,
            quadros_por_compasso,
            volume: def.volume.clamp(0.0, 1.0),
            crossfade,
            no_compasso: transicao.no_compasso,
        }))?;
        self.estado = estado;
        Ok(())
    }

    /// Desliga a música com fade de `fade_s` segundos.
    pub fn parar(&mut self, fade_s: f32) -> Result<(), AudioError> {
        self.set_state_com(
            EstadoMusica::Silencio,
            Transicao {
                crossfade_s: fade_s,
                no_compasso: false,
            },
        )
    }
}

/// Um estado musical tocando (faixa + camadas) com sua posição de crossfade.
pub(crate) struct Deck {
    pub(crate) ativo: bool,
    pub(crate) estado: EstadoMusica,
    tocadores: [Option<TocadorAmostra>; MAX_CAMADAS],
    volume: f32,
    qpc: f64,
    posicao: u64,
    x: f32,
    dx: f32,
    tocando: bool,
    atraso: u64,
    dx_pendente: Option<f32>,
}

impl Deck {
    fn vazio() -> Self {
        Self {
            ativo: false,
            estado: EstadoMusica::Silencio,
            tocadores: Default::default(),
            volume: 1.0,
            qpc: 0.0,
            posicao: 0,
            x: 0.0,
            dx: 0.0,
            tocando: false,
            atraso: 0,
            dx_pendente: None,
        }
    }

    /// Agenda uma mudança de direção do fade (após `atraso` quadros).
    fn agendar(&mut self, dx: f32, atraso: u64) {
        if atraso == 0 {
            self.dx = dx;
            self.tocando = true;
            self.dx_pendente = None;
            self.atraso = 0;
        } else {
            self.dx_pendente = Some(dx);
            self.atraso = atraso;
        }
    }

    fn esvaziar(&mut self, devolver: &mut impl FnMut(Arc<SampleBuffer>)) {
        for t in self.tocadores.iter_mut() {
            if let Some(t) = t.take() {
                devolver(t.buffer);
            }
        }
        *self = Self::vazio();
    }
}

/// Parte musical do mixer (thread de áudio).
pub(crate) struct MusicaCore {
    decks: [Deck; MAX_DECKS],
}

impl MusicaCore {
    pub(crate) fn novo() -> Self {
        Self {
            decks: std::array::from_fn(|_| Deck::vazio()),
        }
    }

    /// Estado e ganho atual de cada deck (para medição).
    pub(crate) fn decks(&self) -> [(EstadoMusica, f32); MAX_DECKS] {
        std::array::from_fn(|i| {
            let d = &self.decks[i];
            if d.ativo && d.tocando {
                (d.estado, curva_potencia_constante(d.x) * d.volume)
            } else {
                (EstadoMusica::Silencio, 0.0)
            }
        })
    }

    /// Quadros até o próximo compasso do deck dominante (0 se não há música).
    fn quadros_ate_compasso(&self) -> u64 {
        let dominante = self
            .decks
            .iter()
            .filter(|d| d.ativo && d.tocando && d.qpc > 1.0 && d.dx >= 0.0)
            .max_by(|a, b| a.x.total_cmp(&b.x));
        match dominante {
            Some(d) => {
                let fase = d.posicao as f64 % d.qpc;
                if fase < 0.5 {
                    0
                } else {
                    (d.qpc - fase).round() as u64
                }
            }
            None => 0,
        }
    }

    pub(crate) fn comando(
        &mut self,
        cmd: ComandoMusica,
        devolver: &mut impl FnMut(Arc<SampleBuffer>),
    ) {
        match cmd {
            ComandoMusica::Silencio {
                crossfade,
                no_compasso,
            } => {
                let atraso = if no_compasso {
                    self.quadros_ate_compasso()
                } else {
                    0
                };
                let dx = -1.0 / crossfade.max(1) as f32;
                for d in self.decks.iter_mut().filter(|d| d.ativo) {
                    d.agendar(dx, atraso);
                }
            }
            ComandoMusica::Estado {
                estado,
                faixas,
                quadros_por_compasso,
                volume,
                crossfade,
                no_compasso,
            } => {
                let atraso = if no_compasso {
                    self.quadros_ate_compasso()
                } else {
                    0
                };
                let passo = 1.0 / crossfade.max(1) as f32;
                let existente = self
                    .decks
                    .iter()
                    .position(|d| d.ativo && d.estado == estado);
                let alvo = match existente {
                    Some(i) => {
                        // O estado ainda soa (saindo): volta a entrar do ponto onde está.
                        for (b, _, _) in faixas.into_iter().flatten() {
                            devolver(b);
                        }
                        self.decks[i].volume = volume;
                        i
                    }
                    None => {
                        let i = self.decks.iter().position(|d| !d.ativo).unwrap_or_else(|| {
                            // Sem deck livre: reaproveita o mais baixo.
                            let mut menor = 0;
                            for (k, d) in self.decks.iter().enumerate() {
                                if d.x < self.decks[menor].x {
                                    menor = k;
                                }
                            }
                            menor
                        });
                        self.decks[i].esvaziar(devolver);
                        let d = &mut self.decks[i];
                        d.ativo = true;
                        d.estado = estado;
                        d.volume = volume;
                        d.qpc = quadros_por_compasso;
                        for (slot, f) in d.tocadores.iter_mut().zip(faixas) {
                            *slot = f.map(|(b, g, rep)| TocadorAmostra::novo(b, rep, g));
                        }
                        i
                    }
                };
                for (k, d) in self.decks.iter_mut().enumerate() {
                    if !d.ativo {
                        continue;
                    }
                    if k == alvo {
                        d.agendar(passo, atraso);
                    } else {
                        d.agendar(-passo, atraso);
                    }
                }
            }
        }
    }

    /// Mistura a música (acumulando) em `l`/`r`.
    pub(crate) fn render(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        devolver: &mut impl FnMut(Arc<SampleBuffer>),
    ) {
        for d in self.decks.iter_mut().filter(|d| d.ativo) {
            for i in 0..l.len() {
                if d.atraso > 0 {
                    d.atraso -= 1;
                    if d.atraso == 0
                        && let Some(dx) = d.dx_pendente.take()
                    {
                        d.dx = dx;
                        d.tocando = true;
                    }
                }
                if !d.tocando {
                    continue;
                }
                d.x = (d.x + d.dx).clamp(0.0, 1.0);
                let g = curva_potencia_constante(d.x) * d.volume;
                for t in d.tocadores.iter_mut().flatten() {
                    let (a, b) = t.proximo();
                    l[i] += a * g;
                    r[i] += b * g;
                }
                d.posicao += 1;
            }
            if d.dx > 0.0 && d.x >= 1.0 {
                d.dx = 0.0;
            }
            let acabou_fade = d.tocando && d.dx < 0.0 && d.x <= 0.0 && d.dx_pendente.is_none();
            let acabou_faixa = d.tocando && d.tocadores.iter().flatten().all(|t| t.terminou());
            if acabou_fade || acabou_faixa {
                d.esvaziar(devolver);
            }
        }
    }
}
