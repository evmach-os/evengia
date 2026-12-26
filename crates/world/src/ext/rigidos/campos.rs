//! Campos de distância das malhas, em memória e em `<projeto>/.evengia/cache/campos`. O cache só
//! poupa tempo: o campo depende apenas da malha, então o mundo é o mesmo com ou sem ele.

use glam::Vec3;
use rigid::campo::Campo;
use sim_core::campo::CampoDistancia;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Muda quando a geração ou o formato mudam.
const VERSAO: u32 = 1;
const PASTA: &str = ".evengia/cache/campos";

#[derive(Default)]
pub(super) struct Campos {
    prontos: BTreeMap<Chave, Option<Pronto>>,
}

/// Resumo da malha de que o campo saiu.
pub(super) type Chave = [u8; 32];

/// Campo gerado e o mesmo campo como o `Sim` o recebe.
#[derive(Clone)]
pub(super) struct Pronto {
    pub(super) campo: Arc<Campo>,
    pub(super) sim: Arc<CampoDistancia>,
}

fn chave(pontos: &[Vec3], triangulos: &[[u32; 3]], d2: bool) -> Chave {
    let mut h = blake3::Hasher::new();
    h.update(&VERSAO.to_le_bytes());
    h.update(&[d2 as u8]);
    h.update(&(pontos.len() as u64).to_le_bytes());
    for x in pontos.iter().flat_map(|p| p.to_array()) {
        h.update(&x.to_bits().to_le_bytes());
    }
    for i in triangulos.iter().flatten() {
        h.update(&i.to_le_bytes());
    }
    *h.finalize().as_bytes()
}

fn ler(arquivo: &Path) -> Option<Campo> {
    let b = std::fs::read(arquivo).ok()?;
    let b = zstd::decode_all(b.as_slice()).ok()?;
    let c: Campo = postcard::from_bytes(&b).ok()?;
    let nos = c.nos.iter().map(|n| *n as usize).product::<usize>();
    (nos == c.distancias.len() && c.nos.iter().all(|n| *n >= 2) && c.celula > 0.0).then_some(c)
}

fn gravar(arquivo: &Path, c: &Campo) -> std::io::Result<()> {
    let erro = std::io::Error::other::<String>;
    if let Some(p) = arquivo.parent() {
        std::fs::create_dir_all(p)?;
    }
    let b = postcard::to_allocvec(c).map_err(|e| erro(e.to_string()))?;
    let b = zstd::encode_all(b.as_slice(), 3)?;
    // nome próprio por processo: duas engines no mesmo projeto não se atropelam
    let t = arquivo.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&t, b)?;
    std::fs::rename(&t, arquivo)
}

impl Campos {
    /// Campo já pronto.
    pub(super) fn achar(&self, k: &Chave) -> Option<&Pronto> {
        self.prontos.get(k)?.as_ref()
    }

    /// Campo de uma malha no espaço do corpo, lido do cache ou gerado. `None` = malha sem superfície.
    pub(super) fn da_malha(
        &mut self,
        raiz: Option<&Path>,
        pontos: &[Vec3],
        triangulos: &[[u32; 3]],
        d2: bool,
    ) -> Option<(Chave, Pronto)> {
        let k = chave(pontos, triangulos, d2);
        if let Some(c) = self.prontos.get(&k) {
            return c.clone().map(|c| (k, c));
        }
        let arquivo: Option<PathBuf> = raiz.map(|r| {
            let nome: String = k[..16].iter().map(|b| format!("{b:02x}")).collect();
            r.join(PASTA).join(format!("{nome}.evcampo"))
        });
        let c = arquivo.as_deref().and_then(ler).or_else(|| {
            let c = if d2 {
                Campo::do_plano(pontos, triangulos)
            } else {
                Campo::da_malha(pontos, triangulos)
            }?;
            if let Some(a) = &arquivo
                && let Err(e) = gravar(a, &c)
            {
                tracing::debug!("rigidos: cache {}: {e}", a.display());
            }
            Some(c)
        });
        let c = c.and_then(|c| {
            match CampoDistancia::novo(c.origem, c.celula, c.nos, c.distancias.clone()) {
                Ok(sim) => Some(Pronto {
                    campo: Arc::new(c),
                    sim,
                }),
                Err(e) => {
                    tracing::warn!("rigidos: malha sem campo de distância: {e}");
                    None
                }
            }
        });
        self.prontos.insert(k, c.clone());
        c.map(|c| (k, c))
    }
}
