//! Relatório do teste: agrega as partidas (vitória/derrota, tempos, causas, objetivos, onde
//! trava, mapas de calor, rotas, partidas problemáticas), junta com a análise estática e dá o
//! veredito; grava `relatorio.json`, `relatorio.txt` e os PNGs.

use super::calor::{FundoNavegacao, MapaCalor, PontoQuente};
use super::estatico::{AnaliseEstatica, Bloqueio, OrigemBloqueio};
use super::mundo::Base;
use super::partida::{FimPartida, ResultadoPartida};
use super::{Estrategia, PlaytestConfig};
use serde::{Deserialize, Serialize};
use sim_core::Vec3;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Média, mediana e percentis de uma amostra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Estatistica {
    /// Amostras.
    pub n: usize,
    /// Média.
    pub media: f64,
    /// Mediana.
    pub mediana: f64,
    /// Percentil 90.
    pub p90: f64,
    /// Mínimo.
    pub min: f64,
    /// Máximo.
    pub max: f64,
}

impl Estatistica {
    /// Calcula (vazio = `None`).
    pub fn de(valores: &[f64]) -> Option<Self> {
        if valores.is_empty() {
            return None;
        }
        let mut v = valores.to_vec();
        v.sort_by(f64::total_cmp);
        let q = |p: f64| {
            let x = p * (v.len() - 1) as f64;
            let i = x.floor() as usize;
            let f = x - i as f64;
            if i + 1 < v.len() {
                v[i] * (1.0 - f) + v[i + 1] * f
            } else {
                v[i]
            }
        };
        Some(Self {
            n: v.len(),
            media: v.iter().sum::<f64>() / v.len() as f64,
            mediana: q(0.5),
            p90: q(0.9),
            min: v[0],
            max: v[v.len() - 1],
        })
    }
}

/// Resultado por estratégia.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResumoEstrategia {
    /// Estratégia.
    pub estrategia: Estrategia,
    /// Partidas.
    pub partidas: usize,
    /// Vitórias.
    pub vitorias: usize,
    /// Derrotas.
    pub derrotas: usize,
    /// Tempo esgotado.
    pub tempo_esgotado: usize,
    /// Tempo médio até vencer, s.
    pub tempo_medio_vitoria_s: Option<f64>,
    /// Mortes somadas.
    pub mortes: usize,
}

/// Objetivo nas partidas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResumoObjetivo {
    /// Id.
    pub id: String,
    /// Título.
    pub titulo: String,
    /// Opcional.
    pub opcional: bool,
    /// Partidas que o concluíram, %.
    pub concluido_pct: f64,
    /// Tempo até concluir (nas que concluíram), s.
    pub tempo_s: Option<Estatistica>,
}

/// Onde as partidas não vencidas travaram, agrupado pelo objetivo ativo no fim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Travamento {
    /// Objetivo obrigatório ativo no fim (`None` = nenhum: todos concluídos, faltou a vitória).
    pub objetivo: Option<String>,
    /// Partidas.
    pub partidas: usize,
    /// Posição média no fim.
    pub posicao_media: Vec3,
    /// Até 8 posições finais.
    pub posicoes: Vec<Vec3>,
}

/// Partida problemática (com o replay para abrir no editor).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartidaProblematica {
    /// Índice.
    pub indice: usize,
    /// Semente.
    pub seed: u64,
    /// Estratégia.
    pub estrategia: Estrategia,
    /// Como terminou.
    pub fim: String,
    /// Motivos.
    pub motivos: Vec<String>,
    /// Replay (relativo ao projeto quando está dentro dele; abre com
    /// `Engine::play_replay(caminho)`).
    pub replay: Option<PathBuf>,
}

/// Veredito do teste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Veredito {
    /// Alguma partida venceu.
    Vencivel,
    /// A análise estática prova que não dá para vencer (os bloqueios dizem onde e por quê).
    Impossivel,
    /// A análise estática não acha bloqueio, mas nenhuma partida venceu.
    NaoVencidaNasPartidas,
}

/// Arquivos gravados.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ArquivosRelatorio {
    /// Pasta de saída.
    pub pasta: PathBuf,
    /// `relatorio.json`.
    pub json: Option<PathBuf>,
    /// `relatorio.txt`.
    pub texto: Option<PathBuf>,
    /// Mapa de calor das mortes.
    pub png_mortes: Option<PathBuf>,
    /// Mapa de calor das posições paradas.
    pub png_paradas: Option<PathBuf>,
    /// Caminhos usados (densidade dos trajetos).
    pub png_caminhos: Option<PathBuf>,
    /// Pasta dos replays.
    pub replays: Option<PathBuf>,
}

/// Relatório do teste automático de uma fase.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelatorioPlaytest {
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// Cena testada.
    pub cena: String,
    /// Jogador.
    pub jogador: String,
    /// Semente do teste.
    pub seed: u64,
    /// Partidas pedidas.
    pub partidas: usize,
    /// Partidas jogadas até o fim (sem as canceladas).
    pub jogadas: usize,
    /// O teste foi cancelado no meio.
    pub cancelado: bool,
    /// Vitórias.
    pub vitorias: usize,
    /// Derrotas.
    pub derrotas: usize,
    /// Tempo esgotado.
    pub tempo_esgotado: usize,
    /// Erros.
    pub erros: usize,
    /// Venceu, % das jogadas.
    pub venceu_pct: f64,
    /// Perdeu, % das jogadas.
    pub perdeu_pct: f64,
    /// Tempo esgotado, % das jogadas.
    pub tempo_esgotado_pct: f64,
    /// Tempo até vencer, s.
    pub tempo_vitoria: Option<Estatistica>,
    /// Causas de derrota (motivo → partidas), da mais comum para a menos.
    pub causas_derrota: Vec<(String, usize)>,
    /// Por estratégia.
    pub por_estrategia: Vec<ResumoEstrategia>,
    /// Objetivos.
    pub objetivos: Vec<ResumoObjetivo>,
    /// Onde trava.
    pub travamentos: Vec<Travamento>,
    /// Mapa de calor das mortes.
    pub mapa_mortes: MapaCalor,
    /// Mapa de calor das posições paradas (segundos).
    pub mapa_paradas: MapaCalor,
    /// Caminhos usados (amostras de trajeto por célula).
    pub mapa_caminhos: MapaCalor,
    /// Lugares onde mais se morre.
    pub pontos_morte: Vec<PontoQuente>,
    /// Lugares onde mais se fica parado.
    pub pontos_parada: Vec<PontoQuente>,
    /// Rotas (sequência de interações, gatilhos e escolhas) → partidas.
    pub rotas: Vec<(String, usize)>,
    /// Partidas problemáticas.
    pub problematicas: Vec<PartidaProblematica>,
    /// Análise estática combinada (regras + navegação).
    pub estatica: AnaliseEstatica,
    /// Bloqueios (os da análise estática e, se ela não explicar, os vistos nas partidas).
    pub bloqueios: Vec<Bloqueio>,
    /// Veredito.
    pub veredito: Veredito,
    /// Tempo de parede do teste, s.
    pub duracao_s: f64,
    /// Passos simulados somados.
    pub passos_totais: u64,
    /// Custo médio de um passo do mundo (num fio), ms.
    pub ms_mundo_por_passo: f64,
    /// Custo médio das decisões do agente por passo simulado, ms.
    pub ms_agente_por_passo: f64,
    /// Arquivos gravados.
    pub arquivos: ArquivosRelatorio,
    /// Resultado de cada partida, em ordem.
    pub resultados: Vec<ResultadoPartida>,
}

fn pct(a: usize, b: usize) -> f64 {
    if b == 0 {
        0.0
    } else {
        a as f64 * 100.0 / b as f64
    }
}

/// Agrega as partidas.
pub(crate) fn montar(
    cfg: &PlaytestConfig,
    base: &Base,
    resultados: Vec<ResultadoPartida>,
    duracao_s: f64,
    pasta: &Path,
) -> RelatorioPlaytest {
    let jogadas: Vec<&ResultadoPartida> = resultados
        .iter()
        .filter(|r| r.fim != FimPartida::Cancelada)
        .collect();
    let n = jogadas.len();
    let conta = |f: fn(&FimPartida) -> bool| jogadas.iter().filter(|r| f(&r.fim)).count();
    let vitorias = conta(|f| matches!(f, FimPartida::Venceu { .. }));
    let derrotas = conta(|f| matches!(f, FimPartida::Perdeu { .. }));
    let tempo_esgotado = conta(|f| matches!(f, FimPartida::TempoEsgotado));
    let erros = conta(|f| matches!(f, FimPartida::Erro(_)));
    let tempos_vit: Vec<f64> = jogadas
        .iter()
        .filter(|r| matches!(r.fim, FimPartida::Venceu { .. }))
        .map(|r| r.tempo_s)
        .collect();
    let mut causas: BTreeMap<String, usize> = BTreeMap::new();
    for r in &jogadas {
        match &r.fim {
            FimPartida::Perdeu { id, motivo } => {
                *causas.entry(format!("{motivo} ({id})")).or_default() += 1;
            }
            FimPartida::TempoEsgotado => {
                *causas
                    .entry(format!(
                        "tempo do teste esgotado ({:.0} s) sem vencer",
                        cfg.tempo_max_s
                    ))
                    .or_default() += 1;
            }
            FimPartida::Erro(e) => *causas.entry(format!("erro: {e}")).or_default() += 1,
            _ => {}
        }
    }
    let mut causas_derrota: Vec<(String, usize)> = causas.into_iter().collect();
    causas_derrota.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut estrategias: Vec<Estrategia> = cfg.estrategias.clone();
    estrategias.dedup();
    let por_estrategia = estrategias
        .iter()
        .map(|e| {
            let rs: Vec<&&ResultadoPartida> =
                jogadas.iter().filter(|r| r.estrategia == *e).collect();
            let tv: Vec<f64> = rs
                .iter()
                .filter(|r| matches!(r.fim, FimPartida::Venceu { .. }))
                .map(|r| r.tempo_s)
                .collect();
            ResumoEstrategia {
                estrategia: *e,
                partidas: rs.len(),
                vitorias: tv.len(),
                derrotas: rs
                    .iter()
                    .filter(|r| matches!(r.fim, FimPartida::Perdeu { .. }))
                    .count(),
                tempo_esgotado: rs
                    .iter()
                    .filter(|r| matches!(r.fim, FimPartida::TempoEsgotado))
                    .count(),
                tempo_medio_vitoria_s: (!tv.is_empty())
                    .then(|| tv.iter().sum::<f64>() / tv.len() as f64),
                mortes: rs.iter().map(|r| r.mortes.len()).sum(),
            }
        })
        .collect();
    let objetivos = base
        .conhecimento
        .objetivos
        .iter()
        .map(|o| {
            let ts: Vec<f64> = jogadas
                .iter()
                .filter_map(|r| r.objetivos.iter().find(|(id, _)| *id == o.id).map(|x| x.1))
                .collect();
            ResumoObjetivo {
                id: o.id.clone(),
                titulo: o.titulo.clone(),
                opcional: o.opcional,
                concluido_pct: pct(ts.len(), n),
                tempo_s: Estatistica::de(&ts),
            }
        })
        .collect();
    let mut grupos: BTreeMap<Option<String>, Vec<Vec3>> = BTreeMap::new();
    for r in &jogadas {
        if matches!(r.fim, FimPartida::Venceu { .. } | FimPartida::Erro(_)) {
            continue;
        }
        grupos
            .entry(r.ultimo_objetivo.clone())
            .or_default()
            .push(r.posicao_final);
    }
    let mut travamentos: Vec<Travamento> = grupos
        .into_iter()
        .map(|(objetivo, ps)| Travamento {
            objetivo,
            partidas: ps.len(),
            posicao_media: ps.iter().copied().sum::<Vec3>() / ps.len().max(1) as f32,
            posicoes: ps.iter().copied().take(8).collect(),
        })
        .collect();
    travamentos.sort_by_key(|t| std::cmp::Reverse(t.partidas));
    let mut mapa_mortes = MapaCalor::new(base.area, base.dim, cfg.celula_calor);
    let mut mapa_paradas = mapa_mortes.clone();
    let mut mapa_caminhos = mapa_mortes.clone();
    let mut rotas: BTreeMap<String, usize> = BTreeMap::new();
    for r in &jogadas {
        for m in &r.mortes {
            mapa_mortes.somar(m.posicao, 1.0);
        }
        for (p, s) in &r.paradas {
            mapa_paradas.somar(*p, *s);
        }
        for p in &r.trajeto {
            mapa_caminhos.somar(*p, 0.5);
        }
        let mut rota = r.rota.clone();
        rota.dedup();
        let txt = if rota.is_empty() {
            "(nenhuma ação)".to_string()
        } else {
            rota.join(" → ")
        };
        let txt = format!("{txt} ⇒ {}", r.fim.nome());
        *rotas.entry(txt).or_default() += 1;
    }
    let mut rotas: Vec<(String, usize)> = rotas.into_iter().collect();
    rotas.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    // Vitórias muito mais lentas que a mediana também merecem um olhar.
    let mediana = Estatistica::de(&tempos_vit).map(|e| e.mediana);
    let problematicas: Vec<PartidaProblematica> = resultados
        .iter()
        .filter(|r| r.fim != FimPartida::Cancelada)
        .filter_map(|r| {
            let mut motivos = r.problemas.clone();
            if let (FimPartida::Venceu { .. }, Some(m)) = (&r.fim, mediana)
                && r.tempo_s > 2.0 * m
                && r.tempo_s > m + 5.0
            {
                motivos.push(format!(
                    "venceu devagar ({:.1} s; mediana {m:.1} s)",
                    r.tempo_s
                ));
            }
            (!motivos.is_empty()).then(|| PartidaProblematica {
                indice: r.indice,
                seed: r.seed,
                estrategia: r.estrategia,
                fim: r.fim.nome().to_string(),
                motivos,
                replay: r.replay.clone(),
            })
        })
        .collect();
    let estatica = base.analise.clone();
    let mut bloqueios = estatica.bloqueios.clone();
    let veredito = if vitorias > 0 {
        Veredito::Vencivel
    } else if !estatica.vitoria_alcancavel {
        Veredito::Impossivel
    } else {
        Veredito::NaoVencidaNasPartidas
    };
    if veredito == Veredito::NaoVencidaNasPartidas
        && let Some(t) = travamentos.first()
    {
        bloqueios.push(Bloqueio {
            objetivo: t.objetivo.clone().unwrap_or_else(|| "vitória".into()),
            origem: OrigemBloqueio::Partidas,
            motivo: format!(
                "nenhuma das {n} partidas venceu; {} travaram com este objetivo ativo",
                t.partidas
            ),
            onde: Some(t.posicao_media),
        });
    }
    let pontos_morte = mapa_mortes.pontos_quentes(5);
    let pontos_parada = mapa_paradas.pontos_quentes(5);
    RelatorioPlaytest {
        projeto: base.raiz.clone(),
        cena: base.cena_rel.clone(),
        jogador: base.jogador.clone(),
        seed: cfg.seed,
        partidas: cfg.partidas,
        jogadas: n,
        cancelado: resultados.iter().any(|r| r.fim == FimPartida::Cancelada)
            || resultados.len() < cfg.partidas,
        vitorias,
        derrotas,
        tempo_esgotado,
        erros,
        venceu_pct: pct(vitorias, n),
        perdeu_pct: pct(derrotas, n),
        tempo_esgotado_pct: pct(tempo_esgotado, n),
        tempo_vitoria: Estatistica::de(&tempos_vit),
        causas_derrota,
        por_estrategia,
        objetivos,
        travamentos,
        mapa_mortes,
        mapa_paradas,
        mapa_caminhos,
        pontos_morte,
        pontos_parada,
        rotas,
        problematicas,
        estatica,
        bloqueios,
        veredito,
        duracao_s,
        passos_totais: jogadas.iter().map(|r| r.passos).sum(),
        ms_mundo_por_passo: {
            let p: u64 = jogadas.iter().map(|r| r.passos).sum();
            jogadas.iter().map(|r| r.segundos_mundo).sum::<f64>() * 1000.0 / p.max(1) as f64
        },
        ms_agente_por_passo: {
            let p: u64 = jogadas.iter().map(|r| r.passos).sum();
            jogadas.iter().map(|r| r.segundos_agente).sum::<f64>() * 1000.0 / p.max(1) as f64
        },
        arquivos: ArquivosRelatorio {
            pasta: pasta.to_path_buf(),
            ..Default::default()
        },
        resultados,
    }
}

fn v3(p: Vec3) -> String {
    format!("({:.1}, {:.1}, {:.1})", p.x, p.y, p.z)
}

impl RelatorioPlaytest {
    /// Partidas por segundo de parede.
    pub fn partidas_por_s(&self) -> f64 {
        if self.duracao_s > 0.0 {
            self.jogadas as f64 / self.duracao_s
        } else {
            0.0
        }
    }

    /// Relatório em texto (português).
    pub fn texto(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(
            s,
            "Teste automático de '{}' (jogador '{}', semente {})",
            self.cena, self.jogador, self.seed
        );
        let _ = writeln!(
            s,
            "partidas: {} jogadas de {} pedidas{} em {:.1} s ({:.1} partidas/s, {} passos; {:.3} ms por passo do mundo + {:.3} ms do agente)",
            self.jogadas,
            self.partidas,
            if self.cancelado { " (cancelado)" } else { "" },
            self.duracao_s,
            self.partidas_por_s(),
            self.passos_totais,
            self.ms_mundo_por_passo,
            self.ms_agente_por_passo
        );
        let _ = writeln!(
            s,
            "veredito: {}",
            match self.veredito {
                Veredito::Vencivel => "VENCÍVEL",
                Veredito::Impossivel => "IMPOSSÍVEL (a análise estática aponta o bloqueio)",
                Veredito::NaoVencidaNasPartidas =>
                    "NÃO VENCIDA nas partidas (sem bloqueio estático: talvez difícil demais)",
            }
        );
        let _ = writeln!(
            s,
            "venceu {:.1}% ({}), perdeu {:.1}% ({}), tempo esgotado {:.1}% ({}), erros {}",
            self.venceu_pct,
            self.vitorias,
            self.perdeu_pct,
            self.derrotas,
            self.tempo_esgotado_pct,
            self.tempo_esgotado,
            self.erros
        );
        if let Some(t) = &self.tempo_vitoria {
            let _ = writeln!(
                s,
                "tempo até vencer: média {:.1} s, mediana {:.1} s, p90 {:.1} s (mín {:.1}, máx {:.1})",
                t.media, t.mediana, t.p90, t.min, t.max
            );
        }
        if !self.causas_derrota.is_empty() {
            let _ = writeln!(s, "causas de derrota:");
            for (c, n) in &self.causas_derrota {
                let _ = writeln!(s, "  {n:>4} × {c}");
            }
        }
        let _ = writeln!(s, "por estratégia:");
        for e in &self.por_estrategia {
            let _ = writeln!(
                s,
                "  {:<10} {:>4} partidas: {:>4} vitórias, {:>4} derrotas, {:>4} tempo esgotado, {:>4} mortes{}",
                e.estrategia.nome(),
                e.partidas,
                e.vitorias,
                e.derrotas,
                e.tempo_esgotado,
                e.mortes,
                e.tempo_medio_vitoria_s
                    .map(|t| format!(", vence em {t:.1} s"))
                    .unwrap_or_default()
            );
        }
        let _ = writeln!(s, "objetivos:");
        for o in &self.objetivos {
            let _ = writeln!(
                s,
                "  {:<24} {:>5.1}%{}{}",
                o.id,
                o.concluido_pct,
                if o.opcional { " (opcional)" } else { "" },
                o.tempo_s
                    .as_ref()
                    .map(|t| format!(", em {:.1} s (mediana)", t.mediana))
                    .unwrap_or_default()
            );
        }
        if !self.travamentos.is_empty() {
            let _ = writeln!(
                s,
                "onde trava (objetivo ativo no fim das partidas não vencidas):"
            );
            for t in &self.travamentos {
                let _ = writeln!(
                    s,
                    "  {:>4} × '{}' perto de {}",
                    t.partidas,
                    t.objetivo
                        .as_deref()
                        .unwrap_or("(todos concluídos; faltou a vitória)"),
                    v3(t.posicao_media)
                );
            }
        }
        if !self.pontos_morte.is_empty() {
            let _ = writeln!(s, "onde mais se morre:");
            for p in &self.pontos_morte {
                let _ = writeln!(s, "  {:>5.0} mortes em {}", p.valor, v3(p.posicao));
            }
        }
        if !self.pontos_parada.is_empty() {
            let _ = writeln!(s, "onde mais se fica parado:");
            for p in &self.pontos_parada {
                let _ = writeln!(s, "  {:>6.0} s em {}", p.valor, v3(p.posicao));
            }
        }
        let _ = writeln!(s, "caminhos usados (rotas mais comuns):");
        for (r, n) in self.rotas.iter().take(6) {
            let _ = writeln!(s, "  {n:>4} × {r}");
        }
        let e = &self.estatica;
        let _ = writeln!(
            s,
            "análise estática: regras {} | vitória alcançável {} {:?} | derrota alcançável {} {:?}",
            if e.logica_ok { "ok" } else { "COM ERROS" },
            if e.vitoria_alcancavel { "sim" } else { "NÃO" },
            e.vitorias,
            if e.derrota_alcancavel { "sim" } else { "NÃO" },
            e.derrotas
        );
        for p in &e.problemas {
            let _ = writeln!(s, "  {p}");
        }
        for a in e.alvos.iter().filter(|a| !a.alcancavel) {
            let _ = writeln!(
                s,
                "  inalcançável: {} em {}: {}",
                a.descricao,
                v3(a.posicao),
                a.motivo.as_deref().unwrap_or("")
            );
        }
        if !self.bloqueios.is_empty() {
            let _ = writeln!(s, "bloqueios:");
            for b in &self.bloqueios {
                let _ = writeln!(
                    s,
                    "  [{}] '{}': {}{}",
                    b.origem.nome(),
                    b.objetivo,
                    b.motivo,
                    b.onde
                        .map(|p| format!(" — onde: {}", v3(p)))
                        .unwrap_or_default()
                );
            }
        }
        let _ = writeln!(s, "partidas problemáticas: {}", self.problematicas.len());
        for p in self.problematicas.iter().take(12) {
            let _ = writeln!(
                s,
                "  #{:03} {:<10} {:<14} {}{}",
                p.indice,
                p.estrategia.nome(),
                p.fim,
                p.motivos.join("; "),
                p.replay
                    .as_ref()
                    .map(|r| format!(" — replay {}", r.display()))
                    .unwrap_or_default()
            );
        }
        if self.problematicas.len() > 12 {
            let _ = writeln!(s, "  ... e mais {}", self.problematicas.len() - 12);
        }
        let a = &self.arquivos;
        for (nome, p) in [
            ("relatório JSON", &a.json),
            ("mapa de mortes", &a.png_mortes),
            ("mapa de paradas", &a.png_paradas),
            ("mapa de caminhos", &a.png_caminhos),
        ] {
            if let Some(p) = p {
                let _ = writeln!(s, "{nome}: {}", p.display());
            }
        }
        s
    }

    /// Grava `relatorio.json`, `relatorio.txt` e (se pedido) os PNGs na pasta do relatório.
    pub(crate) fn salvar(
        &mut self,
        base: &Base,
        gerar_png: bool,
    ) -> Result<(), super::ErroPlaytest> {
        let pasta = self.arquivos.pasta.clone();
        std::fs::create_dir_all(&pasta)
            .map_err(|e| super::ErroPlaytest::Io(format!("{}: {e}", pasta.display())))?;
        if gerar_png {
            let altura = base.inicio.y;
            let fundo =
                FundoNavegacao::amostrar(&self.mapa_mortes, &base.nav, &base.perfil, altura);
            let mut marcas: Vec<(Vec3, [u8; 3])> = vec![(base.inicio, [80, 220, 255])];
            for a in &base.analise.alvos {
                marcas.push((
                    a.posicao,
                    if a.alcancavel {
                        [120, 255, 120]
                    } else {
                        [255, 60, 200]
                    },
                ));
            }
            // A mesma janela nos três mapas: a área por onde as partidas andaram, com folga.
            let pontos: Vec<Vec3> = marcas.iter().map(|(p, _)| *p).collect();
            let janela = self.mapa_caminhos.janela_ativa(&pontos, 6);
            for (nome, mapa, campo) in [
                ("calor_mortes.png", &self.mapa_mortes, 0),
                ("calor_paradas.png", &self.mapa_paradas, 1),
                ("caminhos.png", &self.mapa_caminhos, 2),
            ] {
                let arq = pasta.join(nome);
                mapa.salvar_png(&arq, Some(&fundo), &marcas, Some(janela))
                    .map_err(super::ErroPlaytest::Io)?;
                match campo {
                    0 => self.arquivos.png_mortes = Some(arq),
                    1 => self.arquivos.png_paradas = Some(arq),
                    _ => self.arquivos.png_caminhos = Some(arq),
                }
            }
        }
        let json = pasta.join("relatorio.json");
        let txt = pasta.join("relatorio.txt");
        self.arquivos.json = Some(json.clone());
        self.arquivos.texto = Some(txt.clone());
        let corpo = serde_json::to_string_pretty(self)
            .map_err(|e| super::ErroPlaytest::Io(format!("relatório JSON: {e}")))?;
        std::fs::write(&json, corpo)
            .map_err(|e| super::ErroPlaytest::Io(format!("{}: {e}", json.display())))?;
        std::fs::write(&txt, self.texto())
            .map_err(|e| super::ErroPlaytest::Io(format!("{}: {e}", txt.display())))?;
        Ok(())
    }
}
