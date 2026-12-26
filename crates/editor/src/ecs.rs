//! Modelo de interface do editor em `bevy_ecs` (Bevy só na casca): cada nó da hierarquia da
//! cena é uma entidade ECS com o componente [`NoCena`]; seleção e cursor são marcadores
//! ([`Selecionado`], [`SobCursor`]) aplicados por sistemas a partir dos recursos [`Selecao`] e
//! [`Cursor`]; ferramenta ativa, gizmo, pincel, estado visual e painéis são recursos. O
//! cronograma roda uma vez por quadro e entrega os destaques ([`Destaques`]) para a extração.
//!
//! O mundo da simulação não mora aqui: os nós são um espelho da cena autoral e do mundo vivo,
//! refeito quando a cena muda.

use bevy_ecs::prelude::*;
use glam::Vec3;
use render::{DebugView, QualityPreset};
use std::collections::{BTreeMap, BTreeSet};

/// Categoria de um nó na hierarquia.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Categoria {
    /// Geradores, assets, SDF, corpos e prefabs.
    Entidade,
    /// Câmeras.
    Camera,
    /// Fontes de clima.
    Fonte,
    /// Marcadores de jogo.
    Marcador,
    /// Luzes.
    Luz,
    /// Pinturas de material.
    Pintura,
}

impl Categoria {
    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            Categoria::Entidade => "Entidades",
            Categoria::Camera => "Câmeras",
            Categoria::Fonte => "Fontes e clima",
            Categoria::Marcador => "Marcadores",
            Categoria::Luz => "Luzes",
            Categoria::Pintura => "Pinturas de material",
        }
    }

    /// Todas, na ordem da hierarquia.
    pub const TODAS: [Categoria; 6] = [
        Categoria::Entidade,
        Categoria::Camera,
        Categoria::Fonte,
        Categoria::Marcador,
        Categoria::Luz,
        Categoria::Pintura,
    ];

    /// Categoria pelo nome do tipo de entidade do `world`.
    pub fn do_tipo(tipo: &str) -> Categoria {
        match tipo {
            "camera" => Categoria::Camera,
            "fonte" => Categoria::Fonte,
            "marcador" => Categoria::Marcador,
            "luz" => Categoria::Luz,
            "pintura" => Categoria::Pintura,
            _ => Categoria::Entidade,
        }
    }
}

/// Nó da hierarquia (uma entidade da cena autoral ou um filho expandido de prefab).
#[derive(Component, Clone, Debug, PartialEq)]
pub struct NoCena {
    /// Id da entidade.
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
    /// Tipo (`gerador`, `prefab`, `camera`...).
    pub tipo: String,
    /// Detalhe do tipo (tipo do gerador, caminho do asset ou do prefab, tipo de fonte).
    pub detalhe: String,
    /// Categoria.
    pub categoria: Categoria,
    /// Pai (instância de prefab ou região), se for filho expandido.
    pub pai: Option<String>,
    /// Está na cena autoral (de topo).
    pub autoral: bool,
    /// Ordem na cena.
    pub ordem: usize,
    /// Vivo no mundo.
    pub vivo: bool,
    /// Partículas no mundo vivo.
    pub particulas: usize,
    /// Posição (para ícones e foco).
    pub posicao: Vec3,
}

/// Marcador: o nó está selecionado.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct Selecionado;

/// Marcador: o nó está sob o cursor.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct SobCursor;

/// Seleção (a principal é a última).
#[derive(Resource, Clone, Debug, Default)]
pub struct Selecao {
    /// Ids selecionados, na ordem da seleção.
    pub ids: Vec<String>,
}

impl Selecao {
    /// Seleção principal.
    pub fn principal(&self) -> Option<&str> {
        self.ids.last().map(String::as_str)
    }
}

/// O que está sob o cursor do viewport.
#[derive(Resource, Clone, Debug, Default)]
pub struct Cursor {
    /// Entidade sob o cursor.
    pub entidade: Option<String>,
    /// Partícula sob o cursor.
    pub particula: Option<u32>,
    /// Ponto atingido.
    pub ponto: Option<Vec3>,
}

/// Ferramenta do viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModoFerramenta {
    /// Só selecionar.
    Selecionar,
    /// Gizmo de mover.
    Mover,
    /// Gizmo de girar.
    Girar,
    /// Gizmo de escalar.
    Escalar,
    /// Pincel de material.
    Pincel,
}

impl ModoFerramenta {
    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            ModoFerramenta::Selecionar => "Selecionar (Q)",
            ModoFerramenta::Mover => "Mover (W)",
            ModoFerramenta::Girar => "Girar (E)",
            ModoFerramenta::Escalar => "Escalar (R)",
            ModoFerramenta::Pincel => "Pincel de material (B)",
        }
    }
}

/// Ferramenta ativa e opções.
#[derive(Resource, Clone, Debug)]
pub struct Ferramenta {
    /// Modo.
    pub modo: ModoFerramenta,
    /// Eixos locais (senão globais).
    pub local: bool,
    /// Passo de encaixe ao mover, m (0 = livre).
    pub passo_mover: f32,
    /// Passo de encaixe ao girar, graus (0 = livre).
    pub passo_girar: f32,
}

impl Default for Ferramenta {
    fn default() -> Self {
        Self {
            modo: ModoFerramenta::Mover,
            local: false,
            passo_mover: 0.0,
            passo_girar: 0.0,
        }
    }
}

/// Forma do pincel de material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormaPincel {
    /// Esfera.
    Esfera,
    /// Caixa (cubo).
    Caixa,
}

/// Pincel de material.
#[derive(Resource, Clone, Debug)]
pub struct Pincel {
    /// Material.
    pub material: String,
    /// Raio, m.
    pub raio: f32,
    /// Forma.
    pub forma: FormaPincel,
    /// Só sobre este material (vazio = todas as sólidas).
    pub apenas: String,
    /// Pontos do traço em andamento.
    pub traco: Vec<Vec3>,
}

impl Default for Pincel {
    fn default() -> Self {
        Self {
            material: "areia".into(),
            raio: 1.0,
            forma: FormaPincel::Esfera,
            apenas: String::new(),
            traco: Vec::new(),
        }
    }
}

/// Estado visual do viewport.
#[derive(Resource, Clone, Debug)]
pub struct EstadoVisual {
    /// Visualização de depuração.
    pub visualizacao: DebugView,
    /// Qualidade.
    pub qualidade: QualityPreset,
    /// Ícones das entidades sem partículas (câmeras, fontes, marcadores, luzes).
    pub icones: bool,
    /// Grade no chão.
    pub grade: bool,
    /// Superfície dos líquidos.
    pub liquidos: bool,
    /// Malhas (corpos com pele, peças, árvores, rochas) ou a depuração por partículas.
    pub modo_visual: render::VisualMode,
}

impl Default for EstadoVisual {
    fn default() -> Self {
        Self {
            visualizacao: DebugView::Nenhuma,
            qualidade: QualityPreset::Media,
            icones: true,
            grade: true,
            liquidos: true,
            modo_visual: render::VisualMode::Malhas,
        }
    }
}

/// Aba de um painel lateral ou inferior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aba {
    /// Hierarquia da cena.
    Hierarquia,
    /// Ambiente e fontes.
    Ambiente,
    /// Câmeras.
    Cameras,
    /// Jogo.
    Jogo,
    /// Inspetor.
    Inspetor,
    /// Claude e MCP.
    Claude,
    /// Scripts C#.
    Scripts,
    /// Linha do tempo.
    LinhaDoTempo,
    /// Snapshots e replays.
    Replays,
    /// Histórico.
    Historico,
    /// Logs.
    Logs,
    /// Problemas (validação do projeto).
    Problemas,
    /// Teste automático de fases.
    Playtest,
    /// Construção assistida por IA.
    Construcao,
    /// Chat com a IA.
    Chat,
    /// Janela do jogo.
    JanelaJogo,
}

impl Aba {
    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            Aba::Hierarquia => "Hierarquia",
            Aba::Ambiente => "Ambiente",
            Aba::Cameras => "Câmeras",
            Aba::Jogo => "Jogo",
            Aba::Inspetor => "Inspetor",
            Aba::Claude => "Claude/MCP",
            Aba::Scripts => "Scripts",
            Aba::LinhaDoTempo => "Linha do tempo",
            Aba::Replays => "Snapshots e replays",
            Aba::Historico => "Histórico",
            Aba::Logs => "Logs",
            Aba::Problemas => "Problemas",
            Aba::Playtest => "Teste de fase",
            Aba::Construcao => "Construção por IA",
            Aba::Chat => "Chat",
            Aba::JanelaJogo => "Janela do jogo",
        }
    }

    /// Abas do painel esquerdo.
    pub const ESQUERDA: [Aba; 4] = [Aba::Hierarquia, Aba::Ambiente, Aba::Cameras, Aba::Jogo];
    /// Abas do painel direito.
    pub const DIREITA: [Aba; 5] = [
        Aba::Chat,
        Aba::Inspetor,
        Aba::Claude,
        Aba::Construcao,
        Aba::Scripts,
    ];
    /// Abas do painel de baixo.
    pub const BAIXO: [Aba; 7] = [
        Aba::LinhaDoTempo,
        Aba::Replays,
        Aba::Historico,
        Aba::Logs,
        Aba::Problemas,
        Aba::Playtest,
        Aba::JanelaJogo,
    ];
}

/// Painéis visíveis e abas escolhidas.
#[derive(Resource, Clone, Debug)]
pub struct Paineis {
    /// Painel esquerdo visível.
    pub esquerda: bool,
    /// Painel direito visível.
    pub direita: bool,
    /// Painel de baixo visível.
    pub baixo: bool,
    /// Aba do painel esquerdo.
    pub aba_esquerda: Aba,
    /// Aba do painel direito.
    pub aba_direita: Aba,
    /// Aba do painel de baixo.
    pub aba_baixo: Aba,
}

impl Default for Paineis {
    fn default() -> Self {
        Self {
            esquerda: true,
            direita: true,
            baixo: true,
            aba_esquerda: Aba::Hierarquia,
            aba_direita: Aba::Chat,
            aba_baixo: Aba::LinhaDoTempo,
        }
    }
}

impl Paineis {
    /// Mostra uma aba (abre o painel dela).
    pub fn mostrar(&mut self, aba: Aba) {
        if Aba::ESQUERDA.contains(&aba) {
            self.esquerda = true;
            self.aba_esquerda = aba;
        } else if Aba::DIREITA.contains(&aba) {
            self.direita = true;
            self.aba_direita = aba;
        } else {
            self.baixo = true;
            self.aba_baixo = aba;
        }
    }
}

/// Índice id → entidade ECS.
#[derive(Resource, Clone, Debug, Default)]
pub struct IndiceNos(pub BTreeMap<String, Entity>);

/// Nós novos vindos da engine (aplicados pelo sistema de sincronização).
#[derive(Resource, Clone, Debug, Default)]
pub struct EntradaNos {
    /// Nós (quando `Some`, substituem a hierarquia).
    pub nos: Option<Vec<NoCena>>,
}

/// Ids destacados no viewport (saída do cronograma).
#[derive(Resource, Clone, Debug, Default)]
pub struct Destaques {
    /// Selecionados.
    pub selecionados: BTreeSet<String>,
    /// Sob o cursor.
    pub sob_cursor: BTreeSet<String>,
}

/// Sistema: aplica os nós novos (cria, atualiza e apaga entidades ECS).
fn sincronizar_nos(
    mut commands: Commands,
    mut entrada: ResMut<EntradaNos>,
    mut indice: ResMut<IndiceNos>,
    mut q: Query<&mut NoCena>,
) {
    let Some(nos) = entrada.nos.take() else {
        return;
    };
    let mut vistos = BTreeSet::new();
    for no in nos {
        vistos.insert(no.id.clone());
        match indice.0.get(&no.id).copied() {
            Some(e) => {
                if let Ok(mut atual) = q.get_mut(e) {
                    if *atual != no {
                        *atual = no;
                    }
                } else {
                    let id = no.id.clone();
                    let nova = commands.spawn(no).id();
                    indice.0.insert(id, nova);
                }
            }
            None => {
                let id = no.id.clone();
                let nova = commands.spawn(no).id();
                indice.0.insert(id, nova);
            }
        }
    }
    let sobras: Vec<(String, Entity)> = indice
        .0
        .iter()
        .filter(|(id, _)| !vistos.contains(*id))
        .map(|(id, e)| (id.clone(), *e))
        .collect();
    for (id, e) in sobras {
        indice.0.remove(&id);
        commands.entity(e).despawn();
    }
}

/// Sistema: tira da seleção e do cursor os ids que sumiram.
fn limpar_orfaos(indice: Res<IndiceNos>, mut sel: ResMut<Selecao>, mut cursor: ResMut<Cursor>) {
    if !indice.is_changed() {
        return;
    }
    if sel.ids.iter().any(|id| !indice.0.contains_key(id)) {
        sel.ids.retain(|id| indice.0.contains_key(id));
    }
    if cursor
        .entidade
        .as_ref()
        .is_some_and(|id| !indice.0.contains_key(id))
    {
        cursor.entidade = None;
    }
}

/// Sistema: marca os nós selecionados e sob o cursor.
fn marcar(
    mut commands: Commands,
    sel: Res<Selecao>,
    cursor: Res<Cursor>,
    q: Query<(Entity, &NoCena, Has<Selecionado>, Has<SobCursor>)>,
) {
    for (e, no, selecionado, sob) in &q {
        let deve = sel.ids.contains(&no.id);
        if deve && !selecionado {
            commands.entity(e).insert(Selecionado);
        } else if !deve && selecionado {
            commands.entity(e).remove::<Selecionado>();
        }
        let deve_cursor = cursor.entidade.as_deref() == Some(no.id.as_str());
        if deve_cursor && !sob {
            commands.entity(e).insert(SobCursor);
        } else if !deve_cursor && sob {
            commands.entity(e).remove::<SobCursor>();
        }
    }
}

/// Sistema: junta os destaques para a extração.
fn coletar_destaques(
    sel: Query<&NoCena, With<Selecionado>>,
    sob: Query<&NoCena, With<SobCursor>>,
    mut d: ResMut<Destaques>,
) {
    let s: BTreeSet<String> = sel.iter().map(|n| n.id.clone()).collect();
    let c: BTreeSet<String> = sob.iter().map(|n| n.id.clone()).collect();
    if d.selecionados != s {
        d.selecionados = s;
    }
    if d.sob_cursor != c {
        d.sob_cursor = c;
    }
}

/// Mundo ECS da interface com o cronograma do quadro.
pub struct ModeloEditor {
    /// Mundo ECS.
    pub world: World,
    schedule: Schedule,
}

impl Default for ModeloEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl ModeloEditor {
    /// Modelo vazio com os recursos padrão.
    pub fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(Selecao::default());
        world.insert_resource(Cursor::default());
        world.insert_resource(Ferramenta::default());
        world.insert_resource(Pincel::default());
        world.insert_resource(EstadoVisual::default());
        world.insert_resource(Paineis::default());
        world.insert_resource(IndiceNos::default());
        world.insert_resource(EntradaNos::default());
        world.insert_resource(Destaques::default());
        let mut schedule = Schedule::default();
        schedule.add_systems((sincronizar_nos, limpar_orfaos, marcar, coletar_destaques).chain());
        Self { world, schedule }
    }

    /// Roda o cronograma do quadro.
    pub fn rodar(&mut self) {
        self.schedule.run(&mut self.world);
    }

    /// Recurso (leitura).
    pub fn r<T: Resource>(&self) -> &T {
        self.world.resource::<T>()
    }

    /// Recurso (escrita).
    pub fn m<T: Resource<Mutability = bevy_ecs::component::Mutable>>(&mut self) -> Mut<'_, T> {
        self.world.resource_mut::<T>()
    }

    /// Troca a hierarquia (aplicada no próximo [`ModeloEditor::rodar`]).
    pub fn definir_nos(&mut self, nos: Vec<NoCena>) {
        self.m::<EntradaNos>().nos = Some(nos);
    }

    /// Nós em ordem (categoria, ordem na cena, id).
    pub fn nos(&mut self) -> Vec<(NoCena, bool)> {
        let mut q = self.world.query::<(&NoCena, Has<Selecionado>)>();
        let mut v: Vec<(NoCena, bool)> = q.iter(&self.world).map(|(n, s)| (n.clone(), s)).collect();
        v.sort_by(|a, b| {
            (a.0.categoria, a.0.ordem, &a.0.id).cmp(&(b.0.categoria, b.0.ordem, &b.0.id))
        });
        v
    }

    /// Nó pelo id.
    pub fn no(&self, id: &str) -> Option<NoCena> {
        let e = *self.r::<IndiceNos>().0.get(id)?;
        self.world.get::<NoCena>(e).cloned()
    }

    /// Seleciona (substitui a seleção).
    pub fn selecionar(&mut self, ids: Vec<String>) {
        self.m::<Selecao>().ids = ids;
    }

    /// Acrescenta ou tira um id da seleção.
    pub fn alternar_selecao(&mut self, id: &str) {
        let mut s = self.m::<Selecao>();
        if let Some(i) = s.ids.iter().position(|x| x == id) {
            s.ids.remove(i);
        } else {
            s.ids.push(id.to_string());
        }
    }

    /// Seleção principal.
    pub fn selecao_principal(&self) -> Option<String> {
        self.r::<Selecao>().principal().map(str::to_string)
    }
}
