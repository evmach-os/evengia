//! Caminhos da máquina do autor: a pasta do projeto e a pasta pessoal não podem ir para o jogador.
//! Em texto são trocados; em executável e DLL são cobertos sem mudar o tamanho; nos demais arquivos
//! viram aviso.

use std::path::Path;

/// Pastas do autor, da mais longa para a mais curta.
#[derive(Clone, Debug, Default)]
pub struct Autor {
    pastas: Vec<Pasta>,
}

#[derive(Clone, Debug)]
struct Pasta {
    /// Com `/`, sem barra no fim, minúsculas ASCII.
    texto: String,
    utf16: Vec<u16>,
    projeto: bool,
}

/// Uma ocorrência: onde começa e quantas unidades ocupa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Achado {
    inicio: usize,
    fim: usize,
    projeto: bool,
}

fn e_barra(c: u16) -> bool {
    c == u16::from(b'/') || c == u16::from(b'\\')
}

fn minuscula(c: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
        c + 32
    } else {
        c
    }
}

/// Compara `pasta` com as unidades lidas a partir de `i`; `/` casa com `/`, `\` e `\\`. Devolve o
/// fim. O que vem depois não pode continuar o nome da última pasta.
fn casar(ler: &impl Fn(usize) -> Option<u16>, mut i: usize, pasta: &[u16]) -> Option<usize> {
    for &p in pasta {
        let c = ler(i)?;
        if p == u16::from(b'/') {
            if !e_barra(c) {
                return None;
            }
            i += 1;
            if c == u16::from(b'\\') && ler(i) == Some(u16::from(b'\\')) {
                i += 1;
            }
        } else {
            if minuscula(c) != p {
                return None;
            }
            i += 1;
        }
    }
    let continua = ler(i).is_some_and(|c| {
        c >= 0x80 || c == u16::from(b'_') || (c as u8 as char).is_ascii_alphanumeric()
    });
    (!continua).then_some(i)
}

impl Autor {
    /// Pasta do projeto (como informada e pelo caminho real) e pasta pessoal.
    pub fn novo(projeto: &Path) -> Self {
        let mut a = Self::default();
        a.acrescentar(projeto, true);
        if let Ok(abs) = std::path::absolute(projeto) {
            a.acrescentar(&abs, true);
        }
        if let Ok(real) = std::fs::canonicalize(projeto) {
            a.acrescentar(&real, true);
        }
        if let Some(casa) = dirs::home_dir() {
            a.acrescentar(&casa, false);
        }
        a
    }

    fn acrescentar(&mut self, pasta: &Path, projeto: bool) {
        if !pasta.is_absolute() {
            return;
        }
        let t = pasta.to_string_lossy().replace('\\', "/");
        let t = t
            .strip_prefix("//?/UNC/")
            .map(|r| format!("//{r}"))
            .unwrap_or_else(|| t.strip_prefix("//?/").unwrap_or(&t).to_string());
        let t = t.trim_end_matches('/').to_ascii_lowercase();
        // `C:` ou `/` sozinho cobriria qualquer caminho
        if t.len() < 4 || self.pastas.iter().any(|p| p.texto == t) {
            return;
        }
        self.pastas.push(Pasta {
            utf16: t.encode_utf16().collect(),
            texto: t,
            projeto,
        });
        self.pastas
            .sort_by_key(|p| std::cmp::Reverse(p.texto.len()));
    }

    /// Bytes que a busca em pedaços precisa repetir do pedaço anterior.
    pub fn sobreposicao(&self) -> usize {
        // cada barra pode ocupar duas unidades, e cada unidade UTF-16, dois bytes
        self.pastas
            .iter()
            .map(|p| p.texto.len() * 4 + 4)
            .max()
            .unwrap_or(0)
    }

    fn achar_utf8(&self, b: &[u8]) -> Vec<Achado> {
        let pastas: Vec<(Vec<u16>, bool)> = self
            .pastas
            .iter()
            .map(|p| (p.texto.bytes().map(u16::from).collect(), p.projeto))
            .collect();
        let ler = |i: usize| b.get(i).copied().map(u16::from);
        Self::achar(&pastas, b.len(), &ler)
    }

    fn achar(
        pastas: &[(Vec<u16>, bool)],
        n: usize,
        ler: &impl Fn(usize) -> Option<u16>,
    ) -> Vec<Achado> {
        let mut v = Vec::new();
        let mut i = 0;
        while i < n {
            let c = ler(i).map(minuscula);
            let achado = pastas
                .iter()
                .filter(|(p, _)| {
                    p.first().copied() == c || (p.first() == Some(&47) && c == Some(92))
                })
                .find_map(|(p, projeto)| {
                    casar(ler, i, p).map(|fim| Achado {
                        inicio: i,
                        fim,
                        projeto: *projeto,
                    })
                });
            match achado {
                Some(a) => {
                    i = a.fim;
                    v.push(a);
                }
                None => i += 1,
            }
        }
        v
    }

    /// Posições em bytes das ocorrências em UTF-8 e em UTF-16 (nas duas paridades).
    fn achar_binario(&self, b: &[u8]) -> Vec<Achado> {
        let mut v = self.achar_utf8(b);
        let pastas: Vec<(Vec<u16>, bool)> = self
            .pastas
            .iter()
            .map(|p| (p.utf16.clone(), p.projeto))
            .collect();
        for par in 0..2usize {
            let ler = |i: usize| {
                let o = par + i * 2;
                Some(u16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?]))
            };
            let n = b.len().saturating_sub(par) / 2;
            v.extend(Self::achar(&pastas, n, &ler).into_iter().map(|a| Achado {
                inicio: par + a.inicio * 2,
                fim: par + a.fim * 2,
                projeto: a.projeto,
            }));
        }
        v
    }

    /// O conteúdo cita uma pasta do autor.
    pub fn aparece(&self, b: &[u8]) -> bool {
        !self.pastas.is_empty() && !self.achar_binario(b).is_empty()
    }

    /// Texto sem as pastas do autor: caminhos do projeto ficam relativos a ele e a pasta pessoal
    /// vira `~`. `None` = nada a trocar.
    pub fn limpar_texto(&self, texto: &str) -> Option<String> {
        let b = texto.as_bytes();
        let achados = self.achar_utf8(b);
        if achados.is_empty() {
            return None;
        }
        let mut s = String::with_capacity(texto.len());
        let mut pos = 0;
        for a in achados {
            s.push_str(&texto[pos..a.inicio]);
            pos = a.fim;
            if !a.projeto {
                s.push('~');
                continue;
            }
            let mut fim = pos;
            while fim < b.len() && fim < pos + 2 && matches!(b[fim], b'/' | b'\\') {
                fim += 1;
            }
            if fim == pos {
                s.push('.');
            }
            pos = fim;
        }
        s.push_str(&texto[pos..]);
        Some(s)
    }

    /// Cobre as pastas do autor num binário sem mudar o tamanho. Devolve quantas havia.
    pub fn cobrir(&self, b: &mut [u8]) -> usize {
        let achados = self.achar_binario(b);
        for a in &achados {
            // em UTF-16 os bytes altos são zero nas letras comuns: ficam como estão
            for x in &mut b[a.inicio..a.fim] {
                if *x != 0 {
                    *x = b'_';
                }
            }
        }
        achados.len()
    }
}

/// Primeiro caminho absoluto de Windows (`X:\...`) que sobrou num texto.
pub fn caminho_absoluto(texto: &str) -> Option<&str> {
    let b = texto.as_bytes();
    (0..b.len().saturating_sub(3)).find_map(|i| {
        let comeca = b[i].is_ascii_alphabetic()
            && b[i + 1] == b':'
            && matches!(b[i + 2], b'/' | b'\\')
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric());
        if !comeca {
            return None;
        }
        let resto = &texto[i..];
        let fim = resto
            .char_indices()
            .skip(3)
            .find(|(_, c)| c.is_control() || "\"'<>|*?,;)".contains(*c))
            .map_or(resto.len(), |(p, _)| p);
        // `C:\` sozinho não identifica ninguém
        (fim > 4).then(|| resto[..fim].trim_end())
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn autor() -> Autor {
        let mut a = Autor::default();
        for (p, projeto) in [("F:/jogos/Vale", true), ("C:\\Users\\Fulano", false)] {
            let t = p.replace('\\', "/").to_ascii_lowercase();
            a.pastas.push(Pasta {
                utf16: t.encode_utf16().collect(),
                texto: t,
                projeto,
            });
        }
        a
    }

    #[test]
    fn troca_em_texto() {
        let a = autor();
        assert_eq!(
            a.limpar_texto(r#"(a: "f:\\jogos\\vale\\assets\\x.png", b: "F:/jogos/Vale")"#),
            Some(r#"(a: "assets\\x.png", b: ".")"#.into())
        );
        assert_eq!(
            a.limpar_texto("// c:\\users\\fulano\\fotos"),
            Some("// ~\\fotos".into())
        );
        assert_eq!(a.limpar_texto("F:/jogos/Vale2/x F:/jogos"), None);
    }

    #[test]
    fn cobre_em_binario_sem_mudar_tamanho() {
        let a = autor();
        let mut b = b"abc\0C:\\Users\\Fulano\\x.pdb\0".to_vec();
        b.extend(
            "F:/jogos/Vale/a.cs"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        let n = b.len();
        assert!(a.aparece(&b));
        assert_eq!(a.cobrir(&mut b), 2);
        assert_eq!(b.len(), n);
        assert!(!a.aparece(&b));
        assert!(b.windows(6).any(|w| w == b"\\x.pdb"));
    }

    #[test]
    fn acha_caminho_que_sobrou() {
        assert_eq!(
            caminho_absoluto("som: \"D:\\sons\\a.wav\", x"),
            Some("D:\\sons\\a.wav")
        );
        assert_eq!(caminho_absoluto("http://exemplo.com e C:\\"), None);
    }
}
