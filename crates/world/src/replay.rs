//! Replay `*.evreplay`: seed + cena + entradas por passo, para reproduzir uma partida inteira de
//! forma determinística (depuração, regressão, treino de IA).
//!
//! Formato: contêiner `EVRP` (ver [`crate::format`]) com [`ReplayHeader`] (seed, cena e hash
//! blake3 dela, passos, hash final) e corpo postcard + zstd ([`ReplayData`]: snapshot inicial
//! opcional, entradas por passo e hashes de verificação a cada N passos).
//!
//! [`ReplayPlayer`] reproduz e confere os hashes; na primeira diferença para e aponta o passo.

use crate::error::{WorldError, WorldResult};
use crate::format::{decode_body, decode_header, encode_container, write_bytes};
use crate::scene::SceneGame;
use crate::snapshot::Snapshot;
use crate::value::{Value, ValueMap};
use crate::world::World;
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Versão atual do formato de replay.
pub const REPLAY_FORMAT_VERSION: u32 = 2;
/// Cabeçalho mágico.
pub const REPLAY_MAGIC: &[u8; 4] = b"EVRP";

/// Entrada aplicada num passo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    /// Ação nomeada para uma entidade (`andar`, `pular`, `interagir`...).
    Acao {
        /// Entidade.
        entidade: String,
        /// Ação.
        acao: String,
        /// Botão (0/1) ou eixo (-1..1).
        valor: f32,
        /// Eixo 2D.
        eixo: Vec2,
        /// Parâmetros extras.
        params: ValueMap,
    },
    /// Ativações musculares de um corpo (na ordem dos músculos do corpo).
    Musculos {
        /// Entidade.
        entidade: String,
        /// Ativações 0..1.
        ativacoes: Vec<f32>,
    },
    /// Operação de cena (JSON de `world::edit::SceneOp`).
    Cena {
        /// Operação em JSON.
        op_json: String,
    },
    /// Evento de jogo.
    Jogo {
        /// Tipo (`porta_aberta` vira `game.porta_aberta`).
        tipo: String,
        /// Origem.
        origem: String,
        /// Alvo.
        alvo: String,
        /// Dados.
        dados: ValueMap,
    },
    /// Define ou apaga uma variável de jogo.
    Variavel {
        /// Nome.
        nome: String,
        /// Valor (ausente = apagar).
        valor: Option<Value>,
    },
    /// Entrada do sistema: troca o passo da simulação (predefinição ou passo livre do
    /// governador de ritmo; ver [`crate::ritmo`]). Gravada como qualquer entrada, para replays e
    /// voltar no tempo reproduzirem a mesma sequência de passos.
    Sistema {
        /// Passo novo, ms (preso a [`crate::ritmo::DT_MIN_MS`]..[`crate::ritmo::DT_MAX_MS`]).
        dt_ms: f32,
    },
}

impl InputEvent {
    /// Ação simples (botão ou eixo).
    pub fn action(entidade: &str, acao: &str, valor: f32) -> Self {
        InputEvent::Acao {
            entidade: entidade.to_string(),
            acao: acao.to_string(),
            valor,
            eixo: Vec2::ZERO,
            params: ValueMap::new(),
        }
    }

    /// Troca do passo da simulação, ms.
    pub fn step_dt(dt_ms: f32) -> Self {
        InputEvent::Sistema { dt_ms }
    }

    /// Operação de cena.
    pub fn scene_op(op: &crate::edit::SceneOp) -> Self {
        InputEvent::Cena {
            op_json: op.to_json(),
        }
    }
}

/// Cabeçalho do replay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReplayHeader {
    /// Seed da cena.
    pub seed: u64,
    /// Caminho da cena no projeto.
    pub cena_caminho: String,
    /// Hash blake3 da cena autoral no formato atual.
    pub cena_hash: [u8; 32],
    /// Passo inicial.
    pub passo_inicial: u64,
    /// Passos gravados.
    pub passos: u64,
    /// Hash do mundo no fim.
    pub hash_final: u64,
    /// Versão da engine que gravou.
    pub versao_engine: String,
    /// Há snapshot inicial no corpo.
    pub com_snapshot: bool,
    /// [`sim_core::REVISAO_FISICA`] de quem gravou; 0 = gravado antes de ela existir. Fica por último: o
    /// cabeçalho antigo acaba antes dela.
    #[serde(default, deserialize_with = "zero_se_faltar")]
    pub revisao_fisica: u32,
}

fn zero_se_faltar<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(u32::deserialize(d).unwrap_or(0))
}

/// Corpo do replay.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplayData {
    /// Snapshot inicial (`.evsnap` em bytes), quando a gravação não começou na abertura da cena.
    pub snapshot_inicial: Option<Vec<u8>>,
    /// Entradas: (passo em que foram aplicadas, antes do `step`; entrada).
    pub entradas: Vec<(u64, InputEvent)>,
    /// Intervalo dos hashes de verificação, passos.
    pub intervalo_verificacao: u32,
    /// Hashes de verificação: (passo depois do `step`, hash do mundo).
    pub verificacoes: Vec<(u64, u64)>,
    /// Motor (CPU ou GPU) em que foi gravado: a escolha é medida ao abrir a cena, e uma reprodução
    /// sem snapshot precisa repetir a mesma.
    pub motor: sim_core::Motor,
}

/// Replay completo.
#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    /// Cabeçalho.
    pub cabecalho: ReplayHeader,
    /// Corpo.
    pub dados: ReplayData,
}

impl Replay {
    /// Bytes do arquivo `.evreplay`.
    pub fn to_bytes(&self) -> WorldResult<Vec<u8>> {
        encode_container(
            REPLAY_MAGIC,
            REPLAY_FORMAT_VERSION,
            &self.cabecalho,
            &self.dados,
            3,
        )
    }

    /// Lê de bytes.
    pub fn from_bytes(bytes: &[u8]) -> WorldResult<Self> {
        let (versao, cabecalho, corpo) =
            decode_header::<ReplayHeader>(REPLAY_MAGIC, "replay", bytes)?;
        let dados = match versao {
            REPLAY_FORMAT_VERSION => decode_body("replay", corpo)?,
            v => {
                return Err(WorldError::Versao {
                    formato: "replay",
                    versao: v,
                    suportada: REPLAY_FORMAT_VERSION,
                });
            }
        };
        Ok(Self { cabecalho, dados })
    }

    /// Grava e devolve o tamanho.
    pub fn save(&self, caminho: &Path) -> WorldResult<u64> {
        let b = self.to_bytes()?;
        write_bytes(caminho, &b)?;
        Ok(b.len() as u64)
    }

    /// Lê de arquivo.
    pub fn load(caminho: &Path) -> WorldResult<Self> {
        let b = std::fs::read(caminho).map_err(|e| WorldError::io(caminho, e))?;
        Self::from_bytes(&b)
    }
}

/// Gravador de replay.
#[derive(Clone, Debug)]
pub struct ReplayRecorder {
    replay: Replay,
}

impl ReplayRecorder {
    /// Começa a gravar no estado atual do mundo. Com `com_snapshot`, o estado inicial vai junto
    /// (reprodução sem reabrir a cena); sem ele, o replay pede a cena recém-aberta.
    /// `intervalo` = passos entre hashes de verificação (1 = todo passo).
    pub fn start<G: SceneGame>(
        world: &World<G>,
        com_snapshot: bool,
        intervalo: u32,
    ) -> WorldResult<Self> {
        let snapshot_inicial = if com_snapshot {
            Some(world.snapshot("replay:inicio")?.to_bytes()?)
        } else {
            None
        };
        Ok(Self {
            replay: Replay {
                cabecalho: ReplayHeader {
                    seed: world.scene.seed,
                    cena_caminho: world.cena_caminho.clone().unwrap_or_default(),
                    cena_hash: world.scene_hash()?,
                    passo_inicial: world.sim.step_index,
                    passos: 0,
                    hash_final: world.state_hash(),
                    versao_engine: crate::ENGINE_VERSION.to_string(),
                    com_snapshot,
                    revisao_fisica: sim_core::REVISAO_FISICA,
                },
                dados: ReplayData {
                    snapshot_inicial,
                    entradas: Vec::new(),
                    intervalo_verificacao: intervalo.max(1),
                    verificacoes: Vec::new(),
                    motor: world.sim.motor.motor,
                },
            },
        })
    }

    /// Registra uma entrada aplicada no passo `passo` (antes do `step`).
    pub fn record(&mut self, passo: u64, entrada: InputEvent) {
        self.replay.dados.entradas.push((passo, entrada));
    }

    /// Chamar depois de cada `step`: guarda o hash de verificação quando cabe. Se o mundo
    /// restaurou dentro do passo um estado anterior ao início da gravação (checkpoint,
    /// renascimento), não há o que conferir nesse passo.
    pub fn after_step<G: SceneGame>(&mut self, world: &World<G>) {
        let passo = world.sim.step_index;
        let Some(feitos) = passo.checked_sub(self.replay.cabecalho.passo_inicial) else {
            return;
        };
        if feitos.is_multiple_of(self.replay.dados.intervalo_verificacao as u64) {
            self.replay
                .dados
                .verificacoes
                .push((passo, world.state_hash()));
        }
    }

    /// Aplica as entradas (gravando), avança um passo e confere.
    pub fn step<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        entradas: &[InputEvent],
    ) -> WorldResult<()> {
        let passo = world.sim.step_index;
        for e in entradas {
            world.apply_input(e)?;
            self.record(passo, e.clone());
        }
        world.step();
        self.after_step(world);
        Ok(())
    }

    /// Termina a gravação.
    pub fn finish<G: SceneGame>(mut self, world: &World<G>) -> Replay {
        self.replay.cabecalho.passos = world
            .sim
            .step_index
            .saturating_sub(self.replay.cabecalho.passo_inicial);
        self.replay.cabecalho.hash_final = world.state_hash();
        self.replay
    }
}

/// Primeira divergência encontrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divergence {
    /// Passo em que o hash diferiu.
    pub passo: u64,
    /// Último passo conferido que bateu (a diferença surgiu depois dele).
    pub ultimo_ok: u64,
    /// Hash gravado.
    pub esperado: u64,
    /// Hash obtido.
    pub obtido: u64,
}

impl std::fmt::Display for Divergence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "divergiu no passo {} (último conferido igual: {}): esperado {:016x}, obtido {:016x}",
            self.passo, self.ultimo_ok, self.esperado, self.obtido
        )
    }
}

/// Resultado de uma reprodução.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayReport {
    /// Passos reproduzidos.
    pub passos: u64,
    /// Hashes conferidos.
    pub verificacoes: u32,
    /// Hash final obtido.
    pub hash_final: u64,
    /// Hash final gravado.
    pub hash_esperado: u64,
    /// Primeira divergência.
    pub divergencia: Option<Divergence>,
    /// Por que a reprodução não rodou no motor da gravação (`None` = rodou nele).
    pub outro_motor: Option<String>,
    /// Por que a física não é a da gravação (`None` = é a mesma).
    pub outra_fisica: Option<String>,
}

/// Se o replay foi gravado com outra revisão da física, o aviso para quem o abre.
pub fn outra_fisica(c: &ReplayHeader) -> Option<String> {
    let agora = sim_core::REVISAO_FISICA;
    let quem = match c.revisao_fisica {
        r if r == agora => return None,
        0 => "desconhecida, anterior à 1".to_string(),
        r => r.to_string(),
    };
    Some(format!(
        "gravado com outra revisão da física ({quem}; esta é a {agora}); o resultado pode divergir"
    ))
}

/// Se a reprodução deixou o motor da gravação neste passo, a explicação para quem a pediu.
pub fn outro_motor(sim: &sim_core::Sim) -> Option<String> {
    let nome = |m| match m {
        sim_core::Motor::Cpu => "CPU",
        sim_core::Motor::Gpu => "GPU",
    };
    sim.avisos.first().map(|a| {
        format!(
            "gravado na {}, e daqui em diante rodou na {} ({}): os dois motores não dão o mesmo resultado bit a bit",
            nome(a.de),
            nome(a.para),
            a.causa
        )
    })
}

impl ReplayReport {
    /// O resultado numa frase, com o motivo se o motor ou a física não foi o da gravação.
    pub fn resumo(&self) -> String {
        let mut t = match &self.divergencia {
            Some(d) => d.to_string(),
            None if self.ok() => format!(
                "idêntico: {} passos, {} hashes conferidos, hash final {:016x}",
                self.passos, self.verificacoes, self.hash_final
            ),
            None => format!(
                "divergiu: hash final {:016x}, gravado {:016x}",
                self.hash_final, self.hash_esperado
            ),
        };
        for m in self.outra_fisica.iter().chain(&self.outro_motor) {
            t.push_str("; ");
            t.push_str(m);
        }
        t
    }

    /// Reprodução idêntica.
    pub fn ok(&self) -> bool {
        self.divergencia.is_none() && self.hash_final == self.hash_esperado
    }
}

/// Reprodutor de replay.
#[derive(Clone, Debug)]
pub struct ReplayPlayer {
    replay: Replay,
    k_entrada: usize,
    k_verif: usize,
    ultimo_ok: u64,
    verificados: u32,
    outro_motor: Option<String>,
}

impl ReplayPlayer {
    /// Reprodutor.
    pub fn new(replay: Replay) -> Self {
        let ultimo_ok = replay.cabecalho.passo_inicial;
        Self {
            replay,
            k_entrada: 0,
            k_verif: 0,
            ultimo_ok,
            verificados: 0,
            outro_motor: None,
        }
    }

    /// Por que a reprodução não está no motor da gravação (`None` = está nele).
    pub fn outro_motor(&self) -> Option<&str> {
        self.outro_motor.as_deref()
    }

    /// O replay.
    pub fn replay(&self) -> &Replay {
        &self.replay
    }

    /// Prepara o mundo: restaura o snapshot inicial, ou confere que é a mesma cena (hash) e o
    /// mesmo passo inicial.
    pub fn prepare<G: SceneGame>(&mut self, world: &mut World<G>) -> WorldResult<()> {
        if let Some(b) = &self.replay.dados.snapshot_inicial {
            world.restore(&Snapshot::from_bytes(b)?)?;
        } else {
            world.sim.definir_motor(self.replay.dados.motor);
        }
        let c = &self.replay.cabecalho;
        if world.scene_hash()? != c.cena_hash {
            let onde = if c.cena_caminho.is_empty() {
                String::new()
            } else {
                format!(" ('{}')", c.cena_caminho)
            };
            return Err(WorldError::Replay(format!(
                "a cena aberta não é a do replay{onde}: o conteúdo (hash blake3) é diferente. Ou a cena mudou, ou a engine que \
                 gravou (versão {}) lia dela outros valores",
                c.versao_engine
            )));
        }
        if world.sim.step_index != c.passo_inicial {
            return Err(WorldError::Replay(format!(
                "o mundo está no passo {}, o replay começa no {}",
                world.sim.step_index, c.passo_inicial
            )));
        }
        self.k_entrada = 0;
        self.k_verif = 0;
        let inicial = c.passo_inicial;
        self.ultimo_ok = inicial;
        self.verificados = 0;
        self.outro_motor = None;
        // gravação sem nenhum passo: só há o que veio depois do começo
        if self.finished(world) {
            self.aplicar(world, inicial)?;
        }
        Ok(())
    }

    /// Reproduziu tudo.
    pub fn finished<G: SceneGame>(&self, world: &World<G>) -> bool {
        world.sim.step_index >= self.replay.cabecalho.passo_inicial + self.replay.cabecalho.passos
    }

    /// Um passo: aplica as entradas do passo, avança e confere o hash se houver.
    pub fn step<G: SceneGame>(&mut self, world: &mut World<G>) -> WorldResult<Option<Divergence>> {
        let passo = world.sim.step_index;
        let entradas = &self.replay.dados.entradas;
        while self.k_entrada < entradas.len() && entradas[self.k_entrada].0 < passo {
            self.k_entrada += 1;
        }
        self.aplicar(world, passo)?;
        world.step();
        if self.outro_motor.is_none() {
            self.outro_motor = outro_motor(&world.sim);
        }
        let agora = world.sim.step_index;
        let verifs = &self.replay.dados.verificacoes;
        while self.k_verif < verifs.len() && verifs[self.k_verif].0 < agora {
            self.k_verif += 1;
        }
        if self.k_verif < verifs.len() && verifs[self.k_verif].0 == agora {
            let esperado = verifs[self.k_verif].1;
            let obtido = world.state_hash();
            self.k_verif += 1;
            self.verificados += 1;
            if esperado != obtido {
                return Ok(Some(Divergence {
                    passo: agora,
                    ultimo_ok: self.ultimo_ok,
                    esperado,
                    obtido,
                }));
            }
            self.ultimo_ok = agora;
        }
        // o que foi gravado depois do último passo (os scripts rodam no fim dele) ainda faz parte do estado final
        if self.finished(world) {
            self.aplicar(world, agora)?;
        }
        Ok(None)
    }

    /// Aplica as entradas gravadas no passo dado.
    fn aplicar<G: SceneGame>(&mut self, world: &mut World<G>, passo: u64) -> WorldResult<()> {
        while let Some((p, e)) = self.replay.dados.entradas.get(self.k_entrada)
            && *p == passo
        {
            world.apply_input(e)?;
            self.k_entrada += 1;
        }
        Ok(())
    }

    /// Reproduz do começo ao fim (para na primeira divergência).
    pub fn play<G: SceneGame>(&mut self, world: &mut World<G>) -> WorldResult<ReplayReport> {
        self.prepare(world)?;
        let mut divergencia = None;
        while !self.finished(world) {
            if let Some(d) = self.step(world)? {
                divergencia = Some(d);
                break;
            }
        }
        Ok(ReplayReport {
            passos: world.sim.step_index - self.replay.cabecalho.passo_inicial,
            verificacoes: self.verificados,
            hash_final: world.state_hash(),
            hash_esperado: self.replay.cabecalho.hash_final,
            divergencia,
            outro_motor: self.outro_motor.clone(),
            outra_fisica: outra_fisica(&self.replay.cabecalho),
        })
    }
}
