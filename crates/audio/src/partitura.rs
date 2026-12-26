//! Sons e músicas descritos em dados: instrumentos (ondas, envelope, filtro), notas em texto e
//! efeitos, sintetizados num [`SampleBuffer`] de forma determinística. É como a IA e as ferramentas
//! criam um arquivo de som sem gerador nem gravação. [`conferir`] descreve o resultado em números, e
//! [`espectrograma`] em imagem, para quem não pode ouvir.
//!
//! Notas: itens separados por espaço, `nota:duração*força`, com a duração em batidas.
//! `C4:1 E4:0.5 -:0.5 [C4 E4 G4]:2 (C3:1 G3:1)x4 x:0.25*0.6 880hz:1`. `-` é pausa, `[ ]` acorde,
//! `( )xN` repete, `x` toca sem altura definida, `|` só separa. Duração e oitava valem até mudar.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use crate::SampleBuffer;
use crate::analise::medir;
use crate::dsp::{Ruido, Svf, db_para_ganho, ganho_para_db, pan_potencia_constante};

/// Taxa dos buffers gerados, Hz.
pub const TAXA: u32 = 48_000;
/// Maior duração, s.
pub const DURACAO_MAX_S: f32 = 600.0;
/// Máximo de notas somadas de todas as faixas.
pub const NOTAS_MAX: usize = 20_000;

/// Forma de onda de uma camada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Onda {
    /// Senoide.
    #[default]
    Seno,
    /// Triângulo (suave, tipo flauta).
    Triangulo,
    /// Dente de serra (cordas, metais).
    Serra,
    /// Pulso; ver [`Camada::largura`].
    Quadrada,
    /// Ruído branco.
    Ruido,
    /// Ruído rosa (vento, mar).
    RuidoRosa,
    /// Ruído marrom (trovão, motor).
    RuidoMarrom,
    /// Modulação de frequência; ver [`Camada::razao`] e [`Camada::indice`] (sino, piano elétrico).
    Fm,
    /// Corda dedilhada (Karplus-Strong).
    Corda,
}

/// Uma onda do instrumento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Camada {
    /// Forma.
    pub onda: Onda,
    /// Volume relativo.
    pub ganho: f32,
    /// Transposição, semitons.
    pub semitons: f32,
    /// Desafinação, centésimos de semitom.
    pub desafinar: f32,
    /// Largura do pulso, 0..1.
    pub largura: f32,
    /// FM: frequência moduladora sobre a da nota.
    pub razao: f32,
    /// FM: brilho.
    pub indice: f32,
    /// FM: tempo para o brilho cair, s (0 = não cai).
    pub indice_cai_s: f32,
}

impl Default for Camada {
    fn default() -> Self {
        Self {
            onda: Onda::Seno,
            ganho: 1.0,
            semitons: 0.0,
            desafinar: 0.0,
            largura: 0.5,
            razao: 2.0,
            indice: 2.0,
            indice_cai_s: 0.0,
        }
    }
}

/// Tipo do filtro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoFiltro {
    /// Deixa os graves.
    #[default]
    PassaBaixa,
    /// Deixa os agudos.
    PassaAlta,
    /// Deixa uma faixa em volta do corte.
    PassaBanda,
}

/// Filtro do instrumento, com corte que se move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filtro {
    /// Tipo.
    pub tipo: TipoFiltro,
    /// Corte final, Hz.
    pub corte: f32,
    /// Ressonância (0,7 = plana).
    pub q: f32,
    /// Quanto o corte começa acima (ou abaixo, se negativo) do final, Hz.
    pub desvio: f32,
    /// Tempo para o desvio sumir, s.
    pub desvio_s: f32,
}

impl Default for Filtro {
    fn default() -> Self {
        Self {
            tipo: TipoFiltro::PassaBaixa,
            corte: 2000.0,
            q: 0.7,
            desvio: 0.0,
            desvio_s: 0.1,
        }
    }
}

/// Instrumento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Instrumento {
    /// Ondas somadas.
    pub camadas: Vec<Camada>,
    /// Envelope: subida, s.
    pub ataque: f32,
    /// Envelope: queda até a sustentação, s.
    pub decaimento: f32,
    /// Envelope: nível enquanto a nota dura, 0..1.
    pub sustentacao: f32,
    /// Envelope: sumiço depois da nota, s.
    pub soltura: f32,
    /// Filtro.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filtro: Option<Filtro>,
    /// Vibrato: (Hz, semitons).
    pub vibrato: (f32, f32),
    /// Tremolo: (Hz, profundidade 0..1).
    pub tremolo: (f32, f32),
    /// Deslize: a nota começa deslocada (semitons) e chega à altura em (s). Negativo começa grave.
    pub deslize: (f32, f32),
    /// Saturação, 0..1.
    pub saturacao: f32,
    /// Volume.
    pub ganho: f32,
}

impl Default for Instrumento {
    fn default() -> Self {
        Self {
            camadas: vec![Camada::default()],
            ataque: 0.005,
            decaimento: 0.1,
            sustentacao: 0.7,
            soltura: 0.1,
            filtro: None,
            vibrato: (0.0, 0.0),
            tremolo: (0.0, 0.0),
            deslize: (0.0, 0.0),
            saturacao: 0.0,
            ganho: 1.0,
        }
    }
}

/// Uma sequência de notas de um instrumento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Faixa {
    /// Nome em [`Partitura::instrumentos`].
    pub instrumento: String,
    /// Notas (ver a documentação do módulo).
    pub notas: String,
    /// Volume.
    #[serde(default = "um")]
    pub ganho: f32,
    /// Posição, -1 (esquerda) a 1.
    #[serde(default)]
    pub pan: f32,
    /// Batida em que começa.
    #[serde(default)]
    pub inicio: f32,
    /// Quantas vezes toca.
    #[serde(default = "uma_vez")]
    pub repetir: u32,
    /// Transposição, semitons.
    #[serde(default)]
    pub transpor: f32,
}

fn um() -> f32 {
    1.0
}

fn uma_vez() -> u32 {
    1
}

/// Eco.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Eco {
    /// Atraso, batidas.
    pub batidas: f32,
    /// Quanto volta a cada repetição, 0..0,95.
    pub retorno: f32,
    /// Volume do eco.
    pub mistura: f32,
}

impl Default for Eco {
    fn default() -> Self {
        Self {
            batidas: 0.75,
            retorno: 0.35,
            mistura: 0.25,
        }
    }
}

/// Reverberação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reverberacao {
    /// Tamanho da sala, 0..1.
    pub tamanho: f32,
    /// Volume da sala.
    pub mistura: f32,
}

impl Default for Reverberacao {
    fn default() -> Self {
        Self {
            tamanho: 0.5,
            mistura: 0.2,
        }
    }
}

/// Som ou música completa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Partitura {
    /// Batidas por minuto (com 60, uma batida é um segundo).
    pub bpm: f32,
    /// Duração, s. Ausente = até a última nota (com o rabo dela, se não emendar).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duracao_s: Option<f32>,
    /// O fim continua no começo, para tocar em laço.
    pub emenda: bool,
    /// Semente dos ruídos.
    pub semente: u64,
    /// Pico final, dBFS.
    pub pico_db: f32,
    /// Um canal só (sons posicionados no mundo).
    pub mono: bool,
    /// Instrumentos por nome.
    pub instrumentos: BTreeMap<String, Instrumento>,
    /// Faixas, somadas.
    pub faixas: Vec<Faixa>,
    /// Eco.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eco: Option<Eco>,
    /// Reverberação.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reverberacao: Option<Reverberacao>,
}

impl Default for Partitura {
    fn default() -> Self {
        Self {
            bpm: 60.0,
            duracao_s: None,
            emenda: false,
            semente: 1,
            pico_db: -3.0,
            mono: false,
            instrumentos: BTreeMap::new(),
            faixas: Vec::new(),
            eco: None,
            reverberacao: None,
        }
    }
}

/// Uma nota já no tempo.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Nota {
    /// Batida.
    inicio: f64,
    /// Batidas.
    duracao: f64,
    /// Hz.
    freq: f32,
    /// 0..1.
    forca: f32,
}

/// Problema na descrição do som: diz onde e o que corrigir.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ErroPartitura(pub String);

fn erro(m: impl Into<String>) -> ErroPartitura {
    ErroPartitura(m.into())
}

/// Frequência da nota MIDI.
fn de_midi(m: f32) -> f32 {
    440.0 * ((m - 69.0) / 12.0).exp2()
}

struct Leitor<'a> {
    itens: Vec<&'a str>,
    pos: usize,
    batida: f64,
    duracao: f64,
    oitava: i32,
    notas: Vec<Nota>,
}

/// Separa os itens; `[...]`, `(` e `)...` ficam inteiros.
fn itens(texto: &str) -> Result<Vec<&str>, String> {
    let mut v = Vec::new();
    let mut i = 0;
    let b = texto.as_bytes();
    while i < b.len() {
        if b[i].is_ascii_whitespace() || b[i] == b'|' {
            i += 1;
            continue;
        }
        let ini = i;
        if b[i] == b'(' {
            v.push(&texto[i..=i]);
            i += 1;
            continue;
        }
        if b[i] == b'[' {
            while i < b.len() && b[i] != b']' {
                i += 1;
            }
            if i == b.len() {
                return Err(format!("acorde sem `]`: `{}`", &texto[ini..]));
            }
        }
        i += 1;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'|' | b'(' | b')') {
            i += 1;
        }
        v.push(&texto[ini..i]);
    }
    Ok(v)
}

impl Leitor<'_> {
    /// Lê até o fim ou até o `)` do grupo.
    fn grupo(&mut self, nivel: u32) -> Result<(), String> {
        if nivel > 8 {
            return Err("grupos demais, um dentro do outro".into());
        }
        while let Some(&t) = self.itens.get(self.pos) {
            self.pos += 1;
            if t == "(" {
                let (ini, primeira) = (self.batida, self.notas.len());
                self.grupo(nivel + 1)?;
                // o `)xN` que fechou o grupo
                let fecho = self.itens[self.pos - 1];
                let vezes = match fecho.strip_prefix(')') {
                    Some("") => 1,
                    Some(r) => r
                        .strip_prefix('x')
                        .and_then(|n| n.parse::<usize>().ok())
                        .filter(|n| (1..=1000).contains(n))
                        .ok_or_else(|| format!("repetição inválida: `{fecho}` (use `)x4`)"))?,
                    None => return Err("falta `)`".into()),
                };
                let passo = self.batida - ini;
                let bloco: Vec<Nota> = self.notas[primeira..].to_vec();
                if self.notas.len() + bloco.len() * (vezes - 1) > NOTAS_MAX {
                    return Err(format!("mais de {NOTAS_MAX} notas"));
                }
                for k in 1..vezes {
                    self.notas.extend(bloco.iter().map(|n| Nota {
                        inicio: n.inicio + passo * k as f64,
                        ..*n
                    }));
                }
                self.batida = ini + passo * vezes as f64;
            } else if t.starts_with(')') {
                return if nivel == 0 {
                    Err("`)` sem `(`".into())
                } else {
                    Ok(())
                };
            } else {
                self.item(t)?;
            }
        }
        if nivel == 0 {
            Ok(())
        } else {
            Err("falta `)`".into())
        }
    }

    fn item(&mut self, t: &str) -> Result<(), String> {
        let ruim = |m: &str| format!("`{t}`: {m}");
        let (acorde, resto) = match t.strip_prefix('[') {
            Some(r) => {
                let (a, b) = r.split_once(']').ok_or_else(|| ruim("falta `]`"))?;
                (a, b)
            }
            None => {
                let i = t.find([':', '*']).unwrap_or(t.len());
                (&t[..i], &t[i..])
            }
        };
        let (tempo, forca) = match resto.split_once('*') {
            Some((d, f)) => (
                d,
                f.parse::<f32>()
                    .ok()
                    .filter(|f| (0.0..=4.0).contains(f))
                    .ok_or_else(|| ruim("a força depois de `*` vai de 0 a 4"))?,
            ),
            None => (resto, 1.0),
        };
        if let Some(d) = tempo.strip_prefix(':') {
            self.duracao = d
                .parse::<f64>()
                .ok()
                .filter(|d| *d > 0.0 && *d <= 10_000.0)
                .ok_or_else(|| ruim("a duração depois de `:` é um número de batidas"))?;
        } else if !tempo.is_empty() {
            return Err(ruim("esperado `:duração` ou `*força`"));
        }
        if acorde != "-" {
            for n in acorde.split_whitespace() {
                let freq = self.altura(n).ok_or_else(|| {
                    ruim("nota desconhecida; use C4, F#3, Bb2, 440hz, x (sem altura) ou - (pausa)")
                })?;
                self.notas.push(Nota {
                    inicio: self.batida,
                    duracao: self.duracao,
                    freq,
                    forca,
                });
                if self.notas.len() > NOTAS_MAX {
                    return Err(format!("mais de {NOTAS_MAX} notas"));
                }
            }
        }
        self.batida += self.duracao;
        Ok(())
    }

    fn altura(&mut self, n: &str) -> Option<f32> {
        let baixo = n.to_ascii_lowercase();
        if baixo == "x" {
            return Some(de_midi(60.0));
        }
        if let Some(hz) = baixo.strip_suffix("hz") {
            return hz.parse().ok().filter(|f| (1.0..=20_000.0).contains(f));
        }
        let mut c = baixo.chars();
        let mut semi = match c.next()? {
            'c' => 0,
            'd' => 2,
            'e' => 4,
            'f' => 5,
            'g' => 7,
            'a' => 9,
            'b' => 11,
            _ => return None,
        };
        let mut resto = c.as_str();
        if let Some(r) = resto.strip_prefix('#') {
            semi += 1;
            resto = r;
        } else if let Some(r) = resto.strip_prefix('b') {
            semi -= 1;
            resto = r;
        }
        if !resto.is_empty() {
            self.oitava = resto.parse().ok().filter(|o| (-1..=9).contains(o))?;
        }
        Some(de_midi((semi + (self.oitava + 1) * 12) as f32))
    }
}

/// Notas de um texto e a batida em que ele termina.
fn ler_notas(texto: &str) -> Result<(Vec<Nota>, f64), String> {
    let mut l = Leitor {
        itens: itens(texto)?,
        pos: 0,
        batida: 0.0,
        duracao: 1.0,
        oitava: 4,
        notas: Vec::new(),
    };
    l.grupo(0)?;
    Ok((l.notas, l.batida))
}

/// Correção do degrau das ondas com salto (PolyBLEP): tira o serrilhado dos agudos.
fn blep(fase: f64, passo: f64) -> f64 {
    if fase < passo {
        let t = fase / passo;
        t + t - t * t - 1.0
    } else if fase > 1.0 - passo {
        let t = (fase - 1.0) / passo;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// Uma camada tocando.
struct Oscilador<'a> {
    c: &'a Camada,
    fator: f64,
    fase: f64,
    fase_mod: f64,
    ruido: Ruido,
    rosa: [f32; 3],
    marrom: f32,
    corda: Vec<f32>,
    /// Parte fracionária do atraso da corda: afina as notas agudas.
    resto: f32,
    pos: usize,
    anterior: f32,
}

impl<'a> Oscilador<'a> {
    fn novo(c: &'a Camada, freq: f32, semente: u64) -> Self {
        let fator = f64::from((c.semitons + c.desafinar / 100.0) / 12.0).exp2();
        let mut ruido = Ruido::new(semente);
        let periodo = (f64::from(TAXA) / (f64::from(freq) * fator)).clamp(2.0, 100_000.0);
        let corda = if c.onda == Onda::Corda {
            let n = periodo as usize;
            // a corda puxada a um quarto do comprimento, com um pouco do atrito da palheta; só ruído
            // deixaria a altura ao acaso
            let mut v: Vec<f32> = (0..n)
                .map(|i| {
                    let x = i as f32 / n as f32;
                    let puxada = if x < 0.25 { x / 0.25 } else { (1.0 - x) / 0.75 };
                    puxada * 2.0 + ruido.branco() * 0.2
                })
                .collect();
            let media = v.iter().sum::<f32>() / n as f32;
            v.iter_mut().for_each(|x| *x -= media);
            v
        } else {
            Vec::new()
        };
        Self {
            c,
            fator,
            fase: 0.0,
            fase_mod: 0.0,
            ruido,
            rosa: [0.0; 3],
            marrom: 0.0,
            corda,
            resto: (periodo.fract() as f32).clamp(0.1, 0.9),
            pos: 0,
            anterior: 0.0,
        }
    }

    fn proximo(&mut self, freq: f64, t: f32) -> f32 {
        let f = (freq * self.fator).min(f64::from(TAXA) * 0.45);
        let passo = f / f64::from(TAXA);
        let x = match self.c.onda {
            Onda::Seno => (self.fase * TAU).sin() as f32,
            Onda::Triangulo => (1.0 - 4.0 * (self.fase - 0.5).abs()) as f32,
            Onda::Serra => (2.0 * self.fase - 1.0 - blep(self.fase, passo)) as f32,
            Onda::Quadrada => {
                let l = f64::from(self.c.largura.clamp(0.02, 0.98));
                let alto = if self.fase < l { 1.0 } else { -1.0 };
                let outra = (self.fase + 1.0 - l).fract();
                (alto + blep(self.fase, passo) - blep(outra, passo) - (2.0 * l - 1.0)) as f32
            }
            Onda::Ruido => self.ruido.branco(),
            Onda::RuidoRosa => {
                let b = self.ruido.branco();
                let r = &mut self.rosa;
                r[0] = 0.997_65 * r[0] + b * 0.099_046;
                r[1] = 0.963 * r[1] + b * 0.296_516_4;
                r[2] = 0.57 * r[2] + b * 1.052_691_3;
                (r[0] + r[1] + r[2] + b * 0.1848) * 0.25
            }
            Onda::RuidoMarrom => {
                self.marrom = (self.marrom + self.ruido.branco() * 0.03) * 0.998;
                (self.marrom * 2.5).clamp(-1.0, 1.0)
            }
            Onda::Fm => {
                let queda = if self.c.indice_cai_s > 0.0 {
                    (-t / self.c.indice_cai_s).exp()
                } else {
                    1.0
                };
                let m = (self.fase_mod * TAU).sin() * f64::from(self.c.indice * queda);
                self.fase_mod = (self.fase_mod + passo * f64::from(self.c.razao)).fract();
                (self.fase * TAU + m).sin() as f32
            }
            Onda::Corda => {
                let n = self.corda.len();
                let i = self.pos % n;
                let y = self.corda[i];
                self.corda[i] = 0.996 * (y * (1.0 - self.resto) + self.anterior * self.resto);
                self.anterior = y;
                self.pos += 1;
                y
            }
        };
        self.fase = (self.fase + passo).fract();
        x * self.c.ganho
    }
}

impl Instrumento {
    /// Volume do envelope em `t`, com a nota solta em `solta`.
    fn envelope(&self, t: f32, solta: f32) -> f32 {
        let preso = |t: f32| {
            if t < self.ataque {
                t / self.ataque
            } else if self.decaimento > 0.0 {
                // queda exponencial, como nos instrumentos de verdade
                let k = (-(t - self.ataque) * 4.0 / self.decaimento).exp();
                self.sustentacao + (1.0 - self.sustentacao) * k
            } else {
                self.sustentacao
            }
        };
        if t < solta {
            return preso(t);
        }
        let s = self.soltura.max(0.003);
        let x = ((t - solta) / s).min(1.0);
        preso(solta) * (1.0 - x) * (1.0 - x)
    }

    fn conferir(&self, nome: &str) -> Result<(), String> {
        let ruim = |m: String| Err(format!("instrumento `{nome}`: {m}"));
        if self.camadas.is_empty() || self.camadas.len() > 16 {
            return ruim("use de 1 a 16 `camadas`".into());
        }
        for (campo, v, max) in [
            ("ataque", self.ataque, 60.0),
            ("decaimento", self.decaimento, 60.0),
            ("sustentacao", self.sustentacao, 1.0),
            ("soltura", self.soltura, 60.0),
            ("saturacao", self.saturacao, 1.0),
            ("ganho", self.ganho, 16.0),
        ] {
            if !(0.0..=max).contains(&v) {
                return ruim(format!("`{campo}` vai de 0 a {max}"));
            }
        }
        let livres = [
            self.vibrato.0,
            self.vibrato.1,
            self.tremolo.0,
            self.tremolo.1,
            self.deslize.0,
            self.deslize.1,
        ];
        let das_camadas = self.camadas.iter().flat_map(|c| {
            [
                c.ganho,
                c.semitons,
                c.desafinar,
                c.largura,
                c.razao,
                c.indice,
                c.indice_cai_s,
            ]
        });
        if livres
            .into_iter()
            .chain(das_camadas)
            .any(|v| !v.is_finite() || v.abs() > 20_000.0)
        {
            return ruim("há um valor fora do razoável".into());
        }
        if let Some(f) = &self.filtro
            && (!(20.0..=20_000.0).contains(&f.corte)
                || !(0.1..=30.0).contains(&f.q)
                || !f.desvio.is_finite()
                || !f.desvio_s.is_finite())
        {
            return ruim("filtro: `corte` vai de 20 a 20000 Hz e `q` de 0.1 a 30".into());
        }
        Ok(())
    }

    /// Soma uma nota em `l` e `r` a partir do quadro `ini`; com `emenda`, o que passa do fim volta
    /// ao começo.
    #[allow(clippy::too_many_arguments)]
    fn tocar(
        &self,
        nota: Nota,
        dur_s: f32,
        ini: usize,
        pan: f32,
        semente: u64,
        emenda: bool,
        l: &mut [f32],
        r: &mut [f32],
    ) {
        let taxa = TAXA as f32;
        let total = ((dur_s + self.soltura.max(0.003)) * taxa) as usize;
        let mut ondas: Vec<Oscilador<'_>> = self
            .camadas
            .iter()
            .enumerate()
            .map(|(i, c)| Oscilador::novo(c, nota.freq, semente.wrapping_add(i as u64 * 7919)))
            .collect();
        let mut filtro = self
            .filtro
            .as_ref()
            .map(|f| (f, Svf::novo(f.corte, f.q, taxa)));
        let (gl, gr) = pan_potencia_constante(pan);
        let ganho = self.ganho * nota.forca / (self.camadas.len() as f32).sqrt();
        let n = l.len();
        for i in 0..total {
            let q = ini + i;
            if q >= n && !emenda {
                break;
            }
            let t = i as f32 / taxa;
            let mut semi = 0.0;
            if self.vibrato.1 != 0.0 {
                semi += self.vibrato.1 * (t * self.vibrato.0 * std::f32::consts::TAU).sin();
            }
            if self.deslize.0 != 0.0 && self.deslize.1 > 0.0 {
                semi += self.deslize.0 * (1.0 - t / self.deslize.1).max(0.0);
            }
            let freq = f64::from(nota.freq) * f64::from(semi / 12.0).exp2();
            let mut x: f32 = ondas.iter_mut().map(|o| o.proximo(freq, t)).sum();
            if let Some((f, svf)) = &mut filtro {
                // o corte anda devagar: recalcular a cada 32 amostras basta
                if i % 32 == 0 && f.desvio != 0.0 {
                    let d = f.desvio * (-t / f.desvio_s.max(0.001)).exp();
                    svf.ajustar((f.corte + d).clamp(20.0, taxa * 0.45), f.q, taxa);
                }
                x = match f.tipo {
                    TipoFiltro::PassaBaixa => svf.passa_baixa(x),
                    TipoFiltro::PassaAlta => svf.passa_alta(x),
                    TipoFiltro::PassaBanda => svf.passa_banda(x),
                };
            }
            if self.saturacao > 0.0 {
                let k = 1.0 + self.saturacao * 9.0;
                x = (x * k).tanh() / k.tanh();
            }
            if self.tremolo.1 != 0.0 {
                let o = (t * self.tremolo.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                x *= 1.0 - self.tremolo.1.clamp(0.0, 1.0) * o;
            }
            x *= self.envelope(t, dur_s) * ganho;
            l[q % n] += x * gl;
            r[q % n] += x * gr;
        }
    }
}

/// Filtro pente com amortecimento (reverberação).
struct Pente {
    linha: Vec<f32>,
    pos: usize,
    volta: f32,
    baixo: f32,
}

impl Pente {
    fn novo(n: usize, volta: f32) -> Self {
        Self {
            linha: vec![0.0; n.max(1)],
            pos: 0,
            volta,
            baixo: 0.0,
        }
    }

    fn proximo(&mut self, x: f32) -> f32 {
        let y = self.linha[self.pos];
        self.baixo = y * 0.75 + self.baixo * 0.25;
        self.linha[self.pos] = x + self.baixo * self.volta;
        self.pos = (self.pos + 1) % self.linha.len();
        y
    }

    /// O mesmo atraso como passa-tudo: espalha sem colorir.
    fn difuso(&mut self, x: f32) -> f32 {
        let y = self.linha[self.pos];
        self.linha[self.pos] = x + y * 0.5;
        self.pos = (self.pos + 1) % self.linha.len();
        y - x * 0.5
    }
}

impl Partitura {
    /// Segundos por batida.
    fn batida_s(&self) -> f64 {
        60.0 / f64::from(self.bpm)
    }

    /// Sintetiza. Erros dizem a faixa ou o instrumento e o que corrigir.
    pub fn sintetizar(&self) -> Result<SampleBuffer, ErroPartitura> {
        if !(10.0..=600.0).contains(&self.bpm) {
            return Err(erro("`bpm` vai de 10 a 600"));
        }
        if self.faixas.is_empty() {
            return Err(erro("falta ao menos uma faixa em `faixas`"));
        }
        if !(-60.0..=0.0).contains(&self.pico_db) {
            return Err(erro("`pico_db` vai de -60 a 0"));
        }
        for (nome, i) in &self.instrumentos {
            i.conferir(nome).map_err(erro)?;
        }
        let batida = self.batida_s();
        let mut tocar: Vec<(&Instrumento, Nota, f32)> = Vec::new();
        let mut fim_notas = 0.0f64;
        let mut fim_rabo = 0.0f64;
        for (k, f) in self.faixas.iter().enumerate() {
            let onde = format!("faixa {} (`{}`)", k + 1, f.instrumento);
            let inst = self.instrumentos.get(&f.instrumento).ok_or_else(|| {
                erro(format!(
                    "{onde}: instrumento inexistente; há: {}",
                    self.instrumentos
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
            if !(f.inicio >= 0.0 && f.inicio <= 100_000.0)
                || !(0.0..=16.0).contains(&f.ganho)
                || !(-1.0..=1.0).contains(&f.pan)
                || !(-96.0..=96.0).contains(&f.transpor)
            {
                return Err(erro(format!(
                    "{onde}: `inicio` não é negativo, `ganho` vai de 0 a 16, `pan` de -1 a 1 e `transpor` de -96 a 96"
                )));
            }
            let (notas, batidas) =
                ler_notas(&f.notas).map_err(|e| erro(format!("{onde}, notas: {e}")))?;
            let tom = (f.transpor / 12.0).exp2();
            for v in 0..f.repetir.max(1) {
                let base = f64::from(f.inicio) + batidas * f64::from(v);
                fim_notas = fim_notas.max((base + batidas) * batida);
                for n in &notas {
                    if tocar.len() >= NOTAS_MAX {
                        return Err(erro(format!("mais de {NOTAS_MAX} notas no total")));
                    }
                    let n = Nota {
                        inicio: base + n.inicio,
                        freq: (n.freq * tom).clamp(1.0, 20_000.0),
                        forca: n.forca * f.ganho,
                        ..*n
                    };
                    let fim = (n.inicio + n.duracao) * batida + f64::from(inst.soltura);
                    fim_rabo = fim_rabo.max(fim);
                    tocar.push((inst, n, f.pan));
                }
            }
        }
        if tocar.is_empty() {
            return Err(erro("nenhuma nota: as faixas só têm pausas"));
        }
        let mut rabo = 0.0;
        if !self.emenda {
            if let Some(e) = &self.eco {
                rabo += f64::from(e.batidas) * batida * 4.0;
            }
            if let Some(r) = &self.reverberacao {
                rabo += 0.5 + 2.0 * f64::from(r.tamanho);
            }
        }
        let dur = match self.duracao_s {
            Some(d) => f64::from(d),
            None if self.emenda => fim_notas,
            None => fim_rabo + rabo,
        };
        if !(dur > 0.0 && dur <= f64::from(DURACAO_MAX_S)) {
            return Err(erro(format!(
                "duração de {dur:.1} s; o limite é {DURACAO_MAX_S} s"
            )));
        }
        let taxa = f64::from(TAXA);
        let n = ((dur * taxa).round() as usize).max(1);
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        for (i, (inst, nota, pan)) in tocar.iter().enumerate() {
            let ini = (nota.inicio * batida * taxa).round() as usize;
            if ini >= n && !self.emenda {
                continue;
            }
            inst.tocar(
                *nota,
                (nota.duracao * batida) as f32,
                ini % n,
                *pan,
                self.semente
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .wrapping_add(i as u64),
                self.emenda,
                &mut l,
                &mut r,
            );
        }
        self.efeitos(&mut l, &mut r);
        if !self.emenda {
            // um corte pela duração não pode estalar
            let k = (n / 4).min((0.01 * taxa) as usize);
            for i in 0..k {
                let g = i as f32 / k as f32;
                l[n - 1 - i] *= g;
                r[n - 1 - i] *= g;
            }
        }
        if self.mono {
            for (a, b) in l.iter_mut().zip(&r) {
                *a = (*a + b) * 0.5;
            }
        }
        let pico = medir(&l)
            .pico
            .max(if self.mono { 0.0 } else { medir(&r).pico });
        if pico < 1e-6 {
            return Err(erro(
                "o som saiu mudo: confira `ganho`, `sustentacao` e o corte do filtro",
            ));
        }
        let g = db_para_ganho(self.pico_db) / pico;
        l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= g);
        let b = if self.mono {
            SampleBuffer::mono(TAXA, l)
        } else {
            SampleBuffer::estereo_de_canais(TAXA, &l, &r)
        };
        b.map_err(|e| erro(e.to_string()))
    }

    /// Eco, reverberação e corte da componente contínua. Com emenda, a primeira volta só aquece os
    /// atrasos, para o começo já trazer o rabo do fim.
    fn efeitos(&self, l: &mut [f32], r: &mut [f32]) {
        let taxa = f64::from(TAXA);
        for (canal, v) in [l, r].into_iter().enumerate() {
            let mut eco = self.eco.as_ref().map(|e| {
                let n = (f64::from(e.batidas.clamp(0.01, 16.0)) * self.batida_s() * taxa) as usize;
                (Pente::novo(n, 0.0), e)
            });
            let mut sala = self.reverberacao.as_ref().map(|s| {
                let volta = 0.7 + 0.27 * s.tamanho.clamp(0.0, 1.0);
                // tamanhos primos entre si, um pouco diferentes em cada canal
                let pentes = [1687, 1601, 2053, 2251].map(|n| Pente::novo(n + canal * 37, volta));
                let difusos = [347, 113].map(|n| Pente::novo(n + canal * 11, 0.0));
                (pentes, difusos, s.mistura.clamp(0.0, 1.0))
            });
            let mut continua = Svf::novo(18.0, 0.7, TAXA as f32);
            let voltas = if self.emenda { 2 } else { 1 };
            let original = v.to_vec();
            for volta in 0..voltas {
                for (s, &seco) in v.iter_mut().zip(&original) {
                    let mut x = seco;
                    if let Some((linha, e)) = &mut eco {
                        let atrasado = linha.linha[linha.pos];
                        linha.linha[linha.pos] = seco + atrasado * e.retorno.clamp(0.0, 0.95);
                        linha.pos = (linha.pos + 1) % linha.linha.len();
                        x += atrasado * e.mistura.clamp(0.0, 1.0);
                    }
                    if let Some((pentes, difusos, mistura)) = &mut sala {
                        let mut y: f32 =
                            pentes.iter_mut().map(|p| p.proximo(x)).sum::<f32>() * 0.25;
                        for d in difusos {
                            y = d.difuso(y);
                        }
                        x = x * (1.0 - *mistura * 0.5) + y * *mistura;
                    }
                    let x = continua.passa_alta(x);
                    if volta + 1 == voltas {
                        *s = x;
                    }
                }
            }
        }
    }
}

/// Faixas de frequência de [`Medidas::bandas`]: nome e limites, Hz.
pub const BANDAS: [(&str, f32, f32); 6] = [
    ("subgrave", 20.0, 60.0),
    ("grave", 60.0, 250.0),
    ("médio grave", 250.0, 1000.0),
    ("médio", 1000.0, 4000.0),
    ("agudo", 4000.0, 10_000.0),
    ("brilho", 10_000.0, 20_000.0),
];

/// O som em números.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Medidas {
    /// Duração, s.
    pub duracao_s: f32,
    /// Canais.
    pub canais: u16,
    /// Taxa, Hz.
    pub taxa: u32,
    /// Pico, dBFS.
    pub pico_db: f32,
    /// Volume médio (RMS), dBFS.
    pub volume_db: f32,
    /// Amostras no limite (distorção).
    pub saturadas: usize,
    /// Silêncio no começo, s.
    pub silencio_inicio_s: f32,
    /// Silêncio no fim, s.
    pub silencio_fim_s: f32,
    /// Volume ao longo do tempo: 16 trechos iguais, dBFS.
    pub curva_db: Vec<f32>,
    /// Parte da energia em cada faixa de [`BANDAS`], %.
    pub bandas: Vec<(String, f32)>,
    /// Frequência mais forte, Hz.
    pub principal_hz: f32,
    /// Centro do espectro (brilho), Hz.
    pub centro_hz: f32,
    /// Salto entre a última e a primeira amostra, sobre o maior salto normal do som. Até 1 não estala.
    pub salto_da_emenda: f32,
    /// Diferença de volume entre os 50 ms do fim e os do começo, dB.
    pub degrau_da_emenda_db: f32,
}

const JANELA: usize = 4096;

/// FFT de base 2 no lugar.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut m = 2;
    while m <= n {
        let ang = -TAU / m as f64;
        for k in 0..m / 2 {
            let (s, c) = (ang * k as f64).sin_cos();
            let (s, c) = (s as f32, c as f32);
            let mut i = k;
            while i < n {
                let h = i + m / 2;
                let (a, b) = (re[h] * c - im[h] * s, re[h] * s + im[h] * c);
                (re[h], im[h]) = (re[i] - a, im[i] - b);
                (re[i], im[i]) = (re[i] + a, im[i] + b);
                i += m;
            }
        }
        m *= 2;
    }
}

/// Energia por frequência da janela que começa em `ini`, somada em `soma`.
fn espectro_em(mono: &[f32], ini: usize, soma: &mut [f64]) {
    let mut re = vec![0.0f32; JANELA];
    let mut im = vec![0.0f32; JANELA];
    for (i, x) in re.iter_mut().enumerate() {
        let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / JANELA as f32).cos();
        *x = mono.get(ini + i).copied().unwrap_or(0.0) * w;
    }
    fft(&mut re, &mut im);
    for (s, (a, b)) in soma.iter_mut().zip(re.iter().zip(&im)) {
        *s += f64::from(a * a + b * b);
    }
}

fn em_mono(b: &SampleBuffer) -> Vec<f32> {
    (0..b.quadros()).map(|i| b.quadro_mono(i)).collect()
}

/// Descreve um som em números.
pub fn conferir(b: &SampleBuffer) -> Medidas {
    let mono = em_mono(b);
    let taxa = b.taxa() as f32;
    let geral = medir(b.dados());
    let piso = db_para_ganho(-60.0);
    let primeiro = mono.iter().position(|x| x.abs() > piso);
    let ultimo = mono.iter().rposition(|x| x.abs() > piso);
    let n = mono.len();
    let mut soma = vec![0.0f64; JANELA / 2];
    // no máximo umas 400 janelas, espalhadas pelo som todo
    let passo = (JANELA / 2).max(n / 400);
    for ini in (0..n.max(1)).step_by(passo) {
        espectro_em(&mono, ini, &mut soma);
    }
    let hz = |i: usize| i as f32 * taxa / JANELA as f32;
    let audivel: f64 = soma
        .iter()
        .enumerate()
        .filter(|(i, _)| hz(*i) >= 20.0)
        .map(|(_, e)| e)
        .sum::<f64>()
        .max(1e-30);
    let bandas = BANDAS
        .iter()
        .map(|(nome, a, z)| {
            let e: f64 = soma
                .iter()
                .enumerate()
                .filter(|(i, _)| (*a..*z).contains(&hz(*i)))
                .map(|(_, e)| e)
                .sum();
            (
                nome.to_string(),
                (e / audivel * 1000.0).round() as f32 / 10.0,
            )
        })
        .collect();
    let forte = soma
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(0, |x| x.0);
    let centro: f64 = soma
        .iter()
        .enumerate()
        .map(|(i, e)| f64::from(hz(i)) * e)
        .sum::<f64>()
        / audivel;
    let trecho = n.div_ceil(16).max(1);
    let db = |x: f32| (ganho_para_db(x).max(-120.0) * 10.0).round() / 10.0;
    let maior_passo = mono
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(1e-6f32, f32::max);
    let borda = ((0.05 * taxa) as usize).clamp(1, n.max(1)).min(n);
    let degrau = if n == 0 {
        0.0
    } else {
        db(medir(&mono[n - borda..]).rms) - db(medir(&mono[..borda]).rms)
    };
    Medidas {
        duracao_s: b.duracao_s(),
        canais: b.canais(),
        taxa: b.taxa(),
        pico_db: db(geral.pico),
        volume_db: db(geral.rms),
        saturadas: b.dados().iter().filter(|x| x.abs() >= 0.9999).count(),
        silencio_inicio_s: primeiro.unwrap_or(n) as f32 / taxa,
        silencio_fim_s: ultimo.map_or(n, |u| n - 1 - u) as f32 / taxa,
        curva_db: mono.chunks(trecho).map(|c| db(medir(c).rms)).collect(),
        bandas,
        principal_hz: hz(forte),
        centro_hz: centro as f32,
        salto_da_emenda: match (mono.first(), mono.last()) {
            (Some(a), Some(z)) => (a - z).abs() / maior_passo,
            _ => 0.0,
        },
        degrau_da_emenda_db: degrau,
    }
}

/// Espectrograma: `linhas` valores em dB por coluna do tempo, do grave (primeiro) ao agudo, em escala
/// logarítmica de 40 Hz a 16 kHz. O maior valor é 0.
pub fn espectrograma(b: &SampleBuffer, colunas: usize, linhas: usize) -> Vec<Vec<f32>> {
    let mono = em_mono(b);
    let taxa = b.taxa() as f32;
    let (colunas, linhas) = (colunas.max(1), linhas.max(1));
    let mut maior = 1e-20f64;
    let quadro: Vec<Vec<f64>> = (0..colunas)
        .map(|c| {
            let meio = (c as f64 + 0.5) / colunas as f64 * mono.len() as f64;
            let mut soma = vec![0.0f64; JANELA / 2];
            espectro_em(&mono, (meio as usize).saturating_sub(JANELA / 2), &mut soma);
            (0..linhas)
                .map(|k| {
                    let f = |k: usize| 40.0 * 400f32.powf(k as f32 / linhas as f32);
                    let i = |hz: f32| (hz * JANELA as f32 / taxa) as usize;
                    let a = i(f(k)).min(soma.len() - 1);
                    let z = i(f(k + 1)).clamp(a + 1, soma.len());
                    let e = soma[a..z.max(a + 1)].iter().copied().fold(0.0, f64::max);
                    maior = maior.max(e);
                    e
                })
                .collect()
        })
        .collect();
    quadro
        .into_iter()
        .map(|c| {
            c.into_iter()
                .map(|e| (10.0 * (e / maior).max(1e-12).log10()) as f32)
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::analise::hash_amostras;

    fn simples(notas: &str) -> Partitura {
        Partitura {
            instrumentos: [("a".to_string(), Instrumento::default())].into(),
            faixas: vec![Faixa {
                instrumento: "a".into(),
                notas: notas.into(),
                ganho: 1.0,
                pan: 0.0,
                inicio: 0.0,
                repetir: 1,
                transpor: 0.0,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn notas_em_texto() {
        let (n, fim) = ler_notas("A4:1 | C#5:0.5*0.5 - [C4 E4 G4]:2 (x:0.25 -)x4").unwrap();
        assert_eq!(n.len(), 1 + 1 + 3 + 4);
        assert!((n[0].freq - 440.0).abs() < 0.01);
        assert!((n[1].freq - 554.37).abs() < 0.01 && n[1].forca == 0.5);
        assert_eq!(n[2].inicio, 2.0);
        assert_eq!(n[2].inicio, n[4].inicio);
        assert_eq!(n[6].inicio - n[5].inicio, 0.5);
        assert_eq!(fim, 6.0);
        // a oitava e a duração valem até mudar
        let (n, _) = ler_notas("A3:2 B 220hz").unwrap();
        assert!((n[1].freq - 246.94).abs() < 0.01 && n[1].duracao == 2.0);
        assert!((n[2].freq - 220.0).abs() < 1e-3);
        assert!((ler_notas("Bb2").unwrap().0[0].freq - 116.54).abs() < 0.01);
    }

    #[test]
    fn erros_de_notas_dizem_o_que_fazer() {
        for (t, m) in [
            ("H4", "nota desconhecida"),
            ("C4:x", "batidas"),
            ("(C4 D4", "falta `)`"),
            ("C4)", "sem `(`"),
            ("[C4 E4", "sem `]`"),
            ("(C4)y3", "repetição"),
            ("C4*9", "força"),
        ] {
            let e = ler_notas(t).unwrap_err();
            assert!(e.contains(m), "{t}: {e}");
        }
        let mut p = simples("C4");
        p.faixas[0].instrumento = "b".into();
        let e = p.sintetizar().unwrap_err().to_string();
        assert!(e.contains("faixa 1") && e.contains("há: a"), "{e}");
        assert!(simples("-:4").sintetizar().is_err());
    }

    #[test]
    fn nota_sai_na_altura_e_no_volume_pedidos() {
        let mut p = simples("A4:1");
        for onda in [
            Onda::Seno,
            Onda::Triangulo,
            Onda::Serra,
            Onda::Quadrada,
            Onda::Corda,
        ] {
            p.instrumentos.get_mut("a").unwrap().camadas[0].onda = onda;
            let b = p.sintetizar().unwrap();
            let m = conferir(&b);
            assert!((m.principal_hz - 440.0).abs() < 15.0, "{onda:?}: {m:?}");
            assert!((m.pico_db + 3.0).abs() < 0.2, "{onda:?}: {m:?}");
            assert!((m.duracao_s - 1.1).abs() < 0.01, "{onda:?}: {m:?}");
            assert_eq!(m.saturadas, 0);
            assert!(b.dados().iter().all(|x| x.is_finite()));
        }
    }

    #[test]
    fn mesma_partitura_mesmo_som() {
        let mut p = simples("(x:0.25 x:0.25*0.4)x4");
        p.instrumentos.get_mut("a").unwrap().camadas = vec![
            Camada {
                onda: Onda::Ruido,
                ..Default::default()
            },
            Camada {
                onda: Onda::Fm,
                ..Default::default()
            },
        ];
        p.reverberacao = Some(Reverberacao::default());
        let a = hash_amostras(p.sintetizar().unwrap().dados());
        assert_eq!(a, hash_amostras(p.sintetizar().unwrap().dados()));
        p.semente = 2;
        assert_ne!(a, hash_amostras(p.sintetizar().unwrap().dados()));
    }

    #[test]
    fn emenda_tem_a_duracao_exata_e_nao_estala() {
        let mut p = simples("(A3:1 C4:1 E4:1 C4:1)x2");
        p.bpm = 120.0;
        p.emenda = true;
        p.instrumentos.get_mut("a").unwrap().soltura = 0.8;
        p.eco = Some(Eco::default());
        p.reverberacao = Some(Reverberacao::default());
        let b = p.sintetizar().unwrap();
        assert_eq!(b.quadros(), 4 * TAXA as usize);
        let m = conferir(&b);
        assert!(m.salto_da_emenda <= 1.5, "{m:?}");
        assert!(b.dados().iter().all(|x| x.is_finite() && x.abs() <= 0.72));
    }

    #[test]
    fn filtro_muda_o_espectro() {
        let mut p = simples("x:1");
        p.instrumentos.get_mut("a").unwrap().camadas[0].onda = Onda::Ruido;
        let aberto = conferir(&p.sintetizar().unwrap()).centro_hz;
        p.instrumentos.get_mut("a").unwrap().filtro = Some(Filtro {
            corte: 300.0,
            ..Default::default()
        });
        let fechado = conferir(&p.sintetizar().unwrap()).centro_hz;
        assert!(fechado < aberto * 0.3, "{fechado} {aberto}");
    }

    #[test]
    fn medidas_de_silencio_e_curva() {
        let mut d = vec![0.0f32; TAXA as usize];
        for (i, x) in d.iter_mut().enumerate().skip(24_000).take(12_000) {
            *x = (i as f32 * 0.1).sin() * 0.5;
        }
        let m = conferir(&SampleBuffer::mono(TAXA, d).unwrap());
        assert!((m.silencio_inicio_s - 0.5).abs() < 0.01, "{m:?}");
        assert!((m.silencio_fim_s - 0.25).abs() < 0.01, "{m:?}");
        assert_eq!(m.curva_db.len(), 16);
        assert!(m.curva_db[0] < -100.0 && m.curva_db[9] > -12.0, "{m:?}");
        let soma: f32 = m.bandas.iter().map(|b| b.1).sum();
        assert!((soma - 100.0).abs() < 2.0, "{m:?}");
    }

    #[test]
    fn espectrograma_mostra_a_nota() {
        let e = espectrograma(&simples("A5:1").sintetizar().unwrap(), 20, 60);
        assert_eq!((e.len(), e[0].len()), (20, 60));
        let forte = (0..60)
            .max_by(|a, b| e[8][*a].total_cmp(&e[8][*b]))
            .unwrap();
        let hz = 40.0 * 400f32.powf(forte as f32 / 60.0);
        assert!((700.0..1000.0).contains(&hz), "{hz}");
    }
}
