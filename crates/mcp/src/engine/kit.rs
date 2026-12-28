//! O kit: peças que vêm com a engine (`templates/kit/*.json`), prontas para colocar na cena. Personagens que
//! andam, plantas, construções, objetos, céus e luzes, com medidas e uma folha de fotos por categoria.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use exportar::procedencia::{Origem, Procedencia};
use serde::Deserialize;
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{Content, ToolContext, ToolDef, ToolError, ToolGroup, ToolOutput};

/// O que se escreve antes do nome de uma peça em `modelo_colocar`.
pub(super) const PREFIXO: &str = "kit:";
/// Personagem de quem não escolheu nenhum.
pub(super) const JOGADOR: &str = "aventureiro";
const LICENCA: &str = "Licença da Evengia, com permissão de uso em qualquer jogo ou programa (LICENCA.md da Evengia, templates/)";

/// Ferramenta das peças que a própria engine desenha (as árvores): `modelo_colocar` também as aceita.
const GERADOR: &str = "gerador_criar";

fn sim() -> bool {
    true
}

/// Uma peça, ou um céu ou luz pronto (`ferramenta` e `argumentos`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Peca {
    pub nome: String,
    pub categoria: String,
    pub descricao: String,
    /// GLB relativo a `templates/kit/`.
    #[serde(default)]
    pub arquivo: String,
    /// Largura, altura e profundidade, m.
    #[serde(default)]
    pub medidas: Vec<f32>,
    #[serde(default)]
    pub clipes: Vec<String>,
    #[serde(default = "sim")]
    pub colide: bool,
    /// Argumentos de `peca.montar` do Blender que refazem a peça com outras medidas.
    #[serde(default)]
    pub receita: Option<Value>,
    #[serde(default)]
    pub ferramenta: String,
    #[serde(default)]
    pub argumentos: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Indice {
    versao: u32,
    itens: Vec<Peca>,
}

/// `templates/kit`, ao lado dos modelos de jogo.
fn pasta() -> Option<PathBuf> {
    let modelo = crate::modelos::listar().into_iter().next()?.pasta;
    let p = modelo.parent()?.parent()?.join("kit");
    p.is_dir().then_some(p)
}

fn ler_de(pasta: &Path) -> Result<Vec<Peca>, String> {
    let mut arquivos: Vec<PathBuf> = std::fs::read_dir(pasta)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    arquivos.sort();
    let mut v = Vec::new();
    for a in arquivos {
        let nome = a
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let t = std::fs::read_to_string(&a).map_err(|e| format!("{nome}: {e}"))?;
        let i: Indice = serde_json::from_str(&t).map_err(|e| format!("{nome}: {e}"))?;
        if i.versao != 1 {
            return Err(format!("{nome}: versão {} não suportada", i.versao));
        }
        v.extend(i.itens);
    }
    Ok(v)
}

fn ler() -> Result<(PathBuf, Vec<Peca>), ToolError> {
    let p =
        pasta().ok_or_else(|| ToolError::new("esta instalação não tem o kit (templates/kit)"))?;
    let v = ler_de(&p).map_err(|e| ToolError::new(format!("kit ilegível: {e}")))?;
    Ok((p, v))
}

fn por_categoria(v: &[Peca]) -> BTreeMap<&str, Vec<&Peca>> {
    let mut m: BTreeMap<&str, Vec<&Peca>> = BTreeMap::new();
    for p in v {
        m.entry(&p.categoria).or_default().push(p);
    }
    m
}

/// Uma linha por categoria, com os nomes; vazio se não há kit.
pub(super) fn resumo() -> String {
    let Ok((_, v)) = ler() else {
        return String::new();
    };
    let mut t = format!(
        "Kit pronto, para o jogo não ficar de formas simples. Descrições e medidas: `kit_listar` com a categoria; com `fotos: true`, vem também a foto. Colocar: `modelo_colocar` com `modelo: \"{PREFIXO}{JOGADOR}\"`."
    );
    for (c, l) in por_categoria(&v) {
        let nomes: Vec<&str> = l.iter().map(|p| p.nome.as_str()).collect();
        t.push_str(&format!("\n- {c}: {}", nomes.join(", ")));
    }
    t
}

fn linha(p: &Peca, de_todos: &[&String]) -> String {
    let mut t = format!("- `{}`: {}", p.nome, p.descricao);
    if let [l, a, f] = p.medidas[..] {
        t.push_str(&format!(". {l:.2}×{a:.2}×{f:.2} m"));
    }
    let so_dela: Vec<&str> = p
        .clipes
        .iter()
        .filter(|c| !de_todos.contains(c))
        .map(String::as_str)
        .collect();
    if !so_dela.is_empty() {
        t.push_str(&format!(". Também anima: {}", so_dela.join(", ")));
    }
    if !p.ferramenta.is_empty() && p.ferramenta != GERADOR {
        t.push_str(&format!(". Use `{}` com {}", p.ferramenta, p.argumentos));
    }
    if let Some(r) = &p.receita {
        t.push_str(&format!(". Receita: {r}"));
    }
    t
}

/// A categoria em texto: o que vale para todas as peças sai uma vez só.
fn descrever(l: &[&Peca]) -> String {
    let de_todos: Vec<&String> = l.first().map_or_else(Vec::new, |p| {
        p.clipes
            .iter()
            .filter(|c| l.iter().all(|x| x.clipes.contains(c)))
            .collect()
    });
    let mut linhas = Vec::new();
    if !de_todos.is_empty() {
        let nomes: Vec<&str> = de_todos.iter().map(|c| c.as_str()).collect();
        linhas.push(format!("Todos têm as animações: {}.", nomes.join(", ")));
    }
    if l.iter().any(|p| p.receita.is_some()) {
        linhas.push(
            "Com o Blender instalado, a receita refaz a peça em outra medida ou estilo: `blender_executar`, operação `peca.montar`.".into(),
        );
    }
    linhas.extend(l.iter().map(|p| linha(p, &de_todos)));
    linhas.join("\n")
}

/// Arquivos que um GLB cita fora dele (texturas que várias peças dividem), relativos à pasta dele.
fn citados(glb: &[u8]) -> Vec<String> {
    let json = glb
        .get(12..16)
        .and_then(|b| b.try_into().ok())
        .map(|b| u32::from_le_bytes(b) as usize)
        .and_then(|n| glb.get(20..20usize.checked_add(n)?))
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .unwrap_or_default();
    ["images", "buffers"]
        .iter()
        .flat_map(|k| json[*k].as_array().into_iter().flatten())
        .filter_map(|i| i["uri"].as_str())
        // nada de `data:`, caminho absoluto ou que suba de pasta
        .filter(|u| !u.contains(':') && !u.starts_with('/') && !u.split('/').any(|p| p == ".."))
        .map(str::to_string)
        .collect()
}

fn registrar(ctx: &ToolContext, rel: &str, nome: &str) {
    let registro = Procedencia::registrar(
        ctx.sandbox().raiz(),
        rel,
        Origem {
            origem: "proprio".into(),
            licenca: LICENCA.into(),
            pedido: format!("kit da Evengia, peça {nome}"),
            data: crate::history::horario_iso(std::time::SystemTime::now()),
            ..Origem::default()
        },
    );
    if let Err(e) = registro {
        tracing::warn!("procedência de {rel} não registrada: {e}");
    }
}

/// A peça `nome`, se for das que a engine desenha: não há arquivo a copiar.
pub(super) fn de_gerador(nome: &str) -> Option<Peca> {
    let (_, v) = ler().ok()?;
    v.into_iter()
        .find(|p| p.nome == nome && p.ferramenta == GERADOR)
}

/// Copia a peça para `assets/kit/` do projeto, com a procedência, e devolve o caminho dela. A que já está lá
/// fica como está: o autor pode tê-la mudado.
pub(super) fn trazer(ctx: &ToolContext, nome: &str) -> Result<(String, Peca), ToolError> {
    let (pasta, v) = ler()?;
    let Some(p) = v.iter().find(|p| p.nome == nome) else {
        let categorias: Vec<&str> = por_categoria(&v).into_keys().collect();
        return Err(ToolError::new(format!(
            "o kit não tem `{nome}`; veja os nomes com `kit_listar` (categorias: {})",
            categorias.join(", ")
        )));
    };
    if p.arquivo.is_empty() {
        return Err(ToolError::new(format!(
            "`{nome}` não é um modelo: use `{}` com {}",
            p.ferramenta, p.argumentos
        )));
    }
    let rel = format!("assets/kit/{nome}.glb");
    let origem = pasta.join(&p.arquivo);
    let ler = |de: &Path| {
        std::fs::read(de).map_err(|e| {
            ToolError::new(format!(
                "a peça `{nome}` do kit não abre ({}): {e}",
                de.display()
            ))
        })
    };
    if !ctx.sandbox().resolver_escrita(&rel)?.is_file() {
        let dados = ler(&origem)?;
        // as texturas primeiro: um GLB sem elas apareceria branco
        for c in citados(&dados) {
            let junto = format!("assets/kit/{c}");
            if ctx.sandbox().resolver_escrita(&junto)?.is_file() {
                continue;
            }
            let b = ler(&origem.with_file_name(&c))?;
            super::criacao::gravar(ctx, &junto, &b, &format!("textura do kit {c}"))?;
            registrar(ctx, &junto, nome);
        }
        super::criacao::gravar(ctx, &rel, &dados, &format!("peça do kit {nome}"))?;
        registrar(ctx, &rel, nome);
    }
    Ok((rel, p.clone()))
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "kit_listar",
            ToolGroup::Leitura,
            "Kit de peças prontas",
            "Peças prontas: personagens que andam, plantas, rochas, construções, móveis, objetos, veículos, céus e luzes. Sem argumentos, os nomes; com `categoria`, a descrição e as medidas de cada peça e, com `fotos`, uma imagem com todas. Para colocar: `modelo_colocar`.",
            objeto(
                json!({
                    "categoria": { "type": "string" },
                    "fotos": { "type": "boolean", "description": "Traz a folha de fotos da categoria (padrão: false)." }
                }),
                &[], false),
            |_c, a, _ctx| async move {
                let (pasta, v) = ler()?;
                let Some(cat) = texto_opcional(&a, "categoria") else {
                    return Ok(ToolOutput::texto(resumo()));
                };
                let m = por_categoria(&v);
                let l = m.get(cat).ok_or_else(|| {
                    let ha: Vec<&str> = m.keys().copied().collect();
                    ToolError::new(format!("o kit não tem a categoria `{cat}`; há: {}", ha.join(", ")))
                })?;
                let mut o = ToolOutput::texto(descrever(l));
                if booleano(&a, "fotos", false) {
                    let foto = std::fs::read(pasta.join("fotos").join(format!("{cat}.jpg")))
                        .map_err(|_| ToolError::new(format!("a categoria `{cat}` não tem fotos")))?;
                    // uma folha com todas as peças custa menos que uma imagem por peça
                    o.conteudo.push(Content::imagem(&foto, "image/jpeg"));
                }
                Ok(o)
            },
        )
        .somente_leitura(),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    /// As árvores e os arbustos do kit são geradores que a cena aceita, com as medidas que o kit diz.
    #[test]
    fn arvores_do_kit_tem_as_medidas_ditas() {
        let mut quantas = 0;
        for p in ler().map_err(|e| e.mensagem).unwrap().1 {
            if p.ferramenta != GERADOR {
                continue;
            }
            quantas += 1;
            assert_eq!(p.argumentos["tipo"], "arvore_cenario", "{}", p.nome);
            let a: generators::TreeParams =
                serde_json::from_value(p.argumentos["params"].clone()).unwrap();
            if !a.especie.tem_particulas() {
                // a coroa do coqueiro só o desenho conhece: ela passa um pouco do alto do tronco
                let tronco = generators::grow_tree(&a).unwrap().height();
                assert!((0.7..0.95).contains(&(tronco / p.medidas[1])), "{}", p.nome);
                continue;
            }
            let t = generators::generate_tree(&a).unwrap();
            let (mut lo, mut hi) = (glam::Vec3::MAX, glam::Vec3::MIN);
            for q in &t.asset.particles {
                (lo, hi) = (lo.min(q.pos), hi.max(q.pos));
            }
            let m = hi - lo;
            let dita = glam::Vec3::from_slice(&p.medidas);
            assert!(
                ((m - dita) / m).abs().max_element() < 0.1,
                "{}: {m} e o kit diz {dita}",
                p.nome
            );
        }
        assert_eq!(quantas, 8);
    }

    #[test]
    fn toda_peca_existe_e_tem_nome_unico() {
        let (pasta, v) = ler().map_err(|e| e.mensagem).unwrap();
        let mut nomes = std::collections::BTreeSet::new();
        let mut erros = Vec::new();
        for p in &v {
            let n = &p.nome;
            if !nomes.insert(n.clone()) {
                erros.push(format!("{n}: repetido"));
            }
            if !n
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                erros.push(format!("{n}: nome fora do padrão"));
            }
            if p.arquivo.is_empty() == p.ferramenta.is_empty() {
                erros.push(format!(
                    "{n}: precisa de arquivo ou de ferramenta, e de um só"
                ));
            }
            if !p.arquivo.is_empty() && (p.medidas.len() != 3 || !pasta.join(&p.arquivo).is_file())
            {
                erros.push(format!("{n}: sem medidas ou sem o arquivo {}", p.arquivo));
            }
        }
        for (c, l) in por_categoria(&v) {
            let foto = pasta.join("fotos").join(format!("{c}.jpg"));
            if l.iter().any(|p| !p.arquivo.is_empty()) && !foto.is_file() {
                erros.push(format!("{c}: sem a folha de fotos"));
            }
        }
        assert!(erros.is_empty(), "{}", erros.join("\n"));
        let j = v.iter().find(|p| p.nome == JOGADOR).unwrap();
        for clipe in ["parado", "andar", "correr", "pular"] {
            assert!(j.clipes.iter().any(|c| c == clipe), "{clipe}");
        }
        // entra na resposta de `projeto_criar`, e a categoria é pedida no perfil essencial
        assert!(resumo().len() < 2500, "{}", resumo().len());
        for (c, l) in por_categoria(&v) {
            let n = descrever(&l).len();
            assert!(n < 3500, "{c}: {n} bytes");
        }
    }

    #[test]
    fn acha_as_texturas_de_fora_e_recusa_as_que_saem_da_pasta() {
        let glb = |j: Value| {
            let j = j.to_string();
            let mut b = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
            b.extend((j.len() as u32).to_le_bytes());
            b.extend(b"JSON");
            b.extend(j.as_bytes());
            b
        };
        let b = glb(json!({ "images": [
            { "uri": "texturas/madeira.jpg" }, { "bufferView": 0 }, { "uri": "../fora.jpg" },
            { "uri": "data:image/png;base64,AA" }, { "uri": "C:/x.jpg" }
        ] }));
        assert_eq!(citados(&b), ["texturas/madeira.jpg"]);
        assert!(citados(b"curto").is_empty());
        assert!(citados(&b[..30]).is_empty());
    }
}
