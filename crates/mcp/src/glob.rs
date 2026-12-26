//! Padrões glob para `arquivo_listar`: `*`, `?`, `[a-z]`, `[!x]`, `**` (qualquer profundidade)
//! e alternativas `{a,b}`. Caminhos usam `/`; no Windows a comparação ignora maiúsculas.

/// Limite de padrões gerados pela expansão de `{a,b}` (evita explosão combinatória).
const MAX_EXPANSOES: usize = 256;

/// Padrão glob compilado.
#[derive(Debug, Clone)]
pub struct Glob {
    alternativas: Vec<Vec<Segmento>>,
    ignorar_caixa: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Segmento {
    /// `**`: zero ou mais pastas.
    QualquerProfundidade,
    /// Segmento comum com curingas.
    Padrao(Vec<Token>),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Literal(char),
    Um,
    Muitos,
    Classe {
        negada: bool,
        faixas: Vec<(char, char)>,
    },
}

impl Glob {
    /// Compila um padrão. Erros descrevem o problema em português.
    pub fn new(padrao: &str) -> Result<Self, String> {
        let padrao = padrao.trim();
        if padrao.is_empty() {
            return Err("padrão glob vazio".into());
        }
        let ignorar_caixa = cfg!(windows);
        let mut alternativas = Vec::new();
        for expandido in expandir_chaves(padrao)? {
            let normalizado = expandido.replace('\\', "/");
            let mut segmentos = Vec::new();
            for parte in normalizado
                .split('/')
                .filter(|p| !p.is_empty() && *p != ".")
            {
                if parte == "**" {
                    if segmentos.last() != Some(&Segmento::QualquerProfundidade) {
                        segmentos.push(Segmento::QualquerProfundidade);
                    }
                } else {
                    segmentos.push(Segmento::Padrao(compilar_segmento(parte, ignorar_caixa)?));
                }
            }
            alternativas.push(segmentos);
        }
        Ok(Self {
            alternativas,
            ignorar_caixa,
        })
    }

    /// `true` se o caminho (relativo, com `/`) casa com o padrão.
    pub fn casa(&self, caminho: &str) -> bool {
        let caminho = if self.ignorar_caixa {
            caminho.to_lowercase()
        } else {
            caminho.to_string()
        };
        let partes: Vec<Vec<char>> = caminho
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .map(|p| p.chars().collect())
            .collect();
        self.alternativas
            .iter()
            .any(|segmentos| casa_segmentos(segmentos, &partes))
    }

    /// `true` se o padrão tem mais de um segmento (então casa com o caminho relativo inteiro,
    /// e não só com o nome do arquivo).
    pub fn tem_pastas(&self) -> bool {
        self.alternativas.iter().any(|s| s.len() > 1)
    }
}

fn casa_segmentos(segmentos: &[Segmento], partes: &[Vec<char>]) -> bool {
    match segmentos.first() {
        None => partes.is_empty(),
        Some(Segmento::QualquerProfundidade) => {
            casa_segmentos(&segmentos[1..], partes)
                || (!partes.is_empty() && casa_segmentos(segmentos, &partes[1..]))
        }
        Some(Segmento::Padrao(tokens)) => {
            !partes.is_empty()
                && casa_tokens(tokens, &partes[0])
                && casa_segmentos(&segmentos[1..], &partes[1..])
        }
    }
}

/// Casamento clássico com retrocesso no último `*`.
fn casa_tokens(tokens: &[Token], texto: &[char]) -> bool {
    let (mut ti, mut si) = (0usize, 0usize);
    let mut estrela: Option<(usize, usize)> = None;
    while si < texto.len() {
        if ti < tokens.len() {
            match &tokens[ti] {
                Token::Muitos => {
                    estrela = Some((ti, si));
                    ti += 1;
                    continue;
                }
                token if token_casa(token, texto[si]) => {
                    ti += 1;
                    si += 1;
                    continue;
                }
                _ => {}
            }
        }
        match estrela {
            Some((et, es)) => {
                ti = et + 1;
                si = es + 1;
                estrela = Some((et, es + 1));
            }
            None => return false,
        }
    }
    tokens[ti..].iter().all(|t| *t == Token::Muitos)
}

fn token_casa(token: &Token, c: char) -> bool {
    match token {
        Token::Literal(l) => *l == c,
        Token::Um => true,
        Token::Muitos => true,
        Token::Classe { negada, faixas } => {
            faixas.iter().any(|(a, b)| *a <= c && c <= *b) != *negada
        }
    }
}

fn compilar_segmento(parte: &str, ignorar_caixa: bool) -> Result<Vec<Token>, String> {
    let caixa = |c: char| {
        if ignorar_caixa {
            c.to_lowercase().next().unwrap_or(c)
        } else {
            c
        }
    };
    let chars: Vec<char> = parte.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if tokens.last() != Some(&Token::Muitos) {
                    tokens.push(Token::Muitos);
                }
                i += 1;
            }
            '?' => {
                tokens.push(Token::Um);
                i += 1;
            }
            '[' => {
                let mut j = i + 1;
                let negada = matches!(chars.get(j), Some('!' | '^'));
                if negada {
                    j += 1;
                }
                let inicio = j;
                let mut faixas = Vec::new();
                while j < chars.len() && (chars[j] != ']' || j == inicio) {
                    let a = caixa(chars[j]);
                    if chars.get(j + 1) == Some(&'-') && chars.get(j + 2).is_some_and(|c| *c != ']')
                    {
                        let b = caixa(chars[j + 2]);
                        faixas.push((a.min(b), a.max(b)));
                        j += 3;
                    } else {
                        faixas.push((a, a));
                        j += 1;
                    }
                }
                if j >= chars.len() {
                    return Err(format!("`[` sem `]` correspondente em `{parte}`"));
                }
                tokens.push(Token::Classe { negada, faixas });
                i = j + 1;
            }
            c => {
                tokens.push(Token::Literal(caixa(c)));
                i += 1;
            }
        }
    }
    Ok(tokens)
}

/// Expande `{a,b}` (com aninhamento) em padrões simples.
fn expandir_chaves(padrao: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = padrao.chars().collect();
    let Some(abre) = chars.iter().position(|c| *c == '{') else {
        if padrao.contains('}') {
            return Err(format!("`}}` sem `{{` correspondente em `{padrao}`"));
        }
        return Ok(vec![padrao.to_string()]);
    };
    let mut nivel = 0usize;
    let mut fecha = None;
    let mut virgulas = Vec::new();
    for (i, c) in chars.iter().enumerate().skip(abre) {
        match c {
            '{' => nivel += 1,
            '}' => {
                nivel -= 1;
                if nivel == 0 {
                    fecha = Some(i);
                    break;
                }
            }
            ',' if nivel == 1 => virgulas.push(i),
            _ => {}
        }
    }
    let Some(fecha) = fecha else {
        return Err(format!("`{{` sem `}}` correspondente em `{padrao}`"));
    };
    let prefixo: String = chars[..abre].iter().collect();
    let sufixo: String = chars[fecha + 1..].iter().collect();
    let mut limites = vec![abre];
    limites.extend(virgulas);
    limites.push(fecha);
    let mut saida = Vec::new();
    for janela in limites.windows(2) {
        let opcao: String = chars[janela[0] + 1..janela[1]].iter().collect();
        for expandido in expandir_chaves(&format!("{prefixo}{opcao}{sufixo}"))? {
            saida.push(expandido);
            if saida.len() > MAX_EXPANSOES {
                return Err(format!(
                    "o padrão `{padrao}` gera mais de {MAX_EXPANSOES} alternativas"
                ));
            }
        }
    }
    Ok(saida)
}
