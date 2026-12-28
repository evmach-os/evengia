//! Matas por área (gerador `mata`): milhares de árvores com poucas formas partilhadas.
//!
//! As árvores ficam em setores de [`SETOR`] metros, cada um com quadras de [`QUADRA`]. De perto cada árvore é
//! desenhada no detalhe da distância dela; a meia distância, as de mesma forma da quadra saem juntas; longe, as do
//! setor inteiro. Quem tira os cartões da copa é o shader, aos poucos e pela distância de cada árvore, e da malha
//! só vai à placa o começo, com os cartões que ainda aparecem: nenhuma troca se vê.

use super::arvore::{Arvore, NaMata, Vento};
use super::fora::{Tabela, montar_arvore};
use super::{Ctx, Oficina, Saida};
use crate::scene::Pose;
use crate::tarefas::Vez;
use glam::{Mat4, Quat, Vec3};
use sim_core::{Aabb, Transform};
use std::ops::Range;
use std::sync::Arc;
use world::ext::mata::Plantio;

/// Lado do setor, m.
const SETOR: f32 = 256.0;

/// Lado da quadra, m.
const QUADRA: f32 = 64.0;

/// Até aqui cada árvore tem o detalhe da distância dela, m.
const UMA_A_UMA: f32 = 130.0;

/// Daqui em diante o setor sai inteiro, m.
const INTEIRO: f32 = 380.0;

/// Dentro disto a árvore fora da vista ainda faz sombra no que se vê, m.
const FAZ_SOMBRA: f32 = 50.0;

/// Malhas novas que sobem à placa por quadro com o jogo andando.
const ENVIO: usize = 2;

/// Montagens ao mesmo tempo com o jogo andando.
const EM_ANDAMENTO: usize = 3;

struct Grupo {
    forma: usize,
    arvores: Range<usize>,
}

struct Pedaco {
    limites: Aabb,
    grupos: Vec<Grupo>,
}

struct Setor {
    todo: Pedaco,
    quadras: Vec<Pedaco>,
}

/// Uma mata pronta para desenhar.
struct Posta {
    de: Arc<Plantio>,
    formas: Vec<Option<NaMata>>,
    setores: Vec<Setor>,
    /// Poses na ordem dos setores e na das quadras.
    por_setor: Vec<Pose>,
    por_quadra: Vec<Pose>,
    vento: Vento,
    /// Malhas já mandadas à placa.
    enviadas: usize,
}

/// Mata com as formas em montagem.
struct Chegando {
    de: Arc<Plantio>,
    /// `None` = ainda não veio.
    formas: Vec<Option<Option<Box<Arvore>>>>,
    /// As formas chegaram e as árvores estão sendo arrumadas.
    arrumando: bool,
    /// Número desta montagem, na chave dos pedidos.
    vez: u64,
}

/// O que a oficina entrega.
enum Feito {
    Forma(Option<Box<Arvore>>),
    Posta(Box<Posta>),
}

#[derive(Default)]
pub(super) struct Mata {
    postas: Vec<Posta>,
    chegando: Vec<Chegando>,
    oficina: Oficina<Feito>,
    pedidas: u64,
    faltam: usize,
}

fn casa(p: Vec3, lado: f32) -> (i32, i32) {
    ((p.z / lado).floor() as i32, (p.x / lado).floor() as i32)
}

impl Posta {
    fn nova(de: Arc<Plantio>, arvores: Vec<Option<Box<Arvore>>>) -> Self {
        let formas: Vec<Option<NaMata>> = arvores
            .iter()
            .map(|a| a.as_deref().and_then(Arvore::na_mata))
            .collect();
        let todas = &de.mata.arvores;
        let caixa = |k: u32| {
            let a = &todas[k as usize];
            let mut b = Aabb::EMPTY;
            if let Some(f) = &formas[usize::from(a.forma)] {
                b.grow(a.pe + Vec3::new(-f.raio, f.limites.min.y, -f.raio) * a.escala);
                b.grow(a.pe + Vec3::new(f.raio, f.limites.max.y, f.raio) * a.escala);
            }
            b
        };
        let pose = |k: u32| {
            let a = &todas[k as usize];
            let m = Mat4::from_scale_rotation_translation(
                Vec3::splat(a.escala),
                Quat::from_rotation_y(a.giro),
                a.pe,
            );
            let mut p = Pose::nova(m);
            if let Some(f) = &formas[usize::from(a.forma)] {
                let t = Arvore::tom_no_lugar(de.mata.formas[usize::from(a.forma)].seed, a.pe);
                p.cor = [t.x, t.y, t.z, f.cresce];
                p.params[3] = -f.piso;
            }
            p
        };
        // as árvores de cada pedaço juntas por forma, com as poses na mesma ordem
        let pedaco = |ids: &[u32], poses: &mut Vec<Pose>| {
            let mut limites = Aabb::EMPTY;
            let mut grupos: Vec<Grupo> = Vec::new();
            for &k in ids {
                let forma = usize::from(todas[k as usize].forma);
                let b = caixa(k);
                limites.grow(b.min);
                limites.grow(b.max);
                let ini = poses.len();
                poses.push(pose(k));
                match grupos.last_mut() {
                    Some(g) if g.forma == forma => g.arvores.end = ini + 1,
                    _ => grupos.push(Grupo {
                        forma,
                        arvores: ini..ini + 1,
                    }),
                }
            }
            Pedaco { limites, grupos }
        };
        let mut ids: Vec<u32> = (0..todas.len() as u32)
            .filter(|&k| formas[usize::from(todas[k as usize].forma)].is_some())
            .collect();
        let setor = |k: &u32| casa(todas[*k as usize].pe, SETOR);
        let quadra = |k: &u32| casa(todas[*k as usize].pe, QUADRA);
        let forma = |k: &u32| todas[*k as usize].forma;
        ids.sort_by_key(|k| (setor(k), quadra(k), forma(k), *k));
        let (mut por_setor, mut por_quadra) = (Vec::new(), Vec::new());
        let setores = ids
            .chunk_by(|a, b| setor(a) == setor(b))
            .map(|s| {
                let quadras = (s.chunk_by(|a, b| quadra(a) == quadra(b)))
                    .map(|q| pedaco(q, &mut por_quadra))
                    .collect();
                let mut s = s.to_vec();
                s.sort_by_key(|k| (forma(k), *k));
                Setor {
                    todo: pedaco(&s, &mut por_setor),
                    quadras,
                }
            })
            .collect();
        Self {
            de,
            formas,
            setores,
            por_setor,
            por_quadra,
            vento: Vento::default(),
            enviadas: 0,
        }
    }

    fn desenhar(&mut self, c: &Ctx<'_>, s: &mut Saida<'_>) {
        let balanco = (c.q.entidade(&self.de.id)).map_or_else(Default::default, |(_, x)| x.balanco);
        let vento = self.vento.seguir(&balanco, c.q.tempo_s);
        // sem instância nada é desenhado, mas a malha sobe e fica: chegar perto não trava o quadro
        let todas = self.formas.iter().flatten().flat_map(NaMata::todas);
        let ini = s.cena.poses.len();
        let aqui = c.camera.unwrap_or_default();
        let mut n = 0;
        for m in todas.take(if c.esperar || c.tapado {
            usize::MAX
        } else {
            self.enviadas + ENVIO
        }) {
            s.objeto(m.clone(), ini, 0, Aabb::new(aqui, aqui), false);
            n += 1;
        }
        self.enviadas = n;
        let aparece = |b: &Aabb| c.distancia(b) <= FAZ_SOMBRA || na_frente(c, b);
        for setor in self.setores.iter().filter(|x| aparece(&x.todo.limites)) {
            let d = c.distancia(&setor.todo.limites);
            if d >= INTEIRO {
                for g in &setor.todo.grupos {
                    let Some(f) = &self.formas[g.forma] else {
                        continue;
                    };
                    let copa = (f.copa.clone(), f.cartoes(d));
                    if copa.1 == 0 {
                        continue;
                    }
                    let ini = s.cena.poses.len();
                    s.cena
                        .poses
                        .extend_from_slice(&self.por_setor[g.arvores.clone()]);
                    let n = g.arvores.len() as u32;
                    s.parte_do_objeto(copa.0, copa.1, ini, n, setor.todo.limites, false);
                }
                continue;
            }
            for q in setor.quadras.iter().filter(|x| aparece(&x.limites)) {
                let d = c.distancia(&q.limites);
                for g in &q.grupos {
                    let Some(f) = &self.formas[g.forma] else {
                        continue;
                    };
                    if f.cartoes(d) == 0 {
                        continue;
                    }
                    let mut por = |arvores: Range<usize>, d: f32, limites: Aabb| {
                        let cartoes = f.cartoes(d);
                        if cartoes == 0 {
                            return;
                        }
                        let ini = s.cena.poses.len();
                        let n = arvores.len() as u32;
                        let com_vento = self.por_quadra[arvores].iter().map(|p| {
                            let mut p = *p;
                            // o balanço da malha é o do tamanho em que ela foi montada
                            let alto = p.linhas[1][1];
                            (p.estado[2], p.estado[3]) = (vento.x * alto, vento.z * alto);
                            p
                        });
                        s.cena.poses.extend(com_vento);
                        if let Some(m) = f.tronco(d) {
                            s.objeto(m.clone(), ini, n, limites, false);
                        }
                        s.parte_do_objeto(f.copa.clone(), cartoes, ini, n, limites, false);
                    };
                    if d > UMA_A_UMA {
                        por(g.arvores.clone(), d, q.limites);
                        continue;
                    }
                    for k in g.arvores.clone() {
                        let p = &self.por_quadra[k];
                        let e = p.linhas[1][1];
                        let pe = Vec3::new(p.linhas[0][3], p.linhas[1][3], p.linhas[2][3]);
                        let caixa = Aabb::new(
                            pe + Vec3::new(-f.raio, f.limites.min.y, -f.raio) * e,
                            pe + Vec3::new(f.raio, f.limites.max.y, f.raio) * e,
                        );
                        por(k..k + 1, c.distancia(&caixa), caixa);
                    }
                }
            }
        }
    }
}

/// A caixa pode estar na tela: um cone largo em volta do olhar.
fn na_frente(c: &Ctx<'_>, b: &Aabb) -> bool {
    /// Meio cone, rad: a diagonal da tela com o campo de visão mais aberto.
    const MEIO: f32 = 1.15;
    let (Some(olho), Some(frente)) = (c.camera, c.frente) else {
        return true;
    };
    let ate = (b.min + b.max) * 0.5 - olho;
    let raio = (b.max - b.min).length() * 0.5;
    let d = ate.length();
    d <= raio || frente.angle_between(ate) <= MEIO + (raio / d).asin()
}

impl Mata {
    /// (faltam, prontas)
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (self.faltam, self.oficina.feitas())
    }

    pub(super) fn extrair(
        &mut self,
        c: &Ctx<'_>,
        s: &mut Saida<'_>,
        tabela: impl FnOnce() -> Arc<Tabela>,
    ) {
        let matas = &c.q.matas;
        let em_dia = |de: &Arc<Plantio>| matas.iter().any(|m| Arc::ptr_eq(m, de));
        self.chegando.retain(|x| em_dia(&x.de));
        let conhece = |m: &Arc<Plantio>, l: &Self| {
            l.postas.iter().any(|p| Arc::ptr_eq(&p.de, m))
                || l.chegando.iter().any(|p| Arc::ptr_eq(&p.de, m))
        };
        for m in matas.iter() {
            if !conhece(m, self) {
                self.pedidas += 1;
                self.chegando.push(Chegando {
                    de: m.clone(),
                    formas: m.mata.formas.iter().map(|_| None).collect(),
                    arrumando: false,
                    vez: self.pedidas,
                });
            }
        }
        if !self.chegando.is_empty() {
            self.montar(c, tabela());
        }
        self.postas
            .retain(|p| matas.iter().any(|m| m.id == p.de.id));
        self.faltam = (self.chegando.iter())
            .map(|x| 1 + x.formas.iter().filter(|f| f.is_none()).count())
            .sum();
        for p in &mut self.postas {
            p.desenhar(c, s);
        }
    }

    fn montar(&mut self, c: &Ctx<'_>, t: Arc<Tabela>) {
        self.colher(false);
        self.pedir(c, &t);
        if c.esperar {
            // as formas, e depois as árvores arrumadas com elas
            for _ in 0..2 {
                self.colher(true);
                self.pedir(c, &t);
            }
            self.colher(true);
        }
    }

    fn pedir(&mut self, c: &Ctx<'_>, t: &Arc<Tabela>) {
        let teto = if c.esperar || c.tapado {
            usize::MAX
        } else {
            EM_ANDAMENTO
        };
        for x in &mut self.chegando {
            for (k, f) in x.formas.iter_mut().enumerate() {
                if f.is_some() {
                    continue;
                }
                let id = x.vez << 16 | k as u64;
                if self.oficina.falhou(id, id) {
                    *f = Some(None);
                    continue;
                }
                if self.oficina.em_andamento() >= teto {
                    break;
                }
                let (de, t) = (x.de.clone(), t.clone());
                self.oficina.pedir_na_vez(Vez::Perto, id, id, move || {
                    let usada = (de.mata.arvores.iter()).any(|a| usize::from(a.forma) == k);
                    let feita = usada
                        .then(|| montar_arvore(&de.mata.formas[k], &Transform::IDENTITY, &t, None))
                        .flatten();
                    Feito::Forma(feita.map(|a| Box::new(a.forma.partilhada(&a.poses))))
                });
            }
            if !x.arrumando && x.formas.iter().all(Option::is_some) {
                x.arrumando = true;
                let id = x.vez << 16 | ARRUMAR;
                let formas = (x.formas.iter_mut()).map(|f| f.take().flatten()).collect();
                x.formas.clear();
                let de = x.de.clone();
                self.oficina.pedir_na_vez(Vez::Perto, id, id, move || {
                    Feito::Posta(Box::new(Posta::nova(de, formas)))
                });
            }
        }
    }

    fn colher(&mut self, esperar: bool) {
        for (id, _, f) in self.oficina.colher(esperar) {
            let Some(k) = self.chegando.iter().position(|x| x.vez == id >> 16) else {
                continue;
            };
            match f {
                Feito::Forma(a) => {
                    if let Some(f) = self.chegando[k].formas.get_mut((id & 0xffff) as usize) {
                        *f = Some(a);
                    }
                }
                Feito::Posta(p) => {
                    self.chegando.remove(k);
                    // a versão anterior da mesma mata valia até aqui
                    self.postas.retain(|x| x.de.id != p.de.id);
                    self.postas.push(*p);
                }
            }
        }
    }
}

/// Lugar, na chave dos pedidos, da arrumação das árvores (as formas são menos que isso).
const ARRUMAR: u64 = 0xffff;

#[cfg(test)]
mod testes {
    use crate::scene::VisualMeshKind;
    use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

    fn mundo() -> World {
        let mut c: Scene = Scene::new("mata", sim_core::Dim::D3);
        let g = |id: &str, tipo: &str, p: &str| {
            SceneEntity::new(
                id,
                EntityKind::Gerador {
                    tipo: tipo.into(),
                    params: Value::from_ron(p).expect("parâmetros"),
                },
            )
        };
        c.entidades = vec![
            g("chao", "plano", r#"{"material": "terra"}"#),
            g(
                "mata",
                "mata",
                r#"{"seed": 3, "tamanho": [1600.0, 300.0], "clareiras": 0.2, "formas": 1, "especies": [
                    {"especie": "Pinheiro", "idades": [4.0]}, {"especie": "Betula", "idades": [6.0]}]}"#,
            ),
        ];
        World::from_scene(c, WorldOptions::default()).expect("mundo")
    }

    /// Nenhuma árvore some, perto ou longe, e a que está longe custa pouco.
    #[test]
    fn toda_arvore_aparece_e_a_de_longe_custa_pouco() {
        let w = mundo();
        let quantas = w
            .extension::<world::ext::mata::MataExtension>()
            .expect("extensão")
            .matas()[0]
            .mata
            .arvores
            .len();
        let mut cache = crate::ExtractCache::new();
        let mut ver = |x: f32| {
            let opts = crate::ExtractOptions {
                camera_position: Some(glam::Vec3::new(x, 2.0, 0.0)),
                esperar: true,
                ..Default::default()
            };
            crate::extract_scene(&w, &opts, &mut cache);
            let c = crate::extract_scene(&w, &opts, &mut cache);
            let copas = |c: &crate::RenderScene| -> (usize, usize) {
                (c.objetos.iter())
                    .filter(|o| o.malha.kind() == VisualMeshKind::Copa)
                    .fold((0, 0), |(n, v), o| {
                        let i = o.instancias as usize;
                        (n + i, v + i * o.indices as usize / 6 * 4)
                    })
            };
            // cada árvore é uma pose só
            for o in &c.objetos {
                if o.malha.kind() == VisualMeshKind::Copa {
                    assert_eq!(o.poses.end - o.poses.start, o.instancias);
                }
            }
            copas(&c)
        };
        let (dentro, muito) = ver(0.0);
        let (fora, pouco) = ver(-3400.0);
        println!("{quantas} árvores: {muito} vértices no meio, {pouco} a 2,6 km");
        assert!(quantas > 1000, "{quantas}");
        assert_eq!((dentro, fora), (quantas, quantas));
        assert!(pouco < quantas * 240, "{pouco} vértices");
    }
}
