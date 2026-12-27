//! `nav`: navegação para NPCs, companheiros e agentes de IA — campos por região calculados do
//! terreno e dos materiais, caminhos em 2D e 3D com a mesma API, atualização dinâmica e rotas
//! entre regiões no nível agregado.
//!
//! # Modelo
//!
//! O espaço é dividido nas regiões de um [`sim_lod::RegionGrid`] (3D: colunas em X e Z; 2D:
//! faixas em X). Cada região carregada tem um tile de colunas verticais de lado
//! [`NavWorld::celula`]; cada coluna tem zero ou mais [`NavCell`] — um por piso (chão, laje,
//! plataforma) — com a altura do piso, o vão livre acima, a profundidade e o tipo de líquido, o
//! material da superfície, o calor (sólidos, líquidos e gás), a inclinação e a marca de fogo. É
//! uma grade 2,5D em camadas: passa-se por baixo de pontes e anda-se em plataformas.
//!
//! As células vêm de:
//!
//! - colisores estáticos do `Sim` (heightfield, plano, caixa, esfera, cápsula) → intervalos
//!   sólidos por coluna;
//! - partículas: sólidos fixos, cinemáticos, granulares ou pesados viram chão elevado ou
//!   obstáculo; líquidos dão profundidade (água rasa encarece, funda bloqueia quem não nada,
//!   lama atrasa); partículas em chamas, brasa e temperatura alta marcam fogo e calor; gás
//!   quente marca a célula.
//!
//! O custo depende do perfil ([`AgentProfile`]: raio, altura, degrau, inclinação máxima, nado,
//! tolerância ao calor, pulo) e da tabela de custos por material ([`TabelaCustos`], por nome e
//! por classe). Um mesmo campo serve a todos os perfis.
//!
//! # Uso
//!
//! - [`NavWorld::build_regions`] / [`NavWorld::build_area`] constroem tiles do `Sim`;
//!   [`NavWorld::sincronizar_lod`] acompanha as regiões ativas do `sim-lod`.
//! - [`NavWorld::find_path`] devolve um [`Path`] (pontos, movimentos, custo, comprimento): A* com
//!   heurística octil admissível e desempate determinístico, suavizado por linha de visada em
//!   3D; em 2D anda sobre os segmentos com ligações de pulo e queda pelo perfil.
//! - [`FlowField`]: custo e direção até um alvo para muitos NPCs.
//! - [`NavWorld::mark_dirty`] + [`NavWorld::rebuild_dirty`] refazem só a área afetada;
//!   [`NavWorld::update_from_sim`] detecta mudanças sozinho (colisores e partículas) com
//!   [`Orcamento`].
//! - Nível agregado: [`GrafoRegioes`] com custo do `RegionSummary` (água, fogo, relevo,
//!   materiais); [`NavWorld::find_path`] passa a ser hierárquico quando o destino está numa
//!   região sem células, refinando até a borda da última região ativa.
//!
//! Determinismo: só `BTreeMap`/`Vec`, fila de prioridade com desempate total por (f, h, nó), sem
//! relógio na lógica (o relógio só mede e, se pedido, limita a varredura por tempo).

#![warn(missing_docs)]

pub mod cell;
mod column;
pub mod config;
pub mod costs;
pub mod error;
pub mod flow;
mod folga;
mod graph;
mod memoria;
pub mod path;
pub mod profile;
pub mod regions;
mod tile;
mod update;
pub mod world;

pub use cell::{CellFlags, NavCell};
pub use config::{NavConfig, Orcamento};
pub use costs::{CUSTOS_FORMAT_VERSION, CustoMaterial, CustosResolvidos, TabelaCustos};
pub use error::NavError;
pub use flow::FlowField;
pub use graph::Movimento;
pub use path::Path;
pub use profile::AgentProfile;
pub use regions::{FonteResumo, GrafoRegioes, ResumoNavRegiao, RotaRegioes};
pub use world::{AguaDefinida, NavWorld, RelatorioNav};
