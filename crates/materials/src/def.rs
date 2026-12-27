//! Definição de material como aparece no arquivo RON.

use serde::{Deserialize, Serialize};
use sim_core::{MaterialParams, Phase};

/// Aparência por material físico (usada pelo `render`; muda com o estado).
///
/// As cores são **sRGB** (0..1, como num seletor de cor ou no Blender com "sRGB"): o `render`
/// converte para linear antes de iluminar (`ExtractOptions::material_colors_srgb`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisualDef {
    /// Cor base (sRGB, 0..1; o render converte para linear).
    pub color: [f32; 3],
    /// Cor quando molhado (sRGB).
    pub wet_color: [f32; 3],
    /// Cor quando queimado (sRGB).
    pub burnt_color: [f32; 3],
    /// Cor quando congelado (sRGB).
    pub frozen_color: [f32; 3],
    /// Rugosidade 0..1.
    pub roughness: f32,
    /// Emissão (brasas, lava).
    pub emissive: f32,
    /// Opacidade 0..1 (água, vapor, fumaça).
    pub opacity: f32,
}

impl Default for VisualDef {
    fn default() -> Self {
        Self {
            color: [0.5, 0.5, 0.5],
            wet_color: [0.35, 0.35, 0.37],
            burnt_color: [0.08, 0.07, 0.06],
            frozen_color: [0.85, 0.9, 0.95],
            roughness: 0.8,
            emissive: 0.0,
            opacity: 1.0,
        }
    }
}

/// Como o material se deforma numa pancada (docs/CONTRATO-SUPERFICIES.md §1).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeformacaoDef {
    /// Tensão de escoamento ou de quebra, Pa. 0 = nunca marca.
    pub limite: f32,
    /// 0 = quebra (vidro), 1 = amassa (metal), entre os dois racha.
    pub ductilidade: f32,
    /// Módulo de elasticidade, Pa: numa batida, o mais mole dos dois leva mais energia.
    pub rigidez: f32,
    /// Espessura da casca, m.
    pub espessura: f32,
    /// Maior deslocamento, em fração da medida do modelo.
    pub esmagamento_max: f32,
}

impl Default for DeformacaoDef {
    fn default() -> Self {
        Self {
            limite: 0.0,
            ductilidade: 1.0,
            rigidez: 1.0e9,
            espessura: 0.001,
            esmagamento_max: 0.25,
        }
    }
}

/// Canal do que fica grudado na superfície de um modelo. A ordem é a do estado e do render.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CanalSuperficie {
    /// Lama.
    Lama,
    /// Poeira, areia, farinha.
    Poeira,
    /// Água.
    Molhado,
    /// Fuligem e cinza.
    Fuligem,
    /// Neve.
    Neve,
    /// Arranhão (não tem massa).
    Arranhao,
    /// Qualquer outra coisa, com cor: tinta, sangue, suco.
    Extra,
}

impl CanalSuperficie {
    /// Todos, na ordem.
    pub const TODOS: [Self; 7] = [
        Self::Lama,
        Self::Poeira,
        Self::Molhado,
        Self::Fuligem,
        Self::Neve,
        Self::Arranhao,
        Self::Extra,
    ];

    /// Nome nos arquivos, comandos e condições.
    pub fn nome(self) -> &'static str {
        match self {
            Self::Lama => "lama",
            Self::Poeira => "poeira",
            Self::Molhado => "molhado",
            Self::Fuligem => "fuligem",
            Self::Neve => "neve",
            Self::Arranhao => "arranhao",
            Self::Extra => "extra",
        }
    }

    /// Canal pelo nome, sem diferenciar maiúsculas nem o til.
    pub fn do_nome(n: &str) -> Option<Self> {
        let n = n.to_lowercase().replace('ã', "a");
        Self::TODOS.into_iter().find(|c| c.nome() == n)
    }

    /// Massa do canal cheio, kg/m² (arranhão: 1, só para a conta).
    pub fn cheio(self) -> f32 {
        match self {
            Self::Lama => 4.0,
            Self::Poeira => 0.2,
            Self::Molhado => 0.4,
            Self::Fuligem => 0.05,
            Self::Neve => 6.0,
            Self::Arranhao => 1.0,
            Self::Extra => 0.4,
        }
    }
}

/// O que o material deixa em quem o toca.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SujaDef {
    /// Canal.
    pub canal: CanalSuperficie,
    /// Cor (sRGB), para [`CanalSuperficie::Extra`].
    #[serde(default)]
    pub cor: [f32; 3],
    /// Quanto adere por contato, 0..1 do canal cheio.
    pub adere: f32,
}

/// Troca de sujeira e de água por contato (docs/CONTRATO-SUPERFICIES.md §2).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SuperficieDef {
    /// O que deixa em quem toca. Sempre gravado, mesmo vazio: o snapshot é binário e lê os campos por ordem.
    pub suja: Option<SujaDef>,
    /// Quanto lava quem toca, 0..1 (água 1).
    pub lava: f32,
    /// Tempo para a superfície deste material secar ao sol, s.
    pub seca_em_s: f32,
    /// Quanto segura o que o suja: 0 vidro, 1 tecido.
    pub segura: f32,
}

impl Default for SuperficieDef {
    fn default() -> Self {
        Self {
            suja: None,
            lava: 0.0,
            seca_em_s: 120.0,
            segura: 0.5,
        }
    }
}

/// Como o material arde e recebe o calor das chamas. Não vai no snapshot: vale o do projeto aberto, pelo nome.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QueimaDef {
    /// Área das folhas por kg, contando as duas faces, m²/kg (folha de verdade: 10 a 40): quem representa um tufo recebe radiação e gases quentes
    /// por ela, e não pela esfera da partícula. 0 = a esfera.
    pub area_por_kg: f32,
    /// Altura da chama em relação à padrão ([`crate::chama::ALTURA_K`]), que é baixa por ter sido calibrada
    /// com capim denso. 7,8 = a correlação de Heskestad inteira.
    pub altura_da_chama: f32,
    /// Massa de folhagem que uma partícula representa para o fogo, kg (0 = a dela). O tufo é o mesmo seja
    /// qual for o espaçamento das partículas, mas o peso delas não: sem isto a mesma árvore, com partículas
    /// menores, soltaria menos calor e o fogo não andaria.
    pub massa_do_tufo: f32,
    /// Só no desenho: o que queima escurece até o preto, com brasa na frente do fogo, em vez de ficar claro.
    pub carboniza: bool,
}

impl Default for QueimaDef {
    fn default() -> Self {
        Self {
            area_por_kg: 0.0,
            altura_da_chama: 1.0,
            massa_do_tufo: 0.0,
            carboniza: false,
        }
    }
}

/// Material completo: identidade, física e aparência.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialDef {
    /// Versão do formato.
    pub version: u32,
    /// Nome único (sem `mb:`), ex.: `carvalho`.
    pub name: String,
    /// Nome para exibir.
    pub display_name: String,
    /// Categoria de som (impacto, passos): `pedra`, `madeira`, `carne`, `agua`, `terra`...
    pub sound: String,
    /// Parâmetros físicos.
    pub physics: MaterialParams,
    /// Aparência.
    pub visual: VisualDef,
    /// Deformação.
    pub deformacao: DeformacaoDef,
    /// Sujeira e água por contato.
    pub superficie: SuperficieDef,
    /// Fogo.
    pub queima: QueimaDef,
    /// O que salta quando algo pisa ou bate.
    pub respingo: crate::respingo::RespingoDef,
}

impl Default for MaterialDef {
    fn default() -> Self {
        Self {
            version: crate::MATERIAL_FORMAT_VERSION,
            name: crate::UNKNOWN_MATERIAL.to_string(),
            display_name: "Desconhecido".to_string(),
            sound: "pedra".to_string(),
            physics: MaterialParams::default(),
            visual: VisualDef {
                color: [1.0, 0.2, 0.8],
                ..VisualDef::default()
            },
            deformacao: DeformacaoDef::default(),
            superficie: SuperficieDef::default(),
            queima: QueimaDef::default(),
            respingo: Default::default(),
        }
    }
}

impl MaterialDef {
    /// Fase padrão.
    pub fn phase(&self) -> Phase {
        self.physics.default_phase
    }
}
