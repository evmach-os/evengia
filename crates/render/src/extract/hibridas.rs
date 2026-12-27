//! Entidades híbridas do quadro: modelos, sprites, emissores, luzes e ícones. Os arquivos são
//! lidos fora da thread do quadro; até chegarem, a entidade não aparece (nos prints, espera).

use super::vestir::{Vestido, ajustar};
use super::{ExtractOptions, mao};
use crate::hibridos::{
    EmissorCena, FormaIcone, FormaLuz, IconeCena, LuzCena, MaterialTrocado, ModeloCena, SolCena,
    SpriteCena, Superficie, fatia, globais_dos_nos,
};
use crate::pendencias::PERTO;
use crate::scene::{Dim, Highlight, RenderScene};
use crate::tarefas::Vez;
use crossbeam_channel::{Receiver, unbounded};
use glam::{Mat4, Vec3};
use import::BancoModelos;
use import::modelo::carregar_textura;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use visual::{Modelo, Textura};
use world::EntityKind;
use world::quadro::{Faixa, InstanciaModelo, NO_DA_ARMA, NaMao, QuadroMundo, QuadroPar};
use world::scene::LightKind;

/// Intensidade 1 de uma luz `Ambiente`, em fração da luz do céu ao meio-dia.
const AMBIENTE: f32 = 0.3;

/// Maior lado de um objeto que se desfaz colado à lente, m. Parede, tronco e móvel grande nunca somem.
const PEQUENO_NA_LENTE: f32 = 1.0;

/// Arquivo pedido. `None` = a leitura falhou (já avisada no log).
enum Pedido<T> {
    Lendo(Receiver<Option<T>>),
    Pronto(Option<T>),
}

impl<T: Clone + Send + 'static> Pedido<T> {
    fn novo(vez: Vez, ler: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let (tx, rx) = unbounded();
        crate::tarefas::montar_na_vez(vez, move || {
            let r = ler().map_err(|e| tracing::warn!("{e}")).ok();
            // quem pediu pode ter fechado o projeto
            let _ = tx.send(r);
        });
        Self::Lendo(rx)
    }

    fn pegar(&mut self, esperar: bool) -> Option<T> {
        if let Self::Lendo(rx) = self {
            let r = if esperar {
                rx.recv().ok()
            } else {
                rx.try_recv().ok()
            };
            if let Some(r) = r {
                *self = Self::Pronto(r);
            }
        }
        match self {
            Self::Pronto(r) => r.clone(),
            Self::Lendo(_) => None,
        }
    }
}

/// Emissor acompanhado entre quadros.
#[derive(Default)]
struct Emissao {
    ligado_em: Option<f64>,
    desligado_em: Option<f64>,
    disparos: u32,
    rajadas: Vec<f64>,
}

/// Arquivos lidos do projeto e estado dos emissores.
#[derive(Default)]
pub(super) struct Acervo {
    banco: Option<Arc<BancoModelos>>,
    modelos: BTreeMap<String, Pedido<Arc<Modelo>>>,
    visuais: BTreeMap<String, Pedido<Arc<MaterialTrocado>>>,
    texturas: BTreeMap<String, Pedido<Arc<Textura>>>,
    emissoes: BTreeMap<String, Emissao>,
    /// Entidades com luz direcional de modelo, já avisadas no log.
    avisadas: BTreeSet<String>,
    sessao: u64,
    /// Arquivos de modelo e material de que se daria falta neste quadro.
    notados: BTreeSet<String>,
    pub(super) coplanares: super::coplanares::Coplanares,
    /// Aparência ajustada a cada corpo (`None` = não serve, já avisado) e de que modelo e corpo ela é.
    ajustes: BTreeMap<String, (Arc<Modelo>, sim_core::BodyId, Option<Vestido>)>,
    /// Corpos desenhados pela aparência neste quadro: a pele comum deles não entra.
    pub(super) vestidos: BTreeSet<String>,
    /// Nós do modelo preso à câmera no último quadro, no referencial dela.
    pub(super) nos_da_mao: Vec<(String, Mat4)>,
}

impl<T> Pedido<T> {
    /// O arquivo ainda está sendo lido.
    fn lendo(&self) -> bool {
        matches!(self, Self::Lendo(rx) if rx.is_empty())
    }
}

impl Acervo {
    /// (faltam, lidos): modelos e materiais; depois, imagens.
    pub(super) fn pendentes(&self) -> [(usize, usize); 2] {
        let conta = |v: Vec<bool>| {
            let faltam = v.iter().filter(|x| **x).count();
            (faltam, v.len() - faltam)
        };
        let modelos = (self.notados.iter()).filter_map(|c| {
            let m = self.modelos.get(c).map(Pedido::lendo);
            m.or_else(|| self.visuais.get(c).map(Pedido::lendo))
        });
        [
            conta(modelos.collect()),
            conta(self.texturas.values().map(Pedido::lendo).collect()),
        ]
    }

    fn abrir(&mut self, projeto: Option<&Path>) {
        if self.banco.as_ref().map(|b| b.raiz()) != projeto {
            *self = Self {
                banco: projeto.map(|p| Arc::new(BancoModelos::novo(p))),
                ..Self::default()
            };
        }
    }

    /// Relê os arquivos mudados no disco.
    pub(super) fn recarregar(&mut self, mudancas: &[import::AssetChanged]) {
        let Some(b) = &self.banco else {
            return;
        };
        for (caminho, r) in b.recarregar(mudancas) {
            match r {
                Ok(_) => {
                    self.modelos.remove(&caminho);
                    self.visuais.remove(&caminho);
                }
                Err(e) => tracing::warn!("{caminho}: {e}"),
            }
        }
        for m in mudancas {
            let c = m.path.to_string_lossy().replace('\\', "/");
            self.texturas.retain(|k, _| !k.eq_ignore_ascii_case(&c));
        }
    }

    pub(super) fn modelo(&mut self, caminho: &str, esperar: bool) -> Option<Arc<Modelo>> {
        self.modelo_a(caminho, true, esperar)
    }

    /// Conta este arquivo entre os que fazem falta.
    fn notar(&mut self, caminho: &str) {
        if !self.notados.contains(caminho) {
            self.notados.insert(caminho.to_string());
        }
    }

    fn modelo_a(&mut self, caminho: &str, perto: bool, esperar: bool) -> Option<Arc<Modelo>> {
        let vez = self.pedido_de(caminho, perto);
        let banco = self.banco.clone();
        if banco.is_none() && !caminho.starts_with("forma:") {
            return None;
        }
        self.modelos
            .entry(caminho.to_string())
            .or_insert_with(|| {
                let c = caminho.to_string();
                Pedido::novo(vez, move || match &banco {
                    Some(b) => b.modelo(&c).map_err(|e| e.to_string()),
                    None => import::modelo::carregar(Path::new("."), &c).map_err(|e| e.to_string()),
                })
            })
            .pegar(esperar)
    }

    /// O modelo foi pedido e ainda não chegou.
    fn lendo(&self, caminho: &str) -> bool {
        matches!(self.modelos.get(caminho), Some(Pedido::Lendo(_)))
    }

    fn pedido_de(&mut self, caminho: &str, perto: bool) -> Vez {
        if perto {
            self.notar(caminho);
            Vez::Perto
        } else {
            Vez::Longe
        }
    }

    fn visual(
        &mut self,
        caminho: &str,
        perto: bool,
        esperar: bool,
    ) -> Option<Arc<MaterialTrocado>> {
        let vez = self.pedido_de(caminho, perto);
        let banco = self.banco.clone()?;
        self.visuais
            .entry(caminho.to_string())
            .or_insert_with(|| {
                let c = caminho.to_string();
                Pedido::novo(vez, move || {
                    let v = banco.visual(&c).map_err(|e| e.to_string())?;
                    let mut material = v.material.clone();
                    // as texturas do arquivo usam o canal que as tangentes do modelo seguem
                    material.canais_uv = Default::default();
                    Ok(Arc::new(MaterialTrocado {
                        material,
                        texturas: v.texturas.iter().cloned().map(Arc::new).collect(),
                    }))
                })
            })
            .pegar(esperar)
    }

    fn textura(&mut self, caminho: &str, esperar: bool) -> Option<Arc<Textura>> {
        let banco = self.banco.clone()?;
        self.texturas
            .entry(caminho.to_string())
            .or_insert_with(|| {
                let c = caminho.to_string();
                Pedido::novo(Vez::Perto, move || {
                    carregar_textura(banco.raiz(), &c, true)
                        .map(|t| {
                            // sprite e efeito não repetem na borda
                            let mut t = Arc::unwrap_or_clone(t);
                            t.repetir = false;
                            Arc::new(t)
                        })
                        .map_err(|e| e.to_string())
                })
            })
            .pegar(esperar)
    }
}

/// Mistura linear, para matrizes de pele: a junta fica no lugar certo e o giro entre dois passos
/// é pequeno.
fn misturar(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    a * (1.0 - t) + b * t
}

/// Mistura de um nó: o giro segue o arco. A mistura linear encolhe o que gira muito entre dois
/// passos (uma roda a 126 km/h cai a 66% do tamanho no meio do caminho e parece quicar).
pub(crate) fn misturar_no(a: Mat4, b: Mat4, t: f32) -> Mat4 {
    let (ea, ra, pa) = a.to_scale_rotation_translation();
    let (eb, rb, pb) = b.to_scale_rotation_translation();
    let valido = ea.is_finite() && eb.is_finite() && ra.is_finite() && rb.is_finite();
    if !valido || ra.dot(rb).abs() > 0.9999 {
        return misturar(a, b, t);
    }
    Mat4::from_scale_rotation_translation(ea.lerp(eb, t), ra.slerp(rb, t), pa.lerp(pb, t))
}

/// Copia as matrizes do modelo para a cena, entre os dois passos.
fn matrizes(
    cena: &mut RenderScene,
    q: &QuadroMundo,
    antes: Option<(&QuadroMundo, Faixa)>,
    f: Faixa,
    alpha: f32,
    mistura: fn(Mat4, Mat4, f32) -> Mat4,
) -> Range<u32> {
    let agora = f.de(&q.matrizes);
    let ini = cena.matrizes.len() as u32;
    match antes.map(|(a, fa)| fa.de(&a.matrizes)) {
        Some(v) if v.len() == agora.len() => cena
            .matrizes
            .extend(v.iter().zip(agora).map(|(a, b)| mistura(*a, *b, alpha))),
        _ => cena.matrizes.extend_from_slice(agora),
    }
    ini..cena.matrizes.len() as u32
}

/// Nome do objeto na mão, como nos nós e poses do personagem: `assets/arma_arco.glb` = `arco`.
fn nome_da_arma(caminho: &str) -> &str {
    let nome = caminho.rsplit(['/', '\\']).next().unwrap_or_default();
    let nome = nome.split('.').next().unwrap_or_default();
    nome.strip_prefix("arma_").unwrap_or(nome)
}

/// Escala própria do nó, de 0 a 1: os clipes ligam e desligam por ela.
fn escala_do_no(modelo: &Modelo, globais: &[Mat4], i: usize) -> f32 {
    let pai = modelo.nos[i]
        .pai
        .map_or(1.0, |p| globais[p as usize].x_axis.length());
    (globais[i].x_axis.length() / pai.max(1e-6)).clamp(0.0, 1.0)
}

/// Nós da arma com a corda puxada até `mao` (no espaço da arma): `corda_cima` e `corda_baixo` nascem nas pontas do arco e
/// se encontram no meio; cada metade gira e estica até a mão. `None` = arma sem corda separada, desenhada em repouso.
fn puxar_corda(arma: &Modelo, mao: Vec3) -> Option<Vec<Mat4>> {
    let pontas = [arma.no("corda_cima")?, arma.no("corda_baixo")?];
    let mut globais = globais_dos_nos(arma, None);
    let origem = pontas.map(|i| globais[i].w_axis.truncate());
    let meio = (origem[0] + origem[1]) * 0.5;
    for (i, o) in pontas.into_iter().zip(origem) {
        let (Some(de), Some(para)) = ((meio - o).try_normalize(), (mao - o).try_normalize()) else {
            continue;
        };
        let estica = (mao - o).length() / (meio - o).length();
        // a metade corre no eixo Y do nó
        let escala = Mat4::from_scale(Vec3::new(1.0, estica, 1.0));
        let giro = Mat4::from_quat(glam::Quat::from_rotation_arc(de, para));
        let mut linear = globais[i];
        linear.w_axis = Vec3::ZERO.extend(1.0);
        globais[i] = Mat4::from_translation(o) * giro * linear * escala;
    }
    Some(globais)
}

/// Fecha as mãos no objeto `nome`, se o personagem traz a pose: `pega_<nome>` são os dedos e `bracos_<nome>` os braços, que
/// valem quanto a escala do nó `segura` (os clipes que usam os braços a encolhem). `bracos_<nome>_longe`, se houver, toma o
/// lugar de `bracos_<nome>` quanto a escala do nó `afasta`: é a pose de correr e agachar, quando as pernas sobem até as
/// mãos. Sem objeto, `pega_vazia` abre a mão.
fn pegar(modelo: &Modelo, globais: &mut [Mat4], nome: &str) {
    let pose = |nome: String| {
        let mut giros = vec![None; modelo.nos.len()];
        let canais = modelo.clipe(&nome).map(|i| &modelo.clipes[i].canais);
        for c in canais.into_iter().flatten() {
            if let (visual::Valores::Rotacao(v), Some(g)) =
                (&c.valores, giros.get_mut(c.no as usize))
            {
                *g = v.first().copied();
            }
        }
        giros
    };
    let bracos = pose(format!("bracos_{nome}"));
    let dedos = pose(format!("pega_{nome}"));
    if bracos.iter().chain(&dedos).all(Option::is_none) {
        return;
    }
    let longe = pose(format!("bracos_{nome}_longe"));
    let afasta = modelo
        .no("afasta")
        .map_or(0.0, |i| escala_do_no(modelo, globais, i));
    let braco = modelo
        .no("segura")
        .map_or(1.0, |i| escala_do_no(modelo, globais, i));
    let antes = globais.to_vec();
    for (i, no) in modelo.nos.iter().enumerate() {
        let pai = no.pai.map(|p| p as usize);
        let local = pai.map_or(antes[i], |p| antes[p].inverse() * antes[i]);
        let giro = dedos[i].map(|g| (g, 1.0)).or_else(|| {
            let perto = bracos[i]?;
            Some((longe[i].map_or(perto, |l| perto.slerp(l, afasta)), braco))
        });
        let local = match giro {
            Some((giro, peso)) => {
                let (e, r, t) = local.to_scale_rotation_translation();
                Mat4::from_scale_rotation_translation(e, r.slerp(giro, peso), t)
            }
            None => local,
        };
        globais[i] = pai.map_or(local, |p| globais[p] * local);
    }
}

/// Some com a arma que vem no corpo e devolve onde fica a que está na mão, no espaço do modelo.
/// `None` = o corpo não tem o nó [`NO_DA_ARMA`]. O nó `arma_mao_<nome>`, se houver, vale para aquele objeto.
fn empunhar(
    cena: &mut RenderScene,
    modelo: &Modelo,
    nos: &mut Range<u32>,
    pele: &mut Range<u32>,
    na_mao: &NaMao,
) -> Option<Mat4> {
    let no = modelo.no(NO_DA_ARMA)?;
    let nome = na_mao
        .objeto
        .as_ref()
        .map_or("vazia", |o| nome_da_arma(&o.caminho));
    let mut globais = if nos.start == nos.end {
        globais_dos_nos(modelo, None)
    } else {
        fatia(&cena.matrizes, nos).to_vec()
    };
    pegar(modelo, &mut globais, nome);
    let encaixe = modelo.no(&format!("{NO_DA_ARMA}_{nome}")).unwrap_or(no);
    let mao = *globais.get(encaixe)?;
    // o nó e o que está pendurado nele encolhem até sumir, como nas quedas
    let mut dentro = vec![false; modelo.nos.len()];
    for (i, n) in modelo.nos.iter().enumerate() {
        dentro[i] = i == no || n.pai.is_some_and(|p| dentro.get(p as usize) == Some(&true));
    }
    let some = Mat4::from_scale(Vec3::splat(1e-3));
    let ini = cena.matrizes.len() as u32;
    cena.matrizes.extend(
        modelo
            .esqueletos
            .iter()
            .flat_map(|e| e.juntas.iter().zip(&e.inversas))
            .map(|(j, inv)| {
                let m = globais.get(*j as usize).copied().unwrap_or_default();
                if dentro.get(*j as usize) == Some(&true) {
                    m * some * *inv
                } else {
                    m * *inv
                }
            }),
    );
    *pele = ini..cena.matrizes.len() as u32;
    let ini = cena.matrizes.len() as u32;
    cena.matrizes.extend(
        globais
            .iter()
            .zip(&dentro)
            .map(|(m, d)| if *d { *m * some } else { *m }),
    );
    *nos = ini..cena.matrizes.len() as u32;
    // o importador virou os dois modelos para -Z: a frente da arma (-Z) vai para onde o nó aponta em -Y e o alto, que é
    // a lâmina na de golpe, para -Z
    Some(mao * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2))
}

/// Destaque das entidades pedidas e das filhas.
pub(super) fn destaques(q: &QuadroMundo, opts: &ExtractOptions<'_>) -> BTreeMap<String, Highlight> {
    let mut out = BTreeMap::new();
    for (ids, h) in [
        (&opts.hovered, Highlight::Sobre),
        (&opts.selected, Highlight::Selecionado),
    ] {
        let mut fila: Vec<&str> = ids.iter().map(String::as_str).collect();
        while let Some(id) = fila.pop() {
            if out.get(id) == Some(&h) {
                continue;
            }
            out.insert(id.to_string(), h);
            if let Some(e) = q.entidades.get(id) {
                fila.extend(e.filhos.iter().map(String::as_str));
            }
        }
    }
    out
}

pub(super) fn chave_do_id(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Põe em cena a aparência dos corpos que têm uma. Se o arquivo não serve, fica a pele comum.
fn vestir_corpos(
    par: &QuadroPar,
    alpha: f32,
    opts: &ExtractOptions<'_>,
    acervo: &mut Acervo,
    destaque_de: &dyn Fn(u32) -> Highlight,
    cena: &mut RenderScene,
) {
    let q = &*par.atual;
    acervo.vestidos.clear();
    let mut vivos = BTreeSet::new();
    for (k, e) in q.entidades.lista.iter().enumerate() {
        let Some((corpo, caminho)) =
            (e.articulado.as_ref()).and_then(|a| Some((a, a.aparencia.as_ref()?)))
        else {
            continue;
        };
        vivos.insert(e.id.as_str());
        let inst = &corpo.instancia;
        // corpo que perdeu partículas volta a ser desenhado por elas
        if !inst.particles.iter().all(|&i| q.particulas.viva(i)) {
            continue;
        }
        let Some(modelo) = acervo.modelo(caminho, opts.esperar) else {
            // como nos modelos, nada aparece até o arquivo chegar: a pele comum piscaria antes da roupa
            if acervo.lendo(caminho) {
                acervo.vestidos.insert(e.id.clone());
            }
            continue;
        };
        let pronto = (acervo.ajustes.get(&e.id))
            .is_some_and(|(m, id, _)| Arc::ptr_eq(m, &modelo) && *id == inst.id);
        if !pronto {
            let v = ajustar(&modelo, inst, &corpo.def)
                .map_err(|m| {
                    tracing::warn!(
                        "'{}': a aparência '{caminho}' não serve neste corpo ({m}); fica a pele comum",
                        e.id
                    );
                })
                .ok();
            acervo
                .ajustes
                .insert(e.id.clone(), (modelo.clone(), inst.id, v));
        }
        let Some((_, _, Some(vestido))) = acervo.ajustes.get(&e.id) else {
            continue;
        };
        let ini = cena.matrizes.len() as u32;
        vestido.pele(inst, |i| par.particula(i, alpha), &mut cena.matrizes);
        cena.modelos.push(ModeloCena {
            pele: ini..cena.matrizes.len() as u32,
            chave: chave_do_id(&e.id),
            superficie: Superficie::Lisa,
            so_sombra: opts.primeira_pessoa == Some(&e.id),
            destaque: destaque_de(k as u32),
            ..ModeloCena::novo(modelo, Mat4::IDENTITY)
        });
        acervo.vestidos.insert(e.id.clone());
    }
    acervo.ajustes.retain(|id, _| vivos.contains(id.as_str()));
}

/// Preenche os modelos, sprites, emissores, luzes e ícones da cena.
#[allow(clippy::too_many_lines)]
pub(super) fn extrair(
    par: &QuadroPar,
    alpha: f32,
    opts: &ExtractOptions<'_>,
    acervo: &mut Acervo,
    destaque: &BTreeMap<String, Highlight>,
    cena: &mut RenderScene,
) {
    let q = &*par.atual;
    acervo.abrir(opts.projeto);
    acervo.notados.clear();
    let perto = |p: Vec3| opts.camera_position.is_none_or(|c| c.distance(p) <= PERTO);
    let lidos: Vec<Option<Arc<Modelo>>> = q
        .modelos
        .iter()
        .map(|m| {
            m.modelo.clone().or_else(|| {
                m.visivel
                    .then(|| {
                        let p = perto(m.pose.translation);
                        acervo.modelo_a(&m.def.caminho, p, opts.esperar)
                    })
                    .flatten()
            })
        })
        .collect();
    acervo.coplanares.atualizar(q, &lidos);
    cena.modelos.clear();
    cena.matrizes.clear();
    cena.pesos.clear();
    cena.sprites.clear();
    cena.emissores.clear();
    cena.luzes.clear();
    cena.icones.clear();
    let interpola = alpha != 1.0 && par.interpolavel();
    let pose = |i: u32, p: sim_core::Transform| {
        let mut p = if interpola {
            par.pose(i, alpha).unwrap_or(p)
        } else {
            p
        };
        // a cena guarda o giro com três casas: sem isto o tamanho mudaria um fio entre o quadro
        // interpolado e o exato, e tudo o que é fino piscaria
        if p.rotation.length_squared() > 1e-12 {
            p.rotation = p.rotation.normalize();
        }
        p
    };
    let id_de = |i: u32| q.entidades.lista.get(i as usize).map_or("", |e| &e.id);
    let destaque_de = |i: u32| destaque.get(id_de(i)).copied().unwrap_or_default();

    // ---------------------------------------------------------------- modelos
    let anteriores: BTreeMap<u32, &InstanciaModelo> = if interpola {
        par.anterior
            .modelos
            .iter()
            .map(|m| (m.entidade, m))
            .collect()
    } else {
        BTreeMap::new()
    };
    for (m, lido) in q.modelos.iter().zip(lidos).filter(|(m, _)| m.visivel) {
        let Some(modelo) = lido else {
            continue;
        };
        let antes = par
            .no_anterior(m.entidade)
            .filter(|_| interpola)
            .and_then(|k| anteriores.get(&k))
            .copied();
        let nos = matrizes(
            cena,
            q,
            antes.map(|a| (&*par.anterior, a.nos)),
            m.nos,
            alpha,
            misturar_no,
        );
        let pele = matrizes(
            cena,
            q,
            antes.map(|a| (&*par.anterior, a.pele)),
            m.pele,
            alpha,
            misturar,
        );
        let agora = m.pesos.de(&q.pesos);
        let ini = cena.pesos.len() as u32;
        match antes.map(|a| a.pesos.de(&par.anterior.pesos)) {
            Some(v) if v.len() == agora.len() => cena
                .pesos
                .extend(v.iter().zip(agora).map(|(a, b)| a + (b - a) * alpha)),
            _ => cena.pesos.extend_from_slice(agora),
        }
        let pesos = ini..cena.pesos.len() as u32;
        // trocas de material: o nome certo vence o `*`
        let mut trocas = BTreeMap::new();
        for (nome, arquivo) in &m.def.visuais {
            let Some(v) = acervo.visual(arquivo, perto(m.pose.translation), opts.esperar) else {
                continue;
            };
            if nome == "*" {
                // inclui as partes sem material (índice depois do último)
                for k in 0..=modelo.materiais.len() as u32 {
                    trocas.entry(k).or_insert_with(|| v.clone());
                }
            } else {
                for (k, x) in modelo.materiais.iter().enumerate() {
                    if x.nome.eq_ignore_ascii_case(nome) {
                        trocas.insert(k as u32, v.clone());
                    }
                }
            }
        }
        let p = pose(m.entidade, m.pose);
        let mut pele = pele;
        let mut nos = nos;
        let arma = m
            .na_mao
            .as_ref()
            .and_then(|n| empunhar(cena, &modelo, &mut nos, &mut pele, n));
        let tamanho = ((modelo.limites.max - modelo.limites.min) * p.scale.abs()).max_element();
        let some_perto =
            opts.some_perto && (m.def.personagem.is_some() || tamanho <= PEQUENO_NA_LENTE);
        cena.modelos.push(ModeloCena {
            modelo,
            some_perto,
            transform: Mat4::from_scale_rotation_translation(p.scale, p.rotation, p.translation),
            nos,
            pele,
            pesos,
            chave: chave_do_id(id_de(m.entidade)),
            cor: m.cor,
            // personagem tem pele e roupa: fica com o que o modelo traz
            superficie: if m.def.personagem.is_some() || m.def.veiculo.is_some() {
                Superficie::Lisa
            } else {
                Superficie::do_material(&m.def.material)
            },
            trocas,
            sem_sombra: m.def.sem_sombra,
            ordem: acervo.coplanares.de(m.entidade),
            na_camera: None,
            so_sombra: opts.primeira_pessoa == Some(id_de(m.entidade)),
            marcas: m.superficie.clone(),
            destaque: destaque_de(m.entidade),
        });
        let Some((na_mao, objeto)) = arma.zip(m.na_mao.as_ref().and_then(|n| n.objeto.as_ref()))
        else {
            continue;
        };
        if let Some(modelo) = acervo.modelo(&objeto.caminho, opts.esperar) {
            let corpo = &cena.modelos[cena.modelos.len() - 1];
            // o nó `corda` do corpo, enquanto os dedos a seguram
            let globais = fatia(&cena.matrizes, &corpo.nos);
            let corda = corpo
                .modelo
                .no("corda")
                .filter(|i| escala_do_no(&corpo.modelo, globais, *i) > 0.5)
                .and_then(|i| {
                    let mao = globais[i].w_axis.truncate();
                    puxar_corda(&modelo, na_mao.inverse().transform_point3(mao))
                });
            let ini = cena.matrizes.len() as u32;
            cena.matrizes.extend(corda.into_iter().flatten());
            let arma = ModeloCena {
                nos: ini..cena.matrizes.len() as u32,
                chave: chave_do_id(id_de(m.entidade)).wrapping_add(1),
                sem_sombra: corpo.sem_sombra,
                so_sombra: corpo.so_sombra,
                some_perto: corpo.some_perto,
                destaque: corpo.destaque,
                ordem: corpo.ordem,
                cor: objeto.cor.unwrap_or([1.0; 4]),
                ..ModeloCena::novo(modelo, corpo.transform * na_mao)
            };
            cena.modelos.push(arma);
        }
    }

    vestir_corpos(par, alpha, opts, acervo, &destaque_de, cena);
    mao::extrair(cena, opts, acervo);
    cena.luzes.extend(opts.luzes_extras.iter().cloned());

    // ---------------------------------------------------------------- sprites
    for s in q.sprites.iter().filter(|s| s.visivel) {
        let Some(textura) = acervo.textura(&s.def.imagem, opts.esperar) else {
            continue;
        };
        let p = pose(s.entidade, s.pose);
        let mut uv = SpriteCena::uv_da_folha(s.def.folha, s.quadro);
        if s.espelhado {
            uv.swap(0, 2);
        }
        cena.sprites.push(SpriteCena {
            textura,
            centro: p.translation,
            direita: p.rotation * Vec3::X * (s.def.tamanho.x * 0.5 * p.scale.x),
            cima: p.rotation * Vec3::Y * (s.def.tamanho.y * 0.5 * p.scale.y),
            uv,
            cor: s.cor,
            camada: s.def.camada,
            voltado: s.def.voltado && q.dim == Dim::D3,
            destaque: destaque_de(s.entidade),
        });
    }

    // ---------------------------------------------------------------- emissores
    if acervo.sessao != q.sessao {
        acervo.sessao = q.sessao;
        acervo.emissoes.clear();
    }
    let agora = q.tempo_s;
    let desenhado = if interpola {
        agora - f64::from(q.dt) * f64::from(1.0 - alpha)
    } else {
        agora
    };
    let mut vistos = BTreeSet::new();
    for e in &q.emissores {
        let id = id_de(e.entidade).to_string();
        let vida = f64::from(e.def.vida.0.max(e.def.vida.1));
        let em = acervo.emissoes.entry(id.clone()).or_default();
        atualizar_emissao(
            em,
            e.ativo,
            e.desde_s,
            e.disparos,
            e.def.rajada,
            agora,
            vida,
        );
        let (ligado_em, desligado_em, rajadas) =
            (em.ligado_em, em.desligado_em, em.rajadas.clone());
        let chave = chave_do_id(&id);
        vistos.insert(id);
        let vivo = !rajadas.is_empty()
            || ligado_em.is_some_and(|_| desligado_em.is_none_or(|d| agora - d <= vida));
        // o emissor marcado como chama é desenhado com as outras
        let vira_chama = opts.chamas != super::ModoChamas::Desligadas
            && super::chamas::chama_do_emissor(q, e).is_some();
        if !vivo || vira_chama {
            continue;
        }
        let textura = if e.def.imagem.is_empty() {
            None
        } else {
            match acervo.textura(&e.def.imagem, opts.esperar) {
                Some(t) => Some(t),
                None => continue,
            }
        };
        cena.emissores.push(EmissorCena {
            chave,
            def: e.def.clone(),
            textura,
            transform: pose(e.entidade, e.pose),
            tempo: desenhado,
            ligado_em,
            desligado_em,
            rajadas,
            seguidas: None,
            estilo: Default::default(),
        });
    }
    acervo.emissoes.retain(|k, _| vistos.contains(k));

    luzes(par, alpha, &mut acervo.avisadas, cena);

    // ---------------------------------------------------------------- ícones do editor
    if opts.icones {
        for (k, e) in q.entidades.lista.iter().enumerate() {
            let Some(def) = e.def.as_deref() else {
                continue;
            };
            let (forma, cor) = match &def.kind {
                // com `props.visual`, o marcador é desenhado de verdade
                EntityKind::Marcador { tipo, .. } if e.modelo.is_none() && e.sprite.is_none() => {
                    match tipo.as_str() {
                        "som" | "audio" | "musica" => (FormaIcone::Som, [0.35, 0.7, 1.0, 1.0]),
                        "jogador" | "nascimento" | "spawn" => {
                            (FormaIcone::Nascimento, [0.3, 0.9, 0.35, 1.0])
                        }
                        _ => (FormaIcone::Marcador, [1.0, 0.75, 0.2, 1.0]),
                    }
                }
                EntityKind::Luz(l) => (
                    FormaIcone::Luz,
                    [l.cor[0].max(0.2), l.cor[1].max(0.2), l.cor[2].max(0.2), 1.0],
                ),
                EntityKind::Camera(_) => (FormaIcone::Camera, [0.85, 0.85, 0.9, 1.0]),
                EntityKind::Emissor(_) | EntityKind::Fonte(_) => {
                    (FormaIcone::Emissor, [0.9, 0.5, 1.0, 1.0])
                }
                _ => continue,
            };
            let Some(s) = q.estados.get(k) else {
                continue;
            };
            cena.icones.push(IconeCena {
                forma,
                posicao: pose(k as u32, s.pose).translation,
                cor,
                lado_px: 26.0,
                destaque: destaque_de(k as u32),
            });
        }
    }
}

/// Luzes do quadro. As de modelo têm pose própria (a do nó): a interpolação da dona entra só como a
/// diferença entre a pose dela no quadro e no passo.
fn luzes(par: &QuadroPar, alpha: f32, avisadas: &mut BTreeSet<String>, cena: &mut RenderScene) {
    let q = &*par.atual;
    cena.luzes.clear();
    cena.sol = None;
    cena.ambiente = Vec3::ZERO;
    for l in q.luzes.iter().filter(|l| l.ligada) {
        let (mut posicao, mut rotacao) = (l.pose.translation, l.pose.rotation);
        if let Some(dona) = q.estados.get(l.entidade as usize).map(|s| s.pose)
            && let Some(agora) = par.pose(l.entidade, alpha)
        {
            let giro = agora.rotation * dona.rotation.inverse();
            posicao = agora.translation + giro * (posicao - dona.translation);
            rotacao = giro * rotacao;
        }
        let cor = Vec3::from_array(l.def.cor);
        let frente = rotacao * Vec3::NEG_Z;
        let forma = match l.def.tipo {
            LightKind::Sol => {
                let Some(e) = q.entidades.lista.get(l.entidade as usize) else {
                    continue;
                };
                let da_cena = e
                    .def
                    .as_deref()
                    .is_some_and(|d| matches!(d.kind, EntityKind::Luz(_)));
                if !da_cena {
                    // o arquivo do modelo não manda no sol do mundo
                    if avisadas.insert(e.id.clone()) {
                        tracing::warn!(
                            "{}: luz direcional dentro do modelo ignorada (o sol é da cena)",
                            e.id
                        );
                    }
                    continue;
                }
                // a primeira ligada, em ordem de id
                cena.sol.get_or_insert(SolCena {
                    direcao: (!l.def.acompanha_sol).then_some(-frente),
                    cor: cor * l.intensidade.max(0.0),
                    sombras: l.def.sombras,
                });
                continue;
            }
            LightKind::Ambiente => {
                cena.ambiente += cor * l.intensidade.max(0.0) * AMBIENTE;
                continue;
            }
            LightKind::Ponto => FormaLuz::Ponto,
            LightKind::Holofote => FormaLuz::Holofote,
        };
        cena.luzes.push(LuzCena {
            forma,
            posicao,
            direcao: frente,
            cor,
            intensidade: l.intensidade,
            alcance: l.def.alcance,
            angulo_deg: l.def.angulo_deg,
            interno_deg: l.interno_deg,
            sombras: l.def.sombras,
        });
    }
}

/// Atualiza um emissor com o que o passo publicou.
fn atualizar_emissao(
    em: &mut Emissao,
    ativo: bool,
    desde: f64,
    disparos: u32,
    rajada: u32,
    agora: f64,
    vida: f64,
) {
    if ativo {
        // religado (ou com outro começo): recomeça a contagem
        if em.desligado_em.is_some() || em.ligado_em != Some(desde) {
            em.ligado_em = Some(desde);
            em.desligado_em = None;
            if rajada > 0 {
                em.rajadas.push(desde);
            }
        }
    } else if em.ligado_em.is_some() && em.desligado_em.is_none() {
        em.desligado_em = Some(agora);
    }
    if disparos > em.disparos && rajada > 0 {
        em.rajadas.push(agora);
    }
    em.disparos = disparos;
    em.rajadas.retain(|t| agora - t <= vida);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::Transform;
    use std::f32::consts::FRAC_PI_2;
    use world::quadro::{EntidadeQuadro, EntidadesQuadro, EstadoEntidade, InstanciaLuz};
    use world::scene::LightDef;

    /// Roda a 180 km/h (138° por passo): em nenhum instante da mistura muda de tamanho nem sai do
    /// eixo, e gira sempre para a frente.
    #[test]
    fn roda_rapida_nao_encolhe_entre_passos() {
        let eixo = Vec3::new(0.8, 0.35, -1.3);
        let passo = 138f32.to_radians();
        let a = Mat4::from_rotation_translation(glam::Quat::from_rotation_x(-0.4), eixo);
        let b = Mat4::from_rotation_translation(glam::Quat::from_rotation_x(-0.4 - passo), eixo);
        let borda = Vec3::Y * 0.345;
        let mut antes = 0.0;
        for k in 1..=10 {
            let m = misturar_no(a, b, k as f32 / 10.0);
            let p = m.transform_point3(borda) - eixo;
            assert!(
                (p.length() - 0.345).abs() < 1e-4,
                "raio {} em {k}",
                p.length()
            );
            let giro = (a.transform_point3(borda) - eixo).angle_between(p);
            assert!(giro > antes, "a roda voltou em {k}");
            antes = giro;
        }
        // a mistura antiga encolhia
        let velha = misturar(a, b, 0.5).transform_point3(borda) - eixo;
        assert!(velha.length() < 0.5 * 0.345);
    }

    #[test]
    fn emissor_liga_dispara_e_desliga() {
        let mut e = Emissao::default();
        atualizar_emissao(&mut e, true, 2.0, 0, 5, 2.0, 1.0);
        assert_eq!((e.ligado_em, e.rajadas.clone()), (Some(2.0), vec![2.0]));
        atualizar_emissao(&mut e, true, 2.0, 0, 5, 2.5, 1.0);
        assert_eq!(e.rajadas.len(), 1);
        atualizar_emissao(&mut e, true, 2.0, 1, 5, 2.6, 1.0);
        assert_eq!(e.rajadas, vec![2.0, 2.6]);
        atualizar_emissao(&mut e, false, 2.0, 1, 5, 3.4, 1.0);
        assert_eq!((e.desligado_em, e.rajadas.clone()), (Some(3.4), vec![2.6]));
        atualizar_emissao(&mut e, true, 5.0, 1, 5, 5.0, 1.0);
        assert_eq!((e.ligado_em, e.desligado_em), (Some(5.0), None));
        assert_eq!(e.rajadas, vec![5.0]);
    }

    fn entidade(id: &str, kind: EntityKind) -> Arc<EntidadeQuadro> {
        let def = world::scene::SceneEntity {
            id: id.into(),
            nome: String::new(),
            tags: Vec::new(),
            transform: Default::default(),
            kind,
            quando: None,
            chance: None,
        };
        Arc::new(EntidadeQuadro {
            id: id.into(),
            revisao: 1,
            nome: String::new(),
            tipo: def.kind.name().into(),
            tags: Vec::new(),
            grupo: None,
            filhos: Vec::new(),
            corpo: sim_core::BodyId::NONE,
            props: Default::default(),
            def: Some(Arc::new(def)),
            pecas: None,
            articulado: None,
            modelo: None,
            sprite: None,
            emissor: None,
            luz: None,
        })
    }

    fn luz(entidade: u32, tipo: LightKind, pose: Transform) -> InstanciaLuz {
        InstanciaLuz {
            entidade,
            def: Arc::new(LightDef {
                tipo,
                ..Default::default()
            }),
            pose,
            interno_deg: None,
            intensidade: 1.0,
            ligada: true,
        }
    }

    /// Dois passos seguidos com uma entidade que vai de `a` para `b`.
    fn par(e: Arc<EntidadeQuadro>, a: Transform, b: Transform, l: Vec<InstanciaLuz>) -> QuadroPar {
        let quadro = |passo, pose, luzes| {
            let mut q = QuadroMundo {
                passo,
                luzes,
                ..Default::default()
            };
            q.entidades.dado = Arc::new(EntidadesQuadro {
                lista: vec![e.clone()],
            });
            q.estados.push(EstadoEntidade {
                pose,
                vivo: true,
                ..Default::default()
            });
            Arc::new(q)
        };
        QuadroPar {
            anterior: quadro(1, a, Vec::new()),
            atual: quadro(2, b, l),
            ..Default::default()
        }
    }

    fn em(t: Vec3, guinada: f32) -> Transform {
        Transform {
            translation: t,
            rotation: glam::Quat::from_rotation_y(guinada),
            ..Default::default()
        }
    }

    #[test]
    fn luzes_do_modelo_ficam_nos_nos_dele() {
        // dois faróis a 1 m do centro, num carro que anda 2 m e gira 90 graus no passo
        let e = entidade("carro", EntityKind::Modelo(Default::default()));
        let (a, b) = (Transform::default(), em(Vec3::X * 2.0, FRAC_PI_2));
        let no = |x: f32| em(b.translation + b.rotation * Vec3::X * x, FRAC_PI_2);
        let farois = vec![
            luz(0, LightKind::Holofote, no(1.0)),
            luz(0, LightKind::Ponto, no(-1.0)),
        ];
        let p = par(e, a, b, farois);
        assert!(p.interpolavel());
        for alpha in [0.0, 0.5, 1.0] {
            let mut cena = RenderScene::default();
            luzes(&p, alpha, &mut BTreeSet::new(), &mut cena);
            assert_eq!(cena.luzes.len(), 2);
            let dona = p.pose(0, alpha).expect("entidade do quadro");
            for (l, x) in cena.luzes.iter().zip([1.0, -1.0]) {
                let certo = dona.translation + dona.rotation * Vec3::X * x;
                assert!((l.posicao - certo).length() < 1e-4, "alpha {alpha}");
                assert!((l.direcao - dona.rotation * Vec3::NEG_Z).length() < 1e-4);
            }
        }
    }

    #[test]
    fn direcional_de_modelo_nao_vira_sol() {
        let fica = Transform::default();
        let sol = |kind| {
            let l = vec![luz(0, LightKind::Sol, fica)];
            let p = par(entidade("a", kind), fica, fica, l);
            let (mut cena, mut avisos) = (RenderScene::default(), BTreeSet::new());
            luzes(&p, 1.0, &mut avisos, &mut cena);
            assert!(cena.luzes.is_empty());
            (cena.sol.is_some(), avisos.len())
        };
        assert_eq!(sol(EntityKind::Modelo(Default::default())), (false, 1));
        assert_eq!(sol(EntityKind::Luz(LightDef::default())), (true, 0));
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Corpo com a mão a 1 m e a arma dela, que é uma junta: a de dentro do corpo some, a mão fica onde estava e a
    /// arma aponta para onde o antebraço aponta, com a lâmina (o alto dela) para a frente.
    #[test]
    fn a_arma_do_corpo_da_lugar_a_da_mao() {
        let no = |nome: &str, pai| visual::No {
            nome: nome.into(),
            pai,
            local: sim_core::Transform {
                translation: Vec3::X,
                ..Default::default()
            },
            malha: None,
            esqueleto: None,
            luz: None,
            pesos: Vec::new(),
        };
        let inversas = vec![
            Mat4::from_translation(-Vec3::X),
            Mat4::from_translation(-2.0 * Vec3::X),
        ];
        let modelo = Modelo {
            nos: vec![no("mao_d", None), no(NO_DA_ARMA, Some(0))],
            esqueletos: vec![visual::Esqueleto {
                nome: String::new(),
                juntas: vec![0, 1],
                inversas,
            }],
            ..Default::default()
        };
        let mut cena = RenderScene::default();
        let (mut nos, mut pele) = (0..0, 0..0);
        let na_mao = NaMao {
            objeto: None,
            de_tiro: true,
        };
        let m = empunhar(&mut cena, &modelo, &mut nos, &mut pele, &na_mao).expect("tem o nó");
        assert!((m.transform_point3(Vec3::ZERO) - 2.0 * Vec3::X).length() < 1e-6);
        assert!((m.transform_vector3(Vec3::NEG_Z) + Vec3::Y).length() < 1e-6);
        assert!((m.transform_vector3(Vec3::Y) + Vec3::Z).length() < 1e-6);
        let pele = fatia(&cena.matrizes, &pele);
        let ponta = Vec3::new(2.0, -0.5, 0.0);
        assert!((pele[0].transform_point3(ponta) - ponta).length() < 1e-6);
        assert!((pele[1].transform_point3(ponta) - 2.0 * Vec3::X).length() < 1e-3);
        // sem o nó, nada muda
        let liso = Modelo::default();
        assert!(empunhar(&mut cena, &liso, &mut (0..0), &mut (0..0), &na_mao).is_none());
    }

    /// Dedo e braço vão para a pose do objeto; com `segura` encolhido, o clipe fica com o braço.
    #[test]
    fn a_mao_fecha_no_objeto() {
        let no = |nome: &str, pai| visual::No {
            nome: nome.into(),
            pai,
            local: sim_core::Transform {
                translation: Vec3::X,
                ..Default::default()
            },
            malha: None,
            esqueleto: None,
            luz: None,
            pesos: Vec::new(),
        };
        let giro = |no, graus: f32| visual::Canal {
            no,
            interpolacao: visual::Interpolacao::Linear,
            tempos: vec![0.0],
            valores: visual::Valores::Rotacao(vec![glam::Quat::from_rotation_z(
                graus.to_radians(),
            )]),
        };
        let clipe = |nome: &str, canais| visual::Clipe {
            nome: nome.into(),
            duracao: 0.0,
            canais,
        };
        let modelo = Modelo {
            nos: vec![
                no("braco", None),
                no("dedo", Some(0)),
                no("ponta", Some(1)),
                no("segura", None),
                no("afasta", None),
            ],
            clipes: vec![
                clipe("pega_arco", vec![giro(1, 90.0)]),
                clipe("bracos_arco", vec![giro(0, 90.0)]),
                clipe("bracos_arco_longe", vec![giro(0, 180.0)]),
            ],
            ..Default::default()
        };
        assert_eq!(nome_da_arma("assets/arma_arco.glb"), "arco");
        let solto = globais_dos_nos(&modelo, None);
        let ponta_a = |escala: f32, afasta: f32, nome: &str| {
            let mut g = solto.clone();
            g[3] *= Mat4::from_scale(Vec3::splat(escala));
            g[4] *= Mat4::from_scale(Vec3::splat(afasta));
            pegar(&modelo, &mut g, nome);
            g[2].w_axis.truncate()
        };
        let ponta = |escala: f32, nome: &str| ponta_a(escala, 1e-3, nome);
        // braço em (1,0,0) virado para +Y, dedo em (1,1,0) virado para -X
        assert!((ponta(1.0, "arco") - Vec3::new(0.0, 1.0, 0.0)).length() < 5e-3);
        // sem o braço: dedo em (2,0,0) virado para +Y
        assert!((ponta(1e-3, "arco") - Vec3::new(2.0, 1.0, 0.0)).length() < 5e-3);
        assert!((ponta(1.0, "espada") - Vec3::new(3.0, 0.0, 0.0)).length() < 1e-5);
        // afastado: braço virado para -X, dedo em (0,0,0) virado para -Y
        let longe = ponta_a(1.0, 1.0, "arco");
        assert!((longe - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-5);
    }

    /// A corda vai até a mão nas duas metades, fica reta com a mão no meio, e arma sem corda separada não muda.
    #[test]
    fn a_corda_acompanha_a_mao() {
        let no = |nome: &str, y| visual::No {
            nome: nome.into(),
            pai: None,
            local: sim_core::Transform {
                translation: Vec3::new(0.0, y, -0.2),
                ..Default::default()
            },
            malha: None,
            esqueleto: None,
            luz: None,
            pesos: Vec::new(),
        };
        let arco = Modelo {
            nos: vec![
                no("arma", 0.0),
                no("corda_cima", 0.5),
                no("corda_baixo", -0.5),
            ],
            ..Default::default()
        };
        let mao = Vec3::new(0.05, 0.02, 0.3);
        let g = puxar_corda(&arco, mao).expect("tem corda");
        for (i, fim) in [(1, -0.5), (2, 0.5)] {
            assert!((g[i].transform_point3(Vec3::Y * fim) - mao).length() < 1e-5);
            assert!((g[i].w_axis.truncate() - arco.nos[i].local.translation).length() < 1e-6);
        }
        let repouso = globais_dos_nos(&arco, None);
        assert_eq!(g[0], repouso[0]);
        let reta = puxar_corda(&arco, Vec3::new(0.0, 0.0, -0.2)).expect("tem corda");
        assert!(
            reta.iter()
                .zip(&repouso)
                .all(|(a, b)| a.abs_diff_eq(*b, 1e-5))
        );
        assert!(puxar_corda(&Modelo::default(), mao).is_none());
    }
}
