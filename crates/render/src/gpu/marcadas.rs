//! Amassados e sujeira dos modelos (docs/CONTRATO-SUPERFICIES.md). Só quem está marcado paga: ganha vértices
//! próprios, já amassados e com o índice da célula de cada um, refeitos quando a forma muda; a sujeira vai num
//! bloco de células por instância, 16 bytes cada, lido no vértice.

use super::types::ModeloVertex;
use glam::{Mat4, Vec3};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use visual::{Modelo, Parte};
use world::ext::rigidos::superficies::{MapaSuperficie, SuperficieQuadro};

/// Célula de cada vértice de uma parte.
struct Vertices {
    /// Segura o mapa: o endereço dele é a chave.
    _mapa: Arc<MapaSuperficie>,
    celulas: Arc<Vec<u32>>,
    /// Onde está a chapa da parte, no modelo em repouso. Roda e vidro não têm: a batida não os move.
    chapa: Option<Caixa>,
    uso: u64,
}

/// Menor e maior canto.
type Caixa = (Vec3, Vec3);

/// Mapa, nó, nível e parte.
type ChaveCelulas = (usize, u32, u32, u32);

#[derive(Default)]
pub(crate) struct Marcadas {
    /// Células de todas as instâncias do quadro. A posição 0 é a limpa.
    pub(crate) celulas: Vec<[u32; 4]>,
    /// Célula de cada vértice, por parte: achar uma a uma é caro, e o mapa não muda.
    vertices: BTreeMap<ChaveCelulas, Vertices>,
    quadro: u64,
}

impl Marcadas {
    pub(crate) fn comecar(&mut self) {
        self.quadro += 1;
        self.celulas.clear();
        self.celulas.push([0; 4]);
        let q = self.quadro;
        if q.is_multiple_of(64) {
            self.vertices.retain(|_, v| v.uso + 600 > q);
        }
    }

    /// Põe as células de uma instância e devolve onde começam (0 = sem sujeira).
    pub(crate) fn por(&mut self, s: &SuperficieQuadro) -> u32 {
        if s.celulas.is_empty() {
            return 0;
        }
        let ini = self.celulas.len() as u32;
        self.celulas
            .extend(s.celulas.iter().map(|c| bytemuck::cast::<_, [u32; 4]>(*c)));
        ini
    }

    /// Célula de cada vértice da parte, e onde está a chapa dela.
    pub(crate) fn da_parte(
        &mut self,
        m: &Modelo,
        no: usize,
        repouso: &Mat4,
        parte: &Parte,
        nivel: (u32, u32),
        s: &SuperficieQuadro,
    ) -> (Arc<Vec<u32>>, Option<Caixa>) {
        let ch = (Arc::as_ptr(&s.mapa) as usize, no as u32, nivel.0, nivel.1);
        let q = self.quadro;
        let e = self.vertices.entry(ch).or_insert_with(|| {
            let c = s.mapa.celulas_dos_vertices(m, no, parte);
            let na_chapa = parte.posicoes.iter().zip(&c).filter(|x| na_chapa(s, *x.1));
            let chapa = na_chapa.fold(None, |a: Option<Caixa>, (p, _)| {
                let p = repouso.transform_point3(*p);
                Some(a.map_or((p, p), |(min, max)| (min.min(p), max.max(p))))
            });
            Vertices {
                chapa,
                _mapa: s.mapa.clone(),
                celulas: Arc::new(c),
                uso: q,
            }
        });
        e.uso = q;
        (e.celulas.clone(), e.chapa)
    }

    /// A parte tem chapa onde a grade mexeu: só então os vértices dela são de um objeto só. Os outros servem a
    /// todos os objetos do mesmo mapa.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn amassada(
        &mut self,
        m: &Modelo,
        no: usize,
        repouso: &Mat4,
        parte: &Parte,
        nivel: (u32, u32),
        s: &SuperficieQuadro,
        mexida: Option<Caixa>,
    ) -> bool {
        let Some((min, max)) = mexida else {
            return false;
        };
        let (_, chapa) = self.da_parte(m, no, repouso, parte, nivel, s);
        chapa.is_some_and(|(a, b)| a.cmple(max).all() && b.cmpge(min).all())
    }

    /// Ajusta os vértices de uma parte: o índice da célula em todos e, na carroceria, o amassado.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn marcar(
        &mut self,
        v: &mut [ModeloVertex],
        m: &Modelo,
        no: usize,
        repouso: &Mat4,
        parte: &Parte,
        nivel: (u32, u32),
        s: &SuperficieQuadro,
        mexida: Option<Caixa>,
    ) {
        let (celulas, _) = self.da_parte(m, no, repouso, parte, nivel, s);
        for (x, c) in v.iter_mut().zip(celulas.iter()) {
            x.celula = *c;
        }
        let Some((min, max)) = mexida else {
            return;
        };
        let volta = repouso.inverse();
        // meio intervalo da grade: a normal segue a cova, não o ruído
        let h = s.mapa.controle.passo * 0.25;
        // vários carros batem no mesmo instante: dividido, o quadro não atrasa
        let pares = v.par_iter_mut().zip(celulas.par_iter()).with_min_len(256);
        pares.for_each(|(x, c)| {
            if !na_chapa(s, *c) {
                return;
            }
            let p = repouso.transform_point3(Vec3::from_array(x.position));
            // a batida pega um canto: o resto da lataria não paga pela conta da grade
            if p.cmplt(min).any() || p.cmpgt(max).any() {
                return;
            }
            let d = |q: Vec3| s.mapa.deslocamento(&s.controle, q);
            let aqui = d(p);
            let eixo = |e: Vec3| (d(p + e) - d(p - e)) / (2.0 * e.length());
            let (dx, dy, dz) = (
                eixo(Vec3::X * h.x),
                eixo(Vec3::Y * h.y),
                eixo(Vec3::Z * h.z),
            );
            if aqui == Vec3::ZERO && dx == Vec3::ZERO && dy == Vec3::ZERO && dz == Vec3::ZERO {
                return;
            }
            x.position = volta.transform_point3(p + aqui).to_array();
            let j = glam::Mat3::from_cols(Vec3::X + dx, Vec3::Y + dy, Vec3::Z + dz);
            let n = repouso.transform_vector3(Vec3::from_array(x.normal));
            // cofatores: a normal certa mesmo onde a chapa dobrou quase toda
            let cof = glam::Mat3::from_cols(
                j.y_axis.cross(j.z_axis),
                j.z_axis.cross(j.x_axis),
                j.x_axis.cross(j.y_axis),
            );
            let n = volta.transform_vector3(cof * n);
            if let Some(n) = n.try_normalize() {
                x.normal = n.to_array();
            }
        });
    }
}

fn na_chapa(s: &SuperficieQuadro, celula: u32) -> bool {
    let c = s.mapa.celulas.get(celula as usize);
    c.is_some_and(|c| s.mapa.na_chapa(c.grupo))
}

/// Caixa, no modelo em repouso, fora da qual a grade não move nada. `None` = nada amassado.
pub(crate) fn mexida(s: &SuperficieQuadro) -> Option<Caixa> {
    let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for (k, d) in s.controle.iter().enumerate() {
        if *d != [0; 3] {
            let p = s.mapa.no_de_controle(k);
            (min, max) = (min.min(p), max.max(p));
        }
    }
    // o nó puxa até o vizinho, e a normal olha um pouco além
    let folga = s.mapa.controle.passo * 1.25;
    (min.x <= max.x).then_some((min - folga, max + folga))
}

#[cfg(test)]
mod tests {
    use super::*;
    use world::ext::rigidos::superficies::CelulaSuperficie;

    fn quadro(celulas: Vec<CelulaSuperficie>, controle: Vec<[i16; 3]>) -> SuperficieQuadro {
        SuperficieQuadro {
            mapa: Arc::default(),
            celulas: Arc::new(celulas),
            controle: Arc::new(controle),
            revisao_celulas: 1,
            revisao_forma: 1,
            partes: Vec::new(),
            medias: [0.0; 7],
            dano: 0.0,
            danos: BTreeMap::new(),
        }
    }

    #[test]
    fn so_quem_tem_celulas_ocupa_o_bloco() {
        let mut m = Marcadas::default();
        m.comecar();
        assert_eq!(m.celulas, [[0; 4]], "só a célula limpa");
        // amassado sem sujeira também não ocupa
        assert_eq!(m.por(&quadro(Vec::new(), vec![[5, 0, 0]])), 0);
        assert_eq!(m.celulas.len(), 1);
        assert!(m.vertices.is_empty());
        let suja = CelulaSuperficie {
            canais: [255, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(m.por(&quadro(vec![suja; 3], Vec::new())), 1);
        assert_eq!(m.por(&quadro(vec![suja; 2], Vec::new())), 4);
        assert_eq!(m.celulas.len(), 6);
        assert_eq!(m.celulas[1][0] & 0xff, 255);
        // o quadro seguinte recomeça
        m.comecar();
        assert_eq!(m.celulas.len(), 1);
    }
    /// O amassado sai igual, bit a bit, com uma e com muitas linhas de execução.
    #[test]
    fn amassado_nao_depende_das_linhas() {
        let m = import::modelo::forma("esfera").expect("forma pronta");
        let mapa = Arc::new(MapaSuperficie::novo(&m, &[]));
        let mut s = quadro(Vec::new(), Vec::new());
        s.controle = Arc::new(
            (0..mapa.nos_de_controle() as i32)
                .map(|k| [k * 37 % 200 - 100, k * 91 % 160 - 80, k * 53 % 240].map(|x| x as i16))
                .collect(),
        );
        s.mapa = mapa;
        let parte = &m.malhas[0].niveis[0].partes[0];
        let liso: Vec<ModeloVertex> = parte
            .posicoes
            .iter()
            .zip(&parte.normais)
            .map(|(p, n)| ModeloVertex {
                position: p.to_array(),
                normal: n.to_array(),
                ..Default::default()
            })
            .collect();
        let com = |linhas: usize| {
            let fila = rayon::ThreadPoolBuilder::new().num_threads(linhas).build();
            let mut v = liso.clone();
            fila.expect("linhas de execução").install(|| {
                let (mut x, r) = (Marcadas::default(), Mat4::IDENTITY);
                let mexe = mexida(&s);
                assert!(x.amassada(&m, 0, &r, parte, (0, 0), &s, mexe));
                assert!(!x.amassada(&m, 0, &r, parte, (0, 0), &s, None));
                x.marcar(&mut v, &m, 0, &r, parte, (0, 0), &s, mexe);
            });
            v
        };
        let bytes = |v: &[ModeloVertex]| bytemuck::cast_slice::<_, u8>(v).to_vec();
        let uma = com(1);
        assert!(uma.len() > 512, "{} vértices: não divide", uma.len());
        assert_ne!(bytes(&uma), bytes(&liso));
        for linhas in [2, 8, 24] {
            assert_eq!(bytes(&uma), bytes(&com(linhas)), "{linhas}");
        }
    }
}
