//! Mundo híbrido pela [`Engine`]: consultas de corpos rígidos, terreno e partículas, e comandos em
//! entidades com corpo, animação ou encaixe (docs/CONTRACTS.md).
//!
//! As consultas só leem. Cada comando vira uma entrada (`InputEvent::Jogo` com o prefixo `rigidos.`),
//! então fica no replay e no voltar no tempo. De um quadro, sem esperar o passo, enfileire a mesma
//! entrada com [`crate::EngineHandle::queue_input`] e as funções `comando_*` daqui.

use crate::convert::{transform_from_proto, vec3_from_proto, vec3_to_proto};
use crate::engine::Engine;
use crate::error::{ApiError, ApiResult};
use crate::grpc::{Servico, ok};
use crate::proto;
use glam::Vec3;
use sim_core::Transform;
use tonic::{Request, Response, Status};
use world::InputEvent;
use world::ext::rigidos::RigidosExtension;

pub use world::ext::rigidos::superficies::CanalSuperficie;
pub use world::ext::rigidos::{
    AcertoRaio, Olhar, comando_amassar, comando_animacao, comando_desencaixar, comando_encaixar,
    comando_expressao, comando_impulso, comando_reparar, comando_soltar_parte, comando_sujar,
    comando_teleportar, comando_trocar, comando_velocidade,
};

/// Movimento de um corpo rígido, personagem ou veículo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EstadoFisico {
    /// Velocidade, m/s.
    pub velocidade: Vec3,
    /// Apoiado em alguma coisa.
    pub no_chao: bool,
    /// Nadando (só personagem).
    pub nadando: bool,
    /// Fração dentro de líquido, 0..1.
    pub submerso: f32,
    /// Para onde olha (só personagem).
    pub olhar: Option<Olhar>,
}

fn finito(v: Vec3, onde: &str) -> ApiResult<Vec3> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(ApiError::invalid(format!("{onde} com valor não finito")))
    }
}

fn positivo(v: f32, onde: &str) -> ApiResult<f32> {
    if v.is_finite() && v > 0.0 {
        Ok(v)
    } else {
        Err(ApiError::invalid(format!("{onde} precisa ser maior que 0")))
    }
}

impl Engine {
    /// O mundo com as consultas em dia. Editar a cena só marca o que mexeu; a primeira consulta depois disso é
    /// que paga, uma vez, e só pelos corpos mexidos.
    fn consultas(&mut self) -> &world::World<game::GameRules> {
        self.world.sincronizar_consultas();
        &self.world
    }

    /// Primeira coisa atingida por um raio: corpo rígido, terreno ou partícula.
    pub fn raio(
        &mut self,
        origem: Vec3,
        direcao: Vec3,
        alcance: f32,
        ignorar: &[&str],
    ) -> ApiResult<Option<AcertoRaio>> {
        let (o, d) = (finito(origem, "origem")?, finito(direcao, "direção")?);
        let alcance = positivo(alcance, "alcance")?;
        Ok(self.consultas().raio(o, d, alcance, ignorar))
    }

    /// Como [`Engine::raio`], com uma esfera de raio `raio`.
    pub fn varredura(
        &mut self,
        origem: Vec3,
        direcao: Vec3,
        alcance: f32,
        raio: f32,
        ignorar: &[&str],
    ) -> ApiResult<Option<AcertoRaio>> {
        let (o, d) = (finito(origem, "origem")?, finito(direcao, "direção")?);
        let alcance = positivo(alcance, "alcance")?;
        let raio = positivo(raio, "raio")?;
        Ok(self.consultas().varredura(o, d, alcance, raio, ignorar))
    }

    /// Entidades que tocam uma esfera, em ordem de id.
    pub fn sobreposicao(&mut self, centro: Vec3, raio: f32) -> ApiResult<Vec<String>> {
        let c = finito(centro, "centro")?;
        Ok(self.consultas().sobreposicao(c, positivo(raio, "raio")?))
    }

    /// Entidades que tocam uma caixa alinhada aos eixos (meias medidas), em ordem de id.
    pub fn sobreposicao_caixa(&mut self, centro: Vec3, meia: Vec3) -> ApiResult<Vec<String>> {
        let c = finito(centro, "centro")?;
        positivo(finito(meia, "tamanho")?.min_element(), "tamanho")?;
        Ok(self.consultas().sobreposicao_caixa(c, meia))
    }

    /// Movimento de uma entidade com corpo rígido.
    pub fn estado_fisico(&self, id: &str) -> ApiResult<EstadoFisico> {
        let w = self.world();
        Ok(EstadoFisico {
            velocidade: w.velocidade(id).ok_or_else(|| self.sem_corpo(id))?,
            no_chao: w.no_chao(id).unwrap_or(false),
            nadando: w.nadando(id).unwrap_or(false),
            submerso: w.submerso(id).unwrap_or(0.0),
            olhar: w.olhar_do_personagem(id),
        })
    }

    /// Apoiada em alguma coisa.
    pub fn no_chao(&self, id: &str) -> ApiResult<bool> {
        self.world().no_chao(id).ok_or_else(|| self.sem_corpo(id))
    }

    /// Velocidade, m/s.
    pub fn velocidade(&self, id: &str) -> ApiResult<Vec3> {
        self.world()
            .velocidade(id)
            .ok_or_else(|| self.sem_corpo(id))
    }

    fn sem_corpo(&self, id: &str) -> ApiError {
        if self.world().entity(id).is_some() {
            ApiError::precondition(format!("'{id}' não tem corpo rígido"))
        } else {
            ApiError::not_found(format!("entidade '{id}' não existe"))
        }
    }

    /// Aplica um comando `rigidos.*` como entrada gravada e devolve se ele valeu.
    fn comando_hibrido(&mut self, id: &str, e: InputEvent, recusa: &str) -> ApiResult<()> {
        if self.world().entity(id).is_none() {
            return Err(ApiError::not_found(format!("entidade '{id}' não existe")));
        }
        self.apply_input(e)?;
        match self
            .world
            .extension_mut::<RigidosExtension>()
            .and_then(RigidosExtension::tomar_resultado)
        {
            Some(Ok(true)) => Ok(()),
            Some(Ok(false)) => Err(ApiError::precondition(format!("'{id}' {recusa}"))),
            Some(Err(m)) => Err(ApiError::invalid(m)),
            None => Err(ApiError::internal(
                "a extensão 'rigidos' não está no mundo (comando ignorado)",
            )),
        }
    }

    /// Soma um impulso (N·s) a um corpo dinâmico ou personagem, no centro ou num ponto do mundo.
    pub fn impulso(&mut self, id: &str, impulso: Vec3, ponto: Option<Vec3>) -> ApiResult<()> {
        finito(impulso, "impulso")?;
        finito(ponto.unwrap_or_default(), "ponto")?;
        let e = comando_impulso(id, impulso, ponto);
        self.comando_hibrido(id, e, "não tem corpo dinâmico nem é personagem")
    }

    /// Define a velocidade de um corpo dinâmico ou personagem, m/s.
    pub fn definir_velocidade(&mut self, id: &str, v: Vec3) -> ApiResult<()> {
        finito(v, "velocidade")?;
        let e = comando_velocidade(id, v);
        self.comando_hibrido(id, e, "não tem corpo dinâmico nem é personagem")
    }

    /// Põe a entidade noutro lugar, parada, sem varrer o caminho (a escala não muda).
    pub fn teleportar(&mut self, id: &str, t: Transform) -> ApiResult<()> {
        finito(t.translation, "posição")?;
        if !t.rotation.is_finite() || t.rotation.length_squared() < 1e-6 {
            return Err(ApiError::invalid("rotação inválida"));
        }
        let e = comando_teleportar(id, &t);
        self.comando_hibrido(id, e, "não tem corpo rígido")
    }

    /// Toca um clipe do modelo, um papel (`atacar`, `ferido`...) ou uma animação de sprite. Vale até
    /// o fim, ou até [`Engine::parar_animacao`] se `repetir`.
    pub fn tocar_animacao(
        &mut self,
        id: &str,
        clipe: &str,
        velocidade: f32,
        repetir: bool,
    ) -> ApiResult<()> {
        let v = positivo(velocidade, "velocidade")?;
        if clipe.trim().is_empty() {
            return Err(ApiError::invalid("clipe vazio"));
        }
        let e = comando_animacao(id, clipe, v, repetir);
        self.comando_hibrido(id, e, &format!("não tem o clipe '{clipe}'"))
    }

    /// Larga a animação de comando: a automática volta.
    pub fn parar_animacao(&mut self, id: &str) -> ApiResult<()> {
        let e = comando_animacao(id, "", 1.0, false);
        self.comando_hibrido(id, e, "não tem animação")
    }

    /// Leva o rosto de um modelo a uma expressão em `transicao` segundos: forma do modelo (`sorrir`,
    /// `visema_a`) ou expressão com nome (`feliz`, `triste`, `raiva`, `surpresa`, `medo`, `dor`, `neutro`).
    /// Falas (`dialog.line`) mexem a boca sozinhas.
    pub fn definir_expressao(
        &mut self,
        id: &str,
        nome: &str,
        peso: f32,
        transicao: f32,
    ) -> ApiResult<()> {
        if !peso.is_finite() || !transicao.is_finite() || transicao < 0.0 {
            return Err(ApiError::invalid("peso ou transição inválidos"));
        }
        let e = comando_expressao(id, nome, peso, transicao);
        self.comando_hibrido(id, e, &format!("não tem a expressão '{nome}'"))
    }

    /// Troca o modelo, a física ou o veículo de uma entidade viva sem a tirar do mundo: ficam a pose, a
    /// velocidade, as ações em curso, as etiquetas e as propriedades.
    pub fn trocar_modelo(&mut self, id: &str, m: &world::scene::ModeloDef) -> ApiResult<()> {
        let e = comando_trocar(id, m).map_err(ApiError::invalid)?;
        self.comando_hibrido(id, e, "não é um modelo")
    }

    /// Dano de um modelo, 0 (intacto) a 1 (perdido): da carroceria, com `parte` vazia, ou de uma parte.
    pub fn dano_de(&self, id: &str, parte: &str) -> ApiResult<f32> {
        let d = self.world().dano_de(id, parte);
        d.ok_or_else(|| self.sem_corpo(id))
    }

    /// Quanto de um canal (`lama`, `poeira`, `molhado`, `fuligem`, `neve`, `arranhao`, `extra`) cobre o
    /// modelo, 0..1.
    pub fn sujeira(&self, id: &str, canal: CanalSuperficie) -> ApiResult<f32> {
        let s = self.world().sujeira(id, canal);
        s.ok_or_else(|| self.sem_corpo(id))
    }

    /// Quanto do modelo está molhado, 0..1.
    pub fn molhado(&self, id: &str) -> ApiResult<f32> {
        self.sujeira(id, CanalSuperficie::Molhado)
    }

    /// Amassa um modelo com `energia` joules num ponto do mundo, empurrando na `direcao`. Recusado se o
    /// material aguentou.
    pub fn amassar(&mut self, id: &str, ponto: Vec3, direcao: Vec3, energia: f32) -> ApiResult<()> {
        finito(ponto, "ponto")?;
        finito(direcao, "direção")?;
        let e = comando_amassar(id, ponto, direcao, positivo(energia, "energia")?);
        self.comando_hibrido(id, e, "aguentou a pancada")
    }

    /// Desamassa tudo (parte vazia) ou devolve uma parte ao lugar.
    pub fn reparar(&mut self, id: &str, parte: &str) -> ApiResult<()> {
        self.comando_hibrido(id, comando_reparar(id, parte), "não tem o que reparar")
    }

    /// Solta (ou quebra, se for vidro) uma parte do modelo.
    pub fn soltar_parte(&mut self, id: &str, parte: &str) -> ApiResult<()> {
        let e = comando_soltar_parte(id, parte);
        self.comando_hibrido(id, e, &format!("já está sem a parte '{parte}'"))
    }

    /// Soma `fracao` (−1..1) do canal cheio às células a até `raio` do ponto do mundo; sem `onde`, no modelo
    /// todo. `cor` (sRGB) vale para o canal extra.
    pub fn sujar(
        &mut self,
        id: &str,
        canal: CanalSuperficie,
        fracao: f32,
        onde: Option<(Vec3, f32)>,
        cor: Option<[u8; 3]>,
    ) -> ApiResult<()> {
        self.pintar_superficie(id, Some(canal), fracao, onde, cor)
    }

    /// Tira `fracao` (0..1) de um canal, ou de todos.
    pub fn limpar(
        &mut self,
        id: &str,
        canal: Option<CanalSuperficie>,
        fracao: f32,
        onde: Option<(Vec3, f32)>,
    ) -> ApiResult<()> {
        self.pintar_superficie(id, canal, -fracao, onde, None)
    }

    /// Molha.
    pub fn molhar(&mut self, id: &str, fracao: f32, onde: Option<(Vec3, f32)>) -> ApiResult<()> {
        self.pintar_superficie(id, Some(CanalSuperficie::Molhado), fracao, onde, None)
    }

    /// Seca.
    pub fn secar(&mut self, id: &str, fracao: f32) -> ApiResult<()> {
        self.pintar_superficie(id, Some(CanalSuperficie::Molhado), -fracao, None, None)
    }

    fn pintar_superficie(
        &mut self,
        id: &str,
        canal: Option<CanalSuperficie>,
        fracao: f32,
        onde: Option<(Vec3, f32)>,
        cor: Option<[u8; 3]>,
    ) -> ApiResult<()> {
        if !fracao.is_finite() || fracao.abs() > 1.0 {
            return Err(ApiError::invalid("a fração vai de 0 a 1"));
        }
        if let Some((p, r)) = onde {
            finito(p, "ponto")?;
            positivo(r, "raio")?;
        }
        let e = comando_sujar(id, canal, fracao, onde, cor);
        self.comando_hibrido(id, e, "já estava assim")
    }

    /// Prende uma entidade híbrida num nó do modelo de outra. O corpo dela fica desligado enquanto
    /// estiver presa. `local` é a pose em relação ao nó; nó vazio = a origem do alvo.
    pub fn encaixar(&mut self, id: &str, alvo: &str, no: &str, local: Transform) -> ApiResult<()> {
        finito(local.translation, "posição")?;
        let e = comando_encaixar(id, alvo, no, &local);
        self.comando_hibrido(id, e, "não pode ser encaixada")
    }

    /// Solta uma entidade encaixada, com o embalo que tinha.
    pub fn desencaixar(&mut self, id: &str) -> ApiResult<()> {
        let e = comando_desencaixar(id);
        self.comando_hibrido(id, e, "não está encaixada")
    }
}

#[tonic::async_trait]
impl proto::physics_server::Physics for Servico {
    async fn raycast(
        &self,
        req: Request<proto::RaycastRequest>,
    ) -> Result<Response<proto::RaycastHit>, Status> {
        let r = req.into_inner();
        let a = self
            .mudar(move |e| {
                let (o, d) = (
                    vec3_from_proto(r.origin.as_ref()),
                    vec3_from_proto(r.direction.as_ref()),
                );
                let fora: Vec<&str> = r.ignore.iter().map(String::as_str).collect();
                if r.radius > 0.0 {
                    e.varredura(o, d, r.distance, r.radius, &fora)
                } else {
                    e.raio(o, d, r.distance, &fora)
                }
            })
            .await?;
        ok(
            a.map_or_else(proto::RaycastHit::default, |a| proto::RaycastHit {
                hit: true,
                entity: a.entidade,
                point: Some(vec3_to_proto(a.ponto)),
                normal: Some(vec3_to_proto(a.normal)),
                distance: a.distancia,
                material: a.material,
            }),
        )
    }

    async fn overlap(
        &self,
        req: Request<proto::OverlapRequest>,
    ) -> Result<Response<proto::EntityIds>, Status> {
        let r = req.into_inner();
        let ids = self
            .mudar(move |e| {
                let c = vec3_from_proto(r.center.as_ref());
                let meia = vec3_from_proto(r.half_extents.as_ref());
                let mut v = if meia == Vec3::ZERO {
                    e.sobreposicao(c, r.radius)?
                } else {
                    e.sobreposicao_caixa(c, meia)?
                };
                if !r.tag.is_empty() {
                    v.retain(|id| {
                        e.world()
                            .entity(id)
                            .is_some_and(|x| x.tags.contains(&r.tag))
                    });
                }
                Ok(v)
            })
            .await?;
        ok(proto::EntityIds { ids })
    }

    async fn get_body(
        &self,
        req: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::BodyState>, Status> {
        let id = req.into_inner().id;
        let s = self.ler(move |e| e.estado_fisico(&id)).await?;
        ok(proto::BodyState {
            velocity: Some(vec3_to_proto(s.velocidade)),
            grounded: s.no_chao,
            swimming: s.nadando,
        })
    }

    async fn apply_impulse(
        &self,
        req: Request<proto::VectorRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = req.into_inner();
        let v = vec3_from_proto(r.vector.as_ref());
        self.mudar(move |e| e.impulso(&r.entity, v, None)).await?;
        ok(proto::Empty {})
    }

    async fn set_velocity(
        &self,
        req: Request<proto::VectorRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = req.into_inner();
        let v = vec3_from_proto(r.vector.as_ref());
        self.mudar(move |e| e.definir_velocidade(&r.entity, v))
            .await?;
        ok(proto::Empty {})
    }

    async fn teleport(
        &self,
        req: Request<proto::MoveEntityRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = req.into_inner();
        let t = transform_from_proto(r.transform.as_ref())?;
        self.mudar(move |e| e.teleportar(&r.id, t)).await?;
        ok(proto::Empty {})
    }
}

#[tonic::async_trait]
impl proto::animation_server::Animation for Servico {
    async fn play(
        &self,
        req: Request<proto::PlayAnimationRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = req.into_inner();
        let v = if r.speed == 0.0 { 1.0 } else { r.speed };
        self.mudar(move |e| {
            // corpos articulados tocam pelo evento da extensão de corpos
            if e.world()
                .entity(&r.entity)
                .is_some_and(|x| x.tipo == "corpo")
            {
                let mut dados = world::ValueMap::new();
                dados.insert("clipe".into(), r.clip.as_str().into());
                dados.insert("velocidade".into(), v.into());
                dados.insert("repetir".into(), r.r#loop.into());
                let peso = if r.weight == 0.0 { 1.0 } else { r.weight };
                dados.insert("peso".into(), peso.into());
                return e.apply_input(InputEvent::Jogo {
                    tipo: "anim.play".into(),
                    origem: r.entity.clone(),
                    alvo: String::new(),
                    dados,
                });
            }
            if r.clip.is_empty() {
                e.parar_animacao(&r.entity)
            } else {
                e.tocar_animacao(&r.entity, &r.clip, v, r.r#loop)
            }
        })
        .await?;
        ok(proto::Empty {})
    }
}
