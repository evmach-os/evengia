//! Materiais do projeto que são cópias antigas da biblioteca.
//!
//! Um projeto pode ter em `materiais/` a sua cópia de um material da engine, e ela vale no lugar da
//! versão nova. Aqui se descobre de que versão a cópia saiu ([`versoes`]), o que a engine mudou desde então e
//! o que a pessoa mudou, campo a campo ([`planejar`]), e se monta o texto novo sem perder as mudanças nem os
//! comentários dela ([`montar`]). Nada aqui toca no disco.
//!
//! A comparação é por valores: comentário, espaço e `1.0` contra `1` não contam.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;

/// O que dizer da versão nova de um material.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Novidade {
    /// O que muda no jogo.
    #[serde(default)]
    pub frase: String,
    /// Materiais que se transformam uns nos outros e só fazem sentido trocados juntos.
    #[serde(default)]
    pub grupo: Option<String>,
    /// Pode mudar como uma fase se resolve.
    #[serde(default)]
    pub aviso: bool,
    /// Já vem escolhido.
    #[serde(default)]
    pub marcado: bool,
    /// O jogo em que a troca foi provada.
    #[serde(default)]
    pub prova: Option<String>,
    /// Defeito conhecido da versão nova: enquanto houver, ela não é oferecida.
    #[serde(default)]
    pub defeito: Option<String>,
}

/// As novidades por material.
pub fn novidades() -> &'static BTreeMap<String, Novidade> {
    static N: OnceLock<BTreeMap<String, Novidade>> = OnceLock::new();
    N.get_or_init(|| {
        ron::from_str(include_str!("../dados/novidades.ron")).unwrap_or_else(|e| {
            tracing::error!("dados/novidades.ron: {e}");
            BTreeMap::new()
        })
    })
}

/// Uma versão que a biblioteca já teve.
#[derive(Clone, Debug)]
pub struct Versao {
    /// Resumo dos valores.
    pub id: String,
    /// O arquivo inteiro.
    pub texto: String,
    folhas: Folhas,
}

/// Versões por material, da mais antiga para a atual.
pub fn versoes() -> &'static BTreeMap<String, Vec<Versao>> {
    static V: OnceLock<BTreeMap<String, Vec<Versao>>> = OnceLock::new();
    V.get_or_init(|| {
        let textos: BTreeMap<String, Vec<String>> =
            ron::from_str(include_str!("../dados/versoes.ron")).unwrap_or_else(|e| {
                tracing::error!("dados/versoes.ron: {e}");
                BTreeMap::new()
            });
        textos
            .into_iter()
            .map(|(nome, textos)| {
                let v = textos
                    .into_iter()
                    .filter_map(|texto| {
                        // o Git pode ter gravado os dados com o fim de linha do Windows
                        let texto = texto.replace("\r\n", "\n");
                        let folhas = ler(&texto)?;
                        Some(Versao {
                            id: folhas.id(),
                            texto,
                            folhas,
                        })
                    })
                    .collect();
                (nome, v)
            })
            .collect()
    })
}

// ---------------------------------------------------------------------------------------------
// Campos de um arquivo, com o lugar de cada valor no texto
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Folha {
    lugar: Range<usize>,
    /// O valor sem comentário nem espaço, com os números numa forma só.
    norma: String,
}

#[derive(Clone, Debug, Default)]
struct Folhas {
    valores: BTreeMap<String, Folha>,
    /// Seção -> fim do último valor dela, onde entra um campo novo.
    secoes: BTreeMap<String, usize>,
    /// Ordem dos campos no arquivo.
    ordem: Vec<String>,
}

impl Folhas {
    fn norma(&self, campo: &str) -> Option<&str> {
        self.valores.get(campo).map(|f| f.norma.as_str())
    }

    /// FNV-1a dos valores, em ordem de campo.
    fn id(&self) -> String {
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        for (c, f) in &self.valores {
            for b in c.bytes().chain(*b"=").chain(f.norma.bytes()).chain(*b";") {
                h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        format!("{h:016x}")
    }
}

struct Leitor<'a> {
    t: &'a str,
    i: usize,
}

impl Leitor<'_> {
    fn resto(&self) -> &str {
        &self.t[self.i..]
    }

    fn atual(&self) -> Option<char> {
        self.resto().chars().next()
    }

    /// Pula espaço, comentários e atributos `#![...]`.
    fn pular(&mut self) {
        loop {
            let r = self.resto();
            if r.starts_with("//") || r.starts_with("#!") {
                self.i += r.find('\n').unwrap_or(r.len());
            } else if r.starts_with("/*") {
                self.i += r.find("*/").map_or(r.len(), |f| f + 2);
            } else {
                match r.chars().next() {
                    Some(c) if c.is_whitespace() || c == '\u{feff}' => self.i += c.len_utf8(),
                    _ => return,
                }
            }
        }
    }

    fn nome(&mut self) -> Option<String> {
        let n: String = self
            .resto()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if n.is_empty() || n.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        self.i += n.len();
        Some(n)
    }

    /// Está em `Nome?( campo:`: entra na seção e fica no primeiro campo.
    fn entrar(&mut self) -> bool {
        let volta = self.i;
        self.nome();
        self.pular();
        if self.atual() == Some('(') {
            self.i += 1;
            self.pular();
            let dentro = self.i;
            if self.nome().is_some() {
                self.pular();
                if self.atual() == Some(':') {
                    self.i = dentro;
                    return true;
                }
            }
        }
        self.i = volta;
        false
    }

    /// Os campos de uma seção até o `)` dela.
    fn secao(&mut self, prefixo: &str, f: &mut Folhas) -> Option<()> {
        loop {
            self.pular();
            if self.atual()? == ')' {
                self.i += 1;
                return Some(());
            }
            let nome = self.nome()?;
            self.pular();
            if self.atual()? != ':' {
                return None;
            }
            self.i += 1;
            self.pular();
            let campo = if prefixo.is_empty() {
                nome
            } else {
                format!("{prefixo}.{nome}")
            };
            let fim = if self.entrar() {
                self.secao(&campo, f)?;
                self.i
            } else {
                let (lugar, norma) = self.valor()?;
                let fim = lugar.end;
                f.ordem.push(campo.clone());
                if f.valores.insert(campo, Folha { lugar, norma }).is_some() {
                    return None;
                }
                fim
            };
            f.secoes.insert(prefixo.to_string(), fim);
            self.pular();
            if self.atual()? == ',' {
                self.i += 1;
            }
        }
    }

    /// Um texto entre aspas, com elas.
    fn texto(&mut self) -> Option<String> {
        let r = self.resto();
        let mut escapa = false;
        let tam = 1 + r[1..].char_indices().find_map(|(k, x)| {
            let fecha = x == '"' && !escapa;
            escapa = x == '\\' && !escapa;
            fecha.then_some(k + 1)
        })?;
        let t = r[..tam].to_string();
        self.i += tam;
        Some(t)
    }

    /// Um valor qualquer, até a vírgula ou o `)` da seção.
    fn valor(&mut self) -> Option<(Range<usize>, String)> {
        let inicio = self.i;
        let (mut fim, mut fundo, mut norma) = (inicio, 0_u32, String::new());
        loop {
            self.pular();
            let c = self.atual()?;
            match c {
                ',' | ')' if fundo == 0 => break,
                '(' | '[' | '{' => {
                    fundo += 1;
                    norma.push(c);
                    self.i += 1;
                }
                ')' | ']' | '}' => {
                    fundo = fundo.checked_sub(1)?;
                    // a vírgula antes do fechamento é opcional
                    if norma.ends_with(',') {
                        norma.pop();
                    }
                    norma.push(c);
                    self.i += 1;
                }
                '"' => {
                    norma.push_str(&self.texto()?);
                }
                ',' | ':' => {
                    norma.push(c);
                    self.i += 1;
                }
                _ => {
                    let r = self.resto();
                    let tam = r
                        .find(|x: char| x.is_whitespace() || "()[]{},:\"/".contains(x))
                        .unwrap_or(r.len())
                        .max(c.len_utf8());
                    let p = &r[..tam];
                    match p.replace('_', "").parse::<f64>() {
                        // `+ 0.0` junta o zero negativo ao positivo
                        Ok(n) if c != '_' => norma.push_str(&format!("{}", n + 0.0)),
                        _ => norma.push_str(p),
                    }
                    self.i += tam;
                }
            }
            fim = self.i;
        }
        (fim > inicio).then_some((inicio..fim, norma))
    }
}

/// O último campo `nome` que começa antes do byte `ate`, em qualquer seção, com o valor e a vírgula dele.
pub(crate) fn campo_no_texto(texto: &str, nome: &str, ate: usize) -> Option<Range<usize>> {
    let mut l = Leitor { t: texto, i: 0 };
    let (mut achado, mut abre_campo) = (None, false);
    loop {
        l.pular();
        let Some(c) = l.atual() else {
            break;
        };
        let inicio = l.i;
        if inicio >= ate {
            break;
        }
        if c == '"' {
            l.texto()?;
            abre_campo = false;
        } else if let Some(n) = l.nome() {
            l.pular();
            if abre_campo && n == nome && l.atual() == Some(':') {
                achado = Some((inicio, l.i + 1));
            }
            abre_campo = false;
        } else {
            abre_campo = matches!(c, '(' | ',');
            l.i += c.len_utf8();
        }
    }
    let (inicio, valor) = achado?;
    l.i = valor;
    l.pular();
    let mut fim = l.valor()?.0.end;
    l.pular();
    if l.atual() == Some(',') {
        fim = l.i + 1;
    }
    Some(inicio..fim)
}

fn ler(texto: &str) -> Option<Folhas> {
    let mut l = Leitor { t: texto, i: 0 };
    let mut f = Folhas::default();
    l.pular();
    if !l.entrar() {
        return None;
    }
    l.secao("", &mut f)?;
    // o formato antigo (v0) tem outras unidades
    (f.norma("version") == Some("1")).then_some(f)
}

// ---------------------------------------------------------------------------------------------
// Plano
// ---------------------------------------------------------------------------------------------

/// O que acontece com um campo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    /// Só a engine mudou: passa ao valor novo.
    Atualiza,
    /// Só a pessoa mudou: fica o dela.
    Mantem,
    /// Os dois mudaram: a pessoa escolhe; sem escolha, fica o dela.
    Escolher,
}

/// Um campo diferente. `None` = o campo não está no arquivo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Campo {
    /// Caminho, como `physics.friction`.
    pub nome: String,
    /// O que acontece.
    pub tipo: Tipo,
    /// Na versão de onde a cópia saiu.
    pub antes: Option<String>,
    /// No projeto.
    pub seu: Option<String>,
    /// Na versão nova.
    pub novo: Option<String>,
}

/// Um material do projeto com versão nova na engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plano {
    /// Nome do material.
    pub nome: String,
    /// Versão de onde a cópia saiu.
    pub origem: String,
    /// Versão atual da engine.
    pub nova: String,
    /// Campos diferentes, na ordem do arquivo novo.
    pub campos: Vec<Campo>,
    /// O que dizer à pessoa.
    pub novidade: Novidade,
}

impl Plano {
    /// Campos de um tipo.
    pub fn do_tipo(&self, tipo: Tipo) -> impl Iterator<Item = &Campo> {
        self.campos.iter().filter(move |c| c.tipo == tipo)
    }

    /// A pessoa ajustou a física e a versão nova também mexe nela: juntas, podem dar um resultado que
    /// ninguém testou.
    pub fn fisica_dos_dois(&self) -> bool {
        let fisica = |c: &Campo| c.nome.starts_with("physics.");
        self.campos
            .iter()
            .any(|c| fisica(c) && c.tipo != Tipo::Atualiza)
            && self
                .campos
                .iter()
                .any(|c| fisica(c) && c.tipo != Tipo::Mantem)
    }
}

/// Situação de um material do projeto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Situacao {
    /// A biblioteca não tem esse material, ou o do projeto é outro com o mesmo nome.
    DoProjeto,
    /// Nada novo na engine para ele.
    EmDia,
    /// Tem versão nova.
    TemNova(Box<Plano>),
}

/// O nome de um material, pelo texto do arquivo.
pub fn nome_de(texto: &str) -> Option<String> {
    let f = ler(texto)?;
    Some(f.norma("name")?.trim_matches('"').to_string())
}

/// Compara a cópia do projeto com as versões da biblioteca. `origem` = a versão anotada na última
/// atualização, se houver; sem ela, vale a versão mais parecida.
pub fn planejar(texto: &str, origem: Option<&str>) -> Situacao {
    let Some(nome) = nome_de(texto) else {
        return Situacao::DoProjeto;
    };
    match versoes().get(&nome) {
        Some(v) => planejar_com(&nome, texto, v, origem),
        None => Situacao::DoProjeto,
    }
}

fn campos_de<'a>(lados: &[&'a Folhas]) -> Vec<&'a str> {
    let mut vistos = BTreeSet::new();
    lados
        .iter()
        .flat_map(|f| f.ordem.iter())
        .map(String::as_str)
        .filter(|c| *c != "version" && vistos.insert(*c))
        .collect()
}

fn planejar_com(nome: &str, texto: &str, versoes: &[Versao], origem: Option<&str>) -> Situacao {
    let (Some(seu), Some(nova)) = (ler(texto), versoes.last()) else {
        return Situacao::DoProjeto;
    };
    let anotada = origem.and_then(|o| versoes.iter().rfind(|v| v.id == o));
    let base = match anotada {
        Some(v) => v,
        None => {
            let longe = |v: &Versao| {
                campos_de(&[&seu, &v.folhas])
                    .into_iter()
                    .filter(|c| seu.norma(c) != v.folhas.norma(c))
                    .count()
            };
            // no empate, a mais nova: não inventa mudança da engine
            let Some((d, v)) = versoes
                .iter()
                .rev()
                .map(|v| (longe(v), v))
                .min_by_key(|(d, _)| *d)
            else {
                return Situacao::DoProjeto;
            };
            // com mais da metade diferente, é outro material com o mesmo nome
            if d * 2 > v.folhas.valores.len() {
                return Situacao::DoProjeto;
            }
            v
        }
    };
    let campos: Vec<Campo> = campos_de(&[&nova.folhas, &seu, &base.folhas])
        .into_iter()
        .filter_map(|c| {
            let (b, s, n) = (base.folhas.norma(c), seu.norma(c), nova.folhas.norma(c));
            let tipo = match (s == b, n == b) {
                _ if s == n => return None,
                (true, _) => Tipo::Atualiza,
                (false, true) => Tipo::Mantem,
                (false, false) => Tipo::Escolher,
            };
            let texto = |x: Option<&str>| x.map(str::to_string);
            Some(Campo {
                nome: c.to_string(),
                tipo,
                antes: texto(b),
                seu: texto(s),
                novo: texto(n),
            })
        })
        .collect();
    if campos.iter().all(|c| c.tipo == Tipo::Mantem) {
        return Situacao::EmDia;
    }
    Situacao::TemNova(Box::new(Plano {
        nome: nome.to_string(),
        origem: base.id.clone(),
        nova: nova.id.clone(),
        campos,
        novidade: novidades().get(nome).cloned().unwrap_or_default(),
    }))
}

/// O arquivo do projeto com a versão nova: muda só os campos do plano. Dos que os dois mudaram, passam ao
/// valor novo só os que estão em `usar_novo`.
pub fn montar(texto: &str, plano: &Plano, usar_novo: &BTreeSet<String>) -> Result<String, String> {
    let v = versoes()
        .get(&plano.nome)
        .ok_or_else(|| format!("a biblioteca não tem o material {}", plano.nome))?;
    let t = montar_com(&texto.replace("\r\n", "\n"), plano, usar_novo, v)?;
    // o fim de linha continua o do arquivo da pessoa
    Ok(if texto.contains("\r\n") {
        t.replace('\n', "\r\n")
    } else {
        t
    })
}

fn montar_com(
    texto: &str,
    plano: &Plano,
    usar_novo: &BTreeSet<String>,
    versoes: &[Versao],
) -> Result<String, String> {
    let achar = |id: &str| versoes.iter().rfind(|v| v.id == id);
    let nova = achar(&plano.nova).ok_or("a versão nova não está na biblioteca")?;
    // cópia que a pessoa não tocou: vai o arquivo novo, com os comentários novos
    let igual = |v: &Versao| v.texto.trim() == texto.trim();
    if versoes.iter().any(igual) {
        return Ok(nova.texto.clone());
    }
    let seu = ler(texto).ok_or("o arquivo não pôde ser lido")?;
    let mut trocas: Vec<(Range<usize>, String)> = Vec::new();
    // seção que a versão nova criou, com os campos dela
    let mut novas: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for c in &plano.campos {
        let troca = match c.tipo {
            Tipo::Atualiza => true,
            Tipo::Mantem => false,
            Tipo::Escolher => usar_novo.contains(&c.nome),
        };
        if !troca {
            continue;
        }
        let valor = nova.folhas.valores.get(&c.nome);
        match (seu.valores.get(&c.nome), valor) {
            (Some(s), Some(n)) => {
                trocas.push((s.lugar.clone(), nova.texto[n.lugar.clone()].to_string()));
            }
            (None, Some(n)) => {
                let (secao, campo) = c.nome.rsplit_once('.').unwrap_or(("", &c.nome));
                let Some(&fim) = seu.secoes.get(secao) else {
                    let valor = &nova.texto[n.lugar.clone()];
                    novas.entry(secao).or_default().push((campo, valor));
                    continue;
                };
                let recuo = 4 * (1 + c.nome.matches('.').count());
                trocas.push((
                    fim..fim,
                    format!(",\n{:recuo$}{campo}: {}", "", &nova.texto[n.lugar.clone()]),
                ));
            }
            (Some(_), None) => {
                return Err(format!(
                    "a versão nova não tem mais o campo `{}`: tire-o à mão",
                    c.nome
                ));
            }
            (None, None) => {}
        }
    }
    for (secao, campos) in novas {
        let (pai, nome) = secao.rsplit_once('.').unwrap_or(("", secao));
        let fim = *seu.secoes.get(pai).ok_or_else(|| {
            format!("falta a seção `{pai}` no arquivo, e a seção `{nome}` é dela")
        })?;
        let recuo = 4 * (1 + secao.matches('.').count());
        let mut v = format!(",\n{:recuo$}{nome}: (\n", "");
        for (campo, valor) in campos {
            v.push_str(&format!("{:1$}{campo}: {valor},\n", "", recuo + 4));
        }
        v.push_str(&format!("{:recuo$})", ""));
        trocas.push((fim..fim, v));
    }
    // de trás para a frente, para os lugares seguintes não andarem; `sort_by` mantém a ordem dos campos novos
    trocas.sort_by_key(|(r, _)| r.start);
    let mut saida = texto.to_string();
    for (r, v) in trocas.into_iter().rev() {
        saida.replace_range(r, &v);
    }
    let lido = crate::format::parse_material(&saida, Path::new(&plano.nome));
    if lido.value.is_none() {
        let motivo: Vec<String> = lido.diagnostics.iter().map(|d| d.message.clone()).collect();
        return Err(format!(
            "o resultado não seria válido: {}",
            motivo.join("; ")
        ));
    }
    Ok(saida)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &str = "Material(\n    version: 1,\n    name: \"lodo\",\n    physics: (\n        density: 1700.0, // kg/m³\n        friction: 0.4,\n        cohesion: 0.6,\n    ),\n    visual: (\n        color: (0.3, 0.2, 0.1),\n        roughness: 0.4,\n    ),\n)\n";

    fn versao(texto: &str) -> Versao {
        let folhas = ler(texto).expect("lê");
        Versao {
            id: folhas.id(),
            texto: texto.into(),
            folhas,
        }
    }

    fn duas() -> Vec<Versao> {
        let v2 = V1
            .replace("friction: 0.4", "friction: 0.5")
            .replace("cohesion: 0.6,", "cohesion: 0.7,\n        viscosity: 0.2,");
        vec![versao(V1), versao(&v2)]
    }

    fn plano(texto: &str, v: &[Versao], origem: Option<&str>) -> Plano {
        match planejar_com("lodo", texto, v, origem) {
            Situacao::TemNova(p) => *p,
            s => panic!("{s:?}"),
        }
    }

    /// Quem mexeu na cópia recebe inteira a seção que não existia, sem perder o que é dele.
    #[test]
    fn secao_nova_entra_inteira() {
        let v2 = V1.replace(
            "    visual: (",
            "    superficie: (\n        suja: Some((canal: Molhado, adere: 1.0)),\n        lava: 0.8,\n    ),\n    visual: (",
        );
        let v = vec![versao(V1), versao(&v2)];
        let seu = V1.replace("roughness: 0.4", "roughness: 0.9");
        let t = montar_com(&seu, &plano(&seu, &v, None), &BTreeSet::new(), &v).expect("monta");
        assert!(t.contains("roughness: 0.9"), "{t}");
        let esperado = "    superficie: (\n        suja: Some((canal: Molhado, adere: 1.0)),\n        lava: 0.8,\n    ),\n)";
        assert!(t.contains(esperado), "{t}");
    }

    /// Só os valores contam.
    #[test]
    fn comentario_espaco_e_forma_do_numero_nao_mudam_a_versao() {
        let outro = V1
            .replace(" // kg/m³", " /* pesada, muito */")
            .replace("1700.0", "1.7e3")
            .replace("(0.3, 0.2, 0.1)", "( 0.30,0.2 , 0.1, )")
            .replace('\n', "\r\n");
        assert_eq!(versao(V1).id, versao(&outro).id);
        assert_ne!(versao(V1).id, versao(&V1.replace("0.4", "0.41")).id);
    }

    #[test]
    fn copia_sem_mudanca_vira_o_arquivo_novo() {
        let v = duas();
        let p = plano(&V1.replace('\n', "\r\n"), &v, None);
        assert_eq!(p.origem, v[0].id);
        assert!(p.campos.iter().all(|c| c.tipo == Tipo::Atualiza));
        assert_eq!(
            montar_com(V1, &p, &BTreeSet::new(), &v).expect("monta"),
            v[1].texto
        );
    }

    #[test]
    fn mantem_o_que_a_pessoa_mudou_e_os_comentarios_dela() {
        let v = duas();
        let seu = V1
            .replace(
                "density: 1700.0, // kg/m³",
                "density: 1900.0, // afinei na ilha 6",
            )
            .replace("friction: 0.4", "friction: 0.9");
        let p = plano(&seu, &v, None);
        let tipos: Vec<_> = p.campos.iter().map(|c| (c.nome.as_str(), c.tipo)).collect();
        assert_eq!(
            tipos,
            [
                ("physics.density", Tipo::Mantem),
                ("physics.friction", Tipo::Escolher),
                ("physics.cohesion", Tipo::Atualiza),
                ("physics.viscosity", Tipo::Atualiza),
            ]
        );
        assert!(p.fisica_dos_dois());

        let meu = montar_com(&seu, &p, &BTreeSet::new(), &v).expect("monta");
        assert!(
            meu.contains("density: 1900.0, // afinei na ilha 6"),
            "{meu}"
        );
        assert!(meu.contains("friction: 0.9") && meu.contains("cohesion: 0.7"));
        assert!(meu.contains("viscosity: 0.2"), "{meu}");
        // com a versão anotada, a escolha não volta a ser perguntada
        assert_eq!(
            planejar_com("lodo", &meu, &v, Some(&p.nova)),
            Situacao::EmDia
        );

        let novo = BTreeSet::from(["physics.friction".to_string()]);
        let novo = montar_com(&seu, &p, &novo, &v).expect("monta");
        assert!(novo.contains("friction: 0.5") && novo.contains("density: 1900.0"));
    }

    #[test]
    fn campo_novo_entra_depois_de_um_ultimo_sem_virgula() {
        let v = duas();
        let seu = V1.replace("cohesion: 0.6,\n", "cohesion: 0.6 // sem vírgula\n");
        let p = plano(&seu, &v, None);
        let t = montar_com(&seu, &p, &BTreeSet::new(), &v).expect("monta");
        assert_eq!(ler(&t).expect("lê").id(), v[1].id, "{t}");
    }

    /// O campo que nem a engine nem as versões dela conhecem é da pessoa, ou de uma engine mais nova.
    #[test]
    fn atualizar_nao_apaga_campo_que_a_engine_nao_conhece() {
        let v = duas();
        let seu = V1.replace(
            "density: 1700.0,",
            "aderencia_magnetica: 5.0, density: 1700.0,",
        );
        let p = plano(&seu, &v, None);
        let t = montar_com(&seu, &p, &BTreeSet::new(), &v).expect("monta");
        assert!(
            t.contains("aderencia_magnetica: 5.0") && t.contains("cohesion: 0.7"),
            "{t}"
        );
    }

    #[test]
    fn outro_material_com_o_mesmo_nome_nao_e_copia() {
        let v = duas();
        let seu = "(version: 1, name: \"lodo\", physics: (density: 1.0, friction: 0.0, cohesion: 0.0), visual: (color: (1.0, 1.0, 1.0), roughness: 0.9))";
        assert_eq!(planejar_com("lodo", seu, &v, None), Situacao::DoProjeto);
        assert_eq!(
            planejar("nada disto é um material", None),
            Situacao::DoProjeto
        );
    }

    /// Cobra `python tools/materiais_versoes.py` de quem muda um material da biblioteca.
    #[test]
    fn a_ultima_versao_guardada_e_a_da_biblioteca() {
        for (arquivo, texto) in crate::builtin::BUILTIN_SOURCES {
            if !arquivo.ends_with(".material.ron") {
                continue;
            }
            let nome = nome_de(texto).unwrap_or_else(|| panic!("{arquivo} não foi lido"));
            let atual = ler(texto).expect("lê").id();
            let guardada = versoes().get(&nome).and_then(|v| v.last());
            assert_eq!(
                guardada.map(|v| v.id.as_str()),
                Some(atual.as_str()),
                "{arquivo} mudou: rode python tools/materiais_versoes.py"
            );
        }
    }

    /// Cada versão guardada, como cópia num projeto, chega à atual com um arquivo válido.
    #[test]
    fn toda_versao_antiga_chega_a_atual() {
        for (nome, v) in versoes() {
            let nova = v.last().expect("tem versão");
            for velha in v {
                // com um comentário a mais, não vale o atalho da cópia intocada
                let seu = format!("// minha cópia\r\n{}", velha.texto.replace('\n', "\r\n"));
                match planejar(&seu, None) {
                    Situacao::EmDia => assert_eq!(velha.id, nova.id, "{nome}"),
                    Situacao::TemNova(p) => {
                        assert_eq!(p.origem, velha.id, "{nome}");
                        // um campo que a versão nova tirou é recusado com o motivo
                        if p.campos.iter().all(|c| c.novo.is_some()) {
                            let t = montar(&seu, &p, &BTreeSet::new())
                                .unwrap_or_else(|e| panic!("{nome} {}: {e}", velha.id));
                            assert_eq!(ler(&t).expect("lê").id(), nova.id, "{nome}");
                            assert_eq!(t.matches('\n').count(), t.matches("\r\n").count());
                        }
                    }
                    Situacao::DoProjeto => panic!("{nome} {} não foi reconhecida", velha.id),
                }
            }
        }
    }

    #[test]
    fn so_vem_marcado_o_que_tem_prova_em_jogo() {
        assert!(!novidades().is_empty());
        for (nome, n) in novidades() {
            assert!(versoes().contains_key(nome), "{nome} não é da biblioteca");
            assert!(!n.marcado || n.prova.is_some(), "{nome} marcado sem prova");
            assert!(
                !n.marcado || n.defeito.is_none(),
                "{nome} marcado com defeito"
            );
        }
    }
}
