//! Arquivos soltos na janela: modelos (GLB, glTF, FBX, OBJ, `.blend`) e imagens PNG são copiados
//! para `assets/` do projeto, sem sobrescrever nada, e entram na cena no ponto sob o cursor.
//!
//! Um glTF leva junto os `.bin` e as texturas que cita, e um OBJ, os materiais. Só valem
//! referências para dentro da pasta do arquivo: um modelo baixado não puxa outros arquivos do
//! computador para o projeto.

use crate::app::EditorApp;
use glam::{Vec2, Vec3};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use world::edit::EdicaoArquivo;
use world::scene::{EntityKind, ModeloDef, SpriteDef};
use world::{Author, SceneEntity, SceneOp};

/// Extensões de modelo, com o ponto.
pub const MODELOS: [&str; 5] = [".glb", ".gltf", ".fbx", ".obj", ".blend"];

/// O que um arquivo solto vira.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    /// Entidade `Modelo`.
    Modelo,
    /// Entidade `Sprite`.
    Imagem,
}

/// Tipo pela extensão.
pub fn tipo_de(p: &Path) -> Option<Tipo> {
    let ext = format!(".{}", p.extension()?.to_str()?.to_lowercase());
    if MODELOS.contains(&ext.as_str()) {
        Some(Tipo::Modelo)
    } else {
        (ext == ".png").then_some(Tipo::Imagem)
    }
}

/// Cópia planejada.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plano {
    /// Caminho do arquivo principal, relativo à pasta do projeto.
    pub principal: String,
    /// Origem e destino absoluto de cada arquivo a copiar. Vazio = já está no projeto.
    pub copias: Vec<(PathBuf, PathBuf)>,
    /// O que ficou de fora e por quê.
    pub avisos: Vec<String>,
}

fn decodificar_uri(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut v = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let n = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| format!("referência inválida: '{s}'"))?;
            v.push(n);
            i += 3;
        } else {
            v.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(v).map_err(|_| format!("referência inválida: '{s}'"))
}

/// Referência relativa que fica dentro da pasta do modelo, normalizada.
fn referencia_segura(r: &str) -> Result<PathBuf, String> {
    let recusa = || format!("o modelo cita '{r}', fora da pasta dele: nada foi copiado");
    let r2 = r.replace('\\', "/");
    if r2.contains(':') || r2.contains('\0') {
        return Err(recusa());
    }
    let mut p = PathBuf::new();
    for c in Path::new(&r2).components() {
        match c {
            Component::Normal(x) => p.push(x),
            Component::CurDir => {}
            _ => return Err(recusa()),
        }
    }
    if p.as_os_str().is_empty() {
        return Err(recusa());
    }
    Ok(p)
}

/// JSON de um `.gltf` ou do primeiro bloco de um `.glb`.
fn json_do_gltf(p: &Path) -> Result<serde_json::Value, String> {
    let erro = |e: &dyn std::fmt::Display| format!("{}: {e}", p.display());
    let bytes = if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb")) {
        let mut f = std::fs::File::open(p).map_err(|e| erro(&e))?;
        let tamanho = f.metadata().map_err(|e| erro(&e))?.len();
        let mut cab = [0u8; 20];
        f.read_exact(&mut cab).map_err(|e| erro(&e))?;
        let n = u32::from_le_bytes([cab[12], cab[13], cab[14], cab[15]]) as u64;
        if &cab[..4] != b"glTF" || &cab[16..20] != b"JSON" || n + 20 > tamanho {
            return Err(erro(&"não é um GLB válido"));
        }
        let mut v = Vec::new();
        f.take(n).read_to_end(&mut v).map_err(|e| erro(&e))?;
        v
    } else {
        std::fs::read(p).map_err(|e| erro(&e))?
    };
    serde_json::from_slice(&bytes).map_err(|e| erro(&e))
}

fn referencias_gltf(p: &Path) -> Result<Vec<String>, String> {
    let j = json_do_gltf(p)?;
    let mut v = Vec::new();
    for lista in ["buffers", "images"] {
        for x in j[lista].as_array().into_iter().flatten() {
            if let Some(u) = x["uri"].as_str()
                && !u.starts_with("data:")
            {
                v.push(decodificar_uri(u)?);
            }
        }
    }
    Ok(v)
}

/// `mtllib` do OBJ e as texturas (`map_*`) de cada material.
fn referencias_obj(p: &Path) -> Vec<String> {
    let citados = |arq: &Path, serve: &dyn Fn(&str) -> bool| -> Vec<String> {
        let Ok(b) = std::fs::read(arq) else {
            return Vec::new();
        };
        String::from_utf8_lossy(&b)
            .lines()
            .filter_map(|l| l.trim().split_once(char::is_whitespace))
            .filter(|(k, _)| serve(&k.to_lowercase()))
            .map(|(_, r)| r.trim().to_string())
            .collect()
    };
    let pasta = p.parent().unwrap_or(Path::new("."));
    let mut v = citados(p, &|k| k == "mtllib");
    for m in v.clone() {
        if let Ok(rel) = referencia_segura(&m) {
            let texturas = citados(&pasta.join(rel), &|k| {
                k.starts_with("map_") || matches!(k, "bump" | "disp" | "norm")
            });
            // opções (`-bm 0.5`) vêm antes do nome do arquivo
            v.extend(texturas.into_iter().map(|t| {
                if t.starts_with('-') {
                    t.rsplit(char::is_whitespace).next().unwrap_or("").into()
                } else {
                    t
                }
            }));
        }
    }
    v
}

fn relativo(projeto: &Path, p: &Path) -> Option<String> {
    Some(
        p.strip_prefix(projeto)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/"),
    )
}

/// Nome livre em `pasta`: `caixa.glb`, `caixa_2.glb`, ...
fn livre(pasta: &Path, base: &str, ext: &str, ocupados: &BTreeSet<PathBuf>) -> PathBuf {
    (1u32..)
        .map(|n| match n {
            1 => pasta.join(format!("{base}{ext}")),
            _ => pasta.join(format!("{base}_{n}{ext}")),
        })
        .find(|p| !p.exists() && !ocupados.contains(p))
        .unwrap_or_else(|| pasta.join(base))
}

/// Decide para onde vai cada arquivo. `ocupados` são destinos de outros arquivos do mesmo lote.
pub fn planejar(
    origem: &Path,
    projeto: &Path,
    ocupados: &mut BTreeSet<PathBuf>,
) -> Result<Plano, String> {
    let nome = origem
        .file_name()
        .ok_or_else(|| format!("{} não é um arquivo", origem.display()))?
        .to_string_lossy()
        .into_owned();
    if tipo_de(origem).is_none() {
        return Err(format!(
            "'{nome}' não entra na cena: use GLB, glTF, FBX, OBJ, .blend ou PNG"
        ));
    }
    let real = origem
        .canonicalize()
        .map_err(|e| format!("{}: {e}", origem.display()))?;
    if !real.is_file() {
        return Err(format!("{} não é um arquivo", origem.display()));
    }
    let raiz = projeto
        .canonicalize()
        .map_err(|e| format!("{}: {e}", projeto.display()))?;
    if let Some(rel) = relativo(&raiz, &real)
        && !rel.starts_with('.')
    {
        return Ok(Plano {
            principal: rel,
            ..Plano::default()
        });
    }
    let pasta_origem = real.parent().unwrap_or(&real).to_path_buf();
    let ext = Path::new(&nome)
        .extension()
        .map(|x| format!(".{}", x.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let base = Path::new(&nome)
        .file_stem()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut avisos = Vec::new();
    // um glTF sem os seus arquivos não abre; um OBJ sem os materiais ainda serve
    let (citados, obrigatorios) = match ext.as_str() {
        ".gltf" | ".glb" => (referencias_gltf(&real)?, true),
        ".obj" => (referencias_obj(&real), false),
        _ => (Vec::new(), false),
    };
    let mut junto: BTreeSet<PathBuf> = BTreeSet::new();
    for c in citados {
        let r = referencia_segura(&c).and_then(|rel| {
            let p = pasta_origem
                .join(&rel)
                .canonicalize()
                .map_err(|_| format!("falta '{c}', citado por '{nome}'"))?;
            // um link dentro da pasta pode apontar para fora
            if p.starts_with(&pasta_origem) && p.is_file() {
                Ok(rel)
            } else {
                Err(format!(
                    "o modelo cita '{c}', fora da pasta dele: nada foi copiado"
                ))
            }
        });
        match r {
            Ok(rel) => {
                junto.insert(rel);
            }
            Err(e) if obrigatorios => return Err(e),
            Err(e) => avisos.push(e),
        }
    }
    let assets = projeto.join("assets");
    let mut copias = Vec::new();
    let destino = if junto.is_empty() {
        livre(&assets, &base, &ext, ocupados)
    } else {
        // com companheiros, tudo vai para uma pasta própria e as referências continuam valendo
        let pasta = livre(&assets, &base, "", ocupados);
        ocupados.insert(pasta.clone());
        for rel in junto {
            copias.push((pasta_origem.join(&rel), pasta.join(&rel)));
        }
        pasta.join(&nome)
    };
    ocupados.insert(destino.clone());
    let principal = relativo(projeto, &destino).ok_or("destino fora do projeto")?;
    copias.push((real, destino));
    Ok(Plano {
        principal,
        copias,
        avisos,
    })
}

/// Copia os arquivos de um plano. Nunca sobrescreve: se um destino apareceu depois do plano, falha
/// e apaga o que copiou.
pub fn copiar(plano: &Plano) -> Result<(), String> {
    let mut feitos: Vec<&Path> = Vec::new();
    for (de, para) in &plano.copias {
        let r = (|| {
            if let Some(p) = para.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut origem = std::fs::File::open(de)?;
            let mut destino = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(para)?;
            feitos.push(para);
            std::io::copy(&mut origem, &mut destino)
        })();
        if let Err(e) = r {
            for f in &feitos {
                let _ = std::fs::remove_file(f);
            }
            return Err(format!("copiar para {}: {e}", para.display()));
        }
    }
    Ok(())
}

/// Entidade de um arquivo do projeto, no ponto dado. `proporcao` = largura / altura da imagem.
pub fn entidade(
    id: &str,
    rel: &str,
    tipo: Tipo,
    ponto: Vec3,
    dim_2d: bool,
    proporcao: f32,
) -> SceneEntity {
    let nome = rel.rsplit('/').next().unwrap_or(rel);
    let nome = nome.rsplit_once('.').map_or(nome, |(a, _)| a);
    let (kind, pos) = match tipo {
        Tipo::Modelo => (
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: rel.to_string(),
                ..Default::default()
            })),
            ponto,
        ),
        Tipo::Imagem => (
            EntityKind::Sprite(Box::new(SpriteDef {
                imagem: rel.to_string(),
                tamanho: Vec2::new(proporcao, 1.0),
                voltado: !dim_2d,
                ..Default::default()
            })),
            // a origem do sprite é o centro: a base fica no chão
            ponto + Vec3::Y * 0.5,
        ),
    };
    SceneEntity::new(id, kind).named(nome).at(pos)
}

/// Arquivo pronto para entrar na cena.
struct Pronto {
    rel: String,
    tipo: Tipo,
    proporcao: f32,
    /// Arquivos novos no projeto.
    copiados: Vec<String>,
}

type Resultado = (Vec<Pronto>, Vec<String>);

/// Lote solto na janela.
pub struct Soltos {
    rx: Receiver<Resultado>,
    ponto: Option<Vec3>,
    desde: Instant,
}

/// Espera pelo movimento do mouse depois de soltar: durante o arraste, o sistema não o informa.
const ESPERA_PONTEIRO: Duration = Duration::from_millis(300);

impl EditorApp {
    /// Arquivos soltos neste quadro e lotes prontos.
    pub(crate) fn arquivos_soltos(&mut self, ctx: &egui::Context) {
        let caminhos: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !caminhos.is_empty()
            && let Err(e) = self.soltar_arquivos(caminhos, None)
        {
            self.avisar_erro(e);
        }
        let Some(s) = &self.soltos else {
            return;
        };
        if s.ponto.is_none() {
            let mexeu = ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::PointerMoved(_)))
            });
            if !mexeu && s.desde.elapsed() < ESPERA_PONTEIRO {
                ctx.request_repaint();
                return;
            }
            let p = ctx.input(|i| i.pointer.latest_pos());
            let ponto = p.and_then(|p| self.ponto_sob(p)).unwrap_or(self.vp.foco);
            if let Some(s) = &mut self.soltos {
                s.ponto = Some(ponto);
            }
        }
        let Some(s) = &self.soltos else {
            return;
        };
        match s.rx.try_recv() {
            Ok((prontos, erros)) => {
                let ponto = s.ponto.unwrap_or(self.vp.foco);
                self.soltos = None;
                for e in erros {
                    self.avisar_erro(e.clone());
                    if let Some(r) = &mut self.roteiro {
                        r.registrar_erro(&e);
                    }
                }
                self.colocar_prontos(prontos, ponto);
            }
            Err(TryRecvError::Empty) => ctx.request_repaint(),
            Err(TryRecvError::Disconnected) => {
                self.soltos = None;
                self.avisar_erro("a cópia dos arquivos parou sem resultado".into());
            }
        }
    }

    /// Ponto do mundo sob uma posição da janela, pelo raio na simulação ou no chão (y = 0; z = 0
    /// numa cena 2D).
    fn ponto_sob(&self, p: egui::Pos2) -> Option<Vec3> {
        let r = self.vp.rect;
        if !r.contains(p) {
            return None;
        }
        let pose = self.vp.pose?;
        let uv = Vec2::new(
            (p.x - r.min.x) / r.width().max(1.0),
            (p.y - r.min.y) / r.height().max(1.0),
        );
        let aspecto = self.vp.tamanho_px[0] as f32 / self.vp.tamanho_px[1].max(1) as f32;
        let (o, d) = crate::camera_editor::raio_da_tela(&pose, aspecto, uv);
        let h = &self.sessao.as_ref()?.handle;
        let q = h.quadro().atual;
        let toque = q
            .raio(o, d, 5000.0, sim_core::BodyId::NONE)
            .map(|t| t.point);
        toque.or_else(|| {
            let n = if self.dados.as_ref().is_some_and(|x| x.dim == "2d") {
                Vec3::Z
            } else {
                Vec3::Y
            };
            let t = -o.dot(n) / d.dot(n);
            (t.is_finite() && t > 0.0 && t < 1000.0).then(|| o + d * t)
        })
    }

    /// Copia os arquivos numa thread; a entidade nasce em `ponto` (`None` = sob o cursor).
    pub(crate) fn soltar_arquivos(
        &mut self,
        caminhos: Vec<PathBuf>,
        ponto: Option<Vec3>,
    ) -> Result<(), String> {
        let s = self
            .sessao
            .as_ref()
            .ok_or("abra um projeto antes de soltar arquivos")?;
        if self.soltos.is_some() {
            return Err("espere a cópia anterior terminar".into());
        }
        let projeto = s.projeto.clone();
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("evengia-soltos".into())
            .spawn(move || {
                let mut ocupados = BTreeSet::new();
                let (mut prontos, mut erros) = (Vec::new(), Vec::new());
                for c in caminhos {
                    match trazer(&c, &projeto, &mut ocupados, &mut erros) {
                        Ok(p) => prontos.push(p),
                        Err(e) => erros.push(e),
                    }
                }
                let _ = tx.send((prontos, erros));
            })
            .map_err(|e| e.to_string())?;
        self.soltos = Some(Soltos {
            rx,
            ponto,
            desde: Instant::now(),
        });
        Ok(())
    }

    fn colocar_prontos(&mut self, prontos: Vec<Pronto>, ponto: Vec3) {
        let Some(d) = &self.dados else {
            return;
        };
        if prontos.is_empty() {
            return;
        }
        let mut cena = (*d.cena).clone();
        let dim_2d = d.dim == "2d";
        let (mut ops, mut ids) = (Vec::new(), Vec::new());
        for (i, p) in prontos.iter().enumerate() {
            let base: String = p
                .rel
                .rsplit('/')
                .next()
                .and_then(|n| n.split('.').next())
                .unwrap_or("modelo")
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '_' })
                .collect();
            let id = cena.unique_id(&base.to_lowercase());
            let e = entidade(
                &id,
                &p.rel,
                p.tipo,
                ponto + Vec3::X * 1.5 * i as f32,
                dim_2d,
                p.proporcao,
            );
            cena.entidades.push(e.clone());
            ops.push(SceneOp::AdicionarEntidade {
                entidade: e,
                indice: None,
            });
            ids.push(id);
        }
        let copiados: Vec<EdicaoArquivo> = prontos
            .iter()
            .flat_map(|p| &p.copiados)
            .map(|c| EdicaoArquivo::apagar(c))
            .collect();
        let n = copiados.len();
        let descricao = format!("trazer {}", ids.join(", "));
        let Some(h) = self.sessao.as_ref().map(|s| s.handle.clone()) else {
            return;
        };
        // arquivos e entidades num passo só de desfazer
        let r = h.with_mut(|e| {
            e.iniciar_grupo(&descricao, Author::User);
            let r = if copiados.is_empty() {
                Ok(())
            } else {
                // `apagar` = o arquivo não existia antes
                e.registrar_arquivos(copiados, Author::User, &descricao)
                    .map(|_| ())
            };
            let r = r.and_then(|()| e.apply_ops(ops, Author::User, true).map(|_| ()));
            e.encerrar_grupo();
            r
        });
        self.cadastro.esquecer_arquivos();
        self.forcar_leitura = true;
        match r {
            Ok(()) => {
                self.avisar(format!(
                    "{} na cena ({n} arquivo(s) copiado(s) para assets/)",
                    ids.join(", ")
                ));
                self.selecao_pendente = Some(ids);
            }
            Err(e) => {
                let m = format!("{descricao}: {e}");
                if let Some(r) = &mut self.roteiro {
                    r.registrar_erro(&m);
                }
                self.avisar_erro(m);
            }
        }
    }

    /// Aviso no viewport enquanto arquivos passam por cima da janela.
    pub(crate) fn aviso_de_arraste(&self, ctx: &egui::Context) {
        let n = ctx.input(|i| i.raw.hovered_files.len());
        if n == 0 {
            return;
        }
        let texto = if self.sessao.is_some() {
            format!("solte para pôr {n} arquivo(s) na cena")
        } else {
            "abra um projeto antes de soltar arquivos".into()
        };
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("soltar-arquivos"),
        ))
        .text(
            self.vp.rect.center(),
            egui::Align2::CENTER_CENTER,
            texto,
            egui::FontId::proportional(22.0),
            egui::Color32::WHITE,
        );
    }
}

fn trazer(
    origem: &Path,
    projeto: &Path,
    ocupados: &mut BTreeSet<PathBuf>,
    avisos: &mut Vec<String>,
) -> Result<Pronto, String> {
    let plano = planejar(origem, projeto, ocupados)?;
    let tipo = tipo_de(origem).ok_or("tipo de arquivo desconhecido")?;
    avisos.extend(plano.avisos.iter().cloned());
    copiar(&plano)?;
    let proporcao = match tipo {
        Tipo::Imagem => {
            let p = projeto.join(&plano.principal);
            let (w, h) =
                image::image_dimensions(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            w as f32 / h.max(1) as f32
        }
        Tipo::Modelo => 1.0,
    };
    Ok(Pronto {
        rel: plano.principal,
        tipo,
        proporcao,
        copiados: plano
            .copias
            .iter()
            .filter_map(|(_, para)| relativo(projeto, para))
            .collect(),
    })
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::fs;

    fn novo(nome: &str) -> (PathBuf, PathBuf) {
        let base =
            std::env::temp_dir().join(format!("evengia-soltos-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (fora, projeto) = (base.join("fora"), base.join("projeto"));
        fs::create_dir_all(&fora).unwrap();
        fs::create_dir_all(projeto.join("assets")).unwrap();
        (fora, projeto)
    }

    fn trazer_um(origem: &Path, projeto: &Path) -> Result<Plano, String> {
        let p = planejar(origem, projeto, &mut BTreeSet::new())?;
        copiar(&p)?;
        Ok(p)
    }

    #[test]
    fn nome_repetido_ganha_numero_e_nada_e_sobrescrito() {
        let (fora, projeto) = novo("repetido");
        fs::write(projeto.join("assets/caixa.fbx"), "antigo").unwrap();
        fs::write(fora.join("caixa.fbx"), "novo").unwrap();
        let p = trazer_um(&fora.join("caixa.fbx"), &projeto).unwrap();
        assert_eq!(p.principal, "assets/caixa_2.fbx");
        assert_eq!(
            fs::read_to_string(projeto.join("assets/caixa.fbx")).unwrap(),
            "antigo"
        );
        let p = trazer_um(&fora.join("caixa.fbx"), &projeto).unwrap();
        assert_eq!(p.principal, "assets/caixa_3.fbx");
    }

    #[test]
    fn dois_do_mesmo_lote_nao_disputam_o_nome() {
        let (fora, projeto) = novo("lote");
        fs::create_dir_all(fora.join("b")).unwrap();
        fs::write(fora.join("x.obj"), "").unwrap();
        fs::write(fora.join("b/x.obj"), "").unwrap();
        let mut oc = BTreeSet::new();
        let a = planejar(&fora.join("x.obj"), &projeto, &mut oc).unwrap();
        let b = planejar(&fora.join("b/x.obj"), &projeto, &mut oc).unwrap();
        assert_ne!(a.principal, b.principal);
    }

    #[test]
    fn gltf_leva_o_que_cita() {
        let (fora, projeto) = novo("gltf");
        fs::create_dir_all(fora.join("tex")).unwrap();
        fs::write(fora.join("casa.bin"), "b").unwrap();
        fs::write(fora.join("tex/a cor.png"), "p").unwrap();
        fs::write(
            fora.join("casa.gltf"),
            r#"{"buffers":[{"uri":"casa.bin"},{"uri":"data:;base64,AA=="}],"images":[{"uri":"tex/a%20cor.png"}]}"#,
        )
        .unwrap();
        let p = trazer_um(&fora.join("casa.gltf"), &projeto).unwrap();
        assert_eq!(p.principal, "assets/casa/casa.gltf");
        for f in ["casa.gltf", "casa.bin", "tex/a cor.png"] {
            assert!(projeto.join("assets/casa").join(f).is_file(), "falta {f}");
        }
    }

    #[test]
    fn gltf_malicioso_nao_copia_nada() {
        let (fora, projeto) = novo("malicioso");
        fs::write(fora.parent().unwrap().join("segredo.txt"), "s").unwrap();
        for uri in [
            "../segredo.txt",
            "%2e%2e/segredo.txt",
            "..\\\\segredo.txt",
            "C:/Windows/win.ini",
            "/etc/passwd",
            "file:///etc/passwd",
            "a/../../segredo.txt",
        ] {
            fs::write(
                fora.join("m.gltf"),
                format!(r#"{{"buffers":[{{"uri":"{uri}"}}]}}"#),
            )
            .unwrap();
            assert!(
                trazer_um(&fora.join("m.gltf"), &projeto).is_err(),
                "aceitou {uri}"
            );
        }
        assert_eq!(fs::read_dir(projeto.join("assets")).unwrap().count(), 0);
    }

    #[test]
    fn arquivo_do_projeto_nao_e_copiado() {
        let (_, projeto) = novo("dentro");
        fs::write(projeto.join("assets/a.blend"), "x").unwrap();
        let p = trazer_um(&projeto.join("assets/a.blend"), &projeto).unwrap();
        assert_eq!(p.principal, "assets/a.blend");
        assert!(p.copias.is_empty());
    }

    #[test]
    fn falha_na_copia_nao_deixa_metade() {
        let (fora, projeto) = novo("metade");
        fs::write(fora.join("a"), "a").unwrap();
        let a = projeto.join("assets/a");
        let plano = Plano {
            principal: "assets/a".into(),
            copias: vec![
                (fora.join("a"), a.clone()),
                (fora.join("nao_existe"), projeto.join("assets/b")),
            ],
            avisos: Vec::new(),
        };
        assert!(copiar(&plano).is_err());
        assert!(!a.exists());
    }

    #[test]
    fn imagem_vira_sprite_apoiado_no_chao() {
        let e = entidade("s", "assets/heroi.png", Tipo::Imagem, Vec3::ZERO, true, 0.5);
        assert_eq!(e.transform.translation.y, 0.5);
        let EntityKind::Sprite(s) = &e.kind else {
            panic!("não é sprite");
        };
        assert_eq!(s.tamanho, Vec2::new(0.5, 1.0));
        assert!(!s.voltado);
    }
}
