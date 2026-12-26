//! Executável do Windows (PE/PE32+) em Rust puro: recursos (ler e gravar), versão, subsistema e
//! DLLs importadas. Os recursos novos vão numa seção acrescentada no fim, então nada do código
//! muda de lugar.

use crate::ErroExportar;
use std::collections::BTreeMap;

/// Tipo de recurso: ícone.
pub const RT_ICON: u32 = 3;
/// Tipo de recurso: grupo de ícones.
pub const RT_GROUP_ICON: u32 = 14;
/// Tipo de recurso: informação de versão.
pub const RT_VERSION: u32 = 16;
/// Português do Brasil.
pub const IDIOMA_PT_BR: u32 = 0x0416;

/// Identificador de recurso. Os nomes vêm antes dos números, como o formato exige.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Id {
    /// Por nome (UTF-16).
    Nome(Vec<u16>),
    /// Por número.
    Numero(u32),
}

/// Um recurso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recurso {
    /// Tipo ([`RT_ICON`]...).
    pub tipo: Id,
    /// Identificador.
    pub id: Id,
    /// Idioma.
    pub idioma: Id,
    /// Conteúdo.
    pub dados: Vec<u8>,
}

fn erro(texto: impl Into<String>) -> ErroExportar {
    ErroExportar::Executavel(texto.into())
}

fn grande() -> ErroExportar {
    erro("executável grande demais")
}

fn u16_em(b: &[u8], o: usize) -> Option<u16> {
    let f = b.get(o..o.checked_add(2)?)?;
    Some(u16::from_le_bytes([f[0], f[1]]))
}

fn u32_em(b: &[u8], o: usize) -> Option<u32> {
    let f = b.get(o..o.checked_add(4)?)?;
    Some(u32::from_le_bytes([f[0], f[1], f[2], f[3]]))
}

fn por_u16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn por_u32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

fn alinhar(v: u64, a: u32) -> u64 {
    v.next_multiple_of(u64::from(a.max(1)))
}

#[derive(Clone, Copy, Debug)]
struct Secao {
    vtam: u32,
    va: u32,
    tam: u32,
    pos: u32,
}

/// Posições dos campos do cabeçalho.
#[derive(Clone, Debug)]
struct Cabecalho {
    coff: usize,
    opcional: usize,
    diretorios: usize,
    n_diretorios: u32,
    tabela: usize,
    secoes: Vec<Secao>,
    alinhamento: u32,
    alinhamento_arquivo: u32,
    tam_cabecalhos: u32,
}

impl Cabecalho {
    /// `None` = não é PE.
    fn ler(b: &[u8]) -> Option<Self> {
        if b.get(..2)? != b"MZ" {
            return None;
        }
        let pe = u32_em(b, 0x3C)? as usize;
        if b.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let coff = pe + 4;
        let n_secoes = usize::from(u16_em(b, coff + 2)?);
        let opcional = coff + 20;
        let diretorios = match u16_em(b, opcional)? {
            0x20b => opcional + 112,
            0x10b => opcional + 96,
            _ => return None,
        };
        let tabela = opcional + usize::from(u16_em(b, coff + 16)?);
        let secoes = (0..n_secoes)
            .map(|i| {
                let s = tabela + i * 40;
                Some(Secao {
                    vtam: u32_em(b, s + 8)?,
                    va: u32_em(b, s + 12)?,
                    tam: u32_em(b, s + 16)?,
                    pos: u32_em(b, s + 20)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            coff,
            opcional,
            diretorios,
            n_diretorios: u32_em(b, diretorios - 4)?,
            tabela,
            secoes,
            alinhamento: u32_em(b, opcional + 32)?,
            alinhamento_arquivo: u32_em(b, opcional + 36)?,
            tam_cabecalhos: u32_em(b, opcional + 60)?,
        })
    }

    /// (endereço, tamanho) de um diretório; zeros se não há.
    fn diretorio(&self, b: &[u8], i: u32) -> (u32, u32) {
        if i >= self.n_diretorios {
            return (0, 0);
        }
        let o = self.diretorios + i as usize * 8;
        (u32_em(b, o).unwrap_or(0), u32_em(b, o + 4).unwrap_or(0))
    }

    fn posicao(&self, rva: u32) -> Option<usize> {
        self.secoes.iter().find_map(|s| {
            let dentro = rva.checked_sub(s.va)?;
            (dentro < s.tam).then(|| s.pos as usize + dentro as usize)
        })
    }
}

/// O conteúdo é um executável ou DLL do Windows.
pub fn e_pe(b: &[u8]) -> bool {
    Cabecalho::ler(b).is_some()
}

/// DLLs importadas (tabela normal e a atrasada), como o `dumpbin /dependents`. `None` se não for
/// PE; um assembly .NET volta só com `mscoree.dll`, ou vazio.
pub fn importacoes(b: &[u8]) -> Option<Vec<String>> {
    let c = Cabecalho::ler(b)?;
    let texto = |o: usize| -> Option<String> {
        let r = b.get(o..)?;
        let fim = r.iter().position(|x| *x == 0)?;
        Some(String::from_utf8_lossy(&r[..fim]).into_owned())
    };
    let mut nomes = Vec::new();
    // (diretório, tamanho do descritor, posição do endereço do nome no descritor)
    for (dir, tamanho, nome) in [(1, 20, 12), (13, 32, 4)] {
        let (rva, _) = c.diretorio(b, dir);
        let Some(mut d) = (rva != 0).then(|| c.posicao(rva)).flatten() else {
            continue;
        };
        while let Some(r) = u32_em(b, d + nome).filter(|r| *r != 0) {
            if let Some(n) = c.posicao(r).and_then(texto) {
                nomes.push(n);
            }
            d += tamanho;
        }
    }
    nomes.sort_by_key(|n| n.to_lowercase());
    nomes.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    Some(nomes)
}

/// DLL do redistribuível do Visual C++.
pub fn dll_do_vc(nome: &str) -> bool {
    let n = nome.to_lowercase();
    ["vcruntime", "msvcp", "concrt", "vccorlib", "vcomp"]
        .iter()
        .any(|p| n.starts_with(p))
}

/// Lê todos os recursos.
pub fn ler_recursos(b: &[u8]) -> Result<Vec<Recurso>, ErroExportar> {
    let c = Cabecalho::ler(b).ok_or_else(|| erro("não é um executável do Windows"))?;
    let (rva, _) = c.diretorio(b, 2);
    if rva == 0 {
        return Ok(Vec::new());
    }
    let base = c
        .posicao(rva)
        .ok_or_else(|| erro("tabela de recursos fora das seções"))?;
    let mut v = Vec::new();
    let mut caminho = Vec::new();
    ler_nivel(b, &c, base, 0, &mut caminho, &mut v).ok_or_else(|| erro("recursos inválidos"))?;
    Ok(v)
}

fn ler_nivel(
    b: &[u8],
    c: &Cabecalho,
    base: usize,
    desloc: usize,
    caminho: &mut Vec<Id>,
    v: &mut Vec<Recurso>,
) -> Option<()> {
    let d = base.checked_add(desloc)?;
    let n = usize::from(u16_em(b, d + 12)?) + usize::from(u16_em(b, d + 14)?);
    for i in 0..n {
        let e = d + 16 + i * 8;
        let (nome, filho) = (u32_em(b, e)?, u32_em(b, e + 4)?);
        let id = if nome & 0x8000_0000 != 0 {
            let o = base + (nome & 0x7fff_ffff) as usize;
            let tamanho = usize::from(u16_em(b, o)?);
            Id::Nome(
                (0..tamanho)
                    .map(|k| u16_em(b, o + 2 + k * 2))
                    .collect::<Option<_>>()?,
            )
        } else {
            Id::Numero(nome)
        };
        caminho.push(id);
        let subpasta = filho & 0x8000_0000 != 0;
        let filho = (filho & 0x7fff_ffff) as usize;
        match (subpasta, caminho.as_slice()) {
            (true, [_] | [_, _]) => ler_nivel(b, c, base, filho, caminho, v)?,
            (false, [tipo, id, idioma]) => {
                let o = base + filho;
                let pos = c.posicao(u32_em(b, o)?)?;
                let tamanho = u32_em(b, o + 4)? as usize;
                v.push(Recurso {
                    tipo: tipo.clone(),
                    id: id.clone(),
                    idioma: idioma.clone(),
                    dados: b.get(pos..pos.checked_add(tamanho)?)?.to_vec(),
                });
                // arquivo defeituoso que repete entradas sem fim
                if v.len() > 65_536 {
                    return None;
                }
            }
            _ => return None,
        }
        caminho.pop();
    }
    Some(())
}

/// Monta a seção de recursos para o endereço `rva`.
fn montar_secao(recursos: &[Recurso], rva: u32) -> Result<Vec<u8>, ErroExportar> {
    type Folhas<'a> = BTreeMap<&'a Id, &'a [u8]>;
    let mut arvore: BTreeMap<&Id, BTreeMap<&Id, Folhas<'_>>> = BTreeMap::new();
    for r in recursos {
        arvore
            .entry(&r.tipo)
            .or_default()
            .entry(&r.id)
            .or_default()
            .insert(&r.idioma, &r.dados);
    }
    let tabela = |n: usize| 16 + n * 8;
    // ordem no arquivo: tabelas (tipos, ids, idiomas), descritores, nomes, conteúdo
    let tam_ids: usize = arvore.values().map(|t| tabela(t.len())).sum();
    let tam_idiomas: usize = arvore
        .values()
        .flat_map(|t| t.values())
        .map(|i| tabela(i.len()))
        .sum();
    let folhas: usize = arvore
        .values()
        .flat_map(|t| t.values())
        .map(BTreeMap::len)
        .sum();
    let inicio_ids = tabela(arvore.len());
    let inicio_idiomas = inicio_ids + tam_ids;
    let inicio_descritores = inicio_idiomas + tam_idiomas;
    let inicio_nomes = inicio_descritores + folhas * 16;

    let mut nomes: Vec<u8> = Vec::new();
    let mut campo = |id: &Id| -> u32 {
        match id {
            Id::Numero(n) => *n,
            Id::Nome(t) => {
                let o = inicio_nomes + nomes.len();
                nomes.extend((t.len() as u16).to_le_bytes());
                nomes.extend(t.iter().flat_map(|c| c.to_le_bytes()));
                0x8000_0000 | o as u32
            }
        }
    };
    fn cabecalho<'a>(s: &mut Vec<u8>, chaves: impl Iterator<Item = &'a &'a Id>) {
        let (mut nomes, mut numeros) = (0u16, 0u16);
        for id in chaves {
            match id {
                Id::Nome(_) => nomes += 1,
                Id::Numero(_) => numeros += 1,
            }
        }
        s.extend([0u8; 12]);
        s.extend(nomes.to_le_bytes());
        s.extend(numeros.to_le_bytes());
    }
    let pasta = |o: usize| (0x8000_0000 | o as u32).to_le_bytes();

    let mut tipos = Vec::new();
    let mut ids = Vec::new();
    let mut idiomas = Vec::new();
    let mut conteudos: Vec<&[u8]> = Vec::new();
    cabecalho(&mut tipos, arvore.keys());
    for (tipo, por_id) in &arvore {
        tipos.extend(campo(tipo).to_le_bytes());
        tipos.extend(pasta(inicio_ids + ids.len()));
        cabecalho(&mut ids, por_id.keys());
        for (id, por_idioma) in por_id {
            ids.extend(campo(id).to_le_bytes());
            ids.extend(pasta(inicio_idiomas + idiomas.len()));
            cabecalho(&mut idiomas, por_idioma.keys());
            for (idioma, dados) in por_idioma {
                idiomas.extend(campo(idioma).to_le_bytes());
                let o = inicio_descritores + conteudos.len() * 16;
                idiomas.extend((o as u32).to_le_bytes());
                conteudos.push(dados);
            }
        }
    }
    let mut pos = (inicio_nomes + nomes.len()).next_multiple_of(8);
    let mut descritores = Vec::new();
    for d in &conteudos {
        let endereco = u32::try_from(pos)
            .ok()
            .and_then(|p| p.checked_add(rva))
            .ok_or_else(|| erro("recursos grandes demais"))?;
        descritores.extend(endereco.to_le_bytes());
        descritores.extend((d.len() as u32).to_le_bytes());
        descritores.extend([0u8; 8]);
        pos = (pos + d.len()).next_multiple_of(8);
    }
    let mut s = tipos;
    s.extend(ids);
    s.extend(idiomas);
    s.extend(descritores);
    s.extend(nomes);
    for d in conteudos {
        s.resize(s.len().next_multiple_of(8), 0);
        s.extend(d);
    }
    Ok(s)
}

/// Troca todos os recursos do executável pelos dados (os que devem ficar precisam estar na lista).
/// A assinatura digital, se havia, sai: ela deixa de valer com qualquer mudança.
pub fn gravar_recursos(b: &mut Vec<u8>, recursos: &[Recurso]) -> Result<(), ErroExportar> {
    let c = Cabecalho::ler(b).ok_or_else(|| erro("não é um executável do Windows"))?;
    if c.n_diretorios < 5
        || c.tabela < c.diretorios + 40
        || c.alinhamento == 0
        || c.alinhamento_arquivo == 0
    {
        return Err(erro("cabeçalho sem diretório de recursos"));
    }
    let (pos_cert, tam_cert) = c.diretorio(b, 4);
    if pos_cert != 0 {
        if u64::from(pos_cert) + u64::from(tam_cert) == b.len() as u64 {
            b.truncate(pos_cert as usize);
        }
        por_u32(b, c.diretorios + 32, 0);
        por_u32(b, c.diretorios + 36, 0);
    }
    let mut n = c.secoes.len();
    let (rva_antigo, _) = c.diretorio(b, 2);
    let mut tirado = 0;
    // seção de recursos no fim do arquivo: sai de vez; noutro lugar, fica sem uso
    if let Some(s) = c.secoes.last().copied()
        && rva_antigo != 0
        && s.va == rva_antigo
        && s.pos != 0
        && u64::from(s.pos) + u64::from(s.tam) >= b.len() as u64
        && c.secoes[..n - 1].iter().all(|o| o.pos < s.pos)
    {
        b.truncate(s.pos as usize);
        n -= 1;
        tirado = s.tam;
        let o = c.tabela + n * 40;
        b[o..o + 40].fill(0);
    }
    let nova = c.tabela + n * 40;
    let primeira = c.secoes[..n]
        .iter()
        .filter(|s| s.pos != 0)
        .map(|s| s.pos)
        .min()
        .unwrap_or(c.tam_cabecalhos)
        .min(c.tam_cabecalhos) as usize;
    let cabe = nova + 40 <= primeira
        && b.get(nova..nova + 40)
            .is_some_and(|f| f.iter().all(|x| *x == 0));
    if !cabe {
        return Err(erro("sem espaço no cabeçalho para a seção de recursos"));
    }
    let fim = c.secoes[..n]
        .iter()
        .map(|s| u64::from(s.va) + u64::from(s.vtam.max(s.tam)))
        .max()
        .unwrap_or(u64::from(c.tam_cabecalhos));
    let va = u32::try_from(alinhar(fim, c.alinhamento)).map_err(|_| grande())?;
    let secao = montar_secao(recursos, va)?;
    let vtam = u32::try_from(secao.len()).map_err(|_| grande())?;
    let pos =
        u32::try_from(alinhar(b.len() as u64, c.alinhamento_arquivo)).map_err(|_| grande())?;
    let tam =
        u32::try_from(alinhar(u64::from(vtam), c.alinhamento_arquivo)).map_err(|_| grande())?;
    let imagem = u32::try_from(alinhar(u64::from(va) + u64::from(vtam), c.alinhamento))
        .map_err(|_| grande())?;
    let total = pos.checked_add(tam).ok_or_else(grande)? as usize;
    b.resize(pos as usize, 0);
    b.extend(&secao);
    b.resize(total, 0);

    b[nova..nova + 8].copy_from_slice(b".rsrc\0\0\0");
    por_u32(b, nova + 8, vtam);
    por_u32(b, nova + 12, va);
    por_u32(b, nova + 16, tam);
    por_u32(b, nova + 20, pos);
    // dados inicializados, leitura
    por_u32(b, nova + 36, 0x4000_0040);
    por_u16(b, c.coff + 2, n as u16 + 1);
    let inicializados = u32_em(b, c.opcional + 8).unwrap_or(0);
    por_u32(
        b,
        c.opcional + 8,
        inicializados.saturating_sub(tirado).saturating_add(tam),
    );
    por_u32(b, c.opcional + 56, imagem);
    por_u32(b, c.diretorios + 16, va);
    por_u32(b, c.diretorios + 20, vtam);
    somar(b, &c);
    Ok(())
}

/// Recalcula a soma de verificação do cabeçalho.
fn somar(b: &mut [u8], c: &Cabecalho) {
    let campo = c.opcional + 64;
    por_u32(b, campo, 0);
    let mut soma: u64 = b
        .chunks(2)
        .map(|p| u64::from(p[0]) | (u64::from(p.get(1).copied().unwrap_or(0)) << 8))
        .sum();
    while soma > 0xffff {
        soma = (soma & 0xffff) + (soma >> 16);
    }
    por_u32(b, campo, (soma + b.len() as u64) as u32);
}

/// Marca o executável como programa de janela: o Windows não abre um console junto.
pub fn sem_console(b: &mut [u8]) -> Result<(), ErroExportar> {
    let c = Cabecalho::ler(b).ok_or_else(|| erro("não é um executável do Windows"))?;
    if b.len() < c.opcional + 70 {
        return Err(erro("cabeçalho incompleto"));
    }
    por_u16(b, c.opcional + 68, 2);
    somar(b, &c);
    Ok(())
}

/// O executável é programa de janela.
pub fn e_de_janela(b: &[u8]) -> bool {
    Cabecalho::ler(b).is_some_and(|c| u16_em(b, c.opcional + 68) == Some(2))
}

/// `1.2.3-beta` → `[1, 2, 3, 0]`.
pub fn numeros_da_versao(versao: &str) -> [u16; 4] {
    let mut v = [0u16; 4];
    for (alvo, parte) in v
        .iter_mut()
        .zip(versao.trim().trim_start_matches('v').split('.'))
    {
        let digitos: String = parte.chars().take_while(char::is_ascii_digit).collect();
        *alvo = match digitos.parse::<u64>() {
            Ok(n) => n.min(u64::from(u16::MAX)) as u16,
            Err(_) => 0,
        };
        if digitos.len() != parte.len() {
            break;
        }
    }
    v
}

fn utf16z(t: &str) -> Vec<u8> {
    t.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Bloco do VS_VERSIONINFO: tamanho, tamanho do valor, tipo, chave, valor e filhos, em múltiplos
/// de quatro bytes.
fn bloco(chave: &str, texto: bool, valor: &[u8], filhos: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; 6];
    b.extend(utf16z(chave));
    b.resize(b.len().next_multiple_of(4), 0);
    b.extend(valor);
    for f in filhos {
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(f);
    }
    let tamanho_valor = if texto { valor.len() / 2 } else { valor.len() };
    let total = b.len() as u16;
    por_u16(&mut b, 0, total);
    por_u16(&mut b, 2, tamanho_valor as u16);
    por_u16(&mut b, 4, u16::from(texto));
    b
}

/// Recurso de versão com as propriedades mostradas pelo Windows.
pub fn recurso_de_versao(versao: &str, textos: &[(&str, &str)]) -> Recurso {
    let v = numeros_da_versao(versao);
    let alto = (u32::from(v[0]) << 16) | u32::from(v[1]);
    let baixo = (u32::from(v[2]) << 16) | u32::from(v[3]);
    let fixo: Vec<u8> = [
        0xFEEF_04BD,
        0x0001_0000,
        alto,
        baixo,
        alto,
        baixo,
        0x3F,
        0,
        0x0004_0004,
        1,
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|x: &u32| x.to_le_bytes())
    .collect();
    let cadeias: Vec<Vec<u8>> = textos
        .iter()
        .filter(|(_, t)| !t.is_empty())
        .map(|(chave, t)| {
            // o bloco inteiro cabe em 16 bits
            let t: String = t.chars().filter(|c| !c.is_control()).take(500).collect();
            bloco(chave, true, &utf16z(&t), &[])
        })
        .collect();
    let tabela = bloco("041604B0", true, &[], &cadeias);
    let traducao = [0x16, 0x04, 0xB0, 0x04];
    let dados = bloco(
        "VS_VERSION_INFO",
        false,
        &fixo,
        &[
            bloco("StringFileInfo", true, &[], &[tabela]),
            bloco(
                "VarFileInfo",
                true,
                &[],
                &[bloco("Translation", false, &traducao, &[])],
            ),
        ],
    );
    Recurso {
        tipo: Id::Numero(RT_VERSION),
        id: Id::Numero(1),
        idioma: Id::Numero(IDIOMA_PT_BR),
        dados,
    }
}

/// Lê de volta as propriedades de um recurso de versão.
pub fn ler_versao(dados: &[u8]) -> BTreeMap<String, String> {
    fn chave(b: &[u8], mut o: usize) -> Option<(String, usize)> {
        let mut t = Vec::new();
        loop {
            let c = u16_em(b, o)?;
            o += 2;
            if c == 0 {
                return Some((String::from_utf16_lossy(&t), o));
            }
            t.push(c);
        }
    }
    fn andar(b: &[u8], o: usize, nivel: u32, m: &mut BTreeMap<String, String>) -> Option<usize> {
        let tamanho = usize::from(u16_em(b, o)?);
        let valor = usize::from(u16_em(b, o + 2)?);
        let texto = u16_em(b, o + 4)? == 1;
        let fim = o + tamanho;
        if tamanho < 6 || fim > b.len() || nivel > 4 {
            return None;
        }
        let (nome, p) = chave(b, o + 6)?;
        let mut p = p.next_multiple_of(4);
        if texto && valor > 0 {
            m.insert(nome, chave(b, p)?.0);
            return Some(fim);
        }
        p += valor;
        while p.next_multiple_of(4) + 6 <= fim {
            p = andar(b, p.next_multiple_of(4), nivel + 1, m)?;
        }
        Some(fim)
    }
    let mut m = BTreeMap::new();
    let _ = andar(dados, 0, 0, &mut m);
    m
}

/// Executável mínimo de 64 bits para os testes: uma seção de código e, se pedido, recursos numa
/// seção no meio, com outra depois.
#[cfg(test)]
pub(crate) fn sintetico(recursos_no_meio: bool) -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    b[..2].copy_from_slice(b"MZ");
    por_u32(&mut b, 0x3C, 0x80);
    b[0x80..0x84].copy_from_slice(b"PE\0\0");
    let coff = 0x84;
    por_u16(&mut b, coff, 0x8664);
    por_u16(&mut b, coff + 16, 240);
    por_u16(&mut b, coff + 18, 0x22);
    let opc = coff + 20;
    por_u16(&mut b, opc, 0x20b);
    por_u32(&mut b, opc + 32, 0x1000);
    por_u32(&mut b, opc + 36, 0x200);
    por_u32(&mut b, opc + 60, 0x400);
    por_u16(&mut b, opc + 68, 3);
    por_u32(&mut b, opc + 108, 16);
    let manifesto = Recurso {
        tipo: Id::Numero(24),
        id: Id::Nome("MANIFESTO".encode_utf16().collect()),
        idioma: Id::Numero(0x409),
        dados: b"<assembly/>".to_vec(),
    };
    let mut secoes: Vec<(&[u8; 8], Vec<u8>)> = vec![(b".text\0\0\0", vec![0xC3; 0x123])];
    if recursos_no_meio {
        secoes.push((b".rsrc\0\0\0", montar_secao(&[manifesto], 0x2000).unwrap()));
        secoes.push((b".reloc\0\0", vec![7; 12]));
    }
    por_u16(&mut b, coff + 2, secoes.len() as u16);
    for (i, (nome, dados)) in secoes.iter().enumerate() {
        let o = opc + 240 + i * 40;
        let va = 0x1000 * (i as u32 + 1);
        let pos = b.len() as u32;
        b[o..o + 8].copy_from_slice(*nome);
        por_u32(&mut b, o + 8, dados.len() as u32);
        por_u32(&mut b, o + 12, va);
        por_u32(&mut b, o + 16, (dados.len() as u32).next_multiple_of(0x200));
        por_u32(&mut b, o + 20, pos);
        b.extend(dados);
        let fim = b.len().next_multiple_of(0x200);
        b.resize(fim, 0);
        if *nome == b".rsrc\0\0\0" {
            por_u32(&mut b, opc + 112 + 16, va);
            por_u32(&mut b, opc + 112 + 20, dados.len() as u32);
        }
    }
    por_u32(&mut b, opc + 56, 0x1000 * (secoes.len() as u32 + 1));
    b
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn recursos_voltam_iguais_e_os_antigos_ficam() {
        for no_meio in [false, true] {
            let mut b = sintetico(no_meio);
            let codigo = b[0x400..0x600].to_vec();
            let mut r = ler_recursos(&b).unwrap();
            assert_eq!(r.len(), usize::from(no_meio));
            r.push(recurso_de_versao(
                "1.2.3",
                &[("ProductName", "Vale do Aço"), ("CompanyName", "Estúdio")],
            ));
            gravar_recursos(&mut b, &r).unwrap();
            assert_eq!(b[0x400..0x600], codigo[..], "o código não muda");
            let lidos = ler_recursos(&b).unwrap();
            for x in &r {
                assert!(lidos.contains(x), "{x:?}");
            }
            assert_eq!(lidos.len(), r.len());
            // gravar outra vez troca a seção do fim em vez de acumular
            let antes = b.len();
            gravar_recursos(&mut b, &r).unwrap();
            assert_eq!(b.len(), antes);
            assert_eq!(ler_recursos(&b).unwrap(), lidos);
            let c = Cabecalho::ler(&b).unwrap();
            assert_eq!(c.secoes.len(), if no_meio { 4 } else { 2 });
            assert_eq!(b.len() % 0x200, 0);
        }
    }

    #[test]
    fn versao_e_lida_de_volta() {
        let r = recurso_de_versao("2.10", &[("ProductName", "Lã"), ("FileVersion", "2.10")]);
        let m = ler_versao(&r.dados);
        assert_eq!(m.get("ProductName").map(String::as_str), Some("Lã"));
        assert_eq!(m.get("FileVersion").map(String::as_str), Some("2.10"));
        assert_eq!(numeros_da_versao("2.10"), [2, 10, 0, 0]);
        assert_eq!(numeros_da_versao("v1.2.3-beta.4"), [1, 2, 3, 0]);
        assert_eq!(numeros_da_versao("99999999.x"), [u16::MAX, 0, 0, 0]);
        // cabeçalho, chave e alinhamento: o bloco fixo começa em 40
        assert_eq!(u32_em(&r.dados, 40), Some(0xFEEF_04BD));
    }

    #[test]
    fn vira_programa_de_janela() {
        let mut b = sintetico(false);
        assert!(!e_de_janela(&b));
        sem_console(&mut b).unwrap();
        assert!(e_de_janela(&b));
    }

    #[test]
    fn arquivo_errado_da_erro_sem_panico() {
        assert!(gravar_recursos(&mut b"MZ".to_vec(), &[]).is_err());
        assert!(ler_recursos(&[]).is_err());
        let b = sintetico(true);
        for n in (0..b.len()).step_by(13) {
            let _ = ler_recursos(&b[..n]);
            let _ = importacoes(&b[..n]);
            let _ = gravar_recursos(&mut b[..n].to_vec(), &[]);
        }
    }

    #[test]
    fn cabecalho_cheio_e_recusado() {
        let mut b = sintetico(false);
        b[0x84 + 20 + 240 + 40] = 1;
        assert!(gravar_recursos(&mut b, &[]).is_err());
    }
}
