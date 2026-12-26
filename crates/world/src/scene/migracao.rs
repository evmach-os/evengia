//! Migração do texto de cenas e prefabs do formato 1 para o 2, sem reescrever o arquivo: só os
//! trechos que mudam são trocados; comentários, ordem e formatação ficam.
//!
//! **O que mudou no formato 2:** um GLB ou glTF voxelizado (`Asset`) passou a olhar para -Z, como os
//! modelos com malha. Cada entidade dessas ganha meia volta em Y no espaço local (depois da rotação
//! que já tem) e continua no mundo como estava. Num prefab, um caminho com parâmetro (`"${modelo}"`)
//! só se conhece na instância: a entidade é marcada com [`super::TAG_FRENTE_ANTIGA`]. Numa sobrescrita de prefab o texto não diz o tipo da
//! entidade: ela é marcada com [`super::EntityOverride::frente_antiga`] e convertida quando o prefab
//! é conhecido.

use super::{SCENE_FORMAT_VERSION, TAG_FRENTE_ANTIGA};
use crate::diag::Diagnostic;
use crate::error::{WorldError, WorldResult};
use glam::Quat;
use std::ops::Range;

/// O caminho é de um modelo glTF.
pub(crate) fn e_gltf(caminho: &str) -> bool {
    let c = caminho.to_ascii_lowercase();
    c.ends_with(".glb") || c.ends_with(".gltf")
}

/// `q` seguida de meia volta em Y local. Só troca e nega componentes: exata.
pub(crate) fn meia_volta(q: Quat) -> Quat {
    Quat::from_xyzw(-q.z, q.w, q.x, -q.y)
}

/// Texto no formato atual e quantas entidades e sobrescritas mudaram. Aceita os formatos 0 (prefab
/// sem versão) e 1.
pub(crate) fn migrar_texto(texto: &str, arquivo: &str) -> WorldResult<(String, usize)> {
    let raiz = Leitor::ler(texto, arquivo)?;
    let mut trocas = Trocas::default();
    match raiz.campo("version") {
        Some(v) => trocas.trocar(v.trecho.clone(), SCENE_FORMAT_VERSION.to_string()),
        None => trocas.inserir(
            raiz.dentro(arquivo, texto)?,
            format!("version: {SCENE_FORMAT_VERSION}, "),
        ),
    }
    let mut n = 0;
    for e in raiz.campo("entidades").map_or(&[][..], |l| &l.itens) {
        let Some((chave, kind)) = e.valor.campo_com_chave("kind") else {
            continue;
        };
        match kind.nome.as_deref() {
            Some("Asset") => {
                let Some(c) = kind.campo("caminho").and_then(|c| c.texto(texto)) else {
                    continue;
                };
                if c.contains("${") {
                    // só a instância sabe o arquivo: decide ao expandir
                    let tag = format!("\"{TAG_FRENTE_ANTIGA}\"");
                    match e.valor.campo("tags").and_then(|t| Some((t.abre?, t))) {
                        Some((dentro, t)) => {
                            let v = if t.itens.is_empty() { "" } else { ", " };
                            trocas.inserir(dentro, format!("{tag}{v}"));
                        }
                        None => trocas.inserir(chave.start, format!("tags: [{tag}], ")),
                    }
                    n += 1;
                } else if e_gltf(&c) {
                    girar(&e.valor, chave.start, texto, arquivo, &mut trocas)?;
                    n += 1;
                }
            }
            Some("Prefab") => {
                for (_, o) in kind.campo("overrides").into_iter().flat_map(No::pares) {
                    let muda = |c: &str| {
                        c == "transform" || c == "transform.rotation" || c.starts_with("kind")
                    };
                    let por_prop = o.campo("props").is_some_and(|p| {
                        p.pares()
                            .any(|(k, _)| k.texto(texto).is_some_and(|k| muda(&k)))
                    });
                    if o.campo("transform").is_some() || por_prop {
                        trocas.inserir(o.dentro(arquivo, texto)?, "frente_antiga: true, ".into());
                        n += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Ok((trocas.aplicar(texto), n))
}

/// Troca o número em `campos` (`["formatos", "cena"]`), se ele existir.
pub(crate) fn trocar_numero(texto: &str, campos: &[&str], valor: u32) -> Option<String> {
    let raiz = Leitor::ler(texto, "").ok()?;
    let mut no = &raiz;
    for c in campos {
        no = no.campo(c)?;
    }
    let mut t = Trocas::default();
    t.trocar(no.trecho.clone(), valor.to_string());
    Some(t.aplicar(texto))
}

/// Dá meia volta na transformação de uma entidade; `antes_de` é onde entra uma transformação nova.
fn girar(
    entidade: &No,
    antes_de: usize,
    texto: &str,
    arquivo: &str,
    trocas: &mut Trocas,
) -> WorldResult<()> {
    const MEIA_VOLTA: &str = "rotation: (0.0, 1.0, 0.0, 0.0)";
    let Some(t) = entidade.campo("transform") else {
        trocas.inserir(antes_de, format!("transform: ({MEIA_VOLTA}), "));
        return Ok(());
    };
    let Some(r) = t.campo("rotation") else {
        let fim = if t.itens.is_empty() { "" } else { ", " };
        trocas.inserir(t.dentro(arquivo, texto)?, format!("{MEIA_VOLTA}{fim}"));
        return Ok(());
    };
    let [x, y, z, w] = &r.itens[..] else {
        return Err(erro(
            arquivo,
            texto,
            r.trecho.start,
            "rotação sem quatro números",
        ));
    };
    let num = |i: &Item| &texto[i.valor.trecho.clone()];
    let menos = |s: &str| match s.strip_prefix('-') {
        Some(p) => p.to_string(),
        None if s.parse::<f64>() == Ok(0.0) => s.to_string(),
        None => format!("-{}", s.trim_start_matches('+')),
    };
    // o mesmo que `meia_volta`, nos textos dos números
    let novos = [menos(num(z)), num(w).into(), num(x).into(), menos(num(y))];
    for (i, novo) in [x, y, z, w].into_iter().zip(novos) {
        trocas.trocar(i.valor.trecho.clone(), novo);
    }
    Ok(())
}

/// Trechos a trocar, em posições do texto original.
#[derive(Default)]
struct Trocas(Vec<(Range<usize>, String)>);

impl Trocas {
    fn trocar(&mut self, onde: Range<usize>, novo: String) {
        self.0.push((onde, novo));
    }

    fn inserir(&mut self, onde: usize, novo: String) {
        self.0.push((onde..onde, novo));
    }

    fn aplicar(mut self, texto: &str) -> String {
        self.0.sort_by_key(|(r, _)| r.start);
        let mut out = String::with_capacity(texto.len() + 64);
        let mut i = 0;
        for (r, novo) in self.0 {
            out.push_str(&texto[i..r.start]);
            out.push_str(&novo);
            i = r.end;
        }
        out.push_str(&texto[i..]);
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Leitor de RON com a posição de cada valor
// ---------------------------------------------------------------------------------------------

/// Valor RON.
struct No {
    /// Nome antes dos parênteses (variante ou estrutura), ou identificador solto.
    nome: Option<String>,
    /// Trecho inteiro.
    trecho: Range<usize>,
    /// Logo depois do `(`, `[` ou `{`.
    abre: Option<usize>,
    /// Campos, itens ou pares.
    itens: Vec<Item>,
}

struct Item {
    /// Nome do campo (e onde ele começa), numa estrutura.
    campo: Option<(String, Range<usize>)>,
    /// Chave, num mapa.
    chave: Option<No>,
    valor: No,
}

impl No {
    /// Tira os invólucros de um item só sem campo: `Some(x)`, `Camera((..))`.
    fn miolo(&self) -> &No {
        match &self.itens[..] {
            [i] if i.campo.is_none()
                && i.chave.is_none()
                && self.nome.is_some()
                && i.valor.abre.is_some() =>
            {
                i.valor.miolo()
            }
            _ => self,
        }
    }

    fn campo(&self, nome: &str) -> Option<&No> {
        self.campo_com_chave(nome).map(|(_, v)| v)
    }

    /// Campo e o trecho do nome dele. `None` (o valor) conta como ausente.
    fn campo_com_chave(&self, nome: &str) -> Option<(&Range<usize>, &No)> {
        self.miolo().itens.iter().find_map(|i| {
            let (n, r) = i.campo.as_ref()?;
            let ausente = i.valor.abre.is_none() && i.valor.nome.as_deref() == Some("None");
            (n == nome && !ausente).then(|| {
                // `Asset(..)` e `Prefab(..)` guardam o nome da variante
                let v = &i.valor;
                let some = v.nome.as_deref() == Some("Some");
                (r, if some { v.miolo() } else { v })
            })
        })
    }

    fn pares(&self) -> impl Iterator<Item = (&No, &No)> {
        self.itens
            .iter()
            .filter_map(|i| Some((i.chave.as_ref()?, i.valor.miolo())))
    }

    /// Texto de uma string.
    fn texto(&self, fonte: &str) -> Option<String> {
        ron::from_str(&fonte[self.trecho.clone()]).ok()
    }

    fn dentro(&self, arquivo: &str, fonte: &str) -> WorldResult<usize> {
        let m = self.miolo();
        m.abre
            .ok_or_else(|| erro(arquivo, fonte, m.trecho.start, "esperava uma estrutura"))
    }
}

fn erro(arquivo: &str, texto: &str, i: usize, m: &str) -> WorldError {
    let antes = &texto[..i.min(texto.len())];
    let linha = antes.matches('\n').count() as u32 + 1;
    let coluna = antes.rsplit('\n').next().map_or(0, |l| l.chars().count()) as u32 + 1;
    WorldError::Ron(Diagnostic::erro(
        arquivo,
        (linha, coluna),
        "migracao",
        format!("não foi possível migrar para o formato {SCENE_FORMAT_VERSION}: {m}"),
    ))
}

struct Leitor<'a> {
    t: &'a str,
    arquivo: &'a str,
    i: usize,
}

impl<'a> Leitor<'a> {
    fn ler(t: &'a str, arquivo: &'a str) -> WorldResult<No> {
        let mut l = Self { t, arquivo, i: 0 };
        l.pular();
        while l.resto().starts_with("#!") {
            // `#![enable(...)]`
            match l.resto().find(']') {
                Some(k) => l.i += k + 1,
                None => return Err(l.falha("atributo sem fim")),
            }
            l.pular();
        }
        let n = l.valor()?;
        l.pular();
        if l.i < t.len() {
            return Err(l.falha("sobra texto depois do valor"));
        }
        Ok(n)
    }

    fn resto(&self) -> &'a str {
        &self.t[self.i..]
    }

    fn ver(&self) -> Option<char> {
        self.resto().chars().next()
    }

    fn falha(&self, m: &str) -> WorldError {
        erro(self.arquivo, self.t, self.i, m)
    }

    /// Espaços e comentários (os de bloco se aninham).
    fn pular(&mut self) {
        loop {
            let r = self.resto();
            self.i += r.len()
                - r.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n'])
                    .len();
            let r = self.resto();
            if r.starts_with("//") {
                self.i += r.find('\n').unwrap_or(r.len());
            } else if r.starts_with("/*") {
                let (mut k, mut nivel) = (2, 1);
                while nivel > 0 && k < r.len() {
                    if r[k..].starts_with("*/") {
                        nivel -= 1;
                        k += 2;
                    } else if r[k..].starts_with("/*") {
                        nivel += 1;
                        k += 2;
                    } else {
                        k += r[k..].chars().next().map_or(1, char::len_utf8);
                    }
                }
                self.i += k;
            } else {
                return;
            }
        }
    }

    fn identificador(&mut self) -> Option<Range<usize>> {
        let r = self.resto();
        if !r.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            return None;
        }
        let n = r
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(r.len());
        self.i += n;
        Some(self.i - n..self.i)
    }

    fn texto(&mut self) -> WorldResult<bool> {
        let r = self.resto();
        let cercas = r
            .strip_prefix('r')
            .map(|x| x.len() - x.trim_start_matches('#').len());
        if let Some(n) = cercas
            && r[1 + n..].starts_with('"')
        {
            let fim = format!("\"{}", "#".repeat(n));
            return match r[n + 2..].find(&fim) {
                Some(k) => {
                    self.i += n + 2 + k + fim.len();
                    Ok(true)
                }
                None => Err(self.falha("texto sem fim")),
            };
        }
        let Some(aspas) = r.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            return Ok(false);
        };
        let mut it = r.char_indices().skip(1);
        while let Some((k, c)) = it.next() {
            if c == '\\' {
                it.next();
            } else if c == aspas {
                self.i += k + 1;
                return Ok(true);
            }
        }
        Err(self.falha("texto sem fim"))
    }

    fn valor(&mut self) -> WorldResult<No> {
        self.pular();
        let ini = self.i;
        let folha = |nome, fim| No {
            nome,
            trecho: ini..fim,
            abre: None,
            itens: Vec::new(),
        };
        if self.texto()? {
            return Ok(folha(None, self.i));
        }
        let nome = self.identificador().map(|r| self.t[r].to_string());
        let depois = self.i;
        self.pular();
        let (fecha, mapa) = match self.ver() {
            Some('(') => (')', false),
            Some('[') if nome.is_none() => (']', false),
            Some('{') if nome.is_none() => ('}', true),
            _ if nome.is_some() => {
                self.i = depois;
                return Ok(folha(nome, depois));
            }
            _ => {
                let r = self.resto();
                let n = r
                    .find(|c: char| !(c.is_alphanumeric() || matches!(c, '+' | '-' | '.' | '_')))
                    .unwrap_or(r.len());
                if n == 0 {
                    return Err(self.falha("valor inesperado"));
                }
                self.i += n;
                return Ok(folha(None, self.i));
            }
        };
        self.i += 1;
        let abre = self.i;
        let mut itens = Vec::new();
        loop {
            self.pular();
            if self.ver() == Some(fecha) {
                self.i += 1;
                break;
            }
            itens.push(self.item(fecha, mapa)?);
            self.pular();
            match self.ver() {
                Some(',') => self.i += 1,
                Some(c) if c == fecha => {}
                _ => return Err(self.falha("esperava ',' ou o fim da lista")),
            }
        }
        Ok(No {
            nome,
            trecho: ini..self.i,
            abre: Some(abre),
            itens,
        })
    }

    fn dois_pontos(&mut self) -> bool {
        self.pular();
        let tem = self.ver() == Some(':');
        self.i += usize::from(tem);
        tem
    }

    fn item(&mut self, fecha: char, mapa: bool) -> WorldResult<Item> {
        if mapa {
            let chave = self.valor()?;
            if !self.dois_pontos() {
                return Err(self.falha("esperava ':'"));
            }
            return Ok(Item {
                campo: None,
                chave: Some(chave),
                valor: self.valor()?,
            });
        }
        let ini = self.i;
        let mut campo = None;
        if fecha == ')'
            && let Some(r) = self.identificador()
        {
            if self.dois_pontos() {
                campo = Some((self.t[r.clone()].to_string(), r));
            } else {
                self.i = ini;
            }
        }
        Ok(Item {
            campo,
            chave: None,
            valor: self.valor()?,
        })
    }
}
