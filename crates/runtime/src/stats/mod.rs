//! Painel de desempenho, o mesmo no jogo e no Studio. Nível 1: quadros por segundo e o 1% e o 0,1% mais
//! lentos. Nível 2: processador, placa e memória. Nível 3: gráfico, tempo por parte e quem limita.
//!
//! Desligado, não guarda nem lê nada. As contas são as de [`api::medidas`].

pub mod sistema;

use std::collections::VecDeque;
use std::sync::Arc;

use api::medidas::{JanelaMovel, PARTES_DO_PASSO, ResumoQuadros, partes_do_passo};
use egui::{Align2, Color32, FontId, LayerId, Order, Pos2, Rect, Stroke, Vec2};
use parking_lot::Mutex;
use sistema::{Leitor, Placa, Sistema};

/// Janela das médias, s: a 60 quadros por segundo, cabe o mínimo do 0,1%.
const JANELA_S: f64 = 30.0;
/// Um quadro destes é um engasgo, ms, se também passar do dobro da média.
const ENGASGO_MS: f64 = 50.0;
/// Quanto o gráfico mostra, s.
const GRAFICO_S: f64 = 4.0;
/// Intervalo entre trocas do texto, s: mais rápido, ninguém lê, e o texto novo custa.
const TEXTO_S: f64 = 0.25;
/// Quadro de 60 por segundo, ms.
const ALVO_MS: f64 = 1000.0 / 60.0;

const CLARO: Color32 = Color32::from_rgb(236, 236, 230);
const FRACO: Color32 = Color32::from_rgb(160, 170, 176);
const BOM: Color32 = Color32::from_rgb(140, 220, 140);
const MEDIO: Color32 = Color32::from_rgb(240, 200, 90);
const RUIM: Color32 = Color32::from_rgb(245, 120, 100);

/// Canto do painel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Canto {
    /// No alto, à esquerda.
    #[default]
    AltoEsquerda,
    /// No alto, à direita.
    AltoDireita,
    /// Embaixo, à esquerda.
    BaixoEsquerda,
    /// Embaixo, à direita.
    BaixoDireita,
}

impl Canto {
    /// Todos, na ordem do menu.
    pub const TODOS: [Canto; 4] = [
        Canto::AltoEsquerda,
        Canto::AltoDireita,
        Canto::BaixoEsquerda,
        Canto::BaixoDireita,
    ];

    /// Nome no menu e nas opções.
    pub fn nome(self) -> &'static str {
        match self {
            Canto::AltoEsquerda => "Alto, à esquerda",
            Canto::AltoDireita => "Alto, à direita",
            Canto::BaixoEsquerda => "Embaixo, à esquerda",
            Canto::BaixoDireita => "Embaixo, à direita",
        }
    }

    /// Pelo nome.
    pub fn por_nome(n: &str) -> Option<Self> {
        Self::TODOS.into_iter().find(|c| c.nome() == n)
    }

    fn em_cima(self) -> bool {
        matches!(self, Canto::AltoEsquerda | Canto::AltoDireita)
    }

    fn ancora(self) -> Align2 {
        match self {
            Canto::AltoEsquerda => Align2::LEFT_TOP,
            Canto::AltoDireita => Align2::RIGHT_TOP,
            Canto::BaixoEsquerda => Align2::LEFT_BOTTOM,
            Canto::BaixoDireita => Align2::RIGHT_BOTTOM,
        }
    }
}

/// Um quadro medido.
#[derive(Clone, Copy, Debug, Default)]
pub struct Quadro<'a> {
    /// Relógio, s.
    pub t: f64,
    /// Tempo desde o anterior, ms.
    pub dt_ms: f64,
    /// Trabalho do processador no quadro, sem esperar a tela, ms.
    pub cpu_ms: Option<f64>,
    /// Trabalho da placa, pelos carimbos dela, ms.
    pub gpu_ms: Option<f64>,
    /// Partes do quadro: nome, processador e placa, ms.
    pub etapas: &'a [(&'static str, f64, Option<f64>)],
}

/// O que o painel mostra e que muda devagar. Pedido só quando o texto vai ser refeito.
#[derive(Clone, Debug, Default)]
pub struct Situacao {
    /// Passos da simulação por segundo.
    pub passos_por_s: f64,
    /// Passo, ms.
    pub dt_ms: f64,
    /// Custo do passo, mediana e 99%, ms.
    pub passo_p50_ms: f64,
    /// 99% ficam abaixo, ms.
    pub passo_p99_ms: f64,
    /// Fração do tempo real que os passos ocupam.
    pub carga: f64,
    /// Da chegada de uma entrada na fila até o fim do passo que a usou, ms.
    pub fila_e_passo_ms: Option<f64>,
    /// Quanto a tela mostra atrás do último passo pronto, ms.
    pub atras_ms: Option<f64>,
    /// Paradas da simulação, da mais nova à mais velha.
    pub paradas: Vec<ParadaVista>,
    /// Scripts que pesam no passo: nome e pior tick, µs ([`api::ScriptStatus::pesados`]).
    pub scripts_pesados: Vec<(String, u32)>,
    /// Intervalo do monitor, com sincronia vertical, ms.
    pub monitor_ms: Option<f64>,
    /// Linhas de depuração (malhas, interpolação, áudio), na parte recolhida.
    pub depuracao: Vec<String>,
}

/// Uma parada da simulação.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParadaVista {
    /// Há quanto tempo, s.
    pub ha_s: f64,
    /// Atraso, ms.
    pub atraso_ms: f64,
    /// Esperando a trava da engine, ms.
    pub trava_ms: f64,
    /// Causa.
    pub causa: String,
}

/// Paradas do último minuto, para [`Situacao::paradas`]. O diário da engine marca o passo, e a hora sai
/// do ritmo atual.
pub fn paradas_recentes(h: &api::EngineHandle, passo: u64, passos_por_s: f64) -> Vec<ParadaVista> {
    use api::vigia::Causa;
    h.paradas()
        .iter()
        .rev()
        .map(|p| ParadaVista {
            ha_s: passo.saturating_sub(p.passo) as f64 / passos_por_s.max(1.0),
            atraso_ms: p.atraso_ms,
            trava_ms: p.trava_ms,
            causa: match &p.causa {
                Causa::Trava(q) => format!("trava com {q}"),
                Causa::Tarefa => "tarefa de fundo".into(),
                Causa::Sono => "faltou processador".into(),
                Causa::Passo => "passo caro".into(),
                Causa::PassoSemProcessador => "passo parado (processador, placa ou disco)".into(),
            },
        })
        .take_while(|p| p.ha_s <= 60.0)
        .collect()
}

/// Tempo de uma entrada até aparecer, por etapa, ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Latencia {
    /// Do aperto à leitura: em média, meio quadro.
    pub tecla: f64,
    /// Na fila, esperando o passo.
    pub fila: f64,
    /// O passo, com a publicação.
    pub passo: f64,
    /// A tela mostra os passos com atraso, para o movimento sair uniforme.
    pub atras: f64,
    /// Montar e desenhar o quadro.
    pub desenho: f64,
    /// Esperar a tela.
    pub tela: f64,
}

impl Latencia {
    fn de(dt_ms: f64, cpu_ms: f64, gpu_ms: f64, s: &Situacao) -> Option<Self> {
        let (fila_e_passo, atras) = (s.fila_e_passo_ms?, s.atras_ms?);
        Some(Self {
            tecla: dt_ms / 2.0,
            fila: (fila_e_passo - s.passo_p50_ms).max(0.0),
            passo: s.passo_p50_ms.min(fila_e_passo),
            atras,
            desenho: cpu_ms + gpu_ms,
            tela: (dt_ms - cpu_ms.max(gpu_ms)).max(0.0),
        })
    }

    /// Soma.
    pub fn total(&self) -> f64 {
        self.tecla + self.fila + self.passo + self.atras + self.desenho + self.tela
    }
}

/// Quem segura a taxa de quadros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limite {
    /// A sincronia vertical: há folga.
    Vsync,
    /// O processador, montando o quadro.
    Cpu,
    /// A placa.
    Gpu,
    /// A simulação não acompanha o tempo real.
    Fisica,
}

impl Limite {
    /// Quem limita, com as médias da janela.
    pub fn de(dt_ms: f64, cpu_ms: f64, gpu_ms: Option<f64>, s: &Situacao) -> Option<Self> {
        if dt_ms <= 0.0 {
            return None;
        }
        if s.carga >= 0.98 {
            return Some(Limite::Fisica);
        }
        let gpu = gpu_ms.unwrap_or(0.0);
        // com folga dos dois lados e o ritmo do monitor, quem segura é ele
        if let Some(m) = s.monitor_ms
            && dt_ms < 1.25 * m
            && cpu_ms.max(gpu) < 0.9 * m
        {
            return Some(Limite::Vsync);
        }
        if gpu >= cpu_ms && gpu > 0.6 * dt_ms {
            Some(Limite::Gpu)
        } else if cpu_ms > 0.6 * dt_ms {
            Some(Limite::Cpu)
        } else {
            None
        }
    }

    fn texto(self) -> &'static str {
        match self {
            Limite::Vsync => "limitado pela sincronia vertical: há folga",
            Limite::Cpu => "limitado pelo processador, montando o quadro",
            Limite::Gpu => "limitado pela placa de vídeo",
            Limite::Fisica => "limitado pela física: a simulação não acompanha o tempo real",
        }
    }
}

/// Média das partes do passo, lida de tempos em tempos.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Passo {
    partes: [f64; PARTES_DO_PASSO.len()],
    /// Custo do passo inteiro, com a publicação, ms.
    total_ms: f64,
}

/// Uma linha do painel: trechos de texto e cor.
type Linha = Vec<(String, Color32)>;

/// Painel de desempenho.
#[derive(Debug, Default)]
pub struct Painel {
    nivel: u8,
    /// Último nível ligado, para o F3.
    ultimo: u8,
    /// Onde fica.
    pub canto: Canto,
    /// Mostra a parte de depuração.
    pub depuracao: bool,
    leitor: Option<Leitor>,
    quadros: Option<Janelas>,
    passo: Arc<Mutex<Option<Passo>>>,
    linhas: Vec<Linha>,
    texto_em: f64,
}

#[derive(Debug)]
struct Janelas {
    dt: JanelaMovel,
    cpu: JanelaMovel,
    gpu: JanelaMovel,
    etapas: Vec<(&'static str, JanelaMovel, JanelaMovel)>,
    engasgos: VecDeque<(f64, f64, &'static str)>,
}

impl Janelas {
    fn novas() -> Self {
        Self {
            dt: JanelaMovel::nova(JANELA_S),
            cpu: JanelaMovel::nova(JANELA_S),
            gpu: JanelaMovel::nova(JANELA_S),
            etapas: Vec::new(),
            engasgos: VecDeque::new(),
        }
    }
}

fn ms(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v:.1} ms").replace('.', ","))
}

fn pct(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v:.0}%"))
}

fn gib(v: Option<u64>) -> String {
    v.map_or_else(
        || "—".into(),
        |v| format!("{:.1} GB", v as f64 / f64::from(1 << 30)).replace('.', ","),
    )
}

fn quadros(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v:.0}"))
}

fn cor_do_quadro(ms: f64) -> Color32 {
    if ms <= ALVO_MS * 1.02 {
        BOM
    } else if ms <= 2.0 * ALVO_MS {
        MEDIO
    } else {
        RUIM
    }
}

impl Painel {
    /// Nível ligado; 0 = desligado.
    pub fn nivel(&self) -> u8 {
        self.nivel
    }

    /// Troca o nível (0 a 3).
    pub fn definir(&mut self, nivel: u8) {
        let nivel = nivel.min(3);
        if nivel > 0 {
            self.ultimo = nivel;
        }
        if (self.nivel == 0) != (nivel == 0) {
            self.quadros = (nivel > 0).then(Janelas::novas);
            self.linhas.clear();
        }
        self.nivel = nivel;
        self.texto_em = f64::NEG_INFINITY;
        if nivel < 2 {
            self.leitor = None;
        }
        if nivel < 3 {
            *self.passo.lock() = None;
        }
    }

    /// 1 → 2 → 3 → desligado.
    pub fn alternar_nivel(&mut self) {
        self.definir((self.nivel + 1) % 4);
    }

    /// Liga no último nível usado, ou desliga.
    pub fn ligar_ou_desligar(&mut self) {
        let n = if self.nivel > 0 {
            0
        } else {
            self.ultimo.max(1)
        };
        self.definir(n);
    }

    /// Começa a thread de leitura quando o nível pede. `h` = de onde vem o tempo das partes do passo.
    pub fn ler_sistema(&mut self, placa: Placa, h: &api::EngineHandle) {
        if self.nivel < 2 || self.leitor.is_some() {
            return;
        }
        let (h, passo) = (h.clone(), self.passo.clone());
        let r = Leitor::novo(placa, move || {
            let lido = h.with_mut(|e| {
                let lido = e.world().profile().filter(|p| p.passos > 0).map(|p| Passo {
                    partes: partes_do_passo(&p.means()),
                    total_ms: 0.0,
                });
                // zera, e liga de novo no mundo refeito por uma troca de cena
                e.medir_fases(true);
                lido.map(|p| Passo {
                    total_ms: e.metrics().passo_ms_medio,
                    ..p
                })
            });
            if lido.is_some() {
                *passo.lock() = lido;
            }
        });
        match r {
            Ok(l) => self.leitor = Some(l),
            Err(e) => tracing::warn!("painel de desempenho: {e}"),
        }
    }

    /// Conta um quadro.
    pub fn quadro(&mut self, q: &Quadro<'_>) {
        let Some(j) = &mut self.quadros else { return };
        let media = j.dt.media();
        j.dt.por(q.t, q.dt_ms);
        if let Some(c) = q.cpu_ms {
            j.cpu.por(q.t, c);
        }
        if let Some(g) = q.gpu_ms {
            j.gpu.por(q.t, g);
        }
        if q.dt_ms > ENGASGO_MS && media.is_some_and(|m| q.dt_ms > 2.0 * m) {
            // o processador e a placa deste quadro são os do anterior, que é quem ocupou o intervalo
            let causa = if q.cpu_ms > Some(0.6 * q.dt_ms) {
                "montagem do quadro"
            } else if q.gpu_ms > Some(0.6 * q.dt_ms) {
                "placa"
            } else {
                "tela ou sistema"
            };
            j.engasgos.push_back((q.t, q.dt_ms, causa));
        }
        while j.engasgos.front().is_some_and(|e| q.t - e.0 > 60.0) {
            j.engasgos.pop_front();
        }
        if self.nivel == 3 {
            for (nome, cpu, gpu) in q.etapas {
                let i = match j.etapas.iter().position(|e| e.0 == *nome) {
                    Some(i) => i,
                    None => {
                        let nova = || JanelaMovel::nova(2.0);
                        j.etapas.push((nome, nova(), nova()));
                        j.etapas.len() - 1
                    }
                };
                j.etapas[i].1.por(q.t, *cpu);
                if let Some(g) = gpu {
                    j.etapas[i].2.por(q.t, *g);
                }
            }
        }
    }

    fn refazer(&mut self, t: f64, s: &Situacao) {
        let Some(j) = &self.quadros else { return };
        let dt = ResumoQuadros::de(&j.dt.valores());
        let mut l: Vec<Linha> = Vec::new();
        let recente: Vec<f64> =
            j.dt.iter()
                .filter(|(x, _)| t - x < 1.0)
                .map(|x| x.1)
                .collect();
        let agora = ResumoQuadros::de(&recente);
        l.push(vec![
            (
                format!("{:.0} FPS", agora.fps),
                cor_do_quadro(agora.media_ms),
            ),
            (
                format!(
                    "   1% low {}   0,1% low {}",
                    quadros(dt.low_1()),
                    quadros(dt.low_01())
                ),
                CLARO,
            ),
        ]);
        let cpu = ResumoQuadros::de(&j.cpu.valores());
        let gpu = ResumoQuadros::de(&j.gpu.valores());
        let gpu_media = (gpu.quadros > 0).then_some(gpu.media_ms);
        if self.nivel >= 2 {
            let x = self
                .leitor
                .as_ref()
                .map_or_else(Sistema::default, Leitor::ultima);
            let campo =
                |nome: &str, valor: String| vec![(format!("{nome:<10}"), FRACO), (valor, CLARO)];
            l.push(campo(
                "CPU",
                format!(
                    "{} jogo · {} máquina · {} · 1% pior {}",
                    pct(x.cpu_jogo),
                    pct(x.cpu_total),
                    ms((cpu.quadros > 0).then_some(cpu.media_ms)),
                    ms(cpu.piores_1_ms)
                ),
            ));
            l.push(campo(
                "GPU",
                format!(
                    "{} jogo · {} máquina · {} · 1% pior {}",
                    pct(x.gpu_jogo),
                    pct(x.gpu_total),
                    ms(gpu_media),
                    ms(gpu.piores_1_ms)
                ),
            ));
            l.push(campo(
                "RAM",
                format!(
                    "{} jogo · {} de {}",
                    gib(x.ram_jogo),
                    gib(x.ram_usada),
                    gib(x.ram_total)
                ),
            ));
            let mut v = campo(
                "VRAM",
                format!("{} jogo de {}", gib(x.vram_jogo), gib(x.vram_total)),
            );
            v.push((
                format!(" · {} na RAM", gib(x.vram_na_ram)),
                if x.vram_na_ram > Some(1 << 30) {
                    MEDIO
                } else {
                    CLARO
                },
            ));
            l.push(v);
            l.push(campo(
                "Swap",
                format!("— jogo · {} de {}", gib(x.swap_usado), gib(x.swap_total)),
            ));
        }
        if self.nivel == 3 {
            let limite = Limite::de(dt.media_ms, cpu.media_ms, gpu_media, s);
            let texto = limite.map_or("sem um limite claro", Limite::texto);
            let cor = if limite == Some(Limite::Vsync) {
                BOM
            } else {
                MEDIO
            };
            l.insert(1, vec![(texto.into(), cor)]);
            self.detalhes(&mut l, t, s, &dt, cpu.media_ms, gpu_media);
        }
        self.linhas = l;
    }

    fn detalhes(
        &self,
        l: &mut Vec<Linha>,
        t: f64,
        s: &Situacao,
        dt: &ResumoQuadros,
        cpu_ms: f64,
        gpu_ms: Option<f64>,
    ) {
        let Some(j) = &self.quadros else { return };
        let passo = *self.passo.lock();
        l.push(vec![
            ("Física    ".into(), FRACO),
            (
                format!(
                    "{:.0} passos/s de {:.1} ms · custo {:.1} ms, 99% até {:.1} · ocupa {:.0}%",
                    s.passos_por_s,
                    s.dt_ms,
                    s.passo_p50_ms,
                    s.passo_p99_ms,
                    100.0 * s.carga
                )
                .replace('.', ","),
                CLARO,
            ),
        ]);
        let mut partes: Vec<(&str, Option<f64>)> = PARTES_DO_PASSO
            .iter()
            .enumerate()
            .map(|(i, n)| (*n, passo.map(|p| p.partes[i])))
            .collect();
        partes.push((
            "publicação do quadro",
            // as duas médias são de janelas diferentes: sem sobra, não há o que dizer
            passo
                .map(|p| p.total_ms - p.partes.iter().sum::<f64>())
                .filter(|v| *v > 0.0),
        ));
        l.extend(em_colunas(&partes));
        l.push(vec![("Desenho".into(), FRACO)]);
        let mut etapas: Vec<(&str, Option<f64>)> = Vec::new();
        for (nome, c, g) in &j.etapas {
            if let Some(v) = c.media().filter(|v| *v > 0.0) {
                etapas.push((nome_da_etapa(nome, false), Some(v)));
            }
            if let Some(v) = g.media() {
                etapas.push((nome_da_etapa(nome, true), Some(v)));
            }
        }
        l.extend(em_colunas(&etapas));
        let numero = |v: f64| format!("{v:.1}").replace('.', ",");
        l.push(vec![(
            match Latencia::de(dt.media_ms, cpu_ms, gpu_ms.unwrap_or(0.0), s) {
                Some(x) => format!(
                    "Entrada até a tela ~{} ms: tecla {} · fila {} · passo {} · atraso da tela {} · desenho {} · espera {}",
                    numero(x.total()),
                    numero(x.tecla),
                    numero(x.fila),
                    numero(x.passo),
                    numero(x.atras),
                    numero(x.desenho),
                    numero(x.tela)
                ),
                None => "Entrada até a tela —".into(),
            },
            CLARO,
        )]);
        let mut e = vec![("Engasgos  ".into(), FRACO)];
        if j.engasgos.is_empty() {
            e.push(("nenhum no último minuto".into(), CLARO));
        } else {
            let lista: Vec<String> = j
                .engasgos
                .iter()
                .rev()
                .take(3)
                .map(|(x, d, c)| format!("{d:.0} ms há {:.0} s ({c})", t - x))
                .collect();
            let texto = format!(
                "{} no último minuto: {}",
                j.engasgos.len(),
                lista.join(", ")
            );
            e.push((texto, MEDIO));
        }
        l.push(e);
        let mut e = vec![("Paradas   ".into(), FRACO)];
        if s.paradas.is_empty() {
            e.push(("nenhuma da física no último minuto".into(), CLARO));
        } else {
            let lista: Vec<String> = s
                .paradas
                .iter()
                .take(2)
                .map(|p| format!("{:.0} ms há {:.0} s ({})", p.atraso_ms, p.ha_s, p.causa))
                .collect();
            let trava: f64 = s.paradas.iter().map(|p| p.trava_ms).sum();
            let texto = format!(
                "{} da física no último minuto, {trava:.0} ms por trava: {}",
                s.paradas.len(),
                lista.join(", ")
            );
            e.push((texto, MEDIO));
        }
        l.push(e);
        if !s.scripts_pesados.is_empty() {
            let lista: Vec<String> = s
                .scripts_pesados
                .iter()
                .map(|(nome, us)| format!("{nome} {:.1} ms", f64::from(*us) / 1000.0))
                .collect();
            l.push(vec![
                ("Scripts pesados   ".into(), FRACO),
                (lista.join(", "), MEDIO),
            ]);
        }
        if self.depuracao {
            l.extend(s.depuracao.iter().map(|d| vec![(d.clone(), FRACO)]));
        } else {
            l.push(vec![(
                "Depuração recolhida (F4 com o painel aberto)".into(),
                FRACO,
            )]);
        }
    }

    /// Desenha dentro de `tela`. `situacao` só é chamada quando o texto vai ser refeito; `ocupado` = o HUD do jogo.
    pub fn desenhar(
        &mut self,
        ctx: &egui::Context,
        tela: Rect,
        t: f64,
        ocupado: impl FnOnce() -> Vec<Rect>,
        situacao: impl FnOnce() -> Situacao,
    ) {
        if self.nivel == 0 {
            return;
        }
        if t - self.texto_em >= TEXTO_S {
            self.texto_em = t;
            let s = if self.nivel == 3 {
                situacao()
            } else {
                Situacao::default()
            };
            self.refazer(t, &s);
        }
        // legível em 720p e proporcional daí para cima
        let letra = (tela.height() / 1080.0 * 17.0).max(12.0);
        let p = ctx.layer_painter(LayerId::new(
            Order::Tooltip,
            egui::Id::unique("evengia_stats"),
        ));
        let fonte = FontId::monospace(letra);
        let folga = letra * 0.6;
        let textos: Vec<_> = self
            .linhas
            .iter()
            .map(|l| {
                let mut j = egui::text::LayoutJob::default();
                for (texto, cor) in l {
                    j.append(texto, 0.0, egui::TextFormat::simple(fonte.clone(), *cor));
                }
                p.layout_job(j)
            })
            .collect();
        let altura_grafico = if self.nivel == 3 { letra * 4.5 } else { 0.0 };
        let largura = textos
            .iter()
            .map(|g| g.size().x)
            .fold(letra * 14.0, f32::max);
        let altura: f32 = textos.iter().map(|g| g.size().y).sum::<f32>() + altura_grafico;
        let fora = Vec2::splat(folga);
        let caixa = self.canto.ancora().align_size_within_rect(
            Vec2::new(largura, altura) + 2.0 * fora,
            tela.shrink(letra * 0.7),
        );
        let caixa = crate::lugar::sem_cobrir(
            caixa,
            &ocupado(),
            self.canto.em_cima(),
            letra * 0.5,
            tela.height() * 0.35,
        );
        p.rect_filled(
            caixa,
            letra * 0.4,
            Color32::from_rgba_unmultiplied(8, 12, 16, 205),
        );
        let mut y = caixa.min.y + folga;
        for (i, g) in textos.into_iter().enumerate() {
            let h = g.size().y;
            p.galley(Pos2::new(caixa.min.x + folga, y), g, CLARO);
            y += h;
            if i == 0 && self.nivel == 3 {
                let r = Rect::from_min_size(
                    Pos2::new(caixa.min.x + folga, y + letra * 0.3),
                    Vec2::new(largura, altura_grafico - letra * 0.6),
                );
                self.grafico(&p, r, t);
                y += altura_grafico;
            }
        }
    }

    fn grafico(&self, p: &egui::Painter, r: Rect, t: f64) {
        let Some(j) = &self.quadros else { return };
        p.rect_filled(r, 2.0, Color32::from_black_alpha(120));
        // o alto é três quadros de 60 por segundo: o que passa disso encosta nele
        let alto = 3.0 * ALVO_MS;
        let y = |v: f64| r.max.y - (v / alto).min(1.0) as f32 * r.height();
        let linha: Vec<Pos2> =
            j.dt.iter()
                .rev()
                .take_while(|(x, _)| t - x <= GRAFICO_S)
                .map(|(x, v)| Pos2::new(r.max.x - ((t - x) / GRAFICO_S) as f32 * r.width(), y(v)))
                .collect();
        p.hline(
            r.x_range(),
            y(ALVO_MS),
            Stroke::new(1.0, BOM.gamma_multiply(0.7)),
        );
        p.add(egui::Shape::line(linha, Stroke::new(1.3, CLARO)));
        p.text(
            Pos2::new(r.min.x + 3.0, y(ALVO_MS)),
            Align2::LEFT_BOTTOM,
            "16,7 ms",
            FontId::monospace(9.0),
            BOM,
        );
    }
}

/// Nome da etapa do quadro no painel: as da placa dizem que são dela.
fn nome_da_etapa(nome: &'static str, placa: bool) -> &'static str {
    match (nome, placa) {
        ("leitura", _) => "extração",
        ("camera", _) => "câmera (na extração)",
        ("desenho", false) => "envio do desenho",
        ("desenho", true) => "GPU total",
        ("sombras", _) => "GPU sombras",
        ("opaca", _) => "GPU opaca",
        ("transparente", _) => "GPU transparente",
        ("camadas", _) => "GPU camadas",
        ("bloom", _) => "GPU bloom",
        ("composicao", _) => "GPU composição",
        (n, _) => n,
    }
}

/// Nome e valor, dois por linha.
fn em_colunas(v: &[(&str, Option<f64>)]) -> Vec<Linha> {
    v.chunks(2)
        .map(|par| {
            par.iter()
                .map(|(n, x)| {
                    let valor =
                        x.map_or_else(|| "—".into(), |x| format!("{x:.2}").replace('.', ","));
                    (format!("  {n:<24}{valor:>6}  "), CLARO)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn atalhos_dos_niveis() {
        let mut p = Painel::default();
        let mut vistos = Vec::new();
        for _ in 0..4 {
            p.alternar_nivel();
            vistos.push(p.nivel());
        }
        assert_eq!(vistos, [1, 2, 3, 0]);
        // o F3 volta ao último
        p.ligar_ou_desligar();
        assert_eq!(p.nivel(), 3);
        p.definir(2);
        p.ligar_ou_desligar();
        p.ligar_ou_desligar();
        assert_eq!(p.nivel(), 2);
        let mut novo = Painel::default();
        novo.ligar_ou_desligar();
        assert_eq!(novo.nivel(), 1);
    }

    #[test]
    fn desligado_nao_guarda_nada() {
        let mut p = Painel::default();
        p.quadro(&Quadro {
            dt_ms: 16.0,
            ..Quadro::default()
        });
        assert!(p.quadros.is_none() && p.linhas.is_empty());
        p.definir(1);
        p.quadro(&Quadro {
            dt_ms: 16.0,
            ..Quadro::default()
        });
        assert!(p.quadros.is_some());
        p.definir(0);
        assert!(p.quadros.is_none() && p.leitor.is_none());
    }

    #[test]
    fn quem_limita() {
        let s = Situacao {
            monitor_ms: Some(16.7),
            carga: 0.3,
            ..Situacao::default()
        };
        let livre = Situacao {
            monitor_ms: None,
            ..s.clone()
        };
        assert_eq!(Limite::de(16.7, 4.0, Some(6.0), &s), Some(Limite::Vsync));
        assert_eq!(Limite::de(20.0, 4.0, Some(18.0), &livre), Some(Limite::Gpu));
        assert_eq!(Limite::de(33.0, 30.0, Some(18.0), &s), Some(Limite::Cpu));
        let presa = Situacao { carga: 1.0, ..s };
        assert_eq!(
            Limite::de(16.7, 4.0, Some(6.0), &presa),
            Some(Limite::Fisica)
        );
        assert_eq!(Limite::de(30.0, 4.0, None, &livre), None);
    }

    #[test]
    fn latencia_soma_as_etapas() {
        let s = Situacao {
            fila_e_passo_ms: Some(14.0),
            atras_ms: Some(20.0),
            passo_p50_ms: 4.0,
            ..Situacao::default()
        };
        let l = Latencia::de(16.0, 3.0, 5.0, &s).unwrap();
        assert_eq!((l.tecla, l.fila, l.passo, l.atras), (8.0, 10.0, 4.0, 20.0));
        assert_eq!((l.desenho, l.tela, l.total()), (8.0, 11.0, 61.0));
        // sem entrada medida, não há número
        let nada = Situacao {
            fila_e_passo_ms: None,
            ..s
        };
        assert_eq!(Latencia::de(16.0, 3.0, 5.0, &nada), None);
    }

    #[test]
    fn sem_leitura_mostra_traco() {
        let mut p = Painel::default();
        p.definir(2);
        p.quadro(&Quadro {
            t: 1.0,
            dt_ms: 10.0,
            cpu_ms: Some(2.0),
            ..Quadro::default()
        });
        p.refazer(1.0, &Situacao::default());
        let texto: Vec<String> = p
            .linhas
            .iter()
            .map(|l| l.iter().map(|x| x.0.as_str()).collect())
            .collect();
        assert_eq!(texto[0], "100 FPS   1% low —   0,1% low —");
        assert!(
            texto[2].contains("— jogo · — máquina · — · 1% pior —"),
            "{}",
            texto[2]
        );
        assert!(texto[4].contains("— jogo de —"), "{}", texto[4]);
    }
}
