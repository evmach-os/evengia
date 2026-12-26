//! O que a interface do jogo lê: um retrato do estado por quadro e o [`UiData`] em cima dele.

use super::telas::{Telas, Vitrines};
use api::QuadroJogo;
use game::runtime::StatusObjetivo;
use game::{ActionMap, DialogView, GameRules, InteractionView, ObjectiveStatus, Outcome};
use render::QualityPreset;
use std::collections::BTreeMap;
use std::sync::Arc;
use ui::{CanalVolume, Dialogo, Interacao, ItemInventario, Objetivo, UiData, Value};
use ui::{
    CombateUi, ConstrucaoUi, CorridaUi, LojaUi, MinimapaUi, NecessidadeUi, ReceitaUi, ResultadoUi,
};
use world::ValueMap;
use world::camera::CameraMode;
use world::quadro::QuadroMundo;

/// Retrato do jogo.
#[derive(Clone, Debug, Default)]
pub struct EstadoJogo {
    /// Variáveis.
    pub vars: Arc<ValueMap>,
    /// Objetivos.
    pub objetivos: Vec<ObjectiveStatus>,
    /// Entidade do jogador.
    pub jogador: Option<String>,
    /// O jogador tem corpo articulado (anda pela marcha simulada).
    pub com_corpo: bool,
    /// Inventários.
    pub inventarios: BTreeMap<String, Vec<ItemInventario>>,
    /// Interação ao alcance.
    pub interacao: Option<InteractionView>,
    /// Diálogo.
    pub dialogo: Option<DialogView>,
    /// Nome de quem fala no diálogo.
    pub falante: String,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Já passou por um checkpoint.
    pub checkpoint: bool,
    /// Música pedida.
    pub musica: String,
    /// Cena 2D.
    pub dim_2d: bool,
    /// Resultado.
    pub resultado: Outcome,
    /// Combate, corrida, minimapa e o resto das telas.
    pub telas: Telas,
    /// Modo da câmera ativa.
    pub camera: Option<CameraMode>,
}

impl EstadoJogo {
    /// Do último quadro publicado. `regras` são as da cena.
    pub fn ler(q: &QuadroMundo, regras: &GameRules) -> Self {
        let Some(j) = QuadroJogo::de(q) else {
            return Self::default();
        };
        let item = |p: &game::Pilha| {
            let def = regras.itens.iter().find(|i| i.id == p.item);
            ItemInventario {
                nome: def
                    .map(|d| d.nome.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| p.item.clone()),
                descricao: def.map(|d| d.descricao.clone()).unwrap_or_default(),
                icone: String::new(),
                quantidade: p.quantidade,
                id: p.item.clone(),
            }
        };
        let ativa = q.cameras.ativa.as_deref().and_then(|c| q.camera(c));
        Self {
            vars: j.vars.clone(),
            objetivos: j.objetivos.clone(),
            jogador: j.jogador.clone(),
            com_corpo: j.jogador_com_corpo,
            inventarios: j
                .inventarios
                .iter()
                .map(|(id, v)| {
                    let itens = v.iter().filter(|p| p.quantidade > 0).map(item).collect();
                    (id.clone(), itens)
                })
                .collect(),
            interacao: api::acoes::melhor_interacao(&j.interacoes).cloned(),
            falante: j
                .dialogo
                .as_ref()
                .map(|d| {
                    q.entidades
                        .get(&d.falante)
                        .map(|e| e.nome.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| d.falante.clone())
                })
                .unwrap_or_default(),
            dialogo: j.dialogo.clone(),
            tempo_s: q.tempo_s,
            checkpoint: j.ultimo_checkpoint.is_some(),
            musica: j.musica.clone(),
            dim_2d: q.dim == sim_core::Dim::D2,
            resultado: j.resultado.clone(),
            telas: Telas::ler(q, j, regras),
            camera: ativa.map(|c| c.mode.clone()),
        }
    }
}

/// Canal de som de um canal da interface.
pub fn canal(c: CanalVolume) -> audio::Canal {
    match c {
        CanalVolume::Musica => audio::Canal::Musica,
        CanalVolume::Efeitos => audio::Canal::Efeitos,
        CanalVolume::Vozes => audio::Canal::Vozes,
        CanalVolume::Interface => audio::Canal::Interface,
    }
}

/// Dados da interface num quadro.
pub struct DadosUi<'a> {
    /// Estado do jogo.
    pub jogo: &'a EstadoJogo,
    /// Controles.
    pub mapa: &'a ActionMap,
    /// Preferências e variáveis que o jogo não define.
    pub extras: &'a BTreeMap<String, Value>,
    /// Receitas e loja.
    pub vitrines: &'a Vitrines,
    /// Som.
    pub som: &'a super::som::Som,
    /// Qualidade do viewport.
    pub qualidade: QualityPreset,
    /// Tamanho do viewport, px.
    pub tamanho: (u32, u32),
}

impl UiData for DadosUi<'_> {
    fn variavel(&self, nome: &str) -> Option<Value> {
        self.jogo
            .vars
            .get(nome)
            .or_else(|| self.extras.get(nome))
            .cloned()
    }

    fn objetivo_atual(&self) -> Option<Objetivo> {
        let mut ativos: Vec<_> = self
            .jogo
            .objetivos
            .iter()
            .filter(|o| !o.oculto && o.status == StatusObjetivo::Active)
            .collect();
        ativos.sort_by_key(|o| o.opcional);
        ativos.first().map(|o| objetivo(o))
    }

    fn objetivos(&self) -> Vec<Objetivo> {
        self.jogo
            .objetivos
            .iter()
            .filter(|o| !o.oculto)
            .map(objetivo)
            .collect()
    }

    fn inventario(&self, entidade: &str) -> Vec<ItemInventario> {
        let n = entidade.trim().trim_start_matches(['@', '/']);
        let id = match n {
            "jogador" | "player" | "" => self.jogo.jogador.as_deref().unwrap_or(n),
            outro => outro,
        };
        self.jogo.inventarios.get(id).cloned().unwrap_or_default()
    }

    fn interacao(&self) -> Option<Interacao> {
        if self.jogo.dialogo.is_some() {
            return None;
        }
        self.jogo.interacao.as_ref().map(|i| Interacao {
            texto: if i.rotulo.is_empty() {
                i.id.clone()
            } else {
                i.rotulo.clone()
            },
            acao: "interagir".into(),
        })
    }

    fn dialogo(&self) -> Option<Dialogo> {
        self.jogo.dialogo.as_ref().map(|d| Dialogo {
            falante: self.jogo.falante.clone(),
            texto: d.texto.clone(),
            opcoes: d.opcoes.iter().map(|o| o.texto.clone()).collect(),
            retrato: String::new(),
        })
    }

    fn volume(&self, c: CanalVolume) -> f32 {
        self.som.volume(canal(c))
    }

    fn binding(&self, acao: &str, indice: u32) -> Option<String> {
        self.mapa
            .bindings(acao)
            .get(indice as usize)
            .map(|b| b.descricao())
            .filter(|t| !t.is_empty())
    }

    fn resolucao(&self) -> (u32, u32) {
        self.tamanho
    }

    fn qualidade(&self) -> String {
        self.qualidade.nome().to_string()
    }

    fn qualidades(&self) -> Vec<String> {
        QualityPreset::ALL
            .iter()
            .map(|q| q.nome().to_string())
            .collect()
    }

    fn combate(&self) -> Option<CombateUi> {
        self.jogo.telas.combate.clone()
    }

    fn necessidades(&self) -> Vec<NecessidadeUi> {
        self.jogo.telas.necessidades.clone()
    }

    fn corrida(&self) -> Option<CorridaUi> {
        self.jogo.telas.corrida.clone()
    }

    fn minimapa(&self) -> Option<MinimapaUi> {
        self.jogo.telas.minimapa.clone()
    }

    fn construcoes(&self) -> Vec<ConstrucaoUi> {
        self.jogo.telas.construcoes.clone()
    }

    fn receitas(&self) -> Vec<ReceitaUi> {
        self.vitrines.receitas()
    }

    fn loja(&self) -> Option<LojaUi> {
        self.vitrines.loja()
    }

    fn resultado(&self) -> Option<ResultadoUi> {
        let (venceu, fim) = match &self.jogo.resultado {
            Outcome::Jogando => return None,
            Outcome::Venceu(f) => (true, f),
            Outcome::Perdeu(f) => (false, f),
        };
        let mortes = self.jogo.vars.get("mortes").and_then(Value::as_i64);
        Some(ResultadoUi {
            venceu,
            motivo: fim.motivo.clone(),
            tempo_s: fim.tempo_s,
            mortes: mortes.and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            // dentro do editor não se passa de fase
            tem_proxima: false,
        })
    }
}

fn objetivo(o: &ObjectiveStatus) -> Objetivo {
    Objetivo {
        id: o.id.clone(),
        titulo: o.titulo.clone(),
        descricao: o.descricao.clone(),
        concluido: o.status == StatusObjetivo::Done,
        progresso: None,
    }
}
