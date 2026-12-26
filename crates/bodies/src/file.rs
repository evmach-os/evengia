//! Arquivo de corpo `*.body.ron`: leitura e escrita com versão, migração e validação.

use crate::BODY_FORMAT_VERSION;
use crate::def::{BodyDef, JointKind};
use std::path::Path;
use thiserror::Error;

/// Erros de arquivo e de validação de corpos.
#[derive(Debug, Error)]
pub enum BodyError {
    /// Falha de leitura ou escrita.
    #[error("erro de E/S em {path}: {source}")]
    Io {
        /// Caminho.
        path: String,
        /// Erro de origem.
        #[source]
        source: std::io::Error,
    },
    /// Texto RON inválido.
    #[error("RON inválido: {0}")]
    Parse(String),
    /// Falha ao gerar o RON.
    #[error("falha ao gravar RON: {0}")]
    Serialize(String),
    /// Versão do arquivo mais nova que a suportada.
    #[error("versão {found} do formato é mais nova que a suportada ({supported})")]
    Version {
        /// Versão encontrada.
        found: u32,
        /// Versão suportada.
        supported: u32,
    },
    /// Definição inconsistente (lista de problemas).
    #[error("corpo inválido: {}", .0.join("; "))]
    Invalid(Vec<String>),
}

fn positive(x: f32) -> bool {
    x > 0.0 && x.is_finite()
}

fn non_negative(x: f32) -> bool {
    x >= 0.0 && x.is_finite()
}

/// Lista os problemas da definição (vazia = válida).
pub fn body_problems(def: &BodyDef) -> Vec<String> {
    let mut p = Vec::new();
    let nb = def.bones.len();
    if nb == 0 {
        p.push("o corpo não tem ossos".into());
    }
    let finite3 = |v: glam::Vec3| v.is_finite();
    for (i, b) in def.bones.iter().enumerate() {
        if b.name.trim().is_empty() {
            p.push(format!("osso {i} sem nome"));
        }
        if def.bones[..i].iter().any(|o| o.name == b.name) {
            p.push(format!("nome de osso repetido: {}", b.name));
        }
        if let Some(par) = b.parent
            && (par >= nb || par == i)
        {
            p.push(format!("osso {}: pai {par} inválido", b.name));
        }
        if !finite3(b.head) || !finite3(b.tail) {
            p.push(format!("osso {}: posição não finita", b.name));
        }
        if !positive(b.radius) {
            p.push(format!("osso {}: raio deve ser positivo", b.name));
        }
        if !non_negative(b.mass) {
            p.push(format!("osso {}: massa deve ser ≥ 0", b.name));
        }
    }
    // ciclos na hierarquia
    for i in 0..nb {
        let mut x = i;
        let mut steps = 0;
        while let Some(par) = def.bones[x].parent {
            if par >= nb {
                break;
            }
            x = par;
            steps += 1;
            if steps > nb {
                p.push(format!(
                    "ciclo na hierarquia a partir do osso {}",
                    def.bones[i].name
                ));
                break;
            }
        }
    }
    if nb > 0 && !def.bones.iter().any(|b| b.parent.is_none()) {
        p.push("nenhum osso raiz (sem pai)".into());
    }
    let mut child_seen = vec![false; nb];
    for j in &def.joints {
        if j.parent >= nb || j.child >= nb {
            p.push(format!("articulação {}: osso fora do esqueleto", j.name));
            continue;
        }
        if j.parent == j.child {
            p.push(format!("articulação {}: pai e filho iguais", j.name));
        }
        if child_seen[j.child] {
            p.push(format!(
                "osso {} é filho de mais de uma articulação",
                def.bones[j.child].name
            ));
        }
        child_seen[j.child] = true;
        if !j.anchor.is_finite() {
            p.push(format!("articulação {}: âncora não finita", j.name));
        }
        match j.kind {
            JointKind::Hinge { axis, min, max } => {
                if !axis.is_finite() || axis.length() <= 1e-6 {
                    p.push(format!("articulação {}: eixo nulo", j.name));
                }
                if min.is_nan() || max.is_nan() || min > max {
                    p.push(format!("articulação {}: mínimo maior que máximo", j.name));
                }
            }
            JointKind::Ball { cone } => {
                if !positive(cone) || cone > std::f32::consts::PI {
                    p.push(format!("articulação {}: cone fora de (0, π]", j.name));
                }
            }
            JointKind::Fixed => {}
        }
    }
    for m in &def.muscles {
        for pt in std::iter::once(&m.origin)
            .chain(m.via.iter())
            .chain(std::iter::once(&m.insertion))
        {
            if pt.bone >= nb {
                p.push(format!("músculo {}: osso {} inexistente", m.name, pt.bone));
            }
            if !pt.pos.is_finite() {
                p.push(format!("músculo {}: ponto não finito", m.name));
            }
        }
        if !positive(m.max_isometric_force) {
            p.push(format!(
                "músculo {}: força máxima deve ser positiva",
                m.name
            ));
        }
        if !positive(m.optimal_fiber_length) {
            p.push(format!(
                "músculo {}: comprimento ótimo deve ser positivo",
                m.name
            ));
        }
        if !non_negative(m.tendon_slack_length) {
            p.push(format!("músculo {}: folga do tendão deve ser ≥ 0", m.name));
        }
        if m.origin.bone < nb
            && m.insertion.bone < nb
            && m.origin.bone == m.insertion.bone
            && m.via.iter().all(|v| v.bone == m.origin.bone)
        {
            p.push(format!("músculo {}: não cruza nenhuma articulação", m.name));
        }
    }
    if let Some(f) = &def.flesh {
        if !positive(f.spacing) {
            p.push("carne: espaçamento deve ser positivo".into());
        }
        if !non_negative(f.default_thickness) {
            p.push("carne: espessura padrão deve ser ≥ 0".into());
        }
        if !(0.0..=1.0).contains(&f.stiffness) {
            p.push("carne: rigidez fora de [0, 1]".into());
        }
        for w in f.layers.windows(2) {
            if w[0].max_depth.is_nan() || w[0].max_depth >= w[1].max_depth {
                p.push("carne: camadas fora de ordem de profundidade".into());
            }
        }
        for (name, t) in &f.thickness {
            if !non_negative(*t) {
                p.push(format!("carne: espessura negativa no osso {name}"));
            }
        }
    }
    if let Some(h) = def.head_bone
        && h >= nb
    {
        p.push(format!("osso da cabeça {h} inexistente"));
    }
    if !positive(def.params.height) {
        p.push("parâmetros: altura deve ser positiva".into());
    }
    if !non_negative(def.params.mass) {
        p.push("parâmetros: massa deve ser ≥ 0".into());
    }
    p
}

/// Valida a definição.
pub fn validate_body(def: &BodyDef) -> Result<(), BodyError> {
    let p = body_problems(def);
    if p.is_empty() {
        Ok(())
    } else {
        Err(BodyError::Invalid(p))
    }
}

/// Migra uma definição lida de um arquivo antigo para a versão atual.
pub fn migrate_body(mut def: BodyDef) -> Result<BodyDef, BodyError> {
    if def.version > BODY_FORMAT_VERSION {
        return Err(BodyError::Version {
            found: def.version,
            supported: BODY_FORMAT_VERSION,
        });
    }
    // versão 0 = arquivo sem versão (antes do formato 1): mesmos campos; camadas de carne
    // ausentes já vêm com o padrão (pele/gordura/músculo).
    def.version = BODY_FORMAT_VERSION;
    Ok(def)
}

/// Lê um corpo de texto RON (migra e valida).
pub fn body_from_ron(text: &str) -> Result<BodyDef, BodyError> {
    let def: BodyDef = ron::from_str(text).map_err(|e| BodyError::Parse(e.to_string()))?;
    let def = migrate_body(def)?;
    validate_body(&def)?;
    Ok(def)
}

/// Gera o texto RON do corpo (com a versão atual).
pub fn body_to_ron(def: &BodyDef) -> Result<String, BodyError> {
    let mut d = def.clone();
    d.version = BODY_FORMAT_VERSION;
    let cfg = ron::ser::PrettyConfig::default()
        .depth_limit(6)
        .struct_names(true);
    ron::ser::to_string_pretty(&d, cfg).map_err(|e| BodyError::Serialize(e.to_string()))
}

/// Carrega um `*.body.ron`.
pub fn load_body(path: &Path) -> Result<BodyDef, BodyError> {
    let text = std::fs::read_to_string(path).map_err(|e| BodyError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    body_from_ron(&text)
}

/// Valida e grava um `*.body.ron`.
pub fn save_body(def: &BodyDef, path: &Path) -> Result<(), BodyError> {
    validate_body(def)?;
    let text = body_to_ron(def)?;
    std::fs::write(path, text).map_err(|e| BodyError::Io {
        path: path.display().to_string(),
        source: e,
    })
}
