//! O que a interface mostra da engine, montado a cada quadro do que a simulação publicou
//! (`EngineHandle::quadro` e `painel`): nunca espera um passo. A cena autoral e a hierarquia só
//! são refeitas quando mudam.

use crate::ecs::{Categoria, NoCena};
use api::engine::RhythmMetrics;
use api::{EngineHandle, Painel, QuadroJogo, ScriptStatus, SimMetrics};
use game::{GameRules, ObjectiveStatus, Outcome};
use glam::Vec3;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use world::quadro::QuadroMundo;
use world::scene::EntityKind;
use world::{BodyInfo, CameraDef, CameraMode, HistoryEntry, Scene, SceneEntity};

/// Resumo de uma entidade viva.
#[derive(Clone, Debug)]
pub struct ResumoViva {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Tipo no `world`.
    pub tipo: String,
    /// Dono (instância de prefab ou região).
    pub grupo: Option<String>,
    /// Viva.
    pub vivo: bool,
    /// Partículas.
    pub particulas: usize,
    /// Posição (centro das partículas ou a transformação).
    pub posicao: Vec3,
    /// Etiquetas.
    pub tags: Vec<String>,
}

/// Dados lidos da engine.
pub struct Dados {
    /// Nome do projeto.
    pub projeto: String,
    /// Cena aberta (caminho relativo).
    pub cena_caminho: String,
    /// `2d` ou `3d`.
    pub dim: &'static str,
    /// Tocando.
    pub tocando: bool,
    /// Passo.
    pub passo: u64,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Velocidade.
    pub velocidade: f32,
    /// Passo fixo, s.
    pub dt: f64,
    /// Partículas vivas.
    pub particulas: usize,
    /// Anos do mundo.
    pub anos: f64,
    /// Hora do dia.
    pub hora: f64,
    /// Dia do ano.
    pub dia: f64,
    /// Cena autoral.
    pub cena: Arc<Scene<GameRules>>,
    /// Muda quando a cena autoral, o histórico ou o salvamento mudam.
    revisao: u64,
    /// Histórico de edição.
    pub historico: Arc<Vec<HistoryEntry>>,
    /// Há o que desfazer.
    pub pode_desfazer: bool,
    /// Há o que refazer.
    pub pode_refazer: bool,
    /// Cena com mudanças não salvas.
    pub sujo: bool,
    /// Câmeras do mundo vivo.
    pub cameras: Vec<CameraDef>,
    /// Câmera ativa do mundo vivo.
    pub camera_ativa: Option<String>,
    /// Passos com snapshot no anel de voltar no tempo.
    pub rewind: Vec<u64>,
    /// Gravando replay.
    pub gravando: bool,
    /// Estado dos scripts C#.
    pub scripts: ScriptStatus,
    /// Arquivos de material recusados ou com campo que a engine não conhece.
    pub problemas_materiais: Vec<world::Diagnostic>,
    /// Host de scripts rodando (pid).
    pub host_pid: Option<u32>,
    /// Objetivos.
    pub objetivos: Vec<ObjectiveStatus>,
    /// Resultado da partida.
    pub resultado: Outcome,
    /// Métricas.
    pub metricas: SimMetrics,
    /// Métricas dos ritmos (passo atual, custo p50/p99, passos/s, latência das entradas).
    pub ritmo: RhythmMetrics,
    /// Entidades vivas, por id.
    pub vivas: Arc<BTreeMap<String, ResumoViva>>,
    /// Corpo da seleção principal.
    pub corpo: Option<BodyInfo>,
    /// Há capturador de tela.
    pub captura: bool,
    /// Variáveis de jogo do mundo vivo.
    pub variaveis: world::ValueMap,
    ultimas_vivas: Instant,
    /// Número do último quadro lido.
    numero: u64,
    /// A hierarquia precisa ser refeita (cena ou mundo vivo mudaram).
    pub hierarquia_mudou: bool,
}

/// Posição de referência de uma câmera (para o ícone).
pub fn posicao_camera(def: &CameraDef) -> Option<Vec3> {
    match &def.mode {
        CameraMode::Free { position, .. }
        | CameraMode::Fixed { position, .. }
        | CameraMode::FixedLookAt { position, .. } => Some(*position),
        CameraMode::Orbit {
            center: world::OrbitCenter::Point(p),
            height,
            ..
        } => Some(*p + Vec3::Y * *height),
        CameraMode::Rail { points, .. } => points.first().copied(),
        _ => None,
    }
}

/// Detalhe do tipo para a hierarquia.
pub fn detalhe(e: &SceneEntity) -> String {
    match &e.kind {
        EntityKind::Asset { caminho, .. } => caminho.clone(),
        EntityKind::Gerador { tipo, .. } => tipo.clone(),
        EntityKind::Sdf { material, .. } => format!("sdf de {material}"),
        EntityKind::Corpo { controlador, .. } => controlador
            .clone()
            .unwrap_or_else(|| "sem controlador".into()),
        EntityKind::Prefab { caminho, .. } => caminho.clone(),
        EntityKind::Camera(c) => modo_camera_nome(&c.mode).into(),
        EntityKind::Fonte(f) => f.name().into(),
        EntityKind::PinturaMaterial { material, .. } => material.clone(),
        EntityKind::Marcador { tipo, .. } => tipo.clone(),
        EntityKind::Luz(l) => format!("{:?}", l.tipo).to_lowercase(),
        EntityKind::Modelo(m) => m.caminho.clone(),
        EntityKind::Sprite(s) => s.imagem.clone(),
        EntityKind::Emissor(e) => e.imagem.clone(),
    }
}

/// Nome do modo de câmera.
pub fn modo_camera_nome(m: &CameraMode) -> &'static str {
    match m {
        CameraMode::Head { .. } => "cabeça",
        CameraMode::ThirdPerson { .. } => "terceira pessoa",
        CameraMode::FixedLookAt { .. } => "fixa olhando alvo",
        CameraMode::Fixed { .. } => "fixa",
        CameraMode::Orbit { .. } => "órbita",
        CameraMode::Rail { .. } => "trilho",
        CameraMode::Free { .. } => "livre",
        CameraMode::Side2D { .. } => "2D lateral",
        CameraMode::Top2D { .. } => "2D superior",
    }
}

/// Posição do ícone de uma entidade autoral.
pub fn posicao_entidade(e: &SceneEntity, viva: Option<&ResumoViva>) -> Vec3 {
    match &e.kind {
        EntityKind::Camera(c) => posicao_camera(c).unwrap_or(e.transform.translation),
        EntityKind::Fonte(world::SourceDef::Nuvem { altitude, .. }) => {
            e.transform.translation + Vec3::Y * *altitude
        }
        EntityKind::Fonte(world::SourceDef::Ignicao { pos, .. }) => e.transform.translation + *pos,
        _ => match viva {
            Some(v) if v.particulas > 0 => v.posicao,
            _ => e.transform.translation,
        },
    }
}

fn ler_vivas(q: &QuadroMundo) -> BTreeMap<String, ResumoViva> {
    q.entidades
        .lista
        .iter()
        .zip(&q.estados)
        .map(|(e, s)| {
            (
                e.id.clone(),
                ResumoViva {
                    id: e.id.clone(),
                    nome: e.nome.clone(),
                    tipo: e.tipo.clone(),
                    grupo: e.grupo.clone(),
                    vivo: s.vivo,
                    particulas: s.particulas.n as usize,
                    posicao: s.posicao,
                    tags: e.tags.clone(),
                },
            )
        })
        .collect()
}

impl Dados {
    /// Primeira leitura.
    pub fn ler(h: &EngineHandle, selecao: Option<&str>) -> Dados {
        let p = h.painel();
        let mut d = Dados {
            projeto: p.projeto.clone(),
            cena_caminho: String::new(),
            dim: "3d",
            tocando: false,
            passo: 0,
            tempo_s: 0.0,
            velocidade: 1.0,
            dt: 0.0,
            particulas: 0,
            anos: 0.0,
            hora: 0.0,
            dia: 0.0,
            cena: p.cena.clone(),
            revisao: p.revisao_edicao,
            historico: p.historico.clone(),
            pode_desfazer: false,
            pode_refazer: false,
            sujo: false,
            cameras: Vec::new(),
            camera_ativa: None,
            rewind: Vec::new(),
            gravando: false,
            scripts: ScriptStatus::default(),
            problemas_materiais: Vec::new(),
            host_pid: None,
            objetivos: Vec::new(),
            resultado: Outcome::default(),
            metricas: p.metricas.clone(),
            ritmo: p.ritmo.clone(),
            vivas: Arc::default(),
            corpo: None,
            captura: false,
            variaveis: world::ValueMap::new(),
            ultimas_vivas: Instant::now(),
            numero: 0,
            hierarquia_mudou: true,
        };
        d.atualizar(h, selecao);
        d.hierarquia_mudou = true;
        d
    }

    /// Atualiza com o último quadro e o último painel publicados.
    pub fn atualizar(&mut self, h: &EngineHandle, selecao: Option<&str>) {
        self.do_painel(&h.painel());
        let par = h.quadro();
        let q = &par.atual;
        self.passo = q.passo;
        if q.numero != self.numero {
            self.numero = q.numero;
            self.do_quadro(q);
        }
        // músculos, ossos e dor não vão no quadro: com a simulação ocupada, fica o anterior
        let com_corpo =
            selecao.filter(|id| q.entidades.get(id).is_some_and(|e| e.articulado.is_some()));
        match com_corpo {
            Some(id) => {
                if let Some(c) = crate::leitura::tentar(h, |e| world::body_info(e.world(), id)) {
                    self.corpo = c;
                }
            }
            None => self.corpo = None,
        }
    }

    fn do_painel(&mut self, p: &Painel) {
        if p.revisao_edicao != self.revisao || p.cena_caminho != self.cena_caminho {
            self.revisao = p.revisao_edicao;
            self.cena = p.cena.clone();
            self.historico = p.historico.clone();
            self.hierarquia_mudou = true;
        }
        self.cena_caminho.clone_from(&p.cena_caminho);
        self.pode_desfazer = p.pode_desfazer;
        self.pode_refazer = p.pode_refazer;
        self.sujo = p.sujo;
        self.tocando = p.tocando;
        self.velocidade = p.velocidade;
        self.gravando = p.gravando;
        self.captura = p.captura;
        self.dt = p.ritmo.dt_ms as f64 / 1000.0;
        self.metricas = p.metricas.clone();
        self.ritmo = p.ritmo.clone();
        self.rewind.clone_from(&p.voltar);
        self.scripts = p.scripts.clone();
        self.problemas_materiais.clone_from(&p.problemas_materiais);
        self.host_pid = p.host_pid;
    }

    fn do_quadro(&mut self, q: &QuadroMundo) {
        self.dim = match q.dim {
            sim_core::Dim::D2 => "2d",
            sim_core::Dim::D3 => "3d",
        };
        self.tempo_s = q.tempo_s;
        self.particulas = q.particulas.vivas().count();
        self.anos = q.relogio.world_years();
        self.hora = q.relogio.hour_of_day();
        self.dia = q.relogio.day_of_year();
        self.camera_ativa.clone_from(&q.cameras.ativa);
        self.cameras.clone_from(&q.cameras.lista);
        if let Some(j) = QuadroJogo::de(q) {
            self.objetivos.clone_from(&j.objetivos);
            self.resultado = j.resultado.clone();
            self.variaveis.clone_from(&j.vars);
        }
        // tocando, a lista só acompanha quatro vezes por segundo
        if self.tocando && self.ultimas_vivas.elapsed() < Duration::from_millis(250) {
            return;
        }
        let vivas = ler_vivas(q);
        self.hierarquia_mudou |= vivas.len() != self.vivas.len()
            || vivas.iter().zip(self.vivas.iter()).any(|((a, x), (b, y))| {
                a != b || x.vivo != y.vivo || x.grupo != y.grupo || x.nome != y.nome
            });
        self.vivas = Arc::new(vivas);
        self.ultimas_vivas = Instant::now();
    }

    /// Nós da hierarquia: entidades da cena autoral e os filhos vivos (prefabs expandidos,
    /// entidades criadas em jogo).
    pub fn nos(&self) -> Vec<NoCena> {
        let mut v = Vec::new();
        for (i, e) in self.cena.entidades.iter().enumerate() {
            let viva = self.vivas.get(&e.id);
            v.push(NoCena {
                id: e.id.clone(),
                nome: if e.nome.is_empty() {
                    e.id.clone()
                } else {
                    e.nome.clone()
                },
                tipo: e.kind.name().to_string(),
                detalhe: detalhe(e),
                categoria: Categoria::do_tipo(e.kind.name()),
                pai: None,
                autoral: true,
                ordem: i,
                vivo: viva.is_none_or(|x| x.vivo),
                particulas: viva.map_or(0, |x| x.particulas),
                posicao: posicao_entidade(e, viva),
            });
        }
        let base = v.len();
        for (k, viva) in self.vivas.values().enumerate() {
            if self.cena.entity(&viva.id).is_some() {
                continue;
            }
            v.push(NoCena {
                id: viva.id.clone(),
                nome: if viva.nome.is_empty() {
                    viva.id.clone()
                } else {
                    viva.nome.clone()
                },
                tipo: viva.tipo.clone(),
                detalhe: if viva.grupo.is_some() {
                    "do prefab".into()
                } else {
                    "criada em jogo".into()
                },
                categoria: Categoria::do_tipo(&viva.tipo),
                pai: viva.grupo.clone(),
                autoral: false,
                ordem: base + k,
                vivo: viva.vivo,
                particulas: viva.particulas,
                posicao: viva.posicao,
            });
        }
        v
    }

    /// Entidade de topo da cena autoral que contém `id` (sobe pelos grupos).
    pub fn raiz_autoral(&self, id: &str) -> Option<String> {
        let mut atual = id.to_string();
        for _ in 0..32 {
            if self.cena.entity(&atual).is_some() {
                return Some(atual);
            }
            atual = self.vivas.get(&atual)?.grupo.clone()?;
        }
        None
    }
}
