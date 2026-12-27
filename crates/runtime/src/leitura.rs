//! O que o laço de quadros lê da engine e o que ele manda para ela, sem nunca esperar o passo da
//! simulação.
//!
//! - [`Publicado`]: o par de passos do quadro (`EngineHandle::quadro_na_tela()`) e o painel da sessão
//!   (`EngineHandle::painel()`). HUD, som, câmera e desenho ([`Extrator`]) saem daqui.
//! - [`Comandos`]: mudanças no mundo e consultas que só ele responde (receitas, loja) vão para uma thread própria, em ordem, e voltam num quadro seguinte.

use crate::combate::{self, PedidoCombate};
use crate::dados::{Fixos, Vitrines};
use crate::visao::ControleCamera;
use api::{Engine, EngineHandle, Painel, QuadroPar, RelogioExibicao};
use crossbeam_channel::{Receiver, Sender};
use game::ActionDef;
use glam::{Vec2, Vec3};
use render::camera::yaw_pitch_dir;
use render::combate::{Acontecimento, Combate, RegrasVisuais};
use render::{
    CameraPose, CameraRig, CameraSwitcher, CameraTurn, ExtractCache, ExtractOptions, FlyInput,
    MeshStats, Projection, RenderScene, active_camera_pose_quadro, camera_em_terceira_pessoa,
    entidade_em_primeira_pessoa, extract_quadro,
};
use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use world::camera::CameraMode;

/// Quanto o campo de visão fecha com a arma na mira.
const APROXIMA_NA_MIRA: f32 = 0.22;

/// O par de passos a mostrar e o painel da sessão. Pegue uma vez por quadro.
#[derive(Clone, Debug)]
pub struct Publicado {
    /// Os dois passos entre os quais o quadro cai, com o `alpha`.
    pub par: QuadroPar,
    /// Scripts, métricas e ritmo.
    pub painel: Arc<Painel>,
}

impl Publicado {
    /// O que está publicado agora (só copia ponteiros).
    pub fn agora(h: &EngineHandle) -> Self {
        Self {
            par: h.quadro(),
            painel: h.painel(),
        }
    }

    /// O que a tela deve mostrar neste quadro, no tempo do relógio da janela. Câmera, entidades, HUD e
    /// som leem deste mesmo par.
    pub fn na_tela(
        h: &EngineHandle,
        relogio: &mut RelogioExibicao,
        monitor: Option<Duration>,
    ) -> Self {
        Self {
            par: h.quadro_na_tela(relogio, monitor),
            painel: h.painel(),
        }
    }

    /// Nome para exibir de uma entidade.
    pub fn nome(&self, id: &str) -> String {
        self.par
            .atual
            .entidade(id)
            .map(|(e, _)| e.nome.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_string())
    }
}

/// Desenho do mundo num instante.
#[derive(Debug)]
pub struct Imagem {
    /// Cena para o renderer.
    pub cena: RenderScene,
    /// Câmera.
    pub pose: CameraPose,
    /// Para onde a câmera de terceira pessoa olha, pelo giro próprio dela.
    pub orbita: Option<Vec3>,
    /// Modo da câmera ativa.
    pub modo: Option<CameraMode>,
    /// Fração entre os dois últimos passos (1 = o atual).
    pub alpha: f32,
    /// Desenhou entre dois passos.
    pub interpolado: bool,
    /// Malhas visuais.
    pub malhas: MeshStats,
    /// Pose da câmera, com os raios contra o cenário, ms.
    pub camera_ms: f64,
}

/// Monta o desenho do mundo a partir dos quadros publicados.
pub struct Extrator {
    projeto: PathBuf,
    rig: CameraRig,
    switcher: CameraSwitcher,
    cache: ExtractCache,
    combate: Combate,
    /// Giro a pôr numa câmera quando a tela chegar a este tempo simulado.
    retomar: Option<(String, CameraTurn, f64)>,
    /// Arquivos do projeto que mudaram (só no desenvolvimento).
    observador: Option<import::AssetWatcher>,
}

impl std::fmt::Debug for Extrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extrator")
            .field("projeto", &self.projeto)
            .finish_non_exhaustive()
    }
}

impl Extrator {
    /// Extrator do projeto; com `observar`, relê modelos e imagens que mudam no disco.
    pub fn new(projeto: PathBuf, observar: bool) -> Self {
        let observador = observar
            .then(|| import::AssetWatcher::new(&projeto, Duration::from_millis(200)))
            .and_then(|r| {
                r.map_err(|e| tracing::warn!("recarga de modelos e imagens: {e}"))
                    .ok()
            });
        Self {
            projeto,
            rig: CameraRig::new(),
            switcher: CameraSwitcher::new(""),
            cache: ExtractCache::new(),
            combate: Combate::default(),
            retomar: None,
            observador,
        }
    }

    /// Outra cena: esquece câmeras e geometria.
    pub fn reiniciar(&mut self) {
        self.rig = CameraRig::new();
        self.switcher = CameraSwitcher::new("");
        self.cache = ExtractCache::new();
        self.combate = Combate::default();
        self.retomar = None;
    }

    /// Aparência do combate na fase aberta.
    pub fn usar_regras(&mut self, r: RegrasVisuais) {
        self.combate.usar_regras(r);
    }

    /// As marcas de tiro e de sangue mais novas, para o save.
    pub fn marcas_para_o_save(&self) -> Vec<u8> {
        self.combate.guardar(&self.cache)
    }

    /// Põe de volta as marcas de um save, aberto no tempo simulado `tempo_s`. Chame depois de
    /// [`Extrator::usar_regras`], que zera o estado.
    pub fn por_marcas(&mut self, bytes: &[u8], tempo_s: f64) {
        if let Err(e) = self.combate.restaurar(bytes, tempo_s, &mut self.cache) {
            // é só aparência: o resto do save vale inteiro
            tracing::warn!("marcas do save: {e}; seguindo sem elas");
        }
    }

    /// Acontecimento do jogo: aparece quando a tela chegar ao instante dele.
    pub fn receber(&mut self, a: Acontecimento) {
        self.combate.receber(a);
    }

    /// Giro da câmera `id`, se é uma que o jogador gira em volta de um alvo.
    pub fn giro(&self, id: &str) -> Option<CameraTurn> {
        self.rig.turn(id)
    }

    /// Põe este giro na câmera `id` quando a tela chegar ao tempo simulado `quando`, por corte.
    pub fn retomar_giro(&mut self, id: String, giro: CameraTurn, quando: f64) {
        self.retomar = Some((id, giro, quando));
    }

    /// O que ainda não chegou ao desenho.
    pub fn pendencias(&self) -> render::Pendencias {
        self.cache.pendencias()
    }

    /// Devolve um desenho usado, para reaproveitar os vetores.
    pub fn devolver(&mut self, c: RenderScene) {
        self.cache.recycle(c);
    }

    /// Desenho do par, com a câmera ativa movida pelo jogador.
    pub fn montar(
        &mut self,
        par: &QuadroPar,
        controle: ControleCamera,
        pedido: PedidoCombate,
        dt: f32,
        tapado: bool,
    ) -> Imagem {
        if let Some(o) = &self.observador {
            let mudancas = o.drain();
            if !mudancas.is_empty() {
                self.cache.recarregar(&mudancas);
            }
        }
        let alpha = par.alpha();
        let def = par.atual.camera_ativa();
        if let Some((id, giro, quando)) = &self.retomar
            && par.atual.tempo_s + 1e-6 >= *quando
            && let Some(d) = par.atual.camera(id)
        {
            self.rig.set_turn(d, *giro);
            self.retomar = None;
            // uma transição que estava no meio atravessaria o mapa
            self.switcher = CameraSwitcher::new("");
        }
        let voo = match def.map(|d| &d.mode) {
            Some(CameraMode::ThirdPerson { .. } | CameraMode::Orbit { .. })
                if controle.olhar != Vec2::ZERO =>
            {
                Some(FlyInput {
                    look: controle.olhar,
                    movement: Vec3::ZERO,
                    ..FlyInput::default()
                })
            }
            Some(CameraMode::Free { .. }) => controle.voo.map(|movement| FlyInput {
                movement,
                look: controle.olhar,
                speed: 8.0,
                boost: controle.rapido,
            }),
            _ => None,
        };
        if let (Some(d), Some(v)) = (def, &voo) {
            self.rig.fly(d, v, dt);
        }
        let t = std::time::Instant::now();
        let mut pose = active_camera_pose_quadro(par, alpha, &mut self.rig, &mut self.switcher, dt);
        let camera_ms = t.elapsed().as_secs_f64() * 1000.0;
        let situacao = combate::situacao(&par.atual, &pose, &pedido);
        self.combate.ligar_respingos(pedido.respingos);
        self.combate
            .preparar(par, &pose, &situacao, pedido.sangue, dt, &mut self.cache);
        // mirar aproxima a vista
        if let Projection::Perspectiva { fov, .. } = &mut pose.projection {
            *fov *= 1.0 - APROXIMA_NA_MIRA * self.combate.mira();
        }
        let opts = ExtractOptions {
            projeto: Some(&self.projeto),
            tapado,
            primeira_pessoa: entidade_em_primeira_pessoa(&par.atual),
            some_perto: camera_em_terceira_pessoa(&par.atual),
            na_mao: self.combate.na_mao(),
            luzes_extras: self.combate.luzes(),
            sangue: self.combate.sangue(pedido.sangue),
            chamas: pedido.chamas,
            vegetacao: pedido.vegetacao,
            ..ExtractOptions::default()
        }
        .with_camera(&pose)
        .with_alpha(alpha);
        let mut cena = extract_quadro(par, &opts, &mut self.cache);
        self.combate.completar(&pose, &self.cache, &mut cena);
        Imagem {
            cena,
            pose,
            orbita: def
                .and_then(|d| self.rig.orbit(&d.id))
                .map(|(guinada, arfagem)| yaw_pitch_dir(guinada, arfagem)),
            modo: def.map(|d| d.mode.clone()),
            alpha,
            interpolado: self.cache.stats().interpolated,
            malhas: self.cache.mesh_stats(),
            camera_ms,
        }
    }
}

/// O que só muda quando a cena é trocada, lido uma vez.
#[derive(Debug)]
pub struct DadosFase {
    /// Passo da simulação, s.
    pub dt: f32,
    /// Ações extras da fase.
    pub acoes_extras: Vec<ActionDef>,
    /// Regras que a interface e o som usam.
    pub fixos: Fixos,
    /// Cena aberta.
    pub cena: String,
    /// Nome dela.
    pub nome: String,
    /// Aparência do combate.
    pub visuais: RegrasVisuais,
    /// O que veio do save que abriu.
    pub aberto: crate::saves::Aberto,
}

impl DadosFase {
    /// Lê da engine.
    pub fn ler(e: &Engine) -> Self {
        let regras = &e.world().game;
        Self {
            dt: e.dt() as f32,
            acoes_extras: regras.acoes_extras.clone(),
            fixos: Fixos::das_regras(regras),
            cena: e.scene_path().to_string(),
            nome: e.world().scene.nome.clone(),
            visuais: combate::das_regras(regras),
            aberto: Default::default(),
        }
    }
}

/// O que um comando devolve ao laço de quadros.
#[derive(Debug, Default)]
pub struct Retorno {
    /// Som de interface.
    pub som: Option<&'static str>,
    /// Aviso na tela.
    pub aviso: Option<(crate::sobreposicao::Nivel, String)>,
    /// Um save foi gravado.
    pub salvou: bool,
    /// Voltou a um checkpoint: `Ok` com o id dele, `Err` = não foi possível.
    pub respawn: Option<Result<String, String>>,
    /// Receitas e loja para a interface.
    pub vitrines: Option<Vitrines>,
    /// O resto do trabalho, sem a engine (compactar e gravar um save): corre noutra thread e responde de novo.
    pub depois: Option<Depois>,
}

/// Trabalho que segue fora da trava da engine.
pub struct Depois(pub Box<dyn FnOnce() -> Retorno + Send>);

impl std::fmt::Debug for Depois {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Depois")
    }
}

impl Retorno {
    /// Nada por ora: `f` faz o resto fora da engine, noutra thread, e a resposta dela chega depois.
    pub fn depois(f: impl FnOnce() -> Retorno + Send + 'static) -> Self {
        Self {
            depois: Some(Depois(Box::new(f))),
            ..Self::default()
        }
    }

    /// Som de confirmação, ou o erro como aviso.
    pub fn de(r: Result<(), String>) -> Self {
        match r {
            Ok(()) => Self {
                som: Some("confirmar"),
                ..Self::default()
            },
            Err(e) => Self {
                som: Some("erro"),
                aviso: Some((crate::sobreposicao::Nivel::Alerta, e)),
                ..Self::default()
            },
        }
    }
}

type Comando = Box<dyn FnOnce(&mut Engine) -> Retorno + Send>;

/// Mudanças e consultas ao mundo, feitas em ordem por uma thread própria: elas esperam a vez entre
/// dois passos, o quadro não.
pub struct Comandos {
    handle: EngineHandle,
    /// Faz na hora (passo fixo por quadro: a simulação só anda com o quadro).
    direto: bool,
    tx: Option<Sender<Comando>>,
    rx: Receiver<Retorno>,
    prontos: Vec<Retorno>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Comandos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Comandos")
            .field("direto", &self.direto)
            .finish_non_exhaustive()
    }
}

/// Um pânico num comando não pode levar a thread (e os comandos seguintes) junto.
fn executar(h: &EngineHandle, c: impl FnOnce(&mut Engine) -> Retorno) -> Retorno {
    std::panic::catch_unwind(AssertUnwindSafe(|| h.with_mut(c))).unwrap_or_else(|p| {
        tracing::error!(
            "comando interrompido: {}",
            crate::abertura::texto_do_panico(&*p)
        );
        Retorno::default()
    })
}

impl Comandos {
    /// Comandos da engine.
    pub fn new(handle: EngineHandle, direto: bool) -> Self {
        let (tx, fila) = crossbeam_channel::unbounded::<Comando>();
        let (tx_ret, rx) = crossbeam_channel::unbounded();
        let h = handle.clone();
        let thread = std::thread::Builder::new()
            .name("evengia-comandos".into())
            .spawn(move || {
                // o disco fica numa thread só dele: ocupado, não segura a engine nem os outros comandos
                let (tx_disco, fila_disco) = crossbeam_channel::unbounded::<Depois>();
                let respostas = tx_ret.clone();
                let disco = std::thread::Builder::new()
                    .name("evengia-gravacao".into())
                    .spawn(move || {
                        while let Ok(d) = fila_disco.recv() {
                            let _ = respostas.send((d.0)());
                        }
                    });
                while let Ok(c) = fila.recv() {
                    let mut r = executar(&h, c);
                    if let Some(d) = r.depois.take()
                        && let Err(e) = tx_disco.send(d)
                    {
                        // sem a thread do disco, grava aqui mesmo, já sem a trava
                        r = (e.0.0)();
                    }
                    if tx_ret.send(r).is_err() {
                        break;
                    }
                }
                drop(tx_disco);
                if let Ok(d) = disco {
                    let _ = d.join();
                }
            });
        let thread = match thread {
            Ok(t) => Some(t),
            Err(e) => {
                tracing::error!("thread de comandos: {e}; fazendo no quadro");
                None
            }
        };
        Self {
            handle,
            direto: direto || thread.is_none(),
            tx: Some(tx),
            rx,
            prontos: Vec::new(),
            thread,
        }
    }

    /// Pede algo ao mundo.
    pub fn pedir(&mut self, f: impl FnOnce(&mut Engine) -> Retorno + Send + 'static) {
        if self.direto {
            let mut r = executar(&self.handle, f);
            if let Some(d) = r.depois.take() {
                r = (d.0)();
            }
            self.prontos.push(r);
        } else if let Some(tx) = &self.tx
            && tx.send(Box::new(f)).is_err()
        {
            tracing::error!("a thread de comandos parou: a ação foi perdida");
        }
    }

    /// Respostas que chegaram.
    pub fn respostas(&mut self) -> Vec<Retorno> {
        let mut v = std::mem::take(&mut self.prontos);
        v.extend(self.rx.try_iter());
        v
    }

    /// Faz o que está na fila e encerra a thread.
    pub fn encerrar(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Condições que esperam a vez delas em outra thread: com a simulação atrasada, tentar a trava uma vez por quadro
/// pode nunca acertar.
pub struct CondicoesNaFila {
    pub quais: Vec<String>,
    pub pronta: std::sync::mpsc::Receiver<BTreeMap<String, Result<bool, String>>>,
}

impl CondicoesNaFila {
    pub fn pedir(h: &EngineHandle, condicoes: &[String]) -> Self {
        let (tx, pronta) = std::sync::mpsc::channel();
        let (h, x) = (h.clone(), condicoes.to_vec());
        std::thread::spawn(move || {
            let v = h.with(|e| x.iter().map(|c| (c.clone(), e.evaluate_bool(c))).collect());
            // quem pediu pode ter desistido
            let _ = tx.send(v);
        });
        Self {
            quais: condicoes.to_vec(),
            pronta,
        }
    }
}

/// Avalia uma vez as condições do roteiro do canal de controle, sem esperar a engine: pelo quadro
/// publicado e, no que ele não sabe, pelo mundo, se a trava estiver livre. A que não pôde ser
/// avaliada fica fora do mapa (não é falsa: vai para [`CondicoesNaFila`]).
pub fn avaliar(h: &EngineHandle, condicoes: &[String]) -> BTreeMap<String, Result<bool, String>> {
    let mut prontas = BTreeMap::new();
    let mut faltam = Vec::new();
    for c in condicoes {
        match h.avaliar(c).map(|r| r.verdade()) {
            Ok(Some(v)) => {
                prontas.insert(c.clone(), Ok(v));
            }
            Ok(None) => faltam.push(c),
            Err(e) => {
                prontas.insert(c.clone(), Err(e));
            }
        }
    }
    if !faltam.is_empty()
        && let Some(v) = h.try_with(|e| {
            faltam
                .iter()
                .map(|c| ((*c).clone(), e.evaluate_bool(c)))
                .collect::<Vec<_>>()
        })
    {
        prontas.extend(v);
    }
    prontas
}
