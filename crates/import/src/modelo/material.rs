//! `*.visual.ron`: leitura, gravação e aplicação em modelos.

use super::{carregar_textura, ler_limitado, relativo_seguro};
use crate::ImportError;
use std::path::Path;
use std::sync::Arc;
use visual::{ArquivoVisual, CanaisUv, MaterialVisual, Modelo, Textura, VERSAO_VISUAL};

const TAMANHO_MAX: u64 = 1024 * 1024;

/// Material visual do projeto com as texturas já lidas.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualCarregado {
    /// Material; os índices de textura apontam para [`VisualCarregado::texturas`].
    pub material: MaterialVisual,
    /// Texturas.
    pub texturas: Vec<Textura>,
    /// Arquivos lidos, relativos ao projeto.
    pub dependencias: Vec<String>,
}

fn conferir(caminho: &str, v: &ArquivoVisual) -> Result<(), ImportError> {
    let erro = |m: String| Err(ImportError::modelo(caminho, m));
    if v.version == 0 || v.version > VERSAO_VISUAL {
        return erro(format!(
            "versão {} não suportada (até a {VERSAO_VISUAL})",
            v.version
        ));
    }
    for (nome, x) in [
        ("metalico", v.metalico),
        ("rugosidade", v.rugosidade),
        ("limiar_alfa", v.limiar_alfa),
        ("forca_oclusao", v.forca_oclusao),
    ] {
        if !(0.0..=1.0).contains(&x) {
            return erro(format!("{nome} = {x} fora de 0..1"));
        }
    }
    if !v.cor_base.is_finite()
        || v.cor_base.min_element() < 0.0
        || !v.emissivo.is_finite()
        || v.emissivo.min_element() < 0.0
        || !v.forca_normal.is_finite()
    {
        return erro("cor, emissão ou força da normal inválida".into());
    }
    Ok(())
}

/// Lê um `*.visual.ron` do projeto, sem abrir as texturas.
pub fn ler_visual(raiz: &Path, caminho: &str) -> Result<ArquivoVisual, ImportError> {
    let p = raiz.join(relativo_seguro(caminho)?);
    let bytes = ler_limitado(&p, TAMANHO_MAX)?;
    let texto = std::str::from_utf8(&bytes).map_err(|e| ImportError::modelo(caminho, e))?;
    let v: ArquivoVisual = ron::Options::default()
        .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
        .from_str(texto)
        .map_err(|e| ImportError::modelo(caminho, e))?;
    conferir(caminho, &v)?;
    Ok(v)
}

/// Grava um `*.visual.ron` no projeto, de forma atômica.
pub fn salvar_visual(raiz: &Path, caminho: &str, v: &ArquivoVisual) -> Result<(), ImportError> {
    let rel = relativo_seguro(caminho)?;
    if !rel.ends_with(".visual.ron") {
        return Err(ImportError::modelo(
            caminho,
            "o nome precisa terminar em .visual.ron",
        ));
    }
    conferir(caminho, v)?;
    for t in v.texturas() {
        relativo_seguro(t)?;
    }
    let texto = ron::ser::to_string_pretty(v, ron::ser::PrettyConfig::default())
        .map_err(|e| ImportError::modelo(caminho, e))?;
    super::cache::gravar_atomico(&raiz.join(rel), texto.as_bytes())
}

/// Lê um `*.visual.ron` e as texturas dele (caminhos relativos ao projeto).
pub fn carregar_visual(raiz: &Path, caminho: &str) -> Result<Arc<VisualCarregado>, ImportError> {
    let arquivo = ler_visual(raiz, caminho)?;
    let mut texturas: Vec<Textura> = Vec::new();
    let mut chaves: Vec<(String, bool)> = Vec::new();
    let material = arquivo.para_material(|c, srgb| {
        let chave = (relativo_seguro(c)?, srgb);
        if let Some(i) = chaves.iter().position(|k| *k == chave) {
            return Ok(i as u32);
        }
        let mut t = Arc::unwrap_or_clone(carregar_textura(raiz, c, srgb)?);
        t.pixelada = arquivo.pixelada;
        texturas.push(t);
        chaves.push(chave);
        Ok::<_, ImportError>(texturas.len() as u32 - 1)
    })?;
    let mut dependencias = vec![relativo_seguro(caminho)?];
    for (c, _) in chaves {
        if !dependencias.contains(&c) {
            dependencias.push(c);
        }
    }
    Ok(Arc::new(VisualCarregado {
        material,
        texturas,
        dependencias,
    }))
}

/// Troca os materiais chamados `alvo` (sem diferenciar maiúsculas; `*` = todos, inclusive partes sem
/// material). Devolve quantos trocou. O nome original fica, para trocas seguintes.
pub fn aplicar_visual(modelo: &mut Modelo, alvo: &str, v: &VisualCarregado) -> usize {
    let todos = alvo == "*";
    let indices: Vec<usize> = (0..modelo.materiais.len())
        .filter(|i| todos || modelo.materiais[*i].nome.eq_ignore_ascii_case(alvo))
        .collect();
    let sem_material = todos
        && modelo
            .malhas
            .iter()
            .flat_map(|m| &m.niveis)
            .flat_map(|n| &n.partes)
            .any(|p| p.material.is_none());
    if indices.is_empty() && !sem_material {
        return 0;
    }
    let base = modelo.texturas.len() as u32;
    modelo.texturas.extend(v.texturas.iter().cloned());
    let mut novo = v.material.clone();
    for t in [
        &mut novo.tex_cor,
        &mut novo.tex_metal_rug,
        &mut novo.tex_normal,
        &mut novo.tex_oclusao,
        &mut novo.tex_emissivo,
    ] {
        *t = t.map(|i| i + base);
    }
    novo.canais_uv = CanaisUv::default();
    for i in &indices {
        let nome = std::mem::take(&mut modelo.materiais[*i].nome);
        modelo.materiais[*i] = MaterialVisual {
            nome,
            ..novo.clone()
        };
    }
    let mut trocados = indices.len();
    if sem_material {
        let i = modelo.materiais.len() as u32;
        modelo.materiais.push(novo);
        for p in modelo
            .malhas
            .iter_mut()
            .flat_map(|m| &mut m.niveis)
            .flat_map(|n| &mut n.partes)
        {
            p.material.get_or_insert(i);
        }
        trocados += 1;
    }
    trocados
}
