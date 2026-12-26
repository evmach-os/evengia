//! Cores e tema resolvido: estilos padrão da engine, temas dos documentos somados e estilo
//! efetivo de cada widget (padrão do tipo ← estilo nomeado, com herança).

use crate::format::{Estilo, Fonte, Tema};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Cor sRGB com alfa não pré-multiplicado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cor(pub [u8; 4]);

impl Cor {
    /// Transparente.
    pub const TRANSPARENTE: Cor = Cor([0, 0, 0, 0]);
    /// Branco.
    pub const BRANCO: Cor = Cor([255, 255, 255, 255]);
    /// Preto.
    pub const PRETO: Cor = Cor([0, 0, 0, 255]);

    /// Nova cor.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Cor {
        Cor([r, g, b, a])
    }

    /// Lê `#RGB`, `#RRGGBB` ou `#RRGGBBAA`.
    pub fn hex(s: &str) -> Option<Cor> {
        let h = s.trim().strip_prefix('#')?;
        let v = |i: usize, n: usize| u8::from_str_radix(h.get(i..i + n)?, 16).ok();
        match h.len() {
            3 => {
                let r = v(0, 1)?;
                let g = v(1, 1)?;
                let b = v(2, 1)?;
                Some(Cor([r * 17, g * 17, b * 17, 255]))
            }
            6 => Some(Cor([v(0, 2)?, v(2, 2)?, v(4, 2)?, 255])),
            8 => Some(Cor([v(0, 2)?, v(2, 2)?, v(4, 2)?, v(6, 2)?])),
            _ => None,
        }
    }

    /// Mesma cor com o alfa multiplicado.
    pub fn com_alfa(self, f: f32) -> Cor {
        let mut c = self;
        c.0[3] = (c.0[3] as f32 * f.clamp(0.0, 1.0)).round() as u8;
        c
    }

    /// Mistura linear com outra cor.
    pub fn misturar(self, o: Cor, t: f32) -> Cor {
        let t = t.clamp(0.0, 1.0);
        let mut c = [0u8; 4];
        for (i, v) in c.iter_mut().enumerate() {
            *v = (self.0[i] as f32 + (o.0[i] as f32 - self.0[i] as f32) * t).round() as u8;
        }
        Cor(c)
    }

    /// É totalmente transparente.
    pub fn invisivel(self) -> bool {
        self.0[3] == 0
    }
}

/// Estilo efetivo de um widget (cores resolvidas, medidas em unidades virtuais).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstiloResolvido {
    /// Texto.
    pub cor_texto: Cor,
    /// Fundo.
    pub cor_fundo: Cor,
    /// Fundo com foco.
    pub cor_foco: Cor,
    /// Texto com foco.
    pub cor_texto_foco: Cor,
    /// Borda.
    pub cor_borda: Cor,
    /// Destaque.
    pub cor_destaque: Cor,
    /// Fonte, unidades virtuais.
    pub tamanho_fonte: f32,
    /// Família.
    pub fonte: Fonte,
    /// Raio dos cantos.
    pub raio: f32,
    /// Espessura da borda.
    pub borda: f32,
    /// Preenchimento.
    pub preenchimento: f32,
    /// Altura mínima.
    pub altura_minima: f32,
}

/// Tema efetivo: o padrão da engine com os temas dos documentos por cima.
#[derive(Clone, Debug, PartialEq)]
pub struct TemaResolvido {
    cores: BTreeMap<String, String>,
    fonte: Fonte,
    tamanho_fonte: f32,
    area_segura: f32,
    estilos: BTreeMap<String, Estilo>,
    textos: BTreeMap<String, String>,
}

impl Default for TemaResolvido {
    fn default() -> Self {
        Self::padrao()
    }
}

fn e(f: impl FnOnce(&mut Estilo)) -> Estilo {
    let mut s = Estilo::default();
    f(&mut s);
    s
}

impl TemaResolvido {
    /// Tema padrão da engine (escuro, âmbar no foco).
    pub fn padrao() -> Self {
        let mut cores = BTreeMap::new();
        for (k, v) in [
            ("texto", "#E8E6E3"),
            ("texto_suave", "#A9B0BC"),
            ("primaria", "#E0A040"),
            ("fundo", "#141A24E6"),
            ("fundo_botao", "#232A36F0"),
            ("borda", "#4A5468"),
            ("perigo", "#D2453A"),
            ("sucesso", "#4CAF6A"),
            ("aviso", "#F2C14E"),
            ("vela", "#05070BB8"),
        ] {
            cores.insert(k.to_string(), v.to_string());
        }
        let mut estilos = BTreeMap::new();
        let mut put = |n: &str, s: Estilo| {
            estilos.insert(n.to_string(), s);
        };
        put(
            "base",
            e(|s| {
                s.cor_texto = "texto".into();
                s.cor_foco = "primaria".into();
                s.cor_texto_foco = "#14181F".into();
                s.cor_borda = "borda".into();
                s.cor_destaque = "primaria".into();
                s.tamanho_fonte = 30.0;
            }),
        );
        put(
            "titulo",
            e(|s| {
                s.tamanho_fonte = 88.0;
                s.cor_texto = "#F4E9D8".into();
            }),
        );
        put(
            "subtitulo",
            e(|s| {
                s.tamanho_fonte = 46.0;
                s.cor_texto = "#F4E9D8".into();
            }),
        );
        put("suave", e(|s| s.cor_texto = "texto_suave".into()));
        put(
            "botao",
            e(|s| {
                s.cor_fundo = "fundo_botao".into();
                s.raio = 10.0;
                s.borda = 2.0;
                s.preenchimento = 18.0;
                s.altura_minima = 68.0;
                s.tamanho_fonte = 34.0;
            }),
        );
        put(
            "painel",
            e(|s| {
                s.cor_fundo = "fundo".into();
                s.raio = 16.0;
                s.borda = 2.0;
                s.preenchimento = 36.0;
            }),
        );
        // camada transparente (raiz do HUD, agrupadores)
        put(
            "camada",
            e(|s| {
                s.cor_fundo = "#00000000".into();
                s.borda = 0.0;
                s.raio = 0.0;
                s.preenchimento = 0.0;
            }),
        );
        put(
            "barra",
            e(|s| {
                s.cor_fundo = "#00000099".into();
                s.cor_destaque = "perigo".into();
                s.cor_borda = "#FFFFFF40".into();
                s.raio = 6.0;
                s.borda = 2.0;
                s.tamanho_fonte = 22.0;
            }),
        );
        for n in ["slider", "alternador", "seletor", "controle"] {
            put(
                n,
                e(|s| {
                    s.cor_fundo = "#1B212CF0".into();
                    s.raio = 10.0;
                    s.borda = 2.0;
                    s.preenchimento = 18.0;
                    s.altura_minima = 64.0;
                    s.tamanho_fonte = 30.0;
                }),
            );
        }
        put(
            "lista",
            e(|s| {
                s.cor_fundo = "#1E2530F0".into();
                s.raio = 8.0;
                s.borda = 2.0;
                s.preenchimento = 12.0;
                s.tamanho_fonte = 28.0;
            }),
        );
        put(
            "dialogo",
            e(|s| {
                s.cor_fundo = "#0E121AEE".into();
                s.raio = 14.0;
                s.borda = 2.0;
                s.preenchimento = 28.0;
                s.altura_minima = 56.0;
                s.tamanho_fonte = 32.0;
            }),
        );
        put(
            "interacao",
            e(|s| {
                s.cor_fundo = "#000000B0".into();
                s.raio = 10.0;
                s.preenchimento = 14.0;
                s.tamanho_fonte = 30.0;
            }),
        );
        put(
            "objetivo",
            e(|s| {
                s.cor_fundo = "#000000C8".into();
                s.raio = 10.0;
                s.preenchimento = 16.0;
                s.tamanho_fonte = 28.0;
            }),
        );
        put(
            "minimapa",
            e(|s| {
                s.cor_fundo = "#0A0F16B8".into();
                s.borda = 3.0;
            }),
        );
        put("mira", e(|s| s.cor_destaque = "#FFFFFFE0".into()));
        put(
            "icone",
            e(|s| {
                s.cor_fundo = "#1E2530C0".into();
                s.raio = 8.0;
                s.borda = 2.0;
                s.preenchimento = 8.0;
                s.tamanho_fonte = 28.0;
            }),
        );
        put(
            "contagem",
            e(|s| {
                s.cor_texto = "aviso".into();
                s.tamanho_fonte = 220.0;
            }),
        );
        let textos = [
            // vazio = a cena inicial do manifesto
            ("cena_inicial", ""),
            ("moeda", "ouro"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        Self {
            cores,
            fonte: Fonte::Proporcional,
            tamanho_fonte: 30.0,
            area_segura: 0.04,
            estilos,
            textos,
        }
    }

    /// Soma o tema de um documento (o que ele define substitui o atual).
    pub fn juntar(&mut self, t: &Tema) {
        for (k, v) in &t.cores {
            self.cores.insert(k.clone(), v.clone());
        }
        if let Some(f) = t.fonte {
            self.fonte = f;
        }
        if t.tamanho_fonte > 0.0 {
            self.tamanho_fonte = t.tamanho_fonte;
            if let Some(b) = self.estilos.get_mut("base") {
                b.tamanho_fonte = t.tamanho_fonte;
            }
        }
        if let Some(a) = t.area_segura {
            self.area_segura = a.clamp(0.0, 0.25);
        }
        for (k, v) in &t.estilos {
            self.estilos.insert(k.clone(), v.clone());
        }
        for (k, v) in &t.textos {
            // marcador do modelo de projeto ainda não trocado (`{{nome}}`): não é texto
            if !v.contains("{{") {
                self.textos.insert(k.clone(), v.clone());
            }
        }
    }

    /// Texto nomeado do tema (`titulo`, `cena_inicial`...).
    pub fn texto(&self, nome: &str) -> Option<&str> {
        self.textos.get(nome).map(String::as_str)
    }

    /// Margem da área segura (fração).
    pub fn area_segura(&self) -> f32 {
        self.area_segura
    }

    /// Cor por nome do tema ou `#hex`.
    pub fn cor(&self, s: &str) -> Option<Cor> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        if s.starts_with('#') {
            return Cor::hex(s);
        }
        // nomes podem apontar para outros nomes (até 4 níveis)
        let mut cur = s;
        for _ in 0..4 {
            let v = self.cores.get(cur)?;
            if v.starts_with('#') {
                return Cor::hex(v);
            }
            cur = v;
        }
        None
    }

    /// O texto é uma cor válida (hex ou nome).
    pub fn cor_valida(&self, s: &str) -> bool {
        self.cor(s).is_some()
    }

    /// Existe estilo com o nome.
    pub fn tem_estilo(&self, nome: &str) -> bool {
        self.estilos.contains_key(nome)
    }

    fn aplicar(&self, r: &mut EstiloResolvido, nome: &str, prof: u32) {
        let Some(s) = self.estilos.get(nome) else {
            return;
        };
        if prof < 8 && !s.herda.is_empty() && s.herda != nome {
            self.aplicar(r, &s.herda.clone(), prof + 1);
        }
        let c = |v: &str, d: Cor| self.cor(v).unwrap_or(d);
        r.cor_texto = c(&s.cor_texto, r.cor_texto);
        r.cor_fundo = c(&s.cor_fundo, r.cor_fundo);
        r.cor_foco = c(&s.cor_foco, r.cor_foco);
        r.cor_texto_foco = c(&s.cor_texto_foco, r.cor_texto_foco);
        r.cor_borda = c(&s.cor_borda, r.cor_borda);
        r.cor_destaque = c(&s.cor_destaque, r.cor_destaque);
        if s.tamanho_fonte > 0.0 {
            r.tamanho_fonte = s.tamanho_fonte;
        }
        if let Some(f) = s.fonte {
            r.fonte = f;
        }
        if s.raio >= 0.0 {
            r.raio = s.raio;
        }
        if s.borda >= 0.0 {
            r.borda = s.borda;
        }
        if s.preenchimento >= 0.0 {
            r.preenchimento = s.preenchimento;
        }
        if s.altura_minima >= 0.0 {
            r.altura_minima = s.altura_minima;
        }
    }

    /// Estilo efetivo: base ← padrão do tipo ← estilo nomeado.
    pub fn estilo(&self, tipo: &str, nome: &str) -> EstiloResolvido {
        let mut r = EstiloResolvido {
            cor_texto: Cor::rgba(232, 230, 227, 255),
            cor_fundo: Cor::TRANSPARENTE,
            cor_foco: Cor::rgba(224, 160, 64, 255),
            cor_texto_foco: Cor::rgba(20, 24, 31, 255),
            cor_borda: Cor::TRANSPARENTE,
            cor_destaque: Cor::rgba(224, 160, 64, 255),
            tamanho_fonte: self.tamanho_fonte,
            fonte: self.fonte,
            raio: 0.0,
            borda: 0.0,
            preenchimento: 0.0,
            altura_minima: 0.0,
        };
        self.aplicar(&mut r, "base", 0);
        // a base não define fundo nem borda: só os estilos de tipo e os nomeados
        r.cor_fundo = Cor::TRANSPARENTE;
        r.borda = 0.0;
        self.aplicar(&mut r, tipo, 0);
        if !nome.is_empty() {
            self.aplicar(&mut r, nome, 0);
        }
        r
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn textos_do_tema() {
        let mut t = TemaResolvido::padrao();
        assert_eq!(t.texto("cena_inicial"), Some(""));
        let mut novo = Tema::default();
        novo.textos.insert("titulo".into(), "{{nome}}".into());
        novo.textos
            .insert("cena_inicial".into(), "cenas/pista.scene.ron".into());
        t.juntar(&novo);
        assert_eq!(t.texto("titulo"), None);
        assert_eq!(t.texto("cena_inicial"), Some("cenas/pista.scene.ron"));
        novo.textos.insert("titulo".into(), "Vale".into());
        t.juntar(&novo);
        assert_eq!(t.texto("titulo"), Some("Vale"));
    }
}
