//! Extensões padrão do mundo: o [`World`](crate::World) as instala sozinho, nesta ordem e antes
//! das extensões do usuário, e cada uma pode ser desligada em [`DefaultExtensions`]
//! (`WorldOptions::padrao`).
//!
//! - [`materiais`] (`"materiais"`): biblioteca de materiais do crate `materials` (padrão
//!   embutida + `assets/materials` + `<projeto>/materiais`), transições de estado a cada passo
//!   (gelo ↔ água, terra → lama, combustão com fumaça), recarga a quente e diagnósticos.
//! - [`assets`] (`"assets"`): geradores (`generators`), importadores (`import`) com o banco de
//!   assets do projeto, marcadores vindos dos arquivos e observador de arquivos que reconstrói
//!   as entidades que usam um asset alterado.
//! - [`corpos`] (`"corpos"`): corpos articulados (`bodies`), controladores por entidade,
//!   músculos, ações do jogador e da IA, sensores, rosto e fala.
//! - [`rigidos`] (`"rigidos"`): corpos rígidos, personagens, veículos e animação das entidades
//!   com malha ou sprite.
//! - [`lod`] (`"lod"`): níveis de detalhe (`sim-lod`): regiões ativas, reduzidas e agregadas
//!   pelos focos (câmera ativa, jogador), população, streaming em disco e eras.
//! - [`passagens`] (`"passagens"`, junto do `lod`): a ponte que dorme longe do jogador continua servindo de chão.
//! - [`memoria`] (`"memoria"`): o que aconteceu com cada pedaço de chão (deitado, pisado), por camadas que se apagam.
//!
//! Todo estado que muda a simulação vai no snapshot (`save_state`/`load_state`) e no hash do
//! mundo; o que é só de execução (observadores de arquivo, caches) é refeito ao abrir.

pub mod assets;
pub mod corpos;
pub mod lod;
pub mod mata;
pub mod materiais;
pub mod memoria;
pub mod passagens;
pub mod repouso;
pub mod rigidos;
pub mod rio;

use crate::scene::SceneGame;
use crate::world::WorldExtension;
use materials::MaterialLibrary;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Quais extensões padrão o mundo instala.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DefaultExtensions {
    /// Materiais e transições (`"materiais"`).
    pub materiais: bool,
    /// Geradores, importadores e marcadores (`"assets"`).
    pub assets: bool,
    /// Corpos articulados (`"corpos"`).
    pub corpos: bool,
    /// Corpos rígidos, personagens, veículos e animação (`"rigidos"`).
    pub rigidos: bool,
    /// Níveis de detalhe e eras (`"lod"`).
    pub lod: bool,
    /// Plantas e estruturas intocadas fora do solver (`"repouso"`).
    pub repouso: bool,
    /// Matas por área (`"mata"`).
    pub mata: bool,
    /// Rios com água simulada perto de quem passa (`"rio"`).
    pub rio: bool,
    /// O que o chão lembra de quem passou (`"memoria"`).
    pub memoria: bool,
}

impl Default for DefaultExtensions {
    fn default() -> Self {
        Self::all()
    }
}

impl DefaultExtensions {
    /// Todas ligadas (padrão).
    pub fn all() -> Self {
        Self {
            materiais: true,
            assets: true,
            corpos: true,
            rigidos: true,
            lod: true,
            repouso: true,
            mata: true,
            rio: true,
            memoria: true,
        }
    }

    /// Nenhuma: o mundo só usa os construtores embutidos (sem transições, sem cache de
    /// assets, sem corpos, sem níveis de detalhe).
    pub fn none() -> Self {
        Self {
            materiais: false,
            assets: false,
            corpos: false,
            rigidos: false,
            lod: false,
            repouso: false,
            mata: false,
            rio: false,
            memoria: false,
        }
    }
}

/// Cria as extensões padrão pedidas, na ordem de instalação.
pub(crate) fn default_extensions<G: SceneGame>(
    quais: &DefaultExtensions,
    biblioteca: MaterialLibrary,
    raiz: Option<&Path>,
    lod: &lod::LodConfig,
    recarga: bool,
) -> Vec<Box<dyn WorldExtension<G>>> {
    let mut v: Vec<Box<dyn WorldExtension<G>>> = Vec::new();
    if quais.materiais {
        v.push(Box::new(materiais::MaterialsExtension::new(
            biblioteca, raiz, recarga,
        )));
    }
    if quais.assets {
        v.push(Box::new(assets::AssetsExtension::new(raiz, recarga)));
    }
    if quais.corpos {
        v.push(Box::new(corpos::BodiesExtension::new()));
    }
    if quais.rigidos {
        v.push(Box::new(rigidos::RigidosExtension::new()));
    }
    // antes dos níveis de detalhe: numa era, a água do rio some antes de tudo virar agregado
    if quais.rio {
        v.push(Box::new(rio::RioExtension::new()));
    }
    if quais.lod {
        v.push(Box::new(lod::LodExtension::new(lod.clone(), raiz)));
        // depois do `lod`, que diz quem dorme
        v.push(Box::new(passagens::PassagensExtension::new()));
    }
    if quais.repouso {
        v.push(Box::new(repouso::RepousoExtension::new()));
    }
    if quais.mata {
        v.push(Box::new(mata::MataExtension::new()));
    }
    // depois dos corpos rígidos, que dizem quem encosta no chão
    if quais.memoria {
        v.push(Box::new(memoria::MemoriaExtension::new()));
    }
    v
}

/// Hash de 64 bits (blake3) de bytes.
pub(crate) fn hash_bytes(b: &[u8]) -> u64 {
    let h = blake3::hash(b);
    let b = h.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}
