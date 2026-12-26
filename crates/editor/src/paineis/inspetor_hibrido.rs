//! Inspetores com campos próprios para modelo, sprite, emissor e luz. As mudanças ficam num
//! rascunho enquanto o mouse está apertado ou um campo de texto tem o foco, e viram uma só
//! operação de cena ao soltar: um passo de desfazer por arraste.

use crate::app::EditorApp;
use crate::comandos::Comando;
use egui::{ComboBox, DragValue, Ui};
use glam::Vec3;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use world::scene::hibrido::{JuntaModeloDef, TipoJuntaDef};
use world::scene::{
    AnimacaoDef, EmissorDef, EntityKind, FisicaDef, FormaColisor, LightDef, LightKind, ModeloDef,
    PersonagemDef, RodaDef, SpriteDef, TipoCorpo, ValidationContext, VeiculoDef, validate_scene,
};
use world::{SceneEntity, SceneOp, Value};

const VERMELHO: egui::Color32 = egui::Color32::from_rgb(240, 110, 100);

/// Edição em andamento.
#[derive(Clone, Debug)]
pub struct Rascunho {
    id: String,
    base: EntityKind,
    atual: EntityKind,
    /// Valor já mandado para a cena e quando: até a leitura nova chegar, o campo não volta.
    enviado: Option<(EntityKind, Instant)>,
    /// O que a validação recusa em `conferido`.
    problemas: Vec<Problema>,
    conferido: Option<(EntityKind, Instant)>,
}

/// Erro da validação de cena: código e mensagem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problema {
    codigo: String,
    mensagem: String,
}

/// Erros que a validação de cena acusa na entidade, com o tipo dado. As outras entidades entram só
/// pelo id, para conferir as juntas.
pub fn problemas(
    id: &str,
    kind: &EntityKind,
    outras: &[String],
    raiz: Option<&std::path::Path>,
) -> Vec<Problema> {
    let mut cena = world::Scene::<game::GameRules>::default();
    cena.entidades.push(SceneEntity::new(id, kind.clone()));
    for o in outras.iter().filter(|o| *o != id) {
        let vazio = EntityKind::Marcador {
            tipo: "outra".into(),
            props: Default::default(),
        };
        cena.entidades.push(SceneEntity::new(o, vazio));
    }
    let mut ctx = ValidationContext::new("");
    ctx.raiz = raiz;
    validate_scene(&cena, None, &mut ctx)
        .into_iter()
        .filter(|d| d.is_error())
        .map(|d| Problema {
            codigo: d.codigo,
            mensagem: d.mensagem,
        })
        .collect()
}

/// Depois disto sem a cena mudar, a operação foi recusada: vale o que está na cena.
const ESPERA_CENA: Duration = Duration::from_secs(3);

/// Operação que leva a entidade de `antes` para `depois`. `None` = nada mudou.
pub fn op_do_tipo(
    id: &str,
    antes: &EntityKind,
    depois: &EntityKind,
) -> Result<Option<SceneOp>, String> {
    if antes == depois {
        return Ok(None);
    }
    Ok(Some(SceneOp::DefinirPropriedade {
        id: Some(id.to_string()),
        caminho: "kind".into(),
        valor: Some(Value::from_serialize(depois).map_err(|e| e.to_string())?),
    }))
}

/// Desenho dos campos; guarda se algum campo de texto está com o foco.
struct Campos<'a> {
    foco: bool,
    materiais: &'a [String],
    modelos: &'a [String],
    imagens: &'a [String],
    visuais: &'a [String],
    entidades: &'a [String],
    /// Erros ainda não mostrados junto de um campo.
    problemas: Vec<Problema>,
}

impl Campos<'_> {
    fn ver(&mut self, r: egui::Response) -> egui::Response {
        self.foco |= r.has_focus();
        r
    }

    /// Mostra aqui os erros com um destes códigos.
    fn erros(&mut self, ui: &mut Ui, codigos: &[&str]) {
        self.problemas.retain(|p| {
            let daqui = codigos.contains(&p.codigo.as_str());
            if daqui {
                ui.colored_label(VERMELHO, &p.mensagem);
            }
            !daqui
        });
    }

    fn numero(&mut self, ui: &mut Ui, v: &mut f32, faixa: (f32, f32), unidade: &str) {
        let vel = ((faixa.1 - faixa.0) * 0.002).clamp(0.005, 20.0);
        let r = ui.add(
            DragValue::new(v)
                .range(faixa.0..=faixa.1)
                .speed(vel)
                .max_decimals(3)
                .suffix(unidade),
        );
        self.ver(r);
    }

    fn real(&mut self, ui: &mut Ui, nome: &str, v: &mut f32, faixa: (f32, f32), unidade: &str) {
        ui.label(nome);
        self.numero(ui, v, faixa, unidade);
        ui.end_row();
    }

    fn par(&mut self, ui: &mut Ui, nome: &str, v: &mut (f32, f32), faixa: (f32, f32), un: &str) {
        ui.label(nome);
        ui.horizontal(|ui| {
            self.numero(ui, &mut v.0, faixa, un);
            ui.label("a");
            self.numero(ui, &mut v.1, faixa, un);
        });
        ui.end_row();
    }

    fn inteiro(&mut self, ui: &mut Ui, nome: &str, v: &mut u32, faixa: (u32, u32)) {
        ui.label(nome);
        let r = ui.add(DragValue::new(v).range(faixa.0..=faixa.1).speed(0.1));
        self.ver(r);
        ui.end_row();
    }

    fn vetor(&mut self, ui: &mut Ui, nome: &str, v: &mut Vec3) {
        ui.label(nome);
        ui.horizontal(|ui| {
            for c in [&mut v.x, &mut v.y, &mut v.z] {
                let r = ui.add(DragValue::new(c).speed(0.01).max_decimals(3));
                self.ver(r);
            }
        });
        ui.end_row();
    }

    fn logico(&mut self, ui: &mut Ui, nome: &str, v: &mut bool) {
        ui.label(nome);
        ui.checkbox(v, "");
        ui.end_row();
    }

    fn texto_solto(&mut self, ui: &mut Ui, v: &mut String, dica: &str, largura: f32) {
        let r = ui.add(
            egui::TextEdit::singleline(v)
                .hint_text(dica)
                .desired_width(largura),
        );
        self.ver(r);
    }

    fn texto(&mut self, ui: &mut Ui, nome: &str, v: &mut String, dica: &str) {
        ui.label(nome);
        self.texto_solto(ui, v, dica, 150.0);
        ui.end_row();
    }

    /// Texto com uma lista de valores conhecidos ao lado.
    fn sugerido(&mut self, ui: &mut Ui, nome: &str, v: &mut String, dica: &str, lista: &[String]) {
        ui.label(nome);
        ui.horizontal(|ui| {
            self.texto_solto(ui, v, dica, 130.0);
            escolher(ui, (nome, "lista"), v, lista);
        });
        ui.end_row();
    }

    /// Número opcional: vazio usa o valor que a engine calcula.
    fn opcional(
        &mut self,
        ui: &mut Ui,
        nome: &str,
        v: &mut Option<f32>,
        novo: f32,
        faixa: (f32, f32),
        automatico: &str,
    ) {
        ui.label(nome);
        ui.horizontal(|ui| {
            let mut fixo = v.is_some();
            if ui.checkbox(&mut fixo, "").changed() {
                *v = fixo.then_some(novo);
            }
            match v {
                Some(x) => self.numero(ui, x, faixa, ""),
                None => {
                    ui.weak(automatico);
                }
            }
        });
        ui.end_row();
    }

    fn cor(&mut self, ui: &mut Ui, nome: &str, v: &mut [f32; 4]) {
        ui.label(nome);
        ui.color_edit_button_rgba_unmultiplied(v);
        ui.end_row();
    }

    fn grade(&mut self, ui: &mut Ui, id: &str, f: impl FnOnce(&mut Self, &mut Ui)) {
        egui::Grid::new(id)
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| f(self, ui));
    }

    /// Seção que liga e desliga uma parte opcional.
    fn parte<T: Default>(
        &mut self,
        ui: &mut Ui,
        nome: &str,
        v: &mut Option<T>,
        f: impl FnOnce(&mut Self, &mut Ui, &mut T),
    ) {
        ui.separator();
        let mut tem = v.is_some();
        if ui
            .checkbox(&mut tem, egui::RichText::new(nome).strong())
            .changed()
        {
            *v = tem.then(T::default);
        }
        if let Some(x) = v {
            ui.indent(nome, |ui| f(self, ui, x));
        }
    }
}

fn escolher(ui: &mut Ui, id: impl egui::AsIdSalt, v: &mut String, lista: &[String]) {
    ComboBox::from_id_salt(id)
        .width(24.0)
        .selected_text("")
        .show_ui(ui, |ui| {
            if lista.is_empty() {
                ui.label("nenhum no projeto");
            }
            for x in lista {
                if ui.selectable_label(v == x, x).clicked() {
                    v.clone_from(x);
                }
            }
        });
}

fn fisica(c: &mut Campos, ui: &mut Ui, f: &mut FisicaDef) {
    c.grade(ui, "fisica", |c, ui| {
        ui.label("movimento");
        ComboBox::from_id_salt("tipo-corpo")
            .selected_text(nome_corpo(f.tipo))
            .show_ui(ui, |ui| {
                for t in [
                    TipoCorpo::Estatico,
                    TipoCorpo::Dinamico,
                    TipoCorpo::Cinematico,
                ] {
                    ui.selectable_value(&mut f.tipo, t, nome_corpo(t));
                }
            });
        ui.end_row();
        ui.label("colisor");
        let atual = nome_forma(&f.forma);
        ComboBox::from_id_salt("forma-colisor")
            .selected_text(atual)
            .show_ui(ui, |ui| {
                for x in [
                    FormaColisor::Auto,
                    FormaColisor::Caixa(Vec3::splat(0.5)),
                    FormaColisor::Esfera(0.5),
                    FormaColisor::Capsula(0.5, 0.3),
                    FormaColisor::Cilindro(0.5, 0.5),
                    FormaColisor::Convexo,
                    FormaColisor::Decomposto,
                    FormaColisor::Malha,
                ] {
                    let nome = nome_forma(&x);
                    if ui.selectable_label(nome == atual, nome).clicked() && nome != atual {
                        f.forma = x;
                    }
                }
            });
        ui.end_row();
        let medida = (0.001, 1000.0);
        match &mut f.forma {
            FormaColisor::Caixa(m) => c.vetor(ui, "meias medidas, m", m),
            FormaColisor::Esfera(r) => c.real(ui, "raio", r, medida, " m"),
            FormaColisor::Capsula(h, r) | FormaColisor::Cilindro(h, r) => {
                c.real(ui, "meia altura", h, medida, " m");
                c.real(ui, "raio", r, medida, " m");
            }
            _ => {}
        }
        c.vetor(ui, "centro, m", &mut f.centro);
        c.opcional(
            ui,
            "massa, kg",
            &mut f.massa,
            10.0,
            (0.001, 1e6),
            "pelo volume e material",
        );
        c.opcional(ui, "atrito", &mut f.atrito, 0.6, (0.0, 5.0), "do material");
        c.real(ui, "quique", &mut f.quique, (0.0, 1.0), "");
        c.real(ui, "amortecimento", &mut f.amortecimento, (0.0, 100.0), "");
        c.real(
            ui,
            "amortecimento do giro",
            &mut f.amortecimento_angular,
            (0.0, 100.0),
            "",
        );
        c.real(ui, "gravidade", &mut f.gravidade, (-10.0, 10.0), " ×");
        c.logico(ui, "não gira", &mut f.sem_rotacao);
        c.logico(ui, "só detecta (sensor)", &mut f.sensor);
        c.logico(ui, "colisão contínua", &mut f.continua);
        c.logico(ui, "colide com partículas", &mut f.particulas);
        c.opcional(
            ui,
            "vedação (boia)",
            &mut f.vedacao,
            1.0,
            (0.0, 1.0),
            "1, ou 0,2 num veículo",
        );
    });
    camadas(ui, "camadas em que está", &mut f.camadas);
    camadas(ui, "camadas com que colide", &mut f.colide_com);
    c.erros(ui, &["colisor", "massa"]);
}

/// Bits de camada: as cinco da engine pelo nome e as livres pelo número.
fn camadas(ui: &mut Ui, nome: &str, v: &mut u32) {
    const NOMES: [&str; 5] = [
        "objetos",
        "personagens",
        "projéteis",
        "sensores",
        "partículas",
    ];
    let resumo = match *v {
        0 => "nenhuma".to_string(),
        u32::MAX => "todas".to_string(),
        x => format!("{} de 32", x.count_ones()),
    };
    egui::CollapsingHeader::new(format!("{nome}: {resumo}"))
        .id_salt(nome)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("todas").clicked() {
                    *v = u32::MAX;
                }
                if ui.small_button("nenhuma").clicked() {
                    *v = 0;
                }
            });
            ui.horizontal_wrapped(|ui| {
                for i in 0..32u32 {
                    let mut sim = *v & (1 << i) != 0;
                    let rotulo = NOMES
                        .get(i as usize)
                        .map_or_else(|| (i + 1).to_string(), |n| n.to_string());
                    if ui.toggle_value(&mut sim, rotulo).changed() {
                        *v ^= 1 << i;
                    }
                }
            });
        });
}

fn nome_corpo(t: TipoCorpo) -> &'static str {
    match t {
        TipoCorpo::Estatico => "parado",
        TipoCorpo::Dinamico => "movido pela física",
        TipoCorpo::Cinematico => "movido por regras",
    }
}

fn nome_forma(f: &FormaColisor) -> &'static str {
    match f {
        FormaColisor::Auto => "automático",
        FormaColisor::Caixa(_) => "caixa",
        FormaColisor::Esfera(_) => "esfera",
        FormaColisor::Capsula(..) => "cápsula",
        FormaColisor::Cilindro(..) => "cilindro",
        FormaColisor::Convexo => "convexo",
        FormaColisor::Decomposto => "vários convexos",
        FormaColisor::Malha => "malha exata",
    }
}

fn personagem(c: &mut Campos, ui: &mut Ui, p: &mut PersonagemDef) {
    c.erros(ui, &["personagem"]);
    c.grade(ui, "personagem", |c, ui| {
        let vel = (0.0, 100.0);
        c.real(ui, "altura", &mut p.altura, (0.1, 20.0), " m");
        c.real(ui, "raio", &mut p.raio, (0.05, 10.0), " m");
        c.real(ui, "massa", &mut p.massa, (0.1, 10_000.0), " kg");
        c.real(ui, "andando", &mut p.velocidade, vel, " m/s");
        c.real(ui, "correndo", &mut p.corrida, vel, " m/s");
        c.real(ui, "agachado", &mut p.agachado, vel, " m/s");
        c.real(ui, "aceleração", &mut p.aceleracao, (0.0, 500.0), " m/s²");
        c.real(ui, "controle no ar", &mut p.controle_no_ar, (0.0, 1.0), "");
        c.real(ui, "pulo", &mut p.pulo, (0.0, 50.0), " m");
        c.inteiro(ui, "pulos no ar", &mut p.pulos_extras, (0, 10));
        c.real(
            ui,
            "tolerância do pulo",
            &mut p.tolerancia_pulo,
            (0.0, 1.0),
            " s",
        );
        c.real(ui, "preparo do pulo", &mut p.preparo_pulo, (0.0, 1.0), " s");
        c.real(ui, "gravidade", &mut p.gravidade, (0.0, 10.0), " ×");
        c.real(ui, "rampa máxima", &mut p.rampa_max, (0.0, 89.0), "°");
        c.real(ui, "degrau", &mut p.degrau, (0.0, 5.0), " m");
        c.logico(ui, "gira para onde anda", &mut p.gira_ao_andar);
        c.real(
            ui,
            "nada com água acima de",
            &mut p.nada_acima,
            (0.0, 1.0),
            " da altura",
        );
    });
}

fn veiculo(c: &mut Campos, ui: &mut Ui, v: &mut VeiculoDef) {
    c.erros(ui, &["veiculo"]);
    c.grade(ui, "veiculo", |c, ui| {
        c.real(ui, "motor", &mut v.forca_motor, (0.0, 200_000.0), " N");
        c.real(ui, "freio", &mut v.forca_freio, (0.0, 200_000.0), " N");
        c.real(ui, "direção", &mut v.angulo_max, (0.0, 80.0), "°");
        c.real(
            ui,
            "velocidade máxima",
            &mut v.velocidade_max,
            (0.0, 300.0),
            " m/s",
        );
        c.real(ui, "suspensão", &mut v.suspensao, (0.0, 3.0), " m");
        c.real(ui, "rigidez", &mut v.rigidez, (0.0, 500.0), "");
        c.real(ui, "amortecimento", &mut v.amortecimento, (0.0, 1.0), "");
        c.real(ui, "aderência", &mut v.aderencia, (0.0, 10.0), "");
    });
    ui.label(egui::RichText::new(format!("Rodas ({})", v.rodas.len())).strong());
    let mut tirar = None;
    for (i, r) in v.rodas.iter_mut().enumerate() {
        ui.push_id(("roda", i), |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("roda {}", i + 1));
                if ui.small_button("remover").clicked() {
                    tirar = Some(i);
                }
            });
            c.grade(ui, "roda", |c, ui| {
                let mut no = r.no.clone().unwrap_or_default();
                c.texto(ui, "nó do modelo", &mut no, "nenhum");
                r.no = (!no.is_empty()).then_some(no);
                c.vetor(ui, "posição, m", &mut r.posicao);
                c.real(ui, "raio", &mut r.raio, (0.01, 10.0), " m");
                c.logico(ui, "vira", &mut r.direcao);
                c.logico(ui, "traciona", &mut r.tracao);
            });
        });
    }
    if let Some(i) = tirar {
        v.rodas.remove(i);
    }
    ui.horizontal(|ui| {
        if ui.button("Acrescentar roda").clicked() {
            v.rodas.push(RodaDef {
                no: None,
                posicao: Vec3::ZERO,
                raio: 0.35,
                direcao: false,
                tracao: true,
            });
        }
        if v.rodas.is_empty() && ui.button("Quatro rodas").clicked() {
            v.rodas = quatro_rodas(0.8, 1.3, 0.35);
        }
    });
}

/// Quatro rodas a `x` e `z` do centro; as da frente (-Z) viram, as de trás puxam.
pub fn quatro_rodas(x: f32, z: f32, raio: f32) -> Vec<RodaDef> {
    [(-x, -z), (x, -z), (-x, z), (x, z)]
        .into_iter()
        .map(|(x, z)| RodaDef {
            no: None,
            posicao: Vec3::new(x, 0.0, z),
            raio,
            direcao: z < 0.0,
            tracao: z > 0.0,
        })
        .collect()
}

/// Mapa de texto para texto, com linhas para mudar, tirar e acrescentar.
fn mapa(
    c: &mut Campos,
    ui: &mut Ui,
    id: &str,
    m: &mut BTreeMap<String, String>,
    dicas: (&str, &str),
    lista: &[String],
) {
    let mut tirar = None;
    for (k, v) in m.iter_mut() {
        ui.push_id((id, k), |ui| {
            ui.horizontal(|ui| {
                ui.label(k);
                c.texto_solto(ui, v, dicas.1, 130.0);
                if !lista.is_empty() {
                    escolher(ui, "lista", v, lista);
                }
                if ui.small_button("x").clicked() {
                    tirar = Some(k.clone());
                }
            });
        });
    }
    if let Some(k) = tirar {
        m.remove(&k);
    }
    let chave = ui.scope_id().with((id, "nova"));
    let mut nova: String = ui.data(|d| d.get_temp(chave)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut nova)
                .hint_text(dicas.0)
                .desired_width(110.0),
        );
        if ui.small_button("+").clicked() && !nova.trim().is_empty() {
            m.entry(nova.trim().to_string()).or_default();
            nova.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(chave, nova));
}

fn animacao(c: &mut Campos, ui: &mut Ui, a: &mut AnimacaoDef) {
    c.grade(ui, "animacao", |c, ui| {
        c.texto(ui, "ao nascer", &mut a.inicial, "nome do clipe");
        c.real(ui, "transição", &mut a.transicao, (0.0, 5.0), " s");
        c.real(ui, "velocidade", &mut a.velocidade, (-10.0, 10.0), " ×");
    });
    ui.label("clipe de cada papel (parado, andar, correr, pular...):");
    mapa(
        c,
        ui,
        "clipes",
        &mut a.clipes,
        ("papel", "clipe do modelo"),
        &[],
    );
    marcas(c, ui, &mut a.marcas);
    ui.label("arquivos com clipes extras:");
    let mut tirar = None;
    for (i, f) in a.fontes.iter_mut().enumerate() {
        ui.push_id(("fonte", i), |ui| {
            ui.horizontal(|ui| {
                c.texto_solto(ui, f, "assets/andar.glb", 150.0);
                escolher(ui, "lista", f, c.modelos);
                if ui.small_button("x").clicked() {
                    tirar = Some(i);
                }
            });
        });
    }
    if let Some(i) = tirar {
        a.fontes.remove(i);
    }
    if ui.small_button("+ arquivo").clicked() {
        a.fontes.push(String::new());
    }
}

/// Instantes com nome em cada clipe, que viram o evento `animacao.marca`.
fn marcas(c: &mut Campos, ui: &mut Ui, m: &mut BTreeMap<String, Vec<(f32, String)>>) {
    ui.label("marcas (passo, golpe) por clipe do modelo:");
    for (clipe, v) in m.iter_mut() {
        ui.push_id(("marcas", clipe), |ui| {
            ui.horizontal(|ui| {
                ui.label(clipe);
                if ui.small_button("+ marca").clicked() {
                    v.push((0.0, "passo".into()));
                }
            });
            let mut tirar = None;
            for (i, (t, nome)) in v.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        c.numero(ui, t, (0.0, 600.0), " s");
                        c.texto_solto(ui, nome, "passo", 100.0);
                        if ui.small_button("x").clicked() {
                            tirar = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = tirar {
                v.remove(i);
            }
        });
    }
    m.retain(|_, v| !v.is_empty());
    let chave = ui.scope_id().with("clipe-novo");
    let mut novo: String = ui.data(|d| d.get_temp(chave)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut novo)
                .hint_text("clipe")
                .desired_width(110.0),
        );
        if ui.small_button("+ clipe").clicked() && !novo.trim().is_empty() {
            m.entry(novo.trim().to_string())
                .or_insert_with(|| vec![(0.0, "passo".into())]);
            novo.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(chave, novo));
}

fn nome_junta(t: &TipoJuntaDef) -> &'static str {
    match t {
        TipoJuntaDef::Fixa => "solda",
        TipoJuntaDef::Dobradica { .. } => "dobradiça",
        TipoJuntaDef::Trilho { .. } => "trilho",
        TipoJuntaDef::Corda(_) => "corda",
    }
}

/// Par opcional (limites, motor).
fn par_opcional(
    c: &mut Campos,
    ui: &mut Ui,
    nome: &str,
    v: &mut Option<(f32, f32)>,
    novo: (f32, f32),
    dicas: (&str, &str),
) {
    ui.label(nome);
    ui.horizontal(|ui| {
        let mut tem = v.is_some();
        if ui.checkbox(&mut tem, "").changed() {
            *v = tem.then_some(novo);
        }
        if let Some((a, b)) = v {
            c.numero(ui, a, (-1e6, 1e6), dicas.0);
            c.numero(ui, b, (-1e6, 1e6), dicas.1);
        }
    });
    ui.end_row();
}

fn juntas(c: &mut Campos, ui: &mut Ui, v: &mut Vec<JuntaModeloDef>) {
    ui.separator();
    ui.strong(format!("Juntas ({})", v.len()));
    c.erros(ui, &["junta"]);
    let entidades = c.entidades;
    let mut tirar = None;
    for (i, j) in v.iter_mut().enumerate() {
        ui.push_id(("junta", i), |ui| {
            c.grade(ui, "junta", |c, ui| {
                ui.label("tipo");
                ui.horizontal(|ui| {
                    let atual = nome_junta(&j.tipo);
                    ComboBox::from_id_salt("tipo-junta")
                        .selected_text(atual)
                        .show_ui(ui, |ui| {
                            for t in [
                                TipoJuntaDef::Fixa,
                                TipoJuntaDef::Dobradica {
                                    eixo: Vec3::Y,
                                    limites: None,
                                    motor: None,
                                },
                                TipoJuntaDef::Trilho {
                                    eixo: Vec3::Y,
                                    limites: Some((0.0, 1.0)),
                                    motor: None,
                                },
                                TipoJuntaDef::Corda(1.0),
                            ] {
                                let n = nome_junta(&t);
                                if ui.selectable_label(n == atual, n).clicked() && n != atual {
                                    j.tipo = t;
                                }
                            }
                        });
                    if ui.small_button("remover").clicked() {
                        tirar = Some(i);
                    }
                });
                ui.end_row();
                c.sugerido(ui, "presa a", &mut j.com, "o mundo", entidades);
                c.vetor(ui, "âncora, m", &mut j.ancora);
                match &mut j.tipo {
                    TipoJuntaDef::Fixa => {}
                    TipoJuntaDef::Dobradica {
                        eixo,
                        limites,
                        motor,
                    } => {
                        c.vetor(ui, "eixo", eixo);
                        par_opcional(c, ui, "limites", limites, (-90.0, 90.0), ("°", "°"));
                        par_opcional(c, ui, "motor", motor, (90.0, 100.0), ("°/s", " N·m"));
                    }
                    TipoJuntaDef::Trilho {
                        eixo,
                        limites,
                        motor,
                    } => {
                        c.vetor(ui, "eixo", eixo);
                        par_opcional(c, ui, "limites", limites, (0.0, 1.0), (" m", " m"));
                        par_opcional(c, ui, "motor", motor, (1.0, 1000.0), (" m/s", " N"));
                    }
                    TipoJuntaDef::Corda(m) => {
                        c.real(ui, "comprimento", m, (0.0, 1000.0), " m");
                    }
                }
                c.logico(ui, "colidem entre si", &mut j.colidem);
            });
        });
    }
    if let Some(i) = tirar {
        v.remove(i);
    }
    if ui.button("Acrescentar junta").clicked() {
        v.push(JuntaModeloDef {
            com: String::new(),
            tipo: TipoJuntaDef::Fixa,
            ancora: Vec3::ZERO,
            colidem: false,
        });
    }
}

const FORMAS: [&str; 6] = [
    "forma:caixa",
    "forma:esfera",
    "forma:cilindro",
    "forma:capsula",
    "forma:plano",
    "forma:cone",
];

fn modelo(c: &mut Campos, ui: &mut Ui, m: &mut ModeloDef) {
    let (modelos, materiais, visuais) = (c.modelos, c.materiais, c.visuais);
    let lista: Vec<String> = FORMAS
        .iter()
        .map(|f| f.to_string())
        .chain(modelos.iter().cloned())
        .collect();
    c.grade(ui, "modelo", |c, ui| {
        c.sugerido(ui, "modelo", &mut m.caminho, "assets/caixa.glb", &lista);
        c.sugerido(ui, "material", &mut m.material, "madeira", materiais);
        ui.label("cor");
        ui.horizontal(|ui| {
            let mut tem = m.cor.is_some();
            if ui.checkbox(&mut tem, "").changed() {
                m.cor = tem.then_some([1.0; 4]);
            }
            match &mut m.cor {
                Some(x) => {
                    ui.color_edit_button_rgba_unmultiplied(x);
                }
                None => {
                    ui.weak("a do modelo");
                }
            }
        });
        ui.end_row();
        let mut sombra = !m.sem_sombra;
        c.logico(ui, "projeta sombra", &mut sombra);
        m.sem_sombra = !sombra;
    });
    c.erros(ui, &["modelo"]);
    egui::CollapsingHeader::new(format!("Aparência trocada ({})", m.visuais.len()))
        .id_salt("visuais")
        .show(ui, |ui| {
            mapa(
                c,
                ui,
                "visuais",
                &mut m.visuais,
                ("material no modelo, ou *", "aco.visual.ron"),
                visuais,
            );
        });
    c.parte(ui, "Física", &mut m.fisica, fisica);
    let era_veiculo = m.veiculo.is_some();
    c.parte(ui, "Personagem", &mut m.personagem, personagem);
    c.parte(ui, "Veículo", &mut m.veiculo, veiculo);
    // um veículo sem rodas não é aceito: começa com quatro
    if !era_veiculo
        && let Some(v) = &mut m.veiculo
        && v.rodas.is_empty()
    {
        v.rodas = quatro_rodas(0.8, 1.3, 0.35);
    }
    // um exclui o outro: vale o que acabou de ser ligado
    if m.personagem.is_some() && m.veiculo.is_some() {
        if era_veiculo {
            m.veiculo = None;
        } else {
            m.personagem = None;
        }
    }
    c.parte(ui, "Animação", &mut m.animacao, animacao);
    juntas(c, ui, &mut m.juntas);
}

fn sprite(c: &mut Campos, ui: &mut Ui, s: &mut SpriteDef) {
    let imagens = c.imagens;
    c.grade(ui, "sprite", |c, ui| {
        c.sugerido(ui, "imagem", &mut s.imagem, "assets/heroi.png", imagens);
        let mut t = (s.tamanho.x, s.tamanho.y);
        c.par(ui, "tamanho", &mut t, (0.001, 1000.0), " m");
        s.tamanho = t.into();
        c.inteiro(ui, "colunas da folha", &mut s.folha.0, (1, 256));
        c.inteiro(ui, "linhas da folha", &mut s.folha.1, (1, 256));
        c.cor(ui, "cor", &mut s.cor);
        ui.label("camada");
        let r = ui.add(DragValue::new(&mut s.camada).speed(0.1));
        c.ver(r);
        ui.end_row();
        c.logico(ui, "vira para a câmera", &mut s.voltado);
        c.texto(ui, "animação ao nascer", &mut s.inicial, "nenhuma");
    });
    c.erros(ui, &["sprite"]);
    ui.label(egui::RichText::new("Animações da folha").strong());
    let mut tirar = None;
    for (nome, (primeiro, quantos, fps)) in s.animacoes.iter_mut() {
        ui.push_id(("quadros", nome), |ui| {
            ui.horizontal(|ui| {
                ui.label(nome);
                for (v, dica) in [(primeiro, "do quadro "), (quantos, "quadros ")] {
                    let r = ui.add(DragValue::new(v).prefix(dica).range(0..=65_535).speed(0.1));
                    c.ver(r);
                }
                c.numero(ui, fps, (0.0, 120.0), " qps");
                if ui.small_button("x").clicked() {
                    tirar = Some(nome.clone());
                }
            });
        });
    }
    if let Some(n) = tirar {
        s.animacoes.remove(&n);
    }
    let chave = ui.scope_id().with("nova-animacao");
    let mut nova: String = ui.data(|d| d.get_temp(chave)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut nova)
                .hint_text("andar")
                .desired_width(110.0),
        );
        if ui.small_button("+ animação").clicked() && !nova.trim().is_empty() {
            let total = s.folha.0 * s.folha.1;
            s.animacoes
                .entry(nova.trim().to_string())
                .or_insert((0, total, 12.0));
            nova.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(chave, nova));
    c.parte(ui, "Física", &mut s.fisica, fisica);
    c.parte(ui, "Personagem", &mut s.personagem, personagem);
}

fn emissor(c: &mut Campos, ui: &mut Ui, e: &mut EmissorDef) {
    let imagens = c.imagens;
    c.grade(ui, "emissor", |c, ui| {
        c.sugerido(ui, "imagem", &mut e.imagem, "disco suave", imagens);
        c.real(ui, "por segundo", &mut e.taxa, (0.0, 10_000.0), "");
        c.inteiro(ui, "rajada", &mut e.rajada, (0, 100_000));
        c.real(
            ui,
            "duração (0 = sempre)",
            &mut e.duracao,
            (0.0, 600.0),
            " s",
        );
        c.par(ui, "vida", &mut e.vida, (0.01, 60.0), " s");
        c.par(ui, "velocidade", &mut e.velocidade, (0.0, 200.0), " m/s");
        c.real(ui, "abertura", &mut e.cone, (0.0, 180.0), "°");
        c.real(ui, "raio de origem", &mut e.raio, (0.0, 100.0), " m");
        c.par(ui, "tamanho", &mut e.tamanho, (0.0, 50.0), " m");
        c.cor(ui, "cor no começo", &mut e.cor_inicio);
        c.cor(ui, "cor no fim", &mut e.cor_fim);
        c.real(ui, "gravidade", &mut e.gravidade, (-10.0, 10.0), " ×");
        c.real(ui, "arrasto", &mut e.arrasto, (0.0, 100.0), "");
        c.logico(ui, "soma a cor (fogo, magia)", &mut e.aditivo);
        c.logico(ui, "começa desligado", &mut e.desligado);
    });
}

fn nome_luz(t: LightKind) -> &'static str {
    match t {
        LightKind::Sol => "sol",
        LightKind::Ponto => "ponto",
        LightKind::Holofote => "holofote",
        LightKind::Ambiente => "ambiente",
    }
}

fn luz(c: &mut Campos, ui: &mut Ui, l: &mut LightDef) {
    c.grade(ui, "luz", |c, ui| {
        ui.label("tipo");
        ComboBox::from_id_salt("tipo-luz")
            .selected_text(nome_luz(l.tipo))
            .show_ui(ui, |ui| {
                for t in [
                    LightKind::Sol,
                    LightKind::Ponto,
                    LightKind::Holofote,
                    LightKind::Ambiente,
                ] {
                    ui.selectable_value(&mut l.tipo, t, nome_luz(t));
                }
            });
        ui.end_row();
        ui.label("cor");
        ui.color_edit_button_rgb(&mut l.cor);
        ui.end_row();
        c.real(ui, "intensidade", &mut l.intensidade, (0.0, 1000.0), "");
        if matches!(l.tipo, LightKind::Ponto | LightKind::Holofote) {
            c.real(ui, "alcance", &mut l.alcance, (0.01, 1000.0), " m");
        }
        if l.tipo == LightKind::Holofote {
            c.real(ui, "abertura", &mut l.angulo_deg, (1.0, 179.0), "°");
        }
        if l.tipo != LightKind::Ambiente {
            c.logico(ui, "projeta sombras", &mut l.sombras);
        }
        if l.tipo == LightKind::Sol {
            c.logico(ui, "segue a hora do dia", &mut l.acompanha_sol);
        }
    });
}

impl EditorApp {
    /// Campos próprios do tipo, se ele tiver. Devolve se desenhou.
    pub(crate) fn inspetor_hibrido(&mut self, ui: &mut Ui, e: &SceneEntity) -> bool {
        if !matches!(
            e.kind,
            EntityKind::Modelo(_)
                | EntityKind::Sprite(_)
                | EntityKind::Emissor(_)
                | EntityKind::Luz(_)
        ) {
            return false;
        }
        let Some(h) = self.sessao.as_ref().map(|s| s.handle.clone()) else {
            return false;
        };
        // sem edição pendente, segue a cena; com edição, segura o rascunho
        let mut r = match self.ui.rascunho_tipo.take() {
            Some(r)
                if r.id == e.id
                    && r.base == e.kind
                    && r.enviado
                        .as_ref()
                        .is_none_or(|(_, t)| t.elapsed() < ESPERA_CENA) =>
            {
                r
            }
            _ => Rascunho {
                id: e.id.clone(),
                base: e.kind.clone(),
                atual: e.kind.clone(),
                enviado: None,
                problemas: Vec::new(),
                conferido: None,
            },
        };
        let materiais = crate::leitura::materiais(&h);
        let modelos = self.cadastro.com_extensao(&crate::arrastar::MODELOS);
        let imagens = self.cadastro.com_extensao(&[".png"]);
        let visuais = self.cadastro.com_extensao(&[".visual.ron"]);
        let entidades: Vec<String> = self
            .dados
            .as_ref()
            .map(|d| d.cena.entidades.iter().map(|x| x.id.clone()).collect())
            .unwrap_or_default();
        let raiz = self.sessao.as_ref().map(|s| s.projeto.clone());
        // relê de tempos em tempos: o arquivo que faltava pode ter chegado
        if r.conferido
            .as_ref()
            .is_none_or(|(k, t)| *k != r.atual || t.elapsed() > Duration::from_secs(1))
        {
            r.problemas = problemas(&e.id, &r.atual, &entidades, raiz.as_deref());
            r.conferido = Some((r.atual.clone(), Instant::now()));
        }
        let mut c = Campos {
            foco: false,
            materiais: &materiais,
            modelos: &modelos,
            imagens: &imagens,
            visuais: &visuais,
            entidades: &entidades,
            problemas: r.problemas.clone(),
        };
        ui.push_id(("hibrido", &e.id), |ui| match &mut r.atual {
            EntityKind::Modelo(m) => modelo(&mut c, ui, m),
            EntityKind::Sprite(s) => sprite(&mut c, ui, s),
            EntityKind::Emissor(x) => emissor(&mut c, ui, x),
            EntityKind::Luz(l) => luz(&mut c, ui, l),
            _ => {}
        });
        let foco = c.foco;
        // os que não têm campo próprio (arquivo que não existe, luz, emissor)
        for p in &c.problemas {
            ui.colored_label(VERMELHO, &p.mensagem);
        }
        if let EntityKind::Modelo(m) = &r.atual
            && !m.caminho.starts_with("forma:")
            && !m.caminho.is_empty()
        {
            let caminho = m.caminho.clone();
            if ui.button("Abrir no Blender").clicked() {
                self.fila.push(Comando::AbrirNoBlender(caminho));
            }
        }
        let mexendo = foco || ui.input(|i| i.pointer.any_down());
        let ja_foi = r.enviado.as_ref().is_some_and(|(k, _)| *k == r.atual);
        let valido =
            r.conferido.as_ref().is_some_and(|(k, _)| *k == r.atual) && r.problemas.is_empty();
        if !valido && r.atual != r.base && !r.problemas.is_empty() {
            ui.horizontal(|ui| {
                ui.colored_label(VERMELHO, "Mudança ainda não aplicada: corrija os erros.");
                if ui.button("Descartar").clicked() {
                    r.atual = r.base.clone();
                }
            });
        }
        if !mexendo && !ja_foi && valido {
            match op_do_tipo(&r.id, &r.base, &r.atual) {
                Ok(Some(op)) => {
                    self.fila.push(Comando::Aplicar {
                        ops: vec![op],
                        selecionar: Vec::new(),
                    });
                    r.enviado = Some((r.atual.clone(), Instant::now()));
                    // o editor genérico recomeça do valor novo
                    self.ui.kind_edicao = None;
                }
                Ok(None) => {}
                Err(e) => self.avisar_erro(format!("propriedades: {e}")),
            }
        }
        self.ui.rascunho_tipo = Some(r);
        true
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use game::GameRules;
    use world::Author;
    use world::{Scene, SceneEditor};

    /// Aplica a operação do inspetor numa cena de verdade e devolve como ficou, e como volta.
    fn ida_e_volta(antes: EntityKind, depois: EntityKind) {
        let mut cena = Scene::<GameRules>::default();
        cena.entidades.push(SceneEntity::new("a", antes.clone()));
        let op = op_do_tipo("a", &antes, &depois).unwrap().unwrap();
        let mut ed = SceneEditor::new(cena);
        ed.apply(op, Author::User).unwrap();
        assert_eq!(ed.scene().entity("a").unwrap().kind, depois);
        ed.undo().unwrap();
        assert_eq!(ed.scene().entity("a").unwrap().kind, antes);
    }

    #[test]
    fn modelo_completo_passa_pela_operacao() {
        ida_e_volta(
            EntityKind::Modelo(Box::default()),
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: "assets/carro.glb".into(),
                visuais: BTreeMap::from([("Lataria.001".into(), "azul.visual.ron".into())]),
                cor: Some([0.1, 0.2, 0.3, 1.0]),
                material: "aco".into(),
                fisica: Some(FisicaDef {
                    tipo: TipoCorpo::Dinamico,
                    forma: FormaColisor::Caixa(Vec3::new(1.0, 0.5, 2.0)),
                    massa: Some(1200.0),
                    ..Default::default()
                }),
                veiculo: Some(VeiculoDef {
                    rodas: quatro_rodas(0.8, 1.3, 0.35),
                    ..Default::default()
                }),
                juntas: vec![JuntaModeloDef {
                    com: "b".into(),
                    tipo: TipoJuntaDef::Dobradica {
                        eixo: Vec3::Y,
                        limites: Some((-90.0, 0.0)),
                        motor: None,
                    },
                    ancora: Vec3::X,
                    colidem: true,
                }],
                animacao: Some(AnimacaoDef {
                    marcas: BTreeMap::from([("Walk".into(), vec![(0.25, "passo".into())])]),
                    clipes: BTreeMap::from([("andar".into(), "Walk".into())]),
                    fontes: vec!["assets/andar.glb".into()],
                    ..Default::default()
                }),
                ..Default::default()
            })),
        );
    }

    #[test]
    fn sprite_emissor_e_luz_passam_pela_operacao() {
        ida_e_volta(
            EntityKind::Sprite(Box::default()),
            EntityKind::Sprite(Box::new(SpriteDef {
                imagem: "assets/heroi.png".into(),
                folha: (8, 2),
                animacoes: BTreeMap::from([("andar".into(), (0, 8, 12.0))]),
                fisica: Some(FisicaDef {
                    forma: FormaColisor::Capsula(0.5, 0.25),
                    ..Default::default()
                }),
                personagem: Some(PersonagemDef::default()),
                ..Default::default()
            })),
        );
        ida_e_volta(
            EntityKind::Emissor(Box::default()),
            EntityKind::Emissor(Box::new(EmissorDef {
                vida: (0.1, 3.0),
                aditivo: true,
                ..Default::default()
            })),
        );
        ida_e_volta(
            EntityKind::Luz(LightDef::default()),
            EntityKind::Luz(LightDef {
                tipo: LightKind::Holofote,
                cor: [1.0, 0.5, 0.25],
                ..Default::default()
            }),
        );
    }

    #[test]
    fn validacao_acusa_no_campo_e_aceita_o_certo() {
        let com = |f: FisicaDef, juntas| {
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: "forma:caixa".into(),
                fisica: Some(f),
                juntas,
                ..Default::default()
            }))
        };
        let junta = |com: &str| JuntaModeloDef {
            com: com.into(),
            tipo: TipoJuntaDef::Fixa,
            ancora: Vec3::ZERO,
            colidem: false,
        };
        let outras = ["b".to_string()];
        let ok = com(FisicaDef::default(), vec![junta("b"), junta("")]);
        assert_eq!(problemas("a", &ok, &outras, None), []);
        let ruim = com(
            FisicaDef {
                massa: Some(0.0),
                ..Default::default()
            },
            vec![junta("sumiu")],
        );
        let codigos: Vec<String> = problemas("a", &ruim, &outras, None)
            .into_iter()
            .map(|p| p.codigo)
            .collect();
        assert_eq!(codigos, ["massa", "junta"]);
    }

    #[test]
    fn sem_mudanca_nao_ha_operacao() {
        let k = EntityKind::Emissor(Box::default());
        assert!(op_do_tipo("a", &k, &k.clone()).unwrap().is_none());
    }
}
