//! Modelos carregados, por caminho e fontes de clipes extras. Só execução: o que se guarda no
//! snapshot é o caminho.

use super::superficies::MapaSuperficie;
use crate::scene::LightKind;
use crate::scene::{LightDef, ModeloDef};
use glam::{Quat, Vec3};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use visual::{Modelo, TipoLuz};

#[derive(Default)]
pub(super) struct Modelos {
    /// Por caminho e fontes de clipes: assim se procura com o que a definição já tem, sem montar chave. É lido
    /// a cada quadro, para cada modelo da cena.
    prontos: BTreeMap<String, BTreeMap<Vec<String>, Option<Lido>>>,
    /// Células de superfície, por caminho; dentro dele, por fontes e nós separados. Também lido a cada quadro.
    mapas: BTreeMap<String, Vec<MapaFeito>>,
}

struct MapaFeito {
    fontes: Vec<String>,
    separados: Vec<String>,
    mapa: Arc<MapaSuperficie>,
}

/// Rodas e partes soltas têm células próprias.
fn separados(d: &ModeloDef) -> impl Iterator<Item = &str> {
    let rodas = d.veiculo.iter().flat_map(|v| &v.rodas);
    rodas
        .filter_map(|r| r.no.as_deref())
        .chain(d.partes.iter().map(|p| p.no.as_str()))
        .chain((!d.apenas.is_empty()).then_some(d.apenas.as_str()))
}

struct Lido {
    modelo: Arc<Modelo>,
    luzes: Vec<LuzPresa>,
}

/// Luz do arquivo pronta para o quadro.
pub(super) struct LuzPresa {
    /// Nó que a leva.
    pub(super) no: usize,
    /// Do -Z local para onde a luz aponta, no espaço do nó.
    pub(super) giro: Quat,
    pub(super) def: Arc<LightDef>,
    pub(super) interno_deg: Option<f32>,
}

/// Claridade em que uma luz sem alcance declarado deixa de contar, lux.
const LUX_MIN: f32 = 0.05;

pub(super) fn luzes(m: &Modelo) -> Vec<LuzPresa> {
    m.nos
        .iter()
        .enumerate()
        .filter_map(|(no, n)| {
            let l = m.luzes.get(n.luz? as usize)?;
            let (tipo, angulo_deg, interno_deg) = match l.tipo {
                TipoLuz::Direcional => (LightKind::Sol, 45.0, None),
                TipoLuz::Ponto => (LightKind::Ponto, 360.0, None),
                TipoLuz::Holofote { interno, externo } => (
                    LightKind::Holofote,
                    2.0 * externo.to_degrees(),
                    Some(interno.to_degrees()),
                ),
            };
            let alcance = l
                .alcance
                .unwrap_or_else(|| (l.intensidade.max(0.0) / LUX_MIN).sqrt().clamp(0.5, 100.0));
            Some(LuzPresa {
                no,
                giro: Quat::from_rotation_arc(Vec3::NEG_Z, l.direcao.normalize_or(Vec3::NEG_Z)),
                def: Arc::new(LightDef {
                    tipo,
                    cor: l.cor.to_array(),
                    intensidade: l.intensidade,
                    alcance,
                    angulo_deg,
                    // poucas luzes têm sombra ao mesmo tempo; um poste com ponto não gasta uma vaga
                    sombras: tipo != LightKind::Ponto,
                    acompanha_sol: false,
                }),
                interno_deg,
            })
        })
        .collect()
}

fn fontes(d: &ModeloDef) -> &[String] {
    d.animacao.as_ref().map_or(&[], |a| &a.fontes)
}

fn ler(raiz: Option<&Path>, caminho: &str) -> Result<Arc<Modelo>, String> {
    let raiz = match raiz {
        Some(r) => r,
        None if caminho.starts_with("forma:") => Path::new("."),
        None => return Err(format!("modelo '{caminho}' sem pasta de projeto")),
    };
    import::modelo::carregar(raiz, caminho).map_err(|e| format!("modelo '{caminho}': {e}"))
}

impl Modelos {
    /// Lê (de novo, se o arquivo mudou) o modelo de uma entidade.
    pub(super) fn carregar(
        &mut self,
        raiz: Option<&Path>,
        d: &ModeloDef,
    ) -> Result<Arc<Modelo>, String> {
        let fontes = fontes(d);
        let r = ler(raiz, &d.caminho).and_then(|base| match raiz {
            Some(raiz) if !fontes.is_empty() => import::modelo::com_clipes(raiz, &base, fontes)
                .map_err(|e| format!("clipes de '{}': {e}", d.caminho)),
            _ => Ok(base),
        });
        let lido = r.as_ref().ok().map(|m| Lido {
            modelo: m.clone(),
            luzes: luzes(m),
        });
        let antes = self.achar(d).cloned();
        let mesmo = matches!((&antes, &r), (Some(a), Ok(b)) if Arc::ptr_eq(a, b));
        if !mesmo && let Some(v) = self.mapas.get_mut(&d.caminho) {
            // o arquivo mudou
            v.retain(|x| x.fontes != fontes);
        }
        let do_caminho = self.prontos.entry(d.caminho.clone()).or_default();
        do_caminho.insert(fontes.to_vec(), lido);
        r
    }

    /// Modelo já lido.
    pub(super) fn achar(&self, d: &ModeloDef) -> Option<&Arc<Modelo>> {
        Some(&self.lido(d)?.as_ref()?.modelo)
    }

    /// `None` = nunca pedido; `Some(None)` = não abriu.
    fn lido(&self, d: &ModeloDef) -> Option<&Option<Lido>> {
        self.prontos.get(d.caminho.as_str())?.get(fontes(d))
    }

    /// Mapa da superfície do modelo já lido, feito na primeira vez.
    pub(super) fn mapa(&mut self, d: &ModeloDef) -> Option<Arc<MapaSuperficie>> {
        if let Some(m) = self.achar_mapa(d) {
            return Some(m.clone());
        }
        let m = self.achar(d)?;
        let nos: Vec<u32> = separados(d)
            .filter_map(|n| m.no(n).map(|i| i as u32))
            .collect();
        let partes: Vec<u32> = d
            .partes
            .iter()
            .map(|p| p.no.as_str())
            .chain((!d.apenas.is_empty()).then_some(d.apenas.as_str()))
            .filter_map(|n| m.no(n).map(|i| i as u32))
            .collect();
        let mapa = Arc::new(MapaSuperficie::novo(m, &nos).com_partes(&partes));
        self.mapas
            .entry(d.caminho.clone())
            .or_default()
            .push(MapaFeito {
                fontes: fontes(d).to_vec(),
                separados: separados(d).map(str::to_string).collect(),
                mapa: mapa.clone(),
            });
        Some(mapa)
    }

    /// Mapa já feito.
    pub(super) fn achar_mapa(&self, d: &ModeloDef) -> Option<&Arc<MapaSuperficie>> {
        let feitos = self.mapas.get(d.caminho.as_str())?;
        let x = feitos.iter().find(|x| {
            x.fontes == fontes(d) && separados(d).eq(x.separados.iter().map(String::as_str))
        })?;
        Some(&x.mapa)
    }

    /// Luzes do modelo já lido.
    pub(super) fn luzes(&self, d: &ModeloDef) -> &[LuzPresa] {
        match self.lido(d) {
            Some(Some(l)) => &l.luzes,
            _ => &[],
        }
    }

    /// Lê o que falta (depois de restaurar um snapshot).
    pub(super) fn garantir(&mut self, raiz: Option<&Path>, d: &ModeloDef) {
        if self.lido(d).is_none()
            && let Err(e) = self.carregar(raiz, d)
        {
            tracing::warn!("rigidos: {e}");
        }
    }
}
