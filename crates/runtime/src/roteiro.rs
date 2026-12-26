//! Roteiro de entradas (`--entrada <roteiro.ron>`): teclas, botões do mouse, botões e eixos do
//! controle e movimento do mouse por quadro, para o jogo rodar sozinho (validação, playtests
//! gravados, demonstrações). As entradas do roteiro entram no mesmo caminho das reais
//! ([`game::RawInput`] → ações nomeadas e navegação da interface).
//!
//! Nomes de tecla, botão e eixo são os do `game::input` (`w`, `espaco`, `enter`, `esc`,
//! `seta_baixo`, `shift_esq`; controle `sul`, `leste`, `dpad_baixo`, `start`, `lx`, `ry`, `rt`).
//!
//! ```ron
//! (
//!     version: 1,
//!     passo_fixo: true,
//!     passos: [
//!         (quadro: 30, teclas: ["seta_baixo"], nota: "desce no menu"),
//!         (quadro: 40, teclas: ["enter"]),
//!         (quadro: 120, teclas: ["w"], duracao: 90),
//!         (quadro: 300, botoes: ["dpad_baixo"]),
//!         (quadro: 320, eixos: {"lx": 0.8}, duracao: 30),
//!         (quadro: 400, mouse: (25.0, 0.0), duracao: 20),
//!         (quadro: 500, print: "pausa"),
//!     ],
//! )
//! ```

use anyhow::Context as _;
use game::RawInput;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Versão do formato do roteiro.
pub const VERSAO_ROTEIRO: u32 = 1;

fn um() -> u64 {
    1
}

/// Um passo do roteiro: o que fica apertado do quadro `quadro` até `quadro + duracao - 1`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Passo {
    /// Quadro em que começa (o primeiro quadro é 1).
    pub quadro: u64,
    /// Quantos quadros fica valendo (padrão 1 = um toque).
    #[serde(default = "um")]
    pub duracao: u64,
    /// Teclas apertadas.
    #[serde(default)]
    pub teclas: Vec<String>,
    /// Botões do mouse apertados (`esquerdo`, `direito`, `meio`).
    #[serde(default)]
    pub mouse_botoes: Vec<String>,
    /// Botões do controle apertados.
    #[serde(default)]
    pub botoes: Vec<String>,
    /// Eixos do controle (-1..1; gatilhos 0..1).
    #[serde(default)]
    pub eixos: BTreeMap<String, f32>,
    /// Movimento do mouse por quadro, pixels (x para a direita, y para cima).
    #[serde(default)]
    pub mouse: Option<(f32, f32)>,
    /// Roda do mouse por quadro.
    #[serde(default)]
    pub roda: f32,
    /// Grava um print com este nome no primeiro quadro do passo (precisa de `--print-a-cada`
    /// ou usa a pasta `prints/` ao lado do roteiro).
    #[serde(default)]
    pub print: Option<String>,
    /// Nota escrita no log no primeiro quadro do passo.
    #[serde(default)]
    pub nota: Option<String>,
}

/// Arquivo de roteiro.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roteiro {
    /// Versão do formato.
    #[serde(default)]
    pub version: u32,
    /// Liga o passo fixo por quadro (como `--passo-fixo`): um passo da simulação por quadro,
    /// para o roteiro dar o mesmo resultado em qualquer máquina.
    #[serde(default)]
    pub passo_fixo: bool,
    /// Passos, em qualquer ordem.
    pub passos: Vec<Passo>,
}

/// O que o roteiro fez num quadro.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EfeitoRoteiro {
    /// Houve entrada de teclado.
    pub teclado: bool,
    /// Houve entrada de mouse.
    pub mouse: bool,
    /// Houve entrada de controle.
    pub controle: bool,
    /// Prints pedidos (nomes).
    pub prints: Vec<String>,
    /// Notas para o log.
    pub notas: Vec<String>,
}

/// Toca um roteiro quadro a quadro.
#[derive(Clone, Debug)]
pub struct TocadorRoteiro {
    roteiro: Roteiro,
    fim: u64,
}

impl TocadorRoteiro {
    /// Lê e confere um roteiro.
    pub fn carregar(caminho: &Path) -> anyhow::Result<Self> {
        let texto = std::fs::read_to_string(caminho)
            .with_context(|| format!("não foi possível ler o roteiro {}", caminho.display()))?;
        // `Some(...)` é opcional nos campos opcionais (`print: "menu"`)
        let roteiro: Roteiro = world::format::ron_options()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(&texto)
            .map_err(|e| anyhow::anyhow!("roteiro {}: RON inválido: {e}", caminho.display()))?;
        if roteiro.version > VERSAO_ROTEIRO {
            anyhow::bail!(
                "roteiro {}: versão {} não suportada (máximo {VERSAO_ROTEIRO})",
                caminho.display(),
                roteiro.version
            );
        }
        for (i, p) in roteiro.passos.iter().enumerate() {
            if p.quadro == 0 {
                anyhow::bail!("roteiro: o passo {i} começa no quadro 0 (o primeiro é 1)");
            }
            if p.eixos.values().any(|v| !v.is_finite()) {
                anyhow::bail!("roteiro: o passo {i} tem eixo não finito");
            }
        }
        let fim = roteiro
            .passos
            .iter()
            .map(|p| p.quadro + p.duracao.max(1))
            .max()
            .unwrap_or(0);
        tracing::info!(
            "roteiro de entrada {}: {} passo(s), até o quadro {fim}",
            caminho.display(),
            roteiro.passos.len()
        );
        Ok(Self { roteiro, fim })
    }

    /// O roteiro pede passo fixo por quadro.
    pub fn passo_fixo(&self) -> bool {
        self.roteiro.passo_fixo
    }

    /// Último quadro com entrada.
    pub fn fim(&self) -> u64 {
        self.fim
    }

    /// Acrescenta em `raw` o que o roteiro aperta no quadro `quadro`.
    pub fn aplicar(&self, quadro: u64, raw: &mut RawInput) -> EfeitoRoteiro {
        let mut ef = EfeitoRoteiro::default();
        for p in &self.roteiro.passos {
            let ativo = quadro >= p.quadro && quadro < p.quadro + p.duracao.max(1);
            if !ativo {
                continue;
            }
            for t in &p.teclas {
                raw.pressionar(t);
                ef.teclado = true;
            }
            for b in &p.mouse_botoes {
                raw.mouse_botoes.insert(game::input::normalizar(b));
                ef.mouse = true;
            }
            for b in &p.botoes {
                raw.controle_botoes.insert(game::input::normalizar(b));
                ef.controle = true;
            }
            for (e, v) in &p.eixos {
                raw.eixo(e, *v);
                ef.controle = true;
            }
            if let Some((x, y)) = p.mouse {
                raw.mouse_delta += glam::Vec2::new(x, y);
                ef.mouse = true;
            }
            if p.roda != 0.0 {
                raw.roda += p.roda;
                ef.mouse = true;
            }
            if quadro == p.quadro {
                if let Some(n) = &p.print {
                    ef.prints.push(n.clone());
                }
                if let Some(n) = &p.nota {
                    ef.notas.push(n.clone());
                }
            }
        }
        ef
    }
}
