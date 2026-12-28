//! Cópia publicada do mundo (docs/CONTRACTS.md): ao fim de cada passo a simulação publica
//! um [`QuadroMundo`] e quem desenha, toca som ou mostra a interface lê só ele, sem esperar o
//! passo seguinte.
//!
//! - **Por passo**, em vetores reaproveitados de um rodízio: partículas, estado das entidades,
//!   instâncias visuais (modelos, sprites, emissores, luzes), clima e relógio.
//! - **Compartilhado** ([`Versao`]): materiais, terreno, câmeras, definição das entidades, peças
//!   de construção, conteúdo fora do `Sim`. Só troca de `Arc` (e de número) quando muda.
//! - **Par** ([`QuadroPar`]): os dois últimos passos, para interpolar. O `alpha` sai do relógio
//!   ([`QuadroPar::alpha`]), sem consultar a engine.
//!
//! Extensões completam o quadro em [`crate::WorldExtension::publicar`] (a `rigidos` põe ali as
//! poses, as matrizes de pele e o quadro dos sprites). O quadro é só saída: nada daqui volta
//! para a simulação nem entra no hash.
//!
//! Propriedades vivas (`LiveEntity::props`) que a publicação lê: `visivel` (bool), `cor` (lista
//! de 3 ou 4 números), `ligada` (bool) e `intensidade` (número) nas luzes, `emitindo` (bool),
//! `disparos` (inteiro, conta as rajadas pedidas) e `emite_desde` (s) nos emissores.

use crate::build::{self, PecaViva};
use crate::camera::{CameraDef, CameraTransition};
use crate::climate::{Climate, ClimateCell, ClimateSample, GradeClima};
use crate::clock::WorldClock;
use crate::ext::lod::LodRegionView;
use crate::ext::mata::{self, MataExtension, Plantio};
use crate::ext::memoria::{Memoria, MemoriaExtension};
use crate::ext::repouso::{self, Balanco, RepousoExtension};
use crate::ext::rio::{RioExtension, TrechoVivo};
use crate::scene::{
    EmissorDef, EntityKind, LightDef, ModeloDef, SceneEntity, SceneGame, SpriteDef,
};
use crate::value::{Value, ValueMap};
use crate::world::{LiveEntity, World, WorldEvent};
use glam::{Mat4, Quat, Vec2, Vec3};
use materials::MaterialRegistry;
use parking_lot::Mutex;
use sim_core::gpu::PosicoesGpu;
use sim_core::{
    Aabb, BodyId, Dim, MaterialId, ParticleFlags, Particles, Phase, RayHit, RayTarget,
    ShapeMatchGroup, SimEvent, StaticCollider, Transform,
};
use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Dado compartilhado entre quadros, com número de revisão: igual = não mudou.
#[derive(Debug)]
pub struct Versao<T> {
    /// Muda junto com o conteúdo (nunca se repete no processo, nem entre publicadores).
    pub revisao: u64,
    /// Conteúdo.
    pub dado: Arc<T>,
}

impl<T> Clone for Versao<T> {
    fn clone(&self) -> Self {
        Self {
            revisao: self.revisao,
            dado: self.dado.clone(),
        }
    }
}

impl<T: Default> Default for Versao<T> {
    fn default() -> Self {
        Self {
            revisao: 0,
            dado: Arc::new(T::default()),
        }
    }
}

impl<T> Deref for Versao<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.dado
    }
}

/// Trecho de um vetor do quadro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faixa {
    /// Primeiro item.
    pub inicio: u32,
    /// Quantidade.
    pub n: u32,
}

impl Faixa {
    /// Itens da faixa em `v` (vazio se ela não couber).
    pub fn de<T>(self, v: &[T]) -> &[T] {
        v.get(self.inicio as usize..(self.inicio + self.n) as usize)
            .unwrap_or(&[])
    }

    /// Nenhum item.
    pub fn vazia(self) -> bool {
        self.n == 0
    }
}

/// Partículas do quadro, no mesmo índice do `Sim` (posições livres vêm com o sinal `DEAD`).
#[derive(Clone, Debug, Default)]
pub struct ParticulasQuadro {
    /// Posição, m.
    pub pos: Vec<Vec3>,
    /// Velocidade, m/s.
    pub vel: Vec<Vec3>,
    /// Raio, m.
    pub raio: Vec<f32>,
    /// Material.
    pub material: Vec<MaterialId>,
    /// Temperatura, °C.
    pub temperatura: Vec<f32>,
    /// Umidade.
    pub umidade: Vec<f32>,
    /// Dano, 0..1.
    pub dano: Vec<f32>,
    /// Corpo dono.
    pub corpo: Vec<BodyId>,
    /// Sinais.
    pub sinais: Vec<ParticleFlags>,
    /// Fase.
    pub fase: Vec<Phase>,
    /// Quem arde, em ordem de índice, e o calor da chama dele, W: o que soltou, ou o do tufo que ela
    /// representa ([`materials::QueimaDef::massa_do_tufo`]). Só para o desenho.
    pub chamas: Vec<(u32, f32)>,
}

/// Mede o calor de quem arde pelo combustível que cada partícula perdeu desde a última medida.
#[derive(Clone, Debug, Default)]
struct MedidorQueima {
    tempo_s: f64,
    /// Partícula, combustível e massa na última medida, em ordem de índice.
    antes: Vec<(u32, f32, f32)>,
    agora: Vec<(u32, f32, f32)>,
    potencias: Vec<(u32, f32)>,
}

impl MedidorQueima {
    fn medir(&mut self, sim: &sim_core::Sim, materiais: &MaterialRegistry) {
        let p = &sim.particles;
        let dt = (sim.time - self.tempo_s) as f32;
        // o mesmo passo publicado de novo: vale a medida que está
        if dt == 0.0 && !self.antes.is_empty() {
            return;
        }
        self.tempo_s = sim.time;
        self.agora.clear();
        self.potencias.clear();
        let mut velhas = self.antes.iter().peekable();
        for (i, f) in p.flags.iter().enumerate() {
            if !f.contains(ParticleFlags::BURNING) || f.contains(ParticleFlags::DEAD) {
                continue;
            }
            let (k, combustivel) = (i as u32, p.fuel[i]);
            let massa = match p.inv_mass[i] {
                m if m > 0.0 => 1.0 / m,
                _ => 0.0,
            };
            while velhas.peek().is_some_and(|v| v.0 < k) {
                velhas.next();
            }
            // ao acender, parte do combustível só vira cinza: queimou o que também saiu da massa
            let queimou = match velhas.peek() {
                // a presa no lugar não perde massa
                Some(v) if v.0 == k && dt > 0.0 => {
                    let saiu = if massa > 0.0 { v.2 - massa } else { f32::MAX };
                    (v.1 - combustivel).min(saiu).max(0.0)
                }
                _ => 0.0,
            };
            self.agora.push((k, combustivel, massa));
            let m = materiais.get(p.material[i]);
            // uma folha faz a chama do tufo que ela representa; o dano dela é a parte que já queimou
            let inteira = massa / (1.0 - p.damage[i]).max(0.02);
            let tufo = materials::chama::escala_do_tufo(&m.queima, inteira).max(1.0);
            let calor = queimou * m.physics.heat_value * tufo;
            self.potencias.push((k, calor / dt.max(1e-6)));
        }
        std::mem::swap(&mut self.antes, &mut self.agora);
    }
}

impl ParticulasQuadro {
    /// Posições no vetor (vivas e livres).
    pub fn len(&self) -> usize {
        self.pos.len()
    }

    /// Sem partículas.
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }

    /// A partícula existe e está viva.
    pub fn viva(&self, i: u32) -> bool {
        self.sinais
            .get(i as usize)
            .is_some_and(|s| !s.contains(ParticleFlags::DEAD))
    }

    /// Índices vivos, em ordem.
    pub fn vivas(&self) -> impl Iterator<Item = u32> + '_ {
        self.sinais
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.contains(ParticleFlags::DEAD))
            .map(|(i, _)| i as u32)
    }

    /// Copia do `Sim`, reaproveitando os vetores.
    pub fn copiar(&mut self, p: &Particles) {
        let Self {
            pos,
            vel,
            raio,
            material,
            temperatura,
            umidade,
            dano,
            corpo,
            sinais,
            fase,
            chamas: _,
        } = self;
        let mut a = || {
            pos.clone_from(&p.pos);
            vel.clone_from(&p.vel);
        };
        let mut b = || {
            raio.clone_from(&p.radius);
            material.clone_from(&p.material);
            temperatura.clone_from(&p.temperature);
            umidade.clone_from(&p.moisture);
            dano.clone_from(&p.damage);
            corpo.clone_from(&p.body);
            sinais.clone_from(&p.flags);
            fase.clone_from(&p.phase);
        };
        if p.len() > 20_000 {
            rayon::join(a, b);
        } else {
            a();
            b();
        }
    }
}

/// Partículas de uma região com `Sim` reduzido.
#[derive(Clone, Debug, Default)]
pub struct RegiaoReduzida {
    /// Centro da região.
    pub centro: Vec3,
    /// Partículas, no último passo dela.
    pub particulas: Arc<ParticulasQuadro>,
    /// E no passo antes dele: o desenho vai de um ao outro enquanto ela não anda de novo.
    antes: Option<Arc<ParticulasQuadro>>,
    /// Passos do mundo desde o último passo dela, e de quantos em quantos ela anda.
    ha: u32,
    cada: u32,
    /// Passo dela, s.
    dt: f32,
    queima: MedidorQueima,
    chave: (u64, usize),
    /// Passo do mundo em que ela andou.
    andou: u64,
}

impl RegiaoReduzida {
    /// Onde desenhar a partícula `i`, com `alpha` entre o passo anterior do mundo e o atual. Uma região que anda a
    /// cada 4 passos aparece 3 passos atrasada, em movimento contínuo.
    pub fn posicao(&self, i: usize, alpha: f32) -> Vec3 {
        let b = &*self.particulas;
        let p = b.pos[i];
        let t = (self.ha as f32 + alpha) / self.cada.max(1) as f32;
        let Some(a) = self.antes.as_deref().filter(|_| t < 1.0) else {
            return p;
        };
        // o índice pode ter mudado de dono
        if !a.viva(i as u32) || a.corpo[i] != b.corpo[i] || a.raio[i] != b.raio[i] {
            return p;
        }
        let q = a.pos[i];
        let v = a.vel[i].length().max(b.vel[i].length());
        if q.distance(p) > 2.0 * v * self.dt + 2.0 * b.raio[i] {
            return p;
        }
        q.lerp(p, t.max(0.0))
    }
}

/// Peças de uma construção.
#[derive(Clone, Debug, Default)]
pub struct PecasQuadro {
    /// Muda quando uma peça perde ou religa partículas, ou a construção é refeita.
    pub revisao: u64,
    /// Peças: forma, material, partículas e repouso. `ultimas` vale no instante da publicação
    /// desta revisão (serve às construções paradas fora do `Sim`).
    pub pecas: Vec<PecaViva>,
}

/// Corpo articulado de uma entidade: o que o render precisa para a pele.
#[derive(Clone, Debug)]
pub struct CorpoQuadro {
    /// Ossos e partículas. A pose sai de `bone_frames_with` com as posições do quadro.
    pub instancia: bodies::BodyInstance,
    /// Definição (malha da pele).
    pub def: bodies::BodyDef,
    /// Modelo que veste o corpo no lugar da pele (chave `aparencia`), relativo ao projeto. Só desenho.
    pub aparencia: Option<String>,
}

/// Parte de uma entidade que raramente muda.
#[derive(Clone, Debug)]
pub struct EntidadeQuadro {
    /// Id.
    pub id: String,
    /// Muda quando algo desta entidade muda.
    pub revisao: u64,
    /// Nome para exibir.
    pub nome: String,
    /// Tipo (como em [`LiveEntity::tipo`]).
    pub tipo: String,
    /// Etiquetas.
    pub tags: Vec<String>,
    /// Dono (instância de prefab ou região).
    pub grupo: Option<String>,
    /// Filhas.
    pub filhos: Vec<String>,
    /// Corpo das partículas.
    pub corpo: BodyId,
    /// Propriedades de jogo.
    pub props: ValueMap,
    /// Definição resolvida. A transformação daqui é a de quando a revisão saiu: a pose do passo
    /// está em [`EstadoEntidade::pose`].
    pub def: Option<Arc<SceneEntity>>,
    /// Peças de construção.
    pub pecas: Option<Arc<PecasQuadro>>,
    /// Corpo articulado ativo no `Sim`.
    pub articulado: Option<Arc<CorpoQuadro>>,
    /// Modelo a desenhar (`Modelo`, ou `Marcador` com `props.visual`).
    pub modelo: Option<Arc<ModeloDef>>,
    /// Sprite a desenhar (`Sprite`, ou `Marcador` com `props.visual` de imagem).
    pub sprite: Option<Arc<SpriteDef>>,
    /// Emissor.
    pub emissor: Option<Arc<EmissorDef>>,
    /// Luz.
    pub luz: Option<Arc<LightDef>>,
}

/// Entidades do quadro, em ordem de id.
#[derive(Clone, Debug, Default)]
pub struct EntidadesQuadro {
    /// Lista; o índice vale em [`QuadroMundo::estados`].
    pub lista: Vec<Arc<EntidadeQuadro>>,
}

impl EntidadesQuadro {
    /// Índice pelo id.
    pub fn indice(&self, id: &str) -> Option<u32> {
        self.lista
            .binary_search_by(|e| e.id.as_str().cmp(id))
            .ok()
            .map(|i| i as u32)
    }

    /// Entidade pelo id.
    pub fn get(&self, id: &str) -> Option<&Arc<EntidadeQuadro>> {
        self.indice(id).map(|i| &self.lista[i as usize])
    }
}

/// Estado de uma entidade no passo.
#[derive(Clone, Copy, Debug, Default)]
pub struct EstadoEntidade {
    /// Pose. Com corpo rígido ou articulado, a da física.
    pub pose: Transform,
    /// Centro das partículas, ou a translação da pose.
    pub posicao: Vec3,
    /// Velocidade média das partículas, ou a do corpo rígido, m/s.
    pub velocidade: Vec3,
    /// Viva.
    pub vivo: bool,
    /// Todas as partículas dela dormem (parada, sem custo até um evento).
    pub dormindo: bool,
    /// Partículas dela em [`QuadroMundo::indices`].
    pub particulas: Faixa,
    /// Olhos (posição e rotação, olhando para +Z), com corpo articulado.
    pub olhos: Option<(Vec3, Quat)>,
    /// Balanço do vento a somar à pose das plantas, no desenho (ver [`crate::ext::repouso`]).
    pub balanco: Balanco,
}

/// Modelo com malha a desenhar.
#[derive(Clone, Debug)]
pub struct InstanciaModelo {
    /// Entidade (índice em [`EntidadesQuadro::lista`]).
    pub entidade: u32,
    /// Caminho, trocas de material e sombra.
    pub def: Arc<ModeloDef>,
    /// Modelo já carregado (a extensão `rigidos` preenche); `None` = o render carrega.
    pub modelo: Option<Arc<visual::Modelo>>,
    /// Pose.
    pub pose: Transform,
    /// Cor que multiplica a do material.
    pub cor: [f32; 4],
    /// Matrizes de pele em [`QuadroMundo::matrizes`], na ordem das juntas dos esqueletos do
    /// modelo, um esqueleto depois do outro. Vazia = pose de repouso.
    pub pele: Faixa,
    /// Matriz de cada nó no espaço do modelo, em [`QuadroMundo::matrizes`]. Vazia = repouso.
    pub nos: Faixa,
    /// Pesos das formas de expressão em [`QuadroMundo::pesos`], nó a nó, só dos nós cuja malha tem
    /// formas. Vazia = pesos iniciais.
    pub pesos: Faixa,
    /// Amassados, partes que faltam e sujeira. `None` = intacto e limpo.
    pub superficie: Option<Arc<crate::ext::rigidos::superficies::SuperficieQuadro>>,
    /// Desenhado.
    pub visivel: bool,
    /// Arma empunhada, no lugar da que vem no modelo. `None` = fica como o modelo traz.
    pub na_mao: Option<NaMao>,
}

/// Nó do personagem em que a arma fica, nos eixos do arquivo: origem na mão, cano em -Y, alto da arma (e lâmina) em +Z.
pub const NO_DA_ARMA: &str = "arma_mao";

/// O que um personagem tem na mão, preso ao nó [`NO_DA_ARMA`].
#[derive(Clone, Debug, PartialEq)]
pub struct NaMao {
    /// Modelo do objeto (no arquivo: cano em +Z, lâmina em +Y, origem na empunhadura). `None` = mão vazia.
    pub objeto: Option<Arc<ModeloDef>>,
    /// Arma de tiro.
    pub de_tiro: bool,
}

/// Sprite a desenhar.
#[derive(Clone, Debug)]
pub struct InstanciaSprite {
    /// Entidade.
    pub entidade: u32,
    /// Imagem, tamanho e folha.
    pub def: Arc<SpriteDef>,
    /// Pose.
    pub pose: Transform,
    /// Quadro da folha, linha a linha.
    pub quadro: u32,
    /// Espelhado na horizontal.
    pub espelhado: bool,
    /// Cor.
    pub cor: [f32; 4],
    /// Desenhado.
    pub visivel: bool,
}

/// Emissor de efeito visual.
#[derive(Clone, Debug)]
pub struct InstanciaEmissor {
    /// Entidade.
    pub entidade: u32,
    /// Definição.
    pub def: Arc<EmissorDef>,
    /// Pose.
    pub pose: Transform,
    /// Emitindo.
    pub ativo: bool,
    /// Desde quando emite, s de simulação.
    pub desde_s: f64,
    /// Rajadas pedidas até aqui (cada aumento solta uma).
    pub disparos: u32,
}

/// Luz da cena ou de um modelo (pode haver várias por entidade).
#[derive(Clone, Debug)]
pub struct InstanciaLuz {
    /// Entidade.
    pub entidade: u32,
    /// Definição.
    pub def: Arc<LightDef>,
    /// Pose (o holofote e o sol apontam para -Z local).
    pub pose: Transform,
    /// Meio ângulo em que o holofote é cheio, graus. `None` = o render escolhe.
    pub interno_deg: Option<f32>,
    /// Intensidade do passo.
    pub intensidade: f32,
    /// Ligada.
    pub ligada: bool,
}

/// Nuvem da cena.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NuvemQuadro {
    /// Id da entidade.
    pub id: String,
    /// Centro (x, z).
    pub centro: Vec2,
    /// Altitude da base, m.
    pub altitude: f32,
    /// Meias dimensões (x, z).
    pub meia_area: Vec2,
    /// Umidade, 0..1.
    pub umidade: f32,
    /// Chovendo.
    pub chovendo: bool,
}

/// Clima do passo.
#[derive(Clone, Debug, Default)]
pub struct ClimaQuadro {
    /// Canto mínimo (x, z) da grade.
    pub origem: Vec2,
    /// Lado da célula, m.
    pub celula: f32,
    /// Células em X.
    pub nx: u32,
    /// Células em Z.
    pub nz: u32,
    /// Células, linha a linha.
    pub celulas: Vec<ClimateCell>,
    /// Clima base da cena, para mundos sem grade.
    pub base: ClimateSample,
    /// Nuvens da cena.
    pub nuvens: Vec<NuvemQuadro>,
    /// Vento global do passo.
    pub vento_global: Vec3,
    dim: Dim,
}

impl ClimaQuadro {
    fn grade(&self) -> GradeClima<'_> {
        GradeClima {
            origem: self.origem,
            celula: self.celula,
            nx: self.nx,
            nz: self.nz,
            dim: self.dim,
            celulas: &self.celulas,
        }
    }

    /// Clima num ponto; sem grade, o clima base.
    pub fn amostra(&self, p: Vec3) -> ClimateSample {
        if self.celulas.is_empty() {
            self.base
        } else {
            self.grade().sample(p)
        }
    }

    /// Média de toda a grade; sem grade, o clima base.
    pub fn media(&self) -> ClimateSample {
        self.grade().media(|_| true).unwrap_or(self.base)
    }

    fn copiar(&mut self, c: &Climate) {
        self.origem = c.origem;
        self.celula = c.cell_size();
        self.nx = c.nx;
        self.nz = c.nz;
        self.dim = c.dim;
        self.celulas.clone_from(&c.celulas);
        self.base = ClimateSample {
            temperatura: c.base.temperatura_media,
            umidade_relativa: c.base.umidade_base,
            precipitacao: 0.0,
            vento: c.base.vento,
            pressao: 1013.0,
            nuvens: 0.0,
        };
        self.vento_global = c.global_wind();
        self.nuvens.resize_with(c.nuvens.len(), Default::default);
        for (q, n) in self.nuvens.iter_mut().zip(&c.nuvens) {
            if q.id != n.id {
                q.id.clone_from(&n.id);
            }
            q.centro = n.centro;
            q.altitude = n.altitude;
            q.meia_area = n.meia_area;
            q.umidade = n.humidity();
            q.chovendo = n.chovendo;
        }
    }
}

/// Câmeras do passo.
#[derive(Clone, Debug, Default)]
pub struct CamerasQuadro {
    /// Ativa.
    pub ativa: Option<String>,
    /// Transição para a ativa.
    pub transicao: CameraTransition,
    /// Tempo de simulação em que a transição começou, s.
    pub desde_s: f64,
    /// Definições, em ordem de id.
    pub lista: Versao<Vec<CameraDef>>,
}

/// Onde está o conteúdo de uma entidade que não tem partículas no `Sim` principal.
#[derive(Clone, Debug, PartialEq)]
pub enum ForaDoSim {
    /// Ainda não construída (longe dos focos): a forma sai da definição.
    Adormecida,
    /// Só cenário (`arvore_cenario`, `agua_cenario`): nunca terá partículas, a forma sai sempre da definição.
    Cenario,
    /// Construída e guardada pelos níveis de detalhe.
    Guardada {
        /// Partículas guardadas na memória (0 com `em_disco` = a região está no disco).
        total: u32,
        /// A região da entidade está gravada em disco.
        em_disco: bool,
        /// Posições guardadas, só quando faltam pontos (a construção perdeu peças). Com a região em disco,
        /// as de quando ela saiu da memória.
        posicoes: Option<Vec<Vec3>>,
    },
}

/// Restrição de distância, para a visualização de tensão.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RestricaoQuadro {
    /// Partícula A.
    pub a: u32,
    /// Partícula B.
    pub b: u32,
    /// Deformação relativa.
    pub deformacao: f32,
}

/// Dados de depuração a publicar (custam cópia por passo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpcoesDepuracao {
    /// Restrições com a deformação.
    pub restricoes: bool,
    /// Regiões de nível de detalhe.
    pub regioes: bool,
}

/// Retrato do mundo ao fim de um passo.
#[derive(Default)]
pub struct QuadroMundo {
    /// Número da publicação (sempre cresce; uma edição com o jogo parado publica de novo o mesmo
    /// passo).
    pub numero: u64,
    /// Muda quando o mundo é trocado ou salta de estado (cena nova, snapshot, voltar no tempo). Dois mundos do mesmo
    /// processo nunca têm o mesmo número.
    pub sessao: u64,
    /// Passo.
    pub passo: u64,
    /// Tempo de simulação, s.
    pub tempo_s: f64,
    /// Duração do passo, s.
    pub dt: f32,
    /// Subpassos usados.
    pub subpassos: u32,
    /// 2D ou 3D.
    pub dim: Dim,
    /// Profundidade do plano 2D.
    pub plano_z: f32,
    /// Limites da simulação.
    pub limites: Option<Aabb>,
    /// Velocidade máxima das partículas, m/s.
    pub velocidade_max: f32,
    /// Relógio do mundo.
    pub relogio: WorldClock,
    /// Latitude da cena, graus.
    pub latitude: f32,
    /// Chão visual além do fim da cena.
    pub horizonte: crate::scene::Horizonte,
    /// Distância da chuva em que o céu começa a se fechar, m (ausente = 45 m, ou mais).
    pub beira_do_ceu: Option<f32>,
    /// Clima.
    pub clima: ClimaQuadro,
    /// Câmeras.
    pub cameras: CamerasQuadro,
    /// Partículas do `Sim` principal.
    pub particulas: ParticulasQuadro,
    /// As mesmas posições na placa em que a simulação roda, para desenhar sem reenviar: `vec4` com
    /// posição e raio, no índice de [`Self::particulas`]. Só quando são exatamente as deste quadro;
    /// `None` (passo na CPU, ou algo mudou posições depois do passo) = use as da CPU. A revisão muda
    /// a cada passo publicado.
    pub posicoes_gpu: Option<Versao<PosicoesGpu>>,
    /// Partículas das regiões reduzidas.
    pub reduzidas: Vec<RegiaoReduzida>,
    /// Trechos de rio com água simulada, que está entre as partículas: o rio desenhado abre espaço para ela.
    pub rios: Vec<TrechoVivo>,
    /// Entidades (parte que raramente muda).
    pub entidades: Versao<EntidadesQuadro>,
    /// Estado de cada entidade, na ordem de `entidades`.
    pub estados: Vec<EstadoEntidade>,
    /// Partículas das entidades (ver [`EstadoEntidade::particulas`]).
    pub indices: Vec<u32>,
    /// Modelos.
    pub modelos: Vec<InstanciaModelo>,
    /// Sprites.
    pub sprites: Vec<InstanciaSprite>,
    /// Emissores.
    pub emissores: Vec<InstanciaEmissor>,
    /// Luzes.
    pub luzes: Vec<InstanciaLuz>,
    /// Matrizes de pele e de nós.
    pub matrizes: Vec<Mat4>,
    /// Pesos das formas de expressão (ver [`InstanciaModelo::pesos`]).
    pub pesos: Vec<f32>,
    /// Eventos físicos do passo (sons de impacto, quebra, respingo). Quem não pode perder nenhum
    /// (mais de um passo por quadro) assina a central de eventos da `api`.
    pub sons: Vec<SimEvent>,
    /// Eventos de som do passo, na ordem: `audio.*`, `music.*`, `dialog.line` e `body.step`.
    pub eventos: Vec<WorldEvent>,
    /// Materiais.
    pub materiais: Versao<MaterialRegistry>,
    /// Colisores estáticos: terreno, chão, caixas.
    pub terreno: Versao<Vec<StaticCollider>>,
    /// Revisão de [`Self::terreno`] sem contar os troncos da mata, que entram e saem com quem passa: quem só
    /// desenha o chão se guia por ela.
    pub chao: u64,
    /// Matas plantadas.
    pub matas: Arc<Vec<Arc<Plantio>>>,
    /// Gramado escolhido na cena.
    pub grama_da_cena: Option<crate::scene::GramaDef>,
    /// O que o chão lembra: onde pisaram, onde algo passou.
    pub memoria: Arc<Memoria>,
    /// Grupos rígidos: partículas, repouso e corpo.
    pub grupos: Versao<Vec<ShapeMatchGroup>>,
    /// Rotação de cada grupo no passo, na ordem de `grupos` (vazio antes do primeiro passo).
    pub rotacoes: Vec<Quat>,
    /// Entidades com o conteúdo fora do `Sim` principal, por id.
    pub fora: Versao<BTreeMap<String, ForaDoSim>>,
    /// Regiões de nível de detalhe (com [`OpcoesDepuracao::regioes`]).
    pub regioes: Vec<LodRegionView>,
    /// Restrições (com [`OpcoesDepuracao::restricoes`]).
    pub restricoes: Vec<RestricaoQuadro>,
    /// Estado do jogo, tipado por quem publica (`api::QuadroJogo`).
    pub jogo: Option<Arc<dyn Any + Send + Sync>>,
}

impl std::fmt::Debug for QuadroMundo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuadroMundo")
            .field("numero", &self.numero)
            .field("passo", &self.passo)
            .field("particulas", &self.particulas.len())
            .field("entidades", &self.entidades.lista.len())
            .finish_non_exhaustive()
    }
}

impl QuadroMundo {
    /// Quadro avulso do estado atual, sem vitrine: prints, testes e ferramentas sem janela. O estado
    /// do jogo fica vazio. Cada chamada dá revisões novas a tudo: quem desenha o mesmo mundo várias
    /// vezes deve guardar um [`Publicador`].
    pub fn de_mundo<G: SceneGame>(w: &World<G>) -> Arc<QuadroMundo> {
        let mut p = Publicador::new();
        p.publicar(w, RitmoQuadro::default(), None);
        p.vitrine.par().atual
    }

    /// Entidade pelo id: a parte fixa e o estado do passo.
    pub fn entidade(&self, id: &str) -> Option<(&EntidadeQuadro, &EstadoEntidade)> {
        let i = self.entidades.indice(id)? as usize;
        Some((&self.entidades.lista[i], self.estados.get(i)?))
    }

    /// Amassados e sujeira de um modelo. `None` = intacto e limpo, ou não é um modelo.
    pub fn superficie(
        &self,
        id: &str,
    ) -> Option<&crate::ext::rigidos::superficies::SuperficieQuadro> {
        let i = self.entidades.indice(id)?;
        let m = self.modelos.iter().find(|m| m.entidade == i)?;
        m.superficie.as_deref()
    }

    /// Partículas de uma entidade e das filhas.
    pub fn particulas_de(&self, id: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let mut fila = vec![id];
        while let Some(id) = fila.pop() {
            if let Some((e, s)) = self.entidade(id) {
                out.extend_from_slice(s.particulas.de(&self.indices));
                fila.extend(e.filhos.iter().map(String::as_str));
            }
        }
        out
    }

    /// Centro das partículas da entidade e das filhas, ou a posição da pose.
    pub fn posicao(&self, id: &str) -> Option<Vec3> {
        let (e, s) = self.entidade(id)?;
        if e.filhos.is_empty() {
            return Some(s.posicao);
        }
        let ps = self.particulas_de(id);
        if ps.is_empty() {
            return Some(s.pose.translation);
        }
        Some(
            ps.iter()
                .map(|&i| self.particulas.pos[i as usize])
                .sum::<Vec3>()
                / ps.len() as f32,
        )
    }

    /// Olhos de uma entidade: os do corpo articulado, ou a posição e a rotação dela.
    pub fn olhos(&self, id: &str) -> Option<(Vec3, Quat)> {
        let (_, s) = self.entidade(id)?;
        s.olhos
            .or_else(|| Some((self.posicao(id)?, s.pose.rotation)))
    }

    /// Câmera pelo id.
    pub fn camera(&self, id: &str) -> Option<&CameraDef> {
        self.cameras.lista.iter().find(|c| c.id == id)
    }

    /// Câmera ativa.
    pub fn camera_ativa(&self) -> Option<&CameraDef> {
        self.camera(self.cameras.ativa.as_deref()?)
    }

    /// Estado do jogo publicado, no tipo de quem publicou.
    pub fn jogo<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.jogo.as_deref()?.downcast_ref()
    }

    /// Troca a pose de uma entidade e das instâncias dela, menos as luzes do modelo (uso das
    /// extensões, em `publicar`).
    pub fn definir_pose(&mut self, entidade: u32, pose: Transform, velocidade: Vec3) {
        if let Some(s) = self.estados.get_mut(entidade as usize) {
            s.pose = pose;
            s.velocidade = velocidade;
            if s.particulas.vazia() {
                s.posicao = pose.translation;
            }
        }
        // as listas saem na ordem das entidades
        for m in da_entidade(&mut self.modelos, entidade, |m| m.entidade) {
            m.pose = pose;
        }
        for x in da_entidade(&mut self.sprites, entidade, |x| x.entidade) {
            x.pose = pose;
        }
        for x in da_entidade(&mut self.emissores, entidade, |x| x.entidade) {
            x.pose = pose;
        }
        // só a luz da própria entidade: as do modelo têm a pose do nó, dada por quem as pôs
        let propria = self
            .entidades
            .lista
            .get(entidade as usize)
            .and_then(|e| e.luz.as_ref());
        if let Some(p) = propria {
            for x in self.luzes.iter_mut().filter(|l| l.entidade == entidade) {
                if Arc::ptr_eq(p, &x.def) {
                    x.pose = pose;
                }
            }
        }
    }

    /// Guarda matrizes no quadro e devolve a faixa (uso das extensões, em `publicar`).
    pub fn guardar_matrizes(&mut self, m: impl IntoIterator<Item = Mat4>) -> Faixa {
        let inicio = self.matrizes.len() as u32;
        self.matrizes.extend(m);
        Faixa {
            inicio,
            n: self.matrizes.len() as u32 - inicio,
        }
    }

    /// Guarda pesos de expressão no quadro e devolve a faixa (uso das extensões, em `publicar`).
    pub fn guardar_pesos(&mut self, p: impl IntoIterator<Item = f32>) -> Faixa {
        let inicio = self.pesos.len() as u32;
        self.pesos.extend(p);
        Faixa {
            inicio,
            n: self.pesos.len() as u32 - inicio,
        }
    }

    /// Altura do chão (colisores estáticos) logo abaixo de `p`, até `alcance` metros.
    pub fn chao_abaixo(&self, p: Vec3, alcance: f32) -> Option<f32> {
        let mut t = None;
        for c in self.terreno.iter() {
            let ate = t.unwrap_or(alcance);
            t = marchar(&c.shape, p, Vec3::NEG_Y, ate).map_or(t, |(d, _)| Some(d));
        }
        t.map(|d| p.y - d)
    }

    /// Primeiro acerto de um raio em partícula ou colisor estático, como `Sim::raycast_ignoring`
    /// (sem as partículas do corpo `ignorar`).
    pub fn raio(&self, origem: Vec3, dir: Vec3, alcance: f32, ignorar: BodyId) -> Option<RayHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO || alcance <= 0.0 {
            return None;
        }
        let mut melhor: Option<RayHit> = None;
        let mut t_max = alcance;
        for (i, c) in self.terreno.iter().enumerate() {
            if let Some((t, normal)) = marchar(&c.shape, origem, dir, t_max) {
                t_max = t;
                melhor = Some(RayHit {
                    target: RayTarget::Collider(i),
                    t,
                    point: origem + dir * t,
                    normal,
                });
            }
        }
        let p = &self.particulas;
        let fora = ParticleFlags::DEAD.0 | ParticleFlags::NO_COLLIDE.0;
        for (k, c) in p.pos.iter().enumerate() {
            // descarte barato: atrás da origem, além do melhor acerto ou longe do eixo
            let r = p.raio[k];
            let re = r * sim_core::query::ESPESSURA_RAIO;
            let oc = *c - origem;
            let b = oc.dot(dir);
            if b < -re || b - re > t_max || oc.length_squared() - b * b > re * re {
                continue;
            }
            if p.sinais[k].0 & fora != 0 || (ignorar.is_some() && p.corpo[k] == ignorar) {
                continue;
            }
            let dentro = oc.length_squared() < re * re;
            let Some(t) = raio_esfera(origem, dir, *c, if dentro { r } else { re }) else {
                continue;
            };
            let normal = (origem + dir * t - *c).normalize_or(-dir);
            let t = if dentro {
                t
            } else {
                (*c + normal * r - origem).dot(dir).max(t)
            };
            if t < t_max {
                t_max = t;
                melhor = Some(RayHit {
                    target: RayTarget::Particle(k as u32),
                    t,
                    point: origem + dir * t,
                    normal,
                });
            }
        }
        melhor
    }
}

/// Trecho de uma lista ordenada por entidade que é da entidade dada.
fn da_entidade<T>(lista: &mut [T], entidade: u32, de: impl Fn(&T) -> u32) -> &mut [T] {
    let ini = lista.partition_point(|x| de(x) < entidade);
    let n = lista[ini..].partition_point(|x| de(x) == entidade);
    &mut lista[ini..ini + n]
}

fn raio_esfera(o: Vec3, dir: Vec3, c: Vec3, r: f32) -> Option<f32> {
    let oc = o - c;
    let b = oc.dot(dir);
    let cc = oc.length_squared() - r * r;
    if cc > 0.0 && b > 0.0 {
        return None;
    }
    let disc = b * b - cc;
    (disc >= 0.0).then(|| (-b - disc.sqrt()).max(0.0))
}

fn marchar(c: &sim_core::Collider, o: Vec3, dir: Vec3, t_max: f32) -> Option<(f32, Vec3)> {
    let fator = if matches!(c, sim_core::Collider::Heightfield(_)) {
        0.5
    } else {
        1.0
    };
    let mut t = 0.0;
    for _ in 0..256 {
        let (d, n) = c.signed_distance(o + dir * t);
        if d <= 1e-4 {
            return Some((t, n));
        }
        t += (d * fator).max(1e-3);
        if t > t_max {
            return None;
        }
    }
    None
}

/// Andamento da simulação no instante da publicação: dele sai o `alpha` sem consultar a engine.
#[derive(Clone, Copy, Debug)]
pub struct RitmoQuadro {
    /// Tocando.
    pub tocando: bool,
    /// Multiplicador de tempo.
    pub velocidade: f32,
    /// Tempo de simulação já devido e ainda não simulado em `base`, s.
    pub acumulado_s: f64,
    /// Atraso da tela, s de simulação: o custo recente de um passo. Sem ele o movimento pararia
    /// enquanto o passo é calculado e saltaria quando ele sai.
    pub atraso_s: f64,
    /// Instante a que `acumulado_s` se refere.
    pub base: Instant,
    /// Instante da publicação: com os outros, diz quanto o passo atrasou.
    pub publicado: Instant,
}

impl Default for RitmoQuadro {
    fn default() -> Self {
        let agora = Instant::now();
        Self {
            tocando: false,
            velocidade: 1.0,
            acumulado_s: 0.0,
            atraso_s: 0.0,
            base: agora,
            publicado: agora,
        }
    }
}

/// Dois passos seguidos: os últimos publicados ([`Vitrine::par`]) ou os que cercam o instante na tela
/// ([`crate::exibicao::RelogioExibicao`], para desenhar movimento).
#[derive(Clone, Debug, Default)]
pub struct QuadroPar {
    /// Passo anterior (o mesmo `Arc` de `atual` depois de um salto).
    pub anterior: Arc<QuadroMundo>,
    /// Último passo.
    pub atual: Arc<QuadroMundo>,
    /// Andamento.
    pub ritmo: RitmoQuadro,
    /// `alpha` escolhido pelo relógio de exibição para o quadro inteiro.
    pub fixo: Option<f32>,
    /// As posições na placa ([`QuadroMundo::posicoes_gpu`]) dos dois passos ainda são deles. Falso =
    /// o rodízio da placa já reaproveitou alguma: use as da CPU.
    pub na_placa: bool,
}

impl QuadroPar {
    /// Os dois quadros são passos seguidos: dá para interpolar.
    pub fn interpolavel(&self) -> bool {
        self.anterior.sessao == self.atual.sessao && self.anterior.passo + 1 == self.atual.passo
    }

    /// Fração entre o passo anterior e o atual a desenhar. Parado = 1. Com o relógio de exibição é
    /// fixa durante o quadro e vai até 1,5: acima de 1, o passo seguinte atrasou e o movimento
    /// continua com a última velocidade.
    pub fn alpha(&self) -> f32 {
        self.fixo.unwrap_or_else(|| self.alpha_em(Instant::now()))
    }

    /// Como [`QuadroPar::alpha`], num instante dado.
    pub fn alpha_em(&self, agora: Instant) -> f32 {
        let r = &self.ritmo;
        if !r.tocando || !self.interpolavel() {
            return 1.0;
        }
        let decorrido = agora.saturating_duration_since(r.base).as_secs_f64() * r.velocidade as f64;
        let dt = (self.atual.dt as f64).max(1e-6);
        ((r.acumulado_s + decorrido - r.atraso_s.min(dt)) / dt).clamp(0.0, 1.0) as f32
    }

    /// Posição interpolada da partícula `i`. Volta a do passo atual quando ela nasceu agora,
    /// trocou de dono ou saltou mais que a velocidade máxima permite (índice reaproveitado).
    pub fn particula(&self, i: u32, alpha: f32) -> Vec3 {
        let (a, b) = (&self.anterior.particulas, &self.atual.particulas);
        let k = i as usize;
        let p = b.pos[k];
        if alpha == 1.0 || !a.viva(i) || a.corpo[k] != b.corpo[k] || a.raio[k] != b.raio[k] {
            return p;
        }
        let q = a.pos[k];
        if alpha > 1.0 && !segue_reto(q, p, b.vel[k], self.atual.dt) {
            return p;
        }
        // o maior passo plausível: a velocidade das duas pontas, com folga para correções
        let v = a.vel[k].length().max(b.vel[k].length());
        let limite = (2.0 * v * self.atual.dt + 2.0 * b.raio[k])
            .min(self.atual.velocidade_max * self.atual.dt + b.raio[k]);
        if q.distance_squared(p) > limite * limite {
            p
        } else {
            q.lerp(p, alpha)
        }
    }

    /// Índice, no quadro anterior, da entidade `i` do atual.
    pub fn no_anterior(&self, i: u32) -> Option<u32> {
        let (a, b) = (&self.anterior.entidades, &self.atual.entidades);
        if a.revisao == b.revisao {
            return Some(i);
        }
        a.indice(&b.lista.get(i as usize)?.id)
    }

    /// Pose interpolada da entidade `i` do quadro atual.
    pub fn pose(&self, i: u32, alpha: f32) -> Option<Transform> {
        let b = self.atual.estados.get(i as usize)?.pose;
        if alpha == 1.0 || !self.interpolavel() {
            return Some(b);
        }
        let Some(a) = self
            .no_anterior(i)
            .and_then(|k| self.anterior.estados.get(k as usize))
        else {
            return Some(b);
        };
        let v = self.atual.estados[i as usize].velocidade;
        if alpha > 1.0 && !segue_reto(a.pose.translation, b.translation, v, self.atual.dt) {
            return Some(b);
        }
        Some(interpolar_pose(&a.pose, &b, alpha))
    }
}

/// O movimento de `a` a `b` continua com a velocidade `v`: nada bateu nem segurou no passo. Só
/// assim ele pode ser prolongado além de `b` sem entrar numa parede.
fn segue_reto(a: Vec3, b: Vec3, v: Vec3, dt: f32) -> bool {
    let media = (b - a) / dt.max(1e-6);
    let folga = 0.25 * media.length() + 0.3;
    v.distance_squared(media) <= folga * folga
}

/// Pose entre `a` e `b` (ou além de `b`, com `alpha` acima de 1); um salto de mais de 5 m num passo (teleporte) não é interpolado.
pub fn interpolar_pose(a: &Transform, b: &Transform, alpha: f32) -> Transform {
    if a.translation.distance_squared(b.translation) > 25.0 {
        return *b;
    }
    Transform {
        translation: a.translation.lerp(b.translation, alpha),
        rotation: a.rotation.slerp(b.rotation, alpha),
        scale: a.scale.lerp(b.scale, alpha),
    }
}

/// Menor número de passos seguidos guardados para a tela escolher o par.
pub const HISTORICO: usize = 5;
/// Maior número: com passos curtos, guarda-se o bastante para [`HISTORICO_S`].
const HISTORICO_MAX: usize = 10;
/// Tempo de simulação coberto pelos passos guardados, s.
const HISTORICO_S: f64 = 0.0665;
/// Quanto a folga encolhe por segundo de simulação, s.
const FOLGA_ENCOLHE: f64 = 0.005;
/// Quanto a folga passa do atraso de agora depois de um tropeço, s.
const FOLGA_SOBRA_S: f64 = 0.025;

/// Menor número de passos que contam como recentes para a margem (no mínimo 1 s).
const RECENTES: usize = 60;
/// Diferença entre o maior e o menor atraso recente que pede a margem: meio passo, e no mínimo isto,
/// s.
const IRREGULAR_S: f64 = 0.005;
/// Margem com ritmo irregular: 0,7 passo, para um passo perdido caber na parte sem freio da
/// extrapolação, e no mínimo isto, s.
const MARGEM_S: f64 = 1.0 / 120.0;

/// O que a [`Vitrine`] guarda sob a trava.
#[derive(Debug, Default)]
struct Linha {
    par: QuadroPar,
    /// Últimos passos seguidos da mesma sessão, do mais velho ao mais novo.
    historico: Vec<Arc<QuadroMundo>>,
    /// Maior atraso recente entre a hora devida de um passo e a publicação dele, s de simulação.
    folga_s: f64,
    /// Atraso de cada um dos últimos passos.
    atrasos: VecDeque<f64>,
    /// Folga a mais enquanto os atrasos variam, s: cobre um passo perdido. Zero com ritmo estável.
    margem_s: f64,
}

/// Lugar de onde os leitores pegam o último par, compartilhado com quem publica. A trava só
/// cobre a troca de dois ponteiros: nunca fica presa durante um passo.
#[derive(Debug, Default)]
pub struct Vitrine {
    linha: Mutex<Linha>,
    depuracao: Mutex<OpcoesDepuracao>,
}

impl Vitrine {
    /// Último par publicado. Para desenhar movimento, use o
    /// [`crate::exibicao::RelogioExibicao`]: este troca na hora irregular em que o passo sai.
    pub fn par(&self) -> QuadroPar {
        self.linha.lock().par.clone()
    }

    /// Passos seguidos guardados, andamento e folga.
    pub(crate) fn linha(&self) -> (Vec<Arc<QuadroMundo>>, RitmoQuadro, f64) {
        let l = self.linha.lock();
        (l.historico.clone(), l.par.ritmo, l.folga_s + l.margem_s)
    }

    /// Põe um quadro pronto na vitrine.
    pub fn publicar(&self, arc: Arc<QuadroMundo>, ritmo: RitmoQuadro) {
        let mut l = self.linha.lock();
        let par = &mut l.par;
        let mesma = par.atual.sessao == arc.sessao;
        let mesmo = mesma && par.atual.passo == arc.passo;
        let seguido = mesma && par.atual.passo + 1 == arc.passo;
        if !mesmo {
            par.anterior = if seguido {
                par.atual.clone()
            } else {
                arc.clone()
            };
        } else if Arc::ptr_eq(&par.anterior, &par.atual) {
            par.anterior = arc.clone();
        }
        par.atual = arc.clone();
        par.ritmo = ritmo;
        par.na_placa = true;
        if mesmo {
            l.historico.pop();
        } else if !seguido {
            l.historico.clear();
        }
        let dt = f64::from(arc.dt).max(1e-6);
        let cabem = ((HISTORICO_S / dt - 1e-3).ceil() as usize + 1).clamp(HISTORICO, HISTORICO_MAX);
        if l.historico.len() >= cabem {
            let sobram = l.historico.len() + 1 - cabem;
            l.historico.drain(..sobram);
        }
        if ritmo.tocando && !mesmo {
            let espera = ritmo.publicado.saturating_duration_since(ritmo.base);
            let atraso = ritmo.acumulado_s + espera.as_secs_f64() * f64::from(ritmo.velocidade);
            // um tropeço isolado não pode empurrar a tela para fora do histórico
            l.folga_s = atraso
                .max(l.folga_s - FOLGA_ENCOLHE * dt)
                .min(atraso + FOLGA_SOBRA_S.max(1.5 * dt));
            while l.atrasos.len() >= RECENTES.max((1.0 / dt) as usize) {
                l.atrasos.pop_front();
            }
            l.atrasos.push_back(atraso);
            let maior = l.atrasos.iter().copied().fold(0.0, f64::max);
            let menor = l.atrasos.iter().copied().fold(f64::INFINITY, f64::min);
            let margem = MARGEM_S.max(0.7 * dt);
            l.margem_s = if maior - menor > IRREGULAR_S.max(0.5 * dt) {
                margem
            } else {
                (l.margem_s - margem / RECENTES as f64).max(0.0)
            };
        }
        l.historico.push(arc);
    }

    /// Escolhe os dados de depuração dos próximos quadros.
    pub fn definir_depuracao(&self, o: OpcoesDepuracao) {
        *self.depuracao.lock() = o;
    }

    /// Dados de depuração pedidos.
    pub fn depuracao(&self) -> OpcoesDepuracao {
        *self.depuracao.lock()
    }

    /// Atualiza só o andamento (tocar, pausar, trocar a velocidade).
    pub fn definir_ritmo(&self, r: RitmoQuadro) {
        self.linha.lock().par.ritmo = r;
    }
}

/// Monta e publica os quadros. Fica com quem dá os passos; os leitores usam a [`Vitrine`].
pub struct Publicador {
    vitrine: Arc<Vitrine>,
    rodizio: Vec<Arc<QuadroMundo>>,
    numero: u64,
    sessao: u64,
    materiais: Versao<MaterialRegistry>,
    terreno: Versao<Vec<StaticCollider>>,
    entidades: Versao<EntidadesQuadro>,
    cameras: Versao<Vec<CameraDef>>,
    grupos: Versao<Vec<ShapeMatchGroup>>,
    fora: Versao<BTreeMap<String, ForaDoSim>>,
    fora_sig: Option<u64>,
    reduzidas: BTreeMap<sim_lod::RegionCoord, RegiaoReduzida>,
    rios: Vec<TrechoVivo>,
    /// Entidades só de cenário: a revisão muda só quando a lista delas muda.
    cenario: Versao<Vec<String>>,
    /// Revisão de `entidades` em que `cenario` foi conferido.
    cenario_visto: u64,
    /// Revisão de `cenario` com que `fora` foi montado sem níveis de detalhe.
    fora_cenario: Option<u64>,
    chao: u64,
    matas: Arc<Vec<Arc<Plantio>>>,
    /// Passo do último quadro montado.
    passo_visto: Option<u64>,
    queima: MedidorQueima,
    custo: CustoQuadro,
}

/// Tempo de parede da última montagem de quadro, ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CustoQuadro {
    /// Conferir o que é compartilhado entre quadros (entidades, terreno, materiais).
    pub conferir_ms: f64,
    /// Parte de conferir: entidades.
    pub entidades_ms: f64,
    /// Parte de conferir: entidades guardadas fora do `Sim`.
    pub fora_ms: f64,
    /// Copiar partículas, estados e instâncias.
    pub copiar_ms: f64,
    /// Extensões ([`crate::WorldExtension::publicar`]): poses, nós, pele e luzes dos modelos.
    pub extensoes_ms: f64,
}

/// Revisão nova, única no processo: quem guarda cópia pela revisão pode trocar de publicador
/// (outro mundo, quadro avulso) sem confundir os conteúdos.
fn nova_revisao() -> u64 {
    static PROXIMA: AtomicU64 = AtomicU64::new(1);
    PROXIMA.fetch_add(1, Ordering::Relaxed)
}

/// De quantos em quantos passos a definição de uma entidade é conferida com o jogo andando.
const CONFERE_DEF: u64 = 8;
/// Abaixo deste tamanho, acordar outra thread custa mais que comparar ou copiar aqui.
const LISTA_LONGA: usize = 4096;

/// Quadros guardados no rodízio: os da vitrine, um em montagem e folga para um leitor que segura o
/// par enquanto mais de um passo sai.
const RODIZIO_MAX: usize = HISTORICO_MAX + 4;

impl Default for Publicador {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Publicador {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Publicador")
            .field("numero", &self.numero)
            .field("rodizio", &self.rodizio.len())
            .finish_non_exhaustive()
    }
}

/// Número de sessão ainda não usado no processo.
fn nova_sessao() -> u64 {
    static PROXIMA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    PROXIMA.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Publicador {
    /// Publicador sem quadro.
    pub fn new() -> Self {
        Self {
            vitrine: Arc::new(Vitrine::default()),
            rodizio: Vec::new(),
            numero: 0,
            sessao: nova_sessao(),
            materiais: Versao::default(),
            terreno: Versao::default(),
            entidades: Versao::default(),
            cameras: Versao::default(),
            grupos: Versao::default(),
            fora: Versao::default(),
            fora_sig: None,
            reduzidas: BTreeMap::new(),
            rios: Vec::new(),
            cenario: Versao::default(),
            cenario_visto: 0,
            fora_cenario: None,
            chao: 0,
            matas: Arc::default(),
            passo_visto: None,
            queima: MedidorQueima::default(),
            custo: CustoQuadro::default(),
        }
    }

    /// De onde os leitores pegam os quadros.
    pub fn vitrine(&self) -> Arc<Vitrine> {
        self.vitrine.clone()
    }

    /// Quanto custou a última montagem.
    pub fn custo(&self) -> CustoQuadro {
        self.custo
    }

    /// Quadros no rodízio (para conferir que nada é alocado em regime).
    pub fn quadros(&self) -> usize {
        self.rodizio.len()
    }

    /// O mundo foi trocado ou saltou de estado: o próximo quadro não interpola com o anterior.
    pub fn saltar(&mut self) {
        self.sessao = nova_sessao();
        self.reduzidas.clear();
        self.rios.clear();
    }

    /// Monta o quadro do estado atual e o publica. `jogo` é o estado do jogo, já tipado.
    pub fn publicar<G: SceneGame>(
        &mut self,
        w: &World<G>,
        ritmo: RitmoQuadro,
        jogo: Option<Arc<dyn Any + Send + Sync>>,
    ) {
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        let t0 = Instant::now();
        self.atualizar_compartilhados(w);
        self.custo.conferir_ms = ms(t0);
        self.atualizar_reduzidas(w);
        self.queima.medir(&w.sim, &w.materiais);
        self.rios.clear();
        self.rios
            .extend(w.extension::<RioExtension>().and_then(|r| r.vivo()));
        let livre = self
            .rodizio
            .iter_mut()
            .position(|q| Arc::get_mut(q).is_some());
        let mut arc = match livre {
            Some(i) => self.rodizio.swap_remove(i),
            None => {
                if self.rodizio.len() >= RODIZIO_MAX {
                    self.rodizio.remove(0);
                }
                Arc::new(QuadroMundo::default())
            }
        };
        self.numero += 1;
        if let Some(q) = Arc::get_mut(&mut arc) {
            q.numero = self.numero;
            q.sessao = self.sessao;
            q.jogo = jogo;
            let t0 = Instant::now();
            self.preencher(w, q);
            self.custo.copiar_ms = ms(t0);
            let t0 = Instant::now();
            w.publicar_extensoes(q);
            self.custo.extensoes_ms = ms(t0);
        }
        self.rodizio.push(arc.clone());
        self.vitrine.publicar(arc, ritmo);
    }

    fn atualizar_compartilhados<G: SceneGame>(&mut self, w: &World<G>) {
        // edição, salto ou primeiro quadro: tudo é conferido agora. No passo comum, o que é grande e
        // quase nunca muda (materiais, definições autorais) é conferido um passo em cada `CONFERE_DEF`
        let passo = w.sim.step_index;
        let comum = self.passo_visto.is_some_and(|p| p + 1 == passo);
        self.passo_visto = Some(passo);
        if self.materiais.revisao == 0
            || ((!comum || passo.is_multiple_of(CONFERE_DEF))
                && self.materiais.defs() != w.materiais.defs())
        {
            self.materiais = Versao {
                revisao: nova_revisao(),
                dado: Arc::new(w.materiais.clone()),
            };
        }
        // o terreno e os grupos de uma construção são listas longas: comparados fora desta thread
        // enquanto ela confere as entidades
        let (terreno, grupos) = (self.terreno.dado.clone(), self.grupos.dado.clone());
        let (colisores, formas) = (&w.sim.colliders, &w.sim.constraints.shape);
        let (mut outro_terreno, mut outros_grupos) = (false, false);
        let alturas: usize = colisores
            .iter()
            .map(|c| match &c.shape {
                sim_core::Collider::Heightfield(h) => h.heights.len(),
                _ => 1,
            })
            .sum();
        if alturas + formas.len() < LISTA_LONGA {
            outro_terreno = *terreno != *colisores;
            outros_grupos = *grupos != *formas;
            self.atualizar_entidades(w, comum);
        } else {
            rayon::in_place_scope(|s| {
                s.spawn(|_| outro_terreno = *terreno != *colisores);
                s.spawn(|_| outros_grupos = *grupos != *formas);
                self.atualizar_entidades(w, comum);
            });
        }
        self.matas =
            (w.extension::<MataExtension>()).map_or_else(Default::default, |m| m.matas().clone());
        if self.terreno.revisao == 0 || outro_terreno {
            let sem_troncos = |l: &[StaticCollider]| -> Vec<usize> {
                (0..l.len())
                    .filter(|&k| !mata::e_tronco(&self.matas, &l[k].shape))
                    .collect()
            };
            let (antes, agora) = (sem_troncos(&terreno), sem_troncos(colisores));
            let mesmo = antes
                .iter()
                .map(|&k| &terreno[k])
                .eq(agora.iter().map(|&k| &colisores[k]));
            if self.chao == 0 || !mesmo {
                self.chao = nova_revisao();
            }
            self.terreno = Versao {
                revisao: nova_revisao(),
                dado: Arc::new(w.sim.colliders.clone()),
            };
        }
        let cams = || {
            w.defs.values().filter_map(|d| match &d.kind {
                EntityKind::Camera(c) => Some(c),
                _ => None,
            })
        };
        if self.cameras.revisao == 0 || !self.cameras.iter().eq(cams()) {
            self.cameras = Versao {
                revisao: nova_revisao(),
                dado: Arc::new(cams().cloned().collect()),
            };
        }
        if self.grupos.revisao == 0 || outros_grupos {
            self.grupos = Versao {
                revisao: nova_revisao(),
                dado: Arc::new(w.sim.constraints.shape.clone()),
            };
        }
        let t0 = Instant::now();
        self.atualizar_fora(w);
        self.custo.fora_ms = t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// Uma passada pelas duas listas, que estão na mesma ordem (por id): só o que mudou é montado, e a
    /// lista só é refeita se algo mudou.
    fn atualizar_entidades<G: SceneGame>(&mut self, w: &World<G>, comum: bool) {
        let t0 = Instant::now();
        let passo = w.sim.step_index;
        let versao = self.entidades.dado.clone();
        let velhas = &versao.lista;
        let mut nova: Option<Vec<Arc<EntidadeQuadro>>> = None;
        let (mut j, mut n) = (0, 0);
        for (i, e) in w.entities.values().enumerate() {
            while velhas.get(j).is_some_and(|v| v.id < e.id) {
                nova.get_or_insert_with(|| velhas[..i].to_vec());
                j += 1;
            }
            let velha = velhas.get(j).filter(|v| v.id == e.id);
            let def = !comum || (i as u64 + passo).is_multiple_of(CONFERE_DEF);
            match velha.filter(|v| mesma_entidade(v, e, w, def)) {
                Some(v) => {
                    if let Some(l) = &mut nova {
                        l.push(v.clone());
                    }
                }
                None => {
                    let x = montar_entidade(e, w, velha.map(|a| &**a), nova_revisao());
                    nova.get_or_insert_with(|| velhas[..i].to_vec())
                        .push(Arc::new(x));
                }
            }
            j += usize::from(velha.is_some());
            n = i + 1;
        }
        if nova.is_none() && velhas.len() > n {
            nova = Some(velhas[..n].to_vec());
        }
        if self.entidades.revisao == 0 || nova.is_some() {
            self.entidades = Versao {
                revisao: nova_revisao(),
                dado: Arc::new(EntidadesQuadro {
                    lista: nova.unwrap_or_default(),
                }),
            };
        }
        self.custo.entidades_ms = t0.elapsed().as_secs_f64() * 1000.0;
    }

    fn atualizar_fora<G: SceneGame>(&mut self, w: &World<G>) {
        if self.cenario_visto != self.entidades.revisao {
            self.cenario_visto = self.entidades.revisao;
            let so_cenario = |e: &&Arc<EntidadeQuadro>| {
                matches!(e.def.as_deref().map(|d| &d.kind),
                    Some(EntityKind::Gerador { tipo, .. }) if build::so_cenario(tipo))
            };
            let ids = || {
                self.entidades
                    .lista
                    .iter()
                    .filter(so_cenario)
                    .map(|e| &e.id)
            };
            if !ids().eq(self.cenario.dado.iter()) {
                self.cenario = Versao {
                    revisao: nova_revisao(),
                    dado: Arc::new(ids().cloned().collect()),
                };
            }
        }
        let cenario = self.cenario.dado.clone();
        let de_cenario = || cenario.iter().map(|id| (id.clone(), ForaDoSim::Cenario));
        let Some(l) = w.lod_extension() else {
            self.fora_sig = None;
            if self.fora_cenario != Some(self.cenario.revisao) {
                self.fora_cenario = Some(self.cenario.revisao);
                self.fora = Versao {
                    revisao: nova_revisao(),
                    dado: Arc::new(de_cenario().collect()),
                };
            }
            return;
        };
        self.fora_cenario = None;
        // a posição e o corpo das entidades decidem a região: entram pela revisão da lista
        // e as que estão entrando em fatias, pela fila
        let mut sig = l.fora_signature();
        // das entidades, só o que muda a resposta: outra propriedade não faz recontar o que está guardado
        let mut soma = |v: u64| sig = (sig ^ v).wrapping_mul(0x0100_0000_01b3);
        for (id, e) in &w.entities {
            id.bytes().for_each(|b| soma(u64::from(b)));
            soma(u64::from(e.corpo.0) << 1 | u64::from(e.particulas.is_empty()));
            if e.corpo.is_some() && e.particulas.is_empty() {
                let c = l
                    .grid()
                    .map(|g| g.coord_of(e.transform.translation))
                    .unwrap_or_default();
                soma((c.x as u32 as u64) << 32 | u64::from(c.z as u32));
                soma(u64::from(c.y as u32));
                soma(w.pieces_revision(id).unwrap_or(0));
            }
        }
        soma(self.cenario.revisao);
        for x in &w.entradas {
            for c in x.corpos() {
                sig = (sig ^ c.0 as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
        if self.fora_sig == Some(sig) {
            return;
        }
        self.fora_sig = Some(sig);
        let guardadas = l.guarded_bodies();
        let adormecidas = l.dormant_entities();
        let mut mapa: BTreeMap<String, ForaDoSim> = de_cenario().collect();
        for (id, e) in &w.entities {
            if adormecidas.contains_key(id) {
                mapa.insert(id.clone(), ForaDoSim::Adormecida);
                continue;
            }
            if !e.corpo.is_some() || !e.particulas.is_empty() {
                continue;
            }
            let entrando = w
                .entradas
                .iter()
                .find(|x| x.corpos().contains(&e.corpo))
                .map(|x| x.do_corpo(e.corpo));
            let total = entrando.as_ref().map_or_else(
                || guardadas.get(&e.corpo).copied().unwrap_or(0),
                |p| p.len() as u32,
            );
            let em_disco = l
                .grid()
                .is_some_and(|g| l.is_on_disk(g.coord_of(e.transform.translation)));
            if total == 0 && !em_disco {
                continue;
            }
            let pontos: usize = w
                .entity_pieces(id)
                .map_or(0, |p| p.iter().map(|x| x.repouso.len()).sum());
            let posicoes = if total > 0 {
                ((total as usize) < pontos)
                    .then(|| entrando.unwrap_or_else(|| l.guarded_positions(e.corpo)))
            } else {
                // a região foi para o disco: vale o que se sabia, senão a peça destruída reapareceria
                match self.fora.dado.get(id) {
                    Some(ForaDoSim::Guardada { posicoes, .. }) => posicoes.clone(),
                    _ => None,
                }
            };
            mapa.insert(
                id.clone(),
                ForaDoSim::Guardada {
                    total,
                    em_disco,
                    posicoes,
                },
            );
        }
        if self.fora.revisao == 0 || *self.fora.dado != mapa {
            self.fora = Versao {
                revisao: nova_revisao(),
                dado: Arc::new(mapa),
            };
        }
    }

    fn preencher<G: SceneGame>(&self, w: &World<G>, q: &mut QuadroMundo) {
        let sim = &w.sim;
        q.passo = sim.step_index;
        q.tempo_s = sim.time;
        q.dt = sim.config.dt;
        q.subpassos = sim.config.substeps;
        q.dim = sim.config.dim;
        q.plano_z = sim.config.plane_z;
        q.limites = sim.config.bounds;
        q.velocidade_max = sim.config.max_velocity;
        q.relogio.clone_from(&w.clock);
        q.latitude = w.scene.ambiente.latitude;
        q.horizonte = w.scene.ambiente.horizonte;
        q.beira_do_ceu = w.scene.ambiente.beira_do_ceu;
        q.grama_da_cena.clone_from(&w.scene.ambiente.grama);
        q.clima.copiar(&w.climate);
        q.cameras.ativa.clone_from(&w.cameras.ativa);
        q.cameras.transicao = w.cameras.transicao;
        q.cameras.desde_s = w.cameras.desde_s;
        q.cameras.lista = self.cameras.clone();
        q.materiais = self.materiais.clone();
        q.terreno = self.terreno.clone();
        q.chao = self.chao;
        q.matas = self.matas.clone();
        q.memoria = (w.extension::<MemoriaExtension>())
            .map_or_else(Default::default, |m| m.memoria().clone());
        q.entidades = self.entidades.clone();
        q.fora = self.fora.clone();
        q.grupos = self.grupos.clone();
        q.rotacoes.clone_from(&sim.shape_rotations);
        if sim.particles.len() < LISTA_LONGA {
            q.particulas.copiar(&sim.particles);
            q.reduzidas.clear();
            q.reduzidas.extend(self.reduzidas.values().cloned());
            q.rios.clone_from(&self.rios);
            self.preencher_estados(w, q);
            self.preencher_instancias(w, q);
        } else {
            let mut particulas = std::mem::take(&mut q.particulas);
            rayon::in_place_scope(|s| {
                s.spawn(|_| particulas.copiar(&sim.particles));
                q.reduzidas.clear();
                q.reduzidas.extend(self.reduzidas.values().cloned());
                q.rios.clone_from(&self.rios);
                self.preencher_estados(w, q);
                self.preencher_instancias(w, q);
            });
            q.particulas = particulas;
        }
        q.particulas.chamas.clone_from(&self.queima.potencias);
        q.posicoes_gpu = (w.passo_fisica == Some(sim.step_index)
            && sim.particles.pos == w.pos_fisica)
            .then(|| sim.posicoes_gpu(sim.step_index))
            .flatten()
            .filter(|p| p.quantidade as usize == sim.particles.len())
            .map(|p| Versao {
                revisao: nova_revisao(),
                dado: Arc::new(p),
            });
        q.sons.clear();
        q.sons.extend(sim.events.iter().cloned());
        q.eventos.clear();
        q.eventos.extend(
            w.events
                .iter()
                .filter(|e| {
                    e.tipo.starts_with("audio.")
                        || e.tipo.starts_with("music.")
                        || matches!(e.tipo.as_str(), "dialog.line" | "body.step")
                })
                .cloned(),
        );
        let o = self.vitrine.depuracao();
        q.restricoes.clear();
        if o.restricoes {
            let p = &sim.particles;
            q.restricoes.extend(
                sim.constraints
                    .distance
                    .iter()
                    .filter(|c| !c.broken && p.is_alive(c.a) && p.is_alive(c.b))
                    .map(|c| {
                        let l = p.pos[c.a as usize].distance(p.pos[c.b as usize]);
                        RestricaoQuadro {
                            a: c.a,
                            b: c.b,
                            deformacao: (l - c.rest).abs() / c.rest.max(1e-6),
                        }
                    }),
            );
        }
        q.regioes.clear();
        if o.regioes {
            q.regioes.extend(w.lod_regions());
        }
    }

    fn atualizar_reduzidas<G: SceneGame>(&mut self, w: &World<G>) {
        let mut velhas = std::mem::take(&mut self.reduzidas);
        let Some((l, g)) = w.lod_extension().and_then(|l| Some((l, l.grid()?))) else {
            return;
        };
        let agora = w.sim.step_index;
        for (c, r) in l.reduced_regions().chain(l.regioes_voltando()) {
            let s = &r.sim;
            let chave = (s.step_index, s.particles.alive_count());
            let velha = velhas.remove(&c);
            // andou desde o último quadro, uma vez só: dá para ir de um estado ao outro
            let seguida =
                (velha.as_ref()).is_some_and(|v| v.chave.0 + 1 == s.step_index && v.andou <= agora);
            let mut d = match velha {
                Some(v) if v.chave == chave && v.andou <= agora => v,
                v => {
                    let mut p = ParticulasQuadro::default();
                    p.copiar(&s.particles);
                    let mut queima = v.as_ref().map(|v| v.queima.clone()).unwrap_or_default();
                    queima.medir(s, &w.materiais);
                    p.chamas.clone_from(&queima.potencias);
                    RegiaoReduzida {
                        centro: g.bounds(c).center(),
                        particulas: Arc::new(p),
                        antes: v.filter(|_| seguida).map(|v| v.particulas),
                        ha: 0,
                        cada: r.every,
                        dt: s.config.dt,
                        queima,
                        chave,
                        andou: agora.saturating_sub(u64::from(r.counter)),
                    }
                }
            };
            d.ha = u32::try_from(agora - d.andou).unwrap_or(u32::MAX);
            self.reduzidas.insert(c, d);
        }
    }

    fn preencher_estados<G: SceneGame>(&self, w: &World<G>, q: &mut QuadroMundo) {
        q.estados.clear();
        q.indices.clear();
        let p = &w.sim.particles;
        let repouso = w.extension::<RepousoExtension>();
        for (x, e) in self.entidades.lista.iter().zip(w.entities.values()) {
            let inicio = q.indices.len() as u32;
            let (mut pos, mut vel) = (Vec3::ZERO, Vec3::ZERO);
            let mut dormindo = true;
            for &i in &e.particulas {
                if p.is_alive(i) {
                    q.indices.push(i);
                    dormindo &= w.sim.dormindo(i);
                    pos += p.pos[i as usize];
                    vel += p.vel[i as usize];
                }
            }
            let n = q.indices.len() as u32 - inicio;
            let k = 1.0 / n.max(1) as f32;
            let articulado = x.articulado.is_some();
            q.estados.push(EstadoEntidade {
                pose: if articulado {
                    w.live_pose(&e.id).unwrap_or(e.transform)
                } else {
                    e.transform
                },
                posicao: if n > 0 {
                    pos * k
                } else {
                    e.transform.translation
                },
                velocidade: vel * k,
                vivo: e.vivo,
                dormindo: dormindo && n > 0,
                particulas: Faixa { inicio, n },
                olhos: if articulado {
                    w.head_eye_pose(&e.id)
                } else {
                    None
                },
                balanco: repouso
                    .and_then(|r| r.balanco(&e.id, w.sim.time))
                    .or_else(|| {
                        // longe, fora do `Sim`: só o desenho existe
                        (n == 0 && x.def.as_deref().is_some_and(repouso::balanca))
                            .then(|| repouso::balanco_longe(&w.sim, e.transform.translation))
                    })
                    .unwrap_or_default(),
            });
        }
    }

    fn preencher_instancias<G: SceneGame>(&self, w: &World<G>, q: &mut QuadroMundo) {
        q.modelos.clear();
        q.sprites.clear();
        q.emissores.clear();
        q.luzes.clear();
        q.matrizes.clear();
        q.pesos.clear();
        for (i, (x, e)) in self
            .entidades
            .lista
            .iter()
            .zip(w.entities.values())
            .enumerate()
        {
            let entidade = i as u32;
            let pose = e.transform;
            let liga = |k: &str, padrao: bool| match e.props.get(k) {
                Some(Value::Bool(b)) => *b,
                _ => padrao,
            };
            // quem morre fica no chão até as regras o tirarem do mundo; o resto some ao ser destruído
            let corpo = x.modelo.as_ref().is_some_and(|m| m.personagem.is_some());
            let visivel = || (e.vivo || corpo) && liga("visivel", true);
            if let Some(def) = &x.modelo {
                q.modelos.push(InstanciaModelo {
                    entidade,
                    def: def.clone(),
                    modelo: None,
                    pose,
                    cor: cor_viva(&e.props).or(def.cor).unwrap_or([1.0; 4]),
                    pele: Faixa::default(),
                    nos: Faixa::default(),
                    pesos: Faixa::default(),
                    superficie: None,
                    visivel: visivel(),
                    na_mao: None,
                });
            }
            if let Some(def) = &x.sprite {
                q.sprites.push(InstanciaSprite {
                    entidade,
                    def: def.clone(),
                    pose,
                    quadro: 0,
                    espelhado: false,
                    cor: cor_viva(&e.props).unwrap_or(def.cor),
                    visivel: visivel(),
                });
            }
            if let Some(def) = &x.emissor {
                q.emissores.push(InstanciaEmissor {
                    entidade,
                    def: def.clone(),
                    pose,
                    ativo: e.vivo && liga("emitindo", !def.desligado),
                    desde_s: numero(&e.props, "emite_desde").unwrap_or(0.0),
                    disparos: numero(&e.props, "disparos").unwrap_or(0.0).max(0.0) as u32,
                });
            }
            if let Some(def) = &x.luz {
                q.luzes.push(InstanciaLuz {
                    entidade,
                    def: def.clone(),
                    pose,
                    interno_deg: None,
                    intensidade: numero(&e.props, "intensidade")
                        .map_or(def.intensidade, |v| v as f32),
                    ligada: e.vivo && liga("ligada", true),
                });
            }
        }
    }
}

fn numero(props: &ValueMap, chave: &str) -> Option<f64> {
    props
        .get(chave)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
}

fn cor_viva(props: &ValueMap) -> Option<[f32; 4]> {
    let Value::List(v) = props.get("cor")? else {
        return None;
    };
    let mut c = [1.0; 4];
    if v.len() < 3 {
        return None;
    }
    for (d, x) in c.iter_mut().zip(v) {
        *d = x.as_f64()? as f32;
    }
    Some(c)
}

/// Definição igual, fora a transformação (que muda a cada passo de quem se move).
fn mesma_def(a: &SceneEntity, b: &SceneEntity) -> bool {
    a.nome == b.nome && a.tags == b.tags && a.kind == b.kind
}

fn articulado<'a, G: SceneGame>(
    w: &'a World<G>,
    e: &LiveEntity,
) -> Option<&'a crate::ext::corpos::BodyRuntime> {
    if e.tipo != "corpo" {
        return None;
    }
    w.bodies_extension()?
        .body(&e.id)
        .filter(|r| r.ativo && !r.instancia.bones.is_empty())
}

fn mesma_entidade<G: SceneGame>(
    v: &EntidadeQuadro,
    e: &LiveEntity,
    w: &World<G>,
    conferir_def: bool,
) -> bool {
    v.corpo == e.corpo
        && v.tags == e.tags
        && v.filhos == e.filhos
        && v.props == e.props
        && (!conferir_def
            || v.nome == e.nome
                && v.tipo == e.tipo
                && v.grupo == e.grupo
                && match (&v.def, w.defs.get(&e.id)) {
                    (Some(a), Some(b)) => mesma_def(a, b),
                    (None, None) => true,
                    _ => false,
                })
        && (!conferir_def && v.pecas.is_none()
            || v.pecas.as_ref().map(|p| p.revisao) == w.pieces_revision(&e.id))
        && match (&v.articulado, articulado(w, e)) {
            (Some(a), Some(r)) => {
                a.instancia.id == r.instancia.id && a.instancia.particles == r.instancia.particles
            }
            (None, None) => true,
            _ => false,
        }
}

fn montar_entidade<G: SceneGame>(
    e: &LiveEntity,
    w: &World<G>,
    antes: Option<&EntidadeQuadro>,
    revisao: u64,
) -> EntidadeQuadro {
    let def = w
        .defs
        .get(&e.id)
        .map(|d| match antes.and_then(|a| a.def.as_ref()) {
            Some(a) if mesma_def(a, d) => a.clone(),
            _ => Arc::new(d.clone()),
        });
    let pecas = w
        .pieces_revision(&e.id)
        .map(|r| match antes.and_then(|a| a.pecas.as_ref()) {
            Some(p) if p.revisao == r => p.clone(),
            _ => Arc::new(PecasQuadro {
                revisao: r,
                pecas: w.entity_pieces(&e.id).unwrap_or_default().to_vec(),
            }),
        });
    let articulado = articulado(w, e).map(|r| match antes.and_then(|a| a.articulado.as_ref()) {
        Some(a)
            if a.instancia.id == r.instancia.id
                && a.instancia.particles == r.instancia.particles =>
        {
            a.clone()
        }
        _ => Arc::new(CorpoQuadro {
            instancia: r.instancia.clone(),
            def: r.def.clone(),
            aparencia: (r.def_valor.as_map())
                .and_then(|m| m.get("aparencia"))
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
    });
    let (mut modelo, mut sprite, mut emissor, mut luz) = (None, None, None, None);
    match def.as_ref().map(|d| &d.kind) {
        Some(EntityKind::Modelo(m)) => modelo = Some(Arc::new((**m).clone())),
        Some(EntityKind::Sprite(s)) => sprite = Some(Arc::new((**s).clone())),
        Some(EntityKind::Emissor(x)) => emissor = Some(Arc::new((**x).clone())),
        Some(EntityKind::Luz(l)) => luz = Some(Arc::new(l.clone())),
        Some(EntityKind::Marcador { props, .. }) => {
            if let Some(v) = props.get("visual").and_then(Value::as_str)
                && !v.is_empty()
            {
                if v.to_ascii_lowercase().ends_with(".png") {
                    sprite = Some(Arc::new(SpriteDef {
                        imagem: v.to_string(),
                        voltado: w.sim.config.dim == Dim::D3,
                        ..SpriteDef::default()
                    }));
                } else {
                    modelo = Some(Arc::new(ModeloDef {
                        caminho: v.to_string(),
                        ..ModeloDef::default()
                    }));
                }
            }
        }
        _ => {}
    }
    EntidadeQuadro {
        id: e.id.clone(),
        revisao,
        nome: e.nome.clone(),
        tipo: e.tipo.clone(),
        tags: e.tags.clone(),
        grupo: e.grupo.clone(),
        filhos: e.filhos.clone(),
        corpo: e.corpo,
        props: e.props.clone(),
        def,
        pecas,
        articulado,
        modelo,
        sprite,
        emissor,
        luz,
    }
}

#[cfg(test)]
mod testes_reduzida {
    use super::*;

    fn estado(x: f32, v: f32) -> Arc<ParticulasQuadro> {
        Arc::new(ParticulasQuadro {
            pos: vec![Vec3::X * x],
            vel: vec![Vec3::X * v],
            raio: vec![0.1],
            corpo: vec![BodyId::default()],
            sinais: vec![ParticleFlags::NONE],
            ..ParticulasQuadro::default()
        })
    }

    /// Uma região que anda a cada 4 passos aparece andando por igual em todos os quadros; a que parou, parada.
    #[test]
    fn a_regiao_que_anda_a_cada_quatro_passos_aparece_em_movimento_continuo() {
        let mut antes = f32::NAN;
        for passo in 4..40u32 {
            let (n, ha) = ((passo / 4) as f32, passo % 4);
            let r = RegiaoReduzida {
                particulas: estado(n * 0.08, 1.2),
                antes: Some(estado((n - 1.0) * 0.08, 1.2)),
                ha,
                cada: 4,
                dt: 4.0 / 60.0,
                ..RegiaoReduzida::default()
            };
            for alpha in [0.0, 0.25, 0.5, 0.75] {
                let x = r.posicao(0, alpha).x;
                assert!(
                    antes.is_nan() || (x - antes - 0.005).abs() < 1e-5,
                    "{passo} {alpha}: {antes} -> {x}"
                );
                antes = x;
            }
            let parada = RegiaoReduzida { ha: ha + 4, ..r };
            assert_eq!(parada.posicao(0, 0.5).x, n * 0.08);
        }
    }
}
