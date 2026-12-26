//! Clipes extras para o mesmo esqueleto, casados pelo nome dos ossos.

use super::importar;
use crate::ImportError;
use glam::{Quat, Vec3};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use visual::{Canal, Clipe, Modelo, Valores};

/// `mixamorig:Hips`, `Armature|hips` e `Hips` são o mesmo osso.
fn chave(nome: &str) -> String {
    nome.rsplit([':', '|'])
        .next()
        .unwrap_or(nome)
        .to_lowercase()
}

fn dividir(a: Vec3, b: Vec3) -> Vec3 {
    let um = |x: f32, y: f32| if y.abs() > 1e-6 { x / y } else { 1.0 };
    Vec3::new(um(a.x, b.x), um(a.y, b.y), um(a.z, b.z))
}

/// Passa os clipes de `fonte` para os nós de mesmo nome de `alvo`, compensando a diferença entre as
/// poses de repouso e o tamanho. Canais de ossos que o alvo não tem ficam de fora.
pub fn redirecionar_clipes(fonte: &Modelo, alvo: &Modelo) -> Vec<Clipe> {
    let mut por_nome: BTreeMap<String, u32> = BTreeMap::new();
    for (i, n) in alvo.nos.iter().enumerate() {
        por_nome.entry(chave(&n.nome)).or_insert(i as u32);
    }
    let destino: Vec<Option<u32>> = fonte
        .nos
        .iter()
        .map(|n| por_nome.get(&chave(&n.nome)).copied())
        .collect();
    let formas_de = |m: &Modelo, no: usize| -> Vec<String> {
        m.nos
            .get(no)
            .and_then(|n| m.malhas.get(n.malha? as usize))
            .map(|x| x.formas.iter().map(|f| f.nome.to_lowercase()).collect())
            .unwrap_or_default()
    };
    // pesos: vão para toda malha do alvo com formas de mesmo nome, seja qual for o nome do nó
    let pesos = |c: &Canal, formas: usize, valores: &[f32]| -> Vec<Canal> {
        let nomes = formas_de(fonte, c.no as usize);
        (0..alvo.nos.len())
            .filter_map(|no| {
                let destino = formas_de(alvo, no);
                let ordem: Vec<Option<usize>> = destino
                    .iter()
                    .map(|n| nomes.iter().position(|x| x == n))
                    .collect();
                if ordem.iter().all(Option::is_none) {
                    return None;
                }
                let inicio = alvo.pesos_iniciais(no);
                let valores = valores
                    .chunks_exact(formas.max(1))
                    .flat_map(|k| {
                        ordem
                            .iter()
                            .zip(&inicio)
                            .map(|(i, p)| i.and_then(|i| k.get(i).copied()).unwrap_or(*p))
                    })
                    .collect();
                Some(Canal {
                    no: no as u32,
                    interpolacao: c.interpolacao,
                    tempos: c.tempos.clone(),
                    valores: Valores::Pesos {
                        formas: destino.len() as u32,
                        valores,
                    },
                })
            })
            .collect()
    };
    let canal = |c: &Canal| -> Option<Canal> {
        let de = &fonte.nos.get(c.no as usize)?.local;
        let no = (*destino.get(c.no as usize)?)?;
        let para = &alvo.nos.get(no as usize)?.local;
        let valores = match &c.valores {
            Valores::Rotacao(v) => {
                let ajuste: Quat = para.rotation * de.rotation.inverse();
                Valores::Rotacao(v.iter().map(|q| (ajuste * *q).normalize()).collect())
            }
            Valores::Translacao(v) => {
                let (a, b) = (de.translation.length(), para.translation.length());
                let escala = if a > 1e-4 && b > 1e-4 { b / a } else { 1.0 };
                Valores::Translacao(
                    v.iter()
                        .map(|t| para.translation + (*t - de.translation) * escala)
                        .collect(),
                )
            }
            Valores::Pesos { .. } => return None,
            Valores::Escala(v) => Valores::Escala(
                v.iter()
                    .map(|s| para.scale * dividir(*s, de.scale))
                    .collect(),
            ),
        };
        Some(Canal {
            no,
            interpolacao: c.interpolacao,
            tempos: c.tempos.clone(),
            valores,
        })
    };
    fonte
        .clipes
        .iter()
        .map(|c| Clipe {
            nome: c.nome.clone(),
            duracao: c.duracao,
            canais: c
                .canais
                .iter()
                .flat_map(|c| match &c.valores {
                    Valores::Pesos { formas, valores } => pesos(c, *formas as usize, valores),
                    _ => canal(c).into_iter().collect(),
                })
                .collect(),
        })
        .filter(|c| !c.canais.is_empty())
        .collect()
}

/// Lê os clipes de outro arquivo do projeto para o esqueleto de `alvo`. Arquivo com um clipe só
/// empresta o próprio nome (`animacoes/correr.glb` → `correr`).
pub fn carregar_clipes(
    raiz: &Path,
    caminho: &str,
    alvo: &Modelo,
) -> Result<Vec<Clipe>, ImportError> {
    let fonte = importar(raiz, caminho)?.modelo;
    if fonte.clipes.is_empty() {
        return Err(ImportError::modelo(caminho, "o arquivo não tem animações"));
    }
    let mut clipes = redirecionar_clipes(&fonte, alvo);
    if clipes.is_empty() {
        return Err(ImportError::modelo(
            caminho,
            format!(
                "nenhum osso com o mesmo nome dos de {}: use o redirecionamento do Blender",
                alvo.nome
            ),
        ));
    }
    if let [unico] = clipes.as_mut_slice() {
        unico.nome.clone_from(&fonte.nome);
    }
    Ok(clipes)
}

/// Modelo com os clipes de `fontes` somados; clipe de mesmo nome é trocado. Sem fontes, devolve o
/// mesmo `Arc`. Copia o modelo: guarde o resultado em vez de chamar a cada uso.
pub fn com_clipes(
    raiz: &Path,
    modelo: &Arc<Modelo>,
    fontes: &[String],
) -> Result<Arc<Modelo>, ImportError> {
    if fontes.is_empty() {
        return Ok(modelo.clone());
    }
    let mut novos = Vec::new();
    for f in fontes {
        novos.extend(carregar_clipes(raiz, f, modelo)?);
    }
    let mut m = Modelo::clone(modelo);
    for c in novos {
        match m.clipe(&c.nome) {
            Some(i) => m.clipes[i] = c,
            None => m.clipes.push(c),
        }
    }
    Ok(Arc::new(m))
}
