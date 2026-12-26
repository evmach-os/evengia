//! Validação do rascunho: ensaio das operações numa cópia da cena (antes de aplicar) e validação
//! da fase aplicada na engine (análise do jogo, alcançabilidade pela navegação e um teste
//! automático curto mostrando vitória e derrota de verdade).

use super::{ContextoProjeto, ErroBuilder, MudancaProposta};
use crate::playtest::{self, Bloqueio, Estrategia, PlaytestConfig, SalvarReplays};
use api::EngineHandle;
use game::GameRules;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use world::edit::SceneEditor;
use world::{Author, PrefabLibrary, Scene};

/// Resultado do ensaio numa cópia da cena.
#[derive(Clone, Debug)]
pub struct Ensaio {
    /// Erros (operação que não aplica, regras sem vitória/derrota alcançável).
    pub erros: Vec<String>,
    /// Cena depois das operações que aplicaram.
    pub cena: Scene<GameRules>,
    /// Vitórias alcançáveis pela análise lógica.
    pub vitorias: Vec<String>,
    /// Derrotas alcançáveis pela análise lógica.
    pub derrotas: Vec<String>,
}

/// Aplica as operações numa cópia da cena do contexto (com os prefabs do projeto) e confere a
/// análise do jogo: ao menos uma vitória e uma derrota alcançáveis e nenhum erro.
pub fn ensaiar(ctx: &ContextoProjeto, ops: &[MudancaProposta]) -> Ensaio {
    let mut ed = SceneEditor::new(ctx.cena.clone())
        .with_prefabs(PrefabLibrary::<GameRules>::new(ctx.raiz.as_deref()));
    let mut erros = Vec::new();
    for (i, m) in ops.iter().enumerate() {
        if let Err(e) = ed.apply(m.op.clone(), Author::AiBuilder) {
            erros.push(format!("operação {} ('{}'): {e}", i + 1, m.descricao));
        }
    }
    let cena = ed.into_scene();
    // com a biblioteca do projeto: as regras dos prefabs colocados entram na análise
    let mut lib = PrefabLibrary::<GameRules>::new(ctx.raiz.as_deref());
    let a = game::analyze_scene_in(&cena, &mut lib);
    for p in a.erros() {
        erros.push(format!("regras de jogo: {p}"));
    }
    if !a.vitoria_alcancavel {
        erros.push("a fase não tem condição de vitória alcançável".into());
    }
    if !a.derrota_alcancavel {
        erros.push("a fase não tem condição de derrota alcançável".into());
    }
    Ensaio {
        erros,
        vitorias: a.vitorias.clone(),
        derrotas: a.derrotas.clone(),
        cena,
    }
}

/// Opções da validação da fase aplicada.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OpcoesValidacao {
    /// Partidas do teste curto (0 = só a análise estática).
    pub partidas: usize,
    /// Tempo máximo de cada partida, s (o bastante para vencer; a derrota aparece pelo
    /// imprudente, que procura os perigos, ou pelo limite de tempo da fase, se couber).
    pub tempo_max_s: f64,
    /// Semente do teste.
    pub seed: u64,
    /// Fios (0 = todos).
    pub threads: usize,
}

impl Default for OpcoesValidacao {
    fn default() -> Self {
        Self {
            partidas: 6,
            tempo_max_s: 60.0,
            seed: 7,
            threads: 0,
        }
    }
}

/// Resumo do teste curto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResumoTesteCurto {
    /// Partidas jogadas.
    pub partidas: usize,
    /// Vitórias.
    pub vitorias: usize,
    /// Derrotas.
    pub derrotas: usize,
    /// Tempo esgotado.
    pub tempo_esgotado: usize,
    /// Causas de derrota.
    pub causas: Vec<(String, usize)>,
    /// Tempo mediano até vencer, s.
    pub tempo_mediano_vitoria_s: Option<f64>,
    /// Tempo de parede, s.
    pub duracao_s: f64,
}

/// Relatório da validação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelatorioValidacao {
    /// A análise do jogo não tem erros.
    pub regras_ok: bool,
    /// Problemas da análise.
    pub problemas: Vec<String>,
    /// Vitórias alcançáveis (regras + navegação).
    pub vitorias: Vec<String>,
    /// Derrotas alcançáveis (regras + navegação).
    pub derrotas: Vec<String>,
    /// Bloqueios (objetivo, motivo, onde).
    pub bloqueios: Vec<Bloqueio>,
    /// Teste curto, se pedido.
    pub teste: Option<ResumoTesteCurto>,
    /// Alguma partida venceu.
    pub vitoria_vista: bool,
    /// Alguma partida perdeu.
    pub derrota_vista: bool,
    /// Tudo certo: regras sem erro, vitória e derrota alcançáveis (e vistas, com teste).
    pub ok: bool,
    /// Pasta do teste.
    pub pasta: Option<PathBuf>,
}

impl RelatorioValidacao {
    /// Texto curto.
    pub fn texto(&self) -> String {
        let mut s = format!(
            "regras {} | vitórias alcançáveis {:?} | derrotas alcançáveis {:?}\n",
            if self.regras_ok { "ok" } else { "COM ERROS" },
            self.vitorias,
            self.derrotas
        );
        for p in &self.problemas {
            s.push_str(&format!("  {p}\n"));
        }
        for b in &self.bloqueios {
            s.push_str(&format!("  bloqueio '{}': {}\n", b.objetivo, b.motivo));
        }
        if let Some(t) = &self.teste {
            s.push_str(&format!(
                "teste curto: {} partidas em {:.1} s → {} vitórias{}, {} derrotas, {} tempo esgotado\n",
                t.partidas,
                t.duracao_s,
                t.vitorias,
                t.tempo_mediano_vitoria_s
                    .map(|x| format!(" (mediana {x:.1} s)"))
                    .unwrap_or_default(),
                t.derrotas,
                t.tempo_esgotado
            ));
            for (c, n) in &t.causas {
                s.push_str(&format!("  {n} × {c}\n"));
            }
        }
        s.push_str(&format!(
            "resultado: {}\n",
            if self.ok { "VÁLIDA" } else { "INVÁLIDA" }
        ));
        s
    }
}

/// Valida a fase aberta na engine (a cena autoral atual): análise do jogo sobre o mundo vivo,
/// alcançabilidade pela navegação e, com `partidas > 0`, um teste automático curto com as
/// estratégias que jogam mais a imprudente (que vai aos perigos e mostra a derrota por mortes).
pub fn validar(
    handle: &EngineHandle,
    opcoes: &OpcoesValidacao,
) -> Result<RelatorioValidacao, ErroBuilder> {
    let (raiz, cena_rel, cena) = handle.with(|e| {
        (
            e.project().raiz.clone(),
            e.scene_path().to_string(),
            e.scene().clone(),
        )
    });
    let logica = handle.with(|e| e.analyze_game());
    let mut cfg = PlaytestConfig::new(&raiz);
    cfg.cena = Some(cena_rel.clone());
    cfg.cena_em_memoria = Some(cena);
    cfg.partidas = opcoes.partidas.max(1);
    cfg.tempo_max_s = opcoes.tempo_max_s;
    cfg.seed = opcoes.seed;
    cfg.threads = opcoes.threads;
    cfg.estrategias = vec![
        Estrategia::Direto,
        Estrategia::Curioso,
        Estrategia::Cauteloso,
        Estrategia::Aleatorio,
        Estrategia::Imprudente,
    ];
    cfg.salvar_replays = SalvarReplays::Nenhum;
    cfg.gerar_png = true;
    cfg.pasta_saida = Some(raiz.join(".evengia").join("construcao").join(format!(
                "validacao-{}",
                std::path::Path::new(&cena_rel)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("cena")
                    .trim_end_matches(".scene.ron")
            )));
    let (estatica, teste, pasta) = if opcoes.partidas == 0 {
        (
            playtest::analisar_cena(&cfg).map_err(|e| ErroBuilder::Validacao(e.to_string()))?,
            None,
            None,
        )
    } else {
        let rel = playtest::executar(&cfg).map_err(|e| ErroBuilder::Validacao(e.to_string()))?;
        let t = ResumoTesteCurto {
            partidas: rel.jogadas,
            vitorias: rel.vitorias,
            derrotas: rel.derrotas,
            tempo_esgotado: rel.tempo_esgotado,
            causas: rel.causas_derrota.clone(),
            tempo_mediano_vitoria_s: rel.tempo_vitoria.as_ref().map(|t| t.mediana),
            duracao_s: rel.duracao_s,
        };
        (
            rel.estatica.clone(),
            Some(t),
            Some(rel.arquivos.pasta.clone()),
        )
    };
    let vitoria_vista = teste.as_ref().is_some_and(|t| t.vitorias > 0);
    let derrota_vista = teste.as_ref().is_some_and(|t| t.derrotas > 0);
    let regras_ok = logica.ok();
    let ok = regras_ok
        && estatica.vitoria_alcancavel
        && estatica.derrota_alcancavel
        && (teste.is_none() || (vitoria_vista && derrota_vista));
    Ok(RelatorioValidacao {
        regras_ok,
        problemas: logica.problemas.iter().map(|p| p.to_string()).collect(),
        vitorias: estatica.vitorias.clone(),
        derrotas: estatica.derrotas.clone(),
        bloqueios: estatica.bloqueios.clone(),
        teste,
        vitoria_vista,
        derrota_vista,
        ok,
        pasta,
    })
}
