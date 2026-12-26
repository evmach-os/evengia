//! Gravador de desempenho do editor: liga pelo menu **Ver → Gravar desempenho** (ou
//! `Ctrl+Shift+F12`, ou os passos `IniciarDesempenho`/`PararDesempenho` dos roteiros), grava uma
//! linha por quadro e, ao parar, exporta um `.csv` com todos os quadros e um `.md` com o resumo
//! em `<projeto>/.evengia/desempenho/` (sem projeto aberto, na pasta temporária).
//!
//! Por quadro: tempo de CPU da interface, intervalo entre quadros, espera pelo lock da engine,
//! extração por etapa (pele, peças/árvores, grupos, sólidos e folhas, fora da área ativa), preparo
//! do render na CPU (e a superfície dos líquidos), tempo de GPU (carimbos de tempo, quando a placa
//! tem), uso de CPU do processo e do sistema, custo do passo da simulação (p50/p99) e passos por
//! segundo, partículas e triângulos. Enquanto grava, o editor redesenha sem parar (parado, ele
//! só redesenha a cada 250 ms e o quadro medido não seria o do uso).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Um quadro gravado.
#[derive(Clone, Debug, Default)]
pub struct Linha {
    /// Segundos desde o começo da gravação.
    pub t_s: f64,
    /// CPU da interface no quadro (do começo de `ui` ao fim), ms.
    pub quadro_ms: f64,
    /// Intervalo desde o quadro anterior, ms.
    pub intervalo_ms: f64,
    /// Extração total, ms.
    pub extracao_ms: f64,
    /// Pele dos corpos, ms.
    pub pele_ms: f64,
    /// Peças, árvores e rochas, ms.
    pub pecas_ms: f64,
    /// Grupos rígidos reconstruídos, ms.
    pub grupos_ms: f64,
    /// Sólidos soltos e folhas, ms.
    pub solidos_ms: f64,
    /// Entidades fora da área ativa, ms.
    pub fora_ms: f64,
    /// Preparo do render na CPU, ms.
    pub render_cpu_ms: f64,
    /// Reconstrução da superfície dos líquidos, ms.
    pub superficie_ms: f64,
    /// Tempo de GPU do quadro (carimbos), ms.
    pub gpu_ms: Option<f64>,
    /// Uso de CPU do processo, % de um núcleo (pode passar de 100).
    pub cpu_processo: f32,
    /// Uso de CPU do sistema inteiro, %.
    pub cpu_sistema: f32,
    /// Simulação tocando.
    pub tocando: bool,
    /// Custo do passo da simulação, p50 / p99, ms.
    pub passo_p50_ms: f64,
    /// Ver [`Linha::passo_p50_ms`].
    pub passo_p99_ms: f64,
    /// Passos por segundo.
    pub passos_s: f64,
    /// Subpassos do passo atual.
    pub subpassos: u32,
    /// Partículas desenhadas.
    pub particulas: usize,
    /// Triângulos das malhas.
    pub triangulos: usize,
}

const COLUNAS: &str = "t_s;quadro_ms;intervalo_ms;extracao_ms;pele_ms;pecas_ms;grupos_ms;solidos_ms;fora_ms;render_cpu_ms;superficie_ms;gpu_ms;cpu_processo_pct;cpu_sistema_pct;tocando;passo_p50_ms;passo_p99_ms;passos_s;subpassos;particulas;triangulos";

impl Linha {
    fn csv(&self) -> String {
        let f = |x: f64| format!("{x:.3}").replace('.', ",");
        let g = self.gpu_ms.map(f).unwrap_or_default();
        format!(
            "{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{}",
            f(self.t_s),
            f(self.quadro_ms),
            f(self.intervalo_ms),
            f(self.extracao_ms),
            f(self.pele_ms),
            f(self.pecas_ms),
            f(self.grupos_ms),
            f(self.solidos_ms),
            f(self.fora_ms),
            f(self.render_cpu_ms),
            f(self.superficie_ms),
            g,
            f(self.cpu_processo as f64),
            f(self.cpu_sistema as f64),
            self.tocando as u8,
            f(self.passo_p50_ms),
            f(self.passo_p99_ms),
            f(self.passos_s),
            self.subpassos,
            self.particulas,
            self.triangulos
        )
    }
}

/// Uso de CPU (processo e sistema), lido a cada ~0,5 s (o `sysinfo` precisa de intervalo).
struct Cpu {
    sys: sysinfo::System,
    pid: Option<sysinfo::Pid>,
    ultima: Instant,
    processo: f32,
    sistema: f32,
}

impl Cpu {
    fn new() -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_cpu_usage();
        let pid = sysinfo::get_current_pid().ok();
        let mut c = Self {
            sys,
            pid,
            ultima: Instant::now(),
            processo: 0.0,
            sistema: 0.0,
        };
        c.ler();
        c
    }

    fn ler(&mut self) {
        self.sys.refresh_cpu_usage();
        self.sistema = self.sys.global_cpu_usage();
        if let Some(pid) = self.pid {
            self.sys.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::Some(&[pid]),
                false,
                sysinfo::ProcessRefreshKind::nothing().with_cpu(),
            );
            if let Some(p) = self.sys.process(pid) {
                self.processo = p.cpu_usage();
            }
        }
        self.ultima = Instant::now();
    }

    fn atualizar(&mut self) -> (f32, f32) {
        if self.ultima.elapsed() >= Duration::from_millis(500) {
            self.ler();
        }
        (self.processo, self.sistema)
    }
}

/// Gravação em andamento.
pub struct Gravador {
    inicio: Instant,
    linhas: Vec<Linha>,
    cpu: Cpu,
    /// Placa de vídeo e backend (cabeçalho do resumo).
    pub adaptador: String,
    /// Projeto e cena (cabeçalho do resumo).
    pub cena: String,
}

impl Gravador {
    /// Começa a gravar.
    pub fn new(adaptador: String, cena: String) -> Self {
        Self {
            inicio: Instant::now(),
            linhas: Vec::new(),
            cpu: Cpu::new(),
            adaptador,
            cena,
        }
    }

    /// Quadros gravados.
    pub fn quadros(&self) -> usize {
        self.linhas.len()
    }

    /// Segundos gravados.
    pub fn segundos(&self) -> f64 {
        self.inicio.elapsed().as_secs_f64()
    }

    /// Grava um quadro (preenche o tempo e o uso de CPU).
    pub fn registrar(&mut self, mut l: Linha) {
        l.t_s = self.inicio.elapsed().as_secs_f64();
        let (p, s) = self.cpu.atualizar();
        l.cpu_processo = p;
        l.cpu_sistema = s;
        self.linhas.push(l);
    }

    /// Exporta `.csv` (todos os quadros, separador `;`, vírgula decimal: abre direto no Excel ou
    /// LibreOffice em português) e `.md` (resumo) em `pasta`. Devolve o caminho do resumo.
    pub fn exportar(&self, pasta: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
        std::fs::create_dir_all(pasta)?;
        let nome = format!("desempenho-{}", carimbo_agora());
        let csv = pasta.join(format!("{nome}.csv"));
        let md = pasta.join(format!("{nome}.md"));
        let mut texto = String::with_capacity(self.linhas.len() * 160);
        texto.push_str(COLUNAS);
        texto.push('\n');
        for l in &self.linhas {
            texto.push_str(&l.csv());
            texto.push('\n');
        }
        std::fs::write(&csv, texto)?;
        let nome_csv = csv
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        std::fs::write(&md, self.resumo(&nome_csv))?;
        Ok((csv, md))
    }

    /// Resumo em Markdown.
    pub fn resumo(&self, nome_csv: &str) -> String {
        let n = self.linhas.len();
        let dur = self.linhas.last().map_or(0.0, |l| l.t_s);
        let mut s = String::new();
        let _ = writeln!(s, "# Desempenho do editor\n");
        let _ = writeln!(s, "- Cena: {}", self.cena);
        let _ = writeln!(s, "- Placa de vídeo: {}", self.adaptador);
        let _ = writeln!(
            s,
            "- Processador: {} núcleos lógicos",
            std::thread::available_parallelism().map_or(0, |x| x.get())
        );
        let _ = writeln!(
            s,
            "- {n} quadros em {dur:.1} s ({:.1} quadros/s); quadros com a simulação tocando: {}",
            n as f64 / dur.max(1e-6),
            self.linhas.iter().filter(|l| l.tocando).count()
        );
        let _ = writeln!(s, "- Quadro a quadro: [{nome_csv}]({nome_csv})\n");
        if n == 0 {
            return s;
        }
        let _ = writeln!(s, "| Medida | média | p50 | p95 | p99 | máx |");
        let _ = writeln!(s, "| --- | ---: | ---: | ---: | ---: | ---: |");
        let colunas: [(&str, fn(&Linha) -> Option<f64>); 15] = [
            ("intervalo entre quadros, ms", |l| Some(l.intervalo_ms)),
            ("CPU da interface no quadro, ms", |l| Some(l.quadro_ms)),
            ("extração, ms", |l| Some(l.extracao_ms)),
            ("· pele dos corpos, ms", |l| Some(l.pele_ms)),
            ("· peças, árvores e rochas, ms", |l| Some(l.pecas_ms)),
            ("· grupos rígidos, ms", |l| Some(l.grupos_ms)),
            ("· sólidos soltos e folhas, ms", |l| Some(l.solidos_ms)),
            ("· fora da área ativa, ms", |l| Some(l.fora_ms)),
            ("render na CPU, ms", |l| Some(l.render_cpu_ms)),
            ("· superfície dos líquidos, ms", |l| {
                Some(l.superficie_ms)
            }),
            ("GPU no quadro, ms", |l| l.gpu_ms),
            ("CPU do processo, % de um núcleo", |l| {
                Some(l.cpu_processo as f64)
            }),
            ("CPU do sistema, %", |l| Some(l.cpu_sistema as f64)),
            ("passo da simulação p99, ms (tocando)", |l| {
                l.tocando.then_some(l.passo_p99_ms)
            }),
            ("passos por segundo (tocando)", |l| {
                l.tocando.then_some(l.passos_s)
            }),
        ];
        for (nome, f) in colunas {
            let mut v: Vec<f64> = self.linhas.iter().filter_map(f).collect();
            if v.is_empty() {
                let _ = writeln!(s, "| {nome} | — | — | — | — | — |");
                continue;
            }
            v.sort_by(f64::total_cmp);
            let media = v.iter().sum::<f64>() / v.len() as f64;
            let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
            let _ = writeln!(
                s,
                "| {nome} | {media:.1} | {:.1} | {:.1} | {:.1} | {:.1} |",
                q(0.5),
                q(0.95),
                q(0.99),
                v[v.len() - 1]
            );
        }
        // onde o tempo vai: a etapa que mais pesa na média
        let media = |f: fn(&Linha) -> f64| self.linhas.iter().map(f).sum::<f64>() / n as f64;
        let mut etapas = [
            ("pele dos corpos", media(|l| l.pele_ms)),
            ("peças, árvores e rochas", media(|l| l.pecas_ms)),
            ("grupos rígidos", media(|l| l.grupos_ms)),
            ("sólidos soltos e folhas", media(|l| l.solidos_ms)),
            ("fora da área ativa", media(|l| l.fora_ms)),
            ("superfície dos líquidos", media(|l| l.superficie_ms)),
            (
                "resto do render na CPU",
                media(|l| (l.render_cpu_ms - l.superficie_ms).max(0.0)),
            ),
            (
                "resto da interface (painéis, egui)",
                media(|l| (l.quadro_ms - l.extracao_ms - l.render_cpu_ms).max(0.0)),
            ),
        ];
        etapas.sort_by(|a, b| b.1.total_cmp(&a.1));
        let _ = writeln!(s, "\n## Onde vai o tempo do quadro (média)\n");
        for (nome, ms) in etapas.iter().filter(|e| e.1 >= 0.05) {
            let _ = writeln!(s, "- {nome}: {ms:.1} ms");
        }
        let gpu = self
            .linhas
            .iter()
            .filter_map(|l| l.gpu_ms)
            .collect::<Vec<_>>();
        if !gpu.is_empty() {
            let g = gpu.iter().sum::<f64>() / gpu.len() as f64;
            let q = media(|l| l.quadro_ms);
            let _ = writeln!(
                s,
                "\nGPU: {g:.1} ms por quadro contra {q:.1} ms de CPU da interface — {}",
                if g < q * 0.5 {
                    "a placa espera a CPU (o gargalo é a CPU)"
                } else if g > q {
                    "a placa é o gargalo"
                } else {
                    "CPU e GPU equilibradas"
                }
            );
        }
        // piores quadros
        let mut piores: Vec<&Linha> = self.linhas.iter().collect();
        piores.sort_by(|a, b| b.intervalo_ms.total_cmp(&a.intervalo_ms));
        let _ = writeln!(s, "\n## Piores quadros\n");
        let _ = writeln!(
            s,
            "| t, s | intervalo, ms | CPU, ms | extração, ms | render, ms | GPU, ms | tocando |"
        );
        let _ = writeln!(s, "| ---: | ---: | ---: | ---: | ---: | ---: | :---: |");
        for l in piores.iter().take(10) {
            let _ = writeln!(
                s,
                "| {:.2} | {:.1} | {:.1} | {:.1} | {:.1} | {} | {} |",
                l.t_s,
                l.intervalo_ms,
                l.quadro_ms,
                l.extracao_ms,
                l.render_cpu_ms,
                l.gpu_ms.map_or("—".to_string(), |g| format!("{g:.1}")),
                if l.tocando { "sim" } else { "não" }
            );
        }
        s
    }
}

/// `AAAA-MM-DD_HH-MM-SS` (UTC) do relógio do sistema (só nomes de arquivo; nada de simulação).
fn carimbo_agora() -> String {
    let s = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (dias, resto) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    // dias desde 1970-01-01 → data civil (algoritmo de Howard Hinnant)
    let z = dias + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let a = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{a:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        resto / 3600,
        (resto / 60) % 60,
        resto % 60
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    fn linha(intervalo: f64, gpu: Option<f64>) -> Linha {
        Linha {
            quadro_ms: intervalo * 0.8,
            intervalo_ms: intervalo,
            extracao_ms: 5.0,
            solidos_ms: 4.0,
            render_cpu_ms: 3.0,
            gpu_ms: gpu,
            ..Linha::default()
        }
    }

    #[test]
    fn csv_tem_uma_coluna_por_campo() {
        let n = COLUNAS.split(';').count();
        assert_eq!(linha(10.0, Some(1.5)).csv().split(';').count(), n);
        assert_eq!(
            linha(10.0, None).csv().split(';').count(),
            n,
            "sem GPU fica vazio"
        );
        assert!(
            linha(10.25, None).csv().contains("10,250"),
            "vírgula decimal"
        );
    }

    #[test]
    fn resumo_aponta_o_gargalo() {
        let mut g = Gravador::new("placa de teste".into(), "cena".into());
        for i in 0..50 {
            g.registrar(linha(if i == 7 { 300.0 } else { 20.0 }, Some(2.0)));
        }
        let md = g.resumo("x.csv");
        assert!(md.contains("50 quadros"));
        assert!(md.contains("a placa espera a CPU"), "{md}");
        assert!(md.contains("| 300.0 |"), "o pior quadro aparece: {md}");
        let pasta =
            std::env::temp_dir().join(format!("evengia-teste-desempenho-{}", std::process::id()));
        let (csv, md) = g.exportar(&pasta).expect("exporta");
        let texto = std::fs::read_to_string(&csv).expect("csv");
        assert_eq!(texto.lines().count(), 51, "cabeçalho + 50 quadros");
        assert!(md.exists());
        let _ = std::fs::remove_dir_all(&pasta);
    }

    #[test]
    fn carimbo_tem_data_valida() {
        let c = carimbo_agora();
        assert_eq!(c.len(), "2026-12-21_10-00-00".len(), "{c}");
        let ano: i32 = c[..4].parse().expect("ano");
        assert!(ano >= 2024);
        let mes: u32 = c[5..7].parse().expect("mês");
        assert!((1..=12).contains(&mes));
    }
}
