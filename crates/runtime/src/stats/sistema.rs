//! Uso do computador: processador, memória, placa. Lido noutra thread, porque uma leitura leva
//! milissegundos. O que o sistema não informa fica `None`, e o painel mostra "—": zero seria mentira.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

/// Intervalo entre leituras.
pub const INTERVALO: Duration = Duration::from_millis(500);

/// Uma leitura. Porcentagens de 0 a 100; memória em bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sistema {
    /// Processador do jogo, sobre todos os núcleos.
    pub cpu_jogo: Option<f64>,
    /// Processador da máquina.
    pub cpu_total: Option<f64>,
    /// Memória do jogo.
    pub ram_jogo: Option<u64>,
    /// Memória em uso na máquina.
    pub ram_usada: Option<u64>,
    /// Memória da máquina.
    pub ram_total: Option<u64>,
    /// Arquivo de paginação em uso na máquina. O Windows não diz a parte de cada programa.
    pub swap_usado: Option<u64>,
    /// Arquivo de paginação da máquina.
    pub swap_total: Option<u64>,
    /// Placa usada pelo jogo: a parte dela mais ocupada (3D, cópia, vídeo).
    pub gpu_jogo: Option<f64>,
    /// Placa usada por todos os programas.
    pub gpu_total: Option<f64>,
    /// Memória de vídeo do jogo.
    pub vram_jogo: Option<u64>,
    /// Memória de vídeo da placa.
    pub vram_total: Option<u64>,
    /// Memória de vídeo do jogo que está na RAM: cresce quando a da placa não basta.
    pub vram_na_ram: Option<u64>,
}

/// A placa que desenha, como o `wgpu` a identifica.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placa {
    /// Fabricante (PCI).
    pub fabricante: u32,
    /// Modelo (PCI).
    pub modelo: u32,
}

/// Thread que lê o sistema enquanto este valor existir.
#[derive(Debug)]
pub struct Leitor {
    ultima: Arc<Mutex<Sistema>>,
    viva: Arc<AtomicBool>,
}

impl Leitor {
    /// Começa a ler. `junto` roda na mesma thread, depois de cada leitura, para o que também não pode
    /// pesar no quadro.
    pub fn novo(placa: Placa, mut junto: impl FnMut() + Send + 'static) -> std::io::Result<Self> {
        let l = Self {
            ultima: Arc::default(),
            viva: Arc::new(AtomicBool::new(true)),
        };
        let (ultima, viva) = (l.ultima.clone(), l.viva.clone());
        std::thread::Builder::new()
            .name("evengia-stats".into())
            .spawn(move || {
                let mut fonte = Fonte::nova(placa);
                while viva.load(Ordering::Relaxed) {
                    let s = fonte.ler();
                    *ultima.lock() = s;
                    junto();
                    std::thread::sleep(INTERVALO);
                }
            })?;
        Ok(l)
    }

    /// Última leitura.
    pub fn ultima(&self) -> Sistema {
        *self.ultima.lock()
    }
}

impl Drop for Leitor {
    fn drop(&mut self) {
        self.viva.store(false, Ordering::Relaxed);
    }
}

struct Fonte {
    sys: sysinfo::System,
    pid: Option<sysinfo::Pid>,
    nucleos: f64,
    /// O uso de processador é a diferença entre duas leituras: a primeira não diz nada.
    leituras: u32,
    #[cfg(windows)]
    placa: janelas::FontePlaca,
}

impl Fonte {
    fn nova(_placa: Placa) -> Self {
        Self {
            sys: sysinfo::System::new(),
            pid: sysinfo::get_current_pid().ok(),
            nucleos: std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64),
            leituras: 0,
            #[cfg(windows)]
            placa: janelas::FontePlaca::nova(_placa),
        }
    }

    fn ler(&mut self) -> Sistema {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        if let Some(p) = self.pid {
            self.sys.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::Some(&[p]),
                true,
                sysinfo::ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory(),
            );
        }
        self.leituras += 1;
        let com_cpu = self.leituras > 1;
        let jogo = self.pid.and_then(|p| self.sys.process(p));
        let positivo = |v: u64| (v > 0).then_some(v);
        #[allow(unused_mut)]
        let mut s = Sistema {
            cpu_jogo: jogo
                .filter(|_| com_cpu)
                .map(|p| (f64::from(p.cpu_usage()) / self.nucleos).min(100.0)),
            cpu_total: com_cpu.then(|| f64::from(self.sys.global_cpu_usage())),
            ram_jogo: jogo.and_then(|p| positivo(p.memory())),
            ram_usada: positivo(self.sys.used_memory()),
            ram_total: positivo(self.sys.total_memory()),
            // sem arquivo de paginação, o total é zero e o uso também: isso o sistema informou
            swap_usado: Some(self.sys.used_swap()),
            swap_total: Some(self.sys.total_swap()),
            ..Sistema::default()
        };
        #[cfg(windows)]
        self.placa.ler(&mut s);
        s
    }
}

/// Soma, por parte da placa, o uso de cada instância do contador `GPU Engine`
/// (`pid_12_luid_0x0_0x1_phys_0_eng_3_engtype_3D`), e devolve a mais ocupada: (do processo, de todos).
#[cfg_attr(not(windows), allow(dead_code))]
fn mais_ocupada(instancias: &[(String, f64)], pid: u32, luid: &str) -> Option<(f64, f64)> {
    let mut partes: std::collections::BTreeMap<&str, (f64, f64)> =
        std::collections::BTreeMap::new();
    let nosso = format!("pid_{pid}_");
    for (nome, v) in instancias {
        // a parte é o que vem depois da placa: `eng_3_engtype_3D`
        let Some((_, resto)) = nome.split_once(luid) else {
            continue;
        };
        let p = partes.entry(resto).or_default();
        p.1 += v;
        if nome.starts_with(&nosso) {
            p.0 += v;
        }
    }
    let maior = |f: fn(&(f64, f64)) -> f64| partes.values().map(f).fold(0.0, f64::max).min(100.0);
    (!partes.is_empty()).then(|| (maior(|p| p.0), maior(|p| p.1)))
}

#[cfg(windows)]
mod janelas {
    use super::{Placa, Sistema, mais_ocupada};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
        IDXGIFactory1,
    };
    use windows::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW,
    };
    use windows::core::{Interface, PCWSTR, w};

    pub(super) struct FontePlaca {
        adaptador: Option<IDXGIAdapter3>,
        /// `luid_0xAAAAAAAA_0xBBBBBBBB`, como nas instâncias do contador.
        luid: String,
        total: Option<u64>,
        contador: Option<Contador>,
    }

    impl FontePlaca {
        pub(super) fn nova(p: Placa) -> Self {
            let mut s = Self {
                adaptador: None,
                luid: String::new(),
                total: None,
                contador: Contador::novo(),
            };
            // SAFETY: chamadas de leitura do DXGI; as interfaces contam as próprias referências.
            unsafe {
                let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else {
                    return s;
                };
                for i in 0.. {
                    let Ok(a) = f.EnumAdapters1(i) else { break };
                    let Ok(d) = a.GetDesc1() else { continue };
                    if (d.VendorId, d.DeviceId) != (p.fabricante, p.modelo) {
                        continue;
                    }
                    s.luid = format!(
                        "luid_0x{:08X}_0x{:08X}",
                        d.AdapterLuid.HighPart, d.AdapterLuid.LowPart
                    );
                    s.total = Some(d.DedicatedVideoMemory as u64).filter(|v| *v > 0);
                    s.adaptador = a.cast().ok();
                    break;
                }
            }
            s
        }

        fn memoria(&self, grupo: DXGI_MEMORY_SEGMENT_GROUP) -> Option<u64> {
            let mut i = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            // SAFETY: `i` vive até o fim da chamada, que só escreve nela.
            unsafe {
                self.adaptador
                    .as_ref()?
                    .QueryVideoMemoryInfo(0, grupo, &mut i)
                    .ok()?;
            }
            Some(i.CurrentUsage)
        }

        pub(super) fn ler(&mut self, s: &mut Sistema) {
            s.vram_total = self.total;
            s.vram_jogo = self.memoria(DXGI_MEMORY_SEGMENT_GROUP_LOCAL);
            s.vram_na_ram = self.memoria(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL);
            if self.luid.is_empty() {
                return;
            }
            if let Some(v) = self.contador.as_mut().and_then(Contador::ler)
                && let Some((jogo, total)) = mais_ocupada(&v, std::process::id(), &self.luid)
            {
                s.gpu_jogo = Some(jogo);
                s.gpu_total = Some(total);
            }
        }
    }

    /// Contador `GPU Engine` do Windows, que serve a placa de qualquer marca.
    struct Contador {
        consulta: PDH_HQUERY,
        contador: PDH_HCOUNTER,
        coletas: u32,
        area: Vec<PDH_FMT_COUNTERVALUE_ITEM_W>,
    }

    impl Contador {
        fn novo() -> Option<Self> {
            let (mut q, mut c) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
            // SAFETY: as duas saídas vivem até o fim das chamadas. A consulta é fechada aqui, se o contador
            // não existe, ou no `Drop`.
            unsafe {
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
                    return None;
                }
                let nome = w!("\\GPU Engine(*)\\Utilization Percentage");
                if PdhAddEnglishCounterW(q, nome, 0, &mut c) != 0 {
                    PdhCloseQuery(q);
                    return None;
                }
            }
            Some(Self {
                consulta: q,
                contador: c,
                coletas: 0,
                area: Vec::new(),
            })
        }

        /// (instância, uso em %), depois da segunda coleta.
        fn ler(&mut self) -> Option<Vec<(String, f64)>> {
            const ITEM: usize = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            // SAFETY: a área tem o tamanho pedido pelo próprio PDH, e os nomes apontam para dentro dela.
            unsafe {
                if PdhCollectQueryData(self.consulta) != 0 {
                    return None;
                }
                self.coletas += 1;
                if self.coletas < 2 {
                    return None;
                }
                let (mut bytes, mut n) = (0u32, 0u32);
                if PdhGetFormattedCounterArrayW(
                    self.contador,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut n,
                    None,
                ) != PDH_MORE_DATA
                {
                    return None;
                }
                self.area
                    .resize((bytes as usize).div_ceil(ITEM), Default::default());
                let r = PdhGetFormattedCounterArrayW(
                    self.contador,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut n,
                    Some(self.area.as_mut_ptr()),
                );
                if r != 0 {
                    return None;
                }
                Some(
                    self.area[..n as usize]
                        .iter()
                        .filter(|i| i.FmtValue.CStatus <= 1)
                        .filter_map(|i| {
                            Some((i.szName.to_string().ok()?, i.FmtValue.Anonymous.doubleValue))
                        })
                        .collect(),
                )
            }
        }
    }

    impl Drop for Contador {
        fn drop(&mut self) {
            // SAFETY: a consulta foi aberta por este valor e só é fechada aqui.
            unsafe {
                PdhCloseQuery(self.consulta);
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn uso_da_placa_e_o_da_parte_mais_ocupada() {
        let i = |pid: u32, luid: u32, parte: &str, v: f64| {
            (
                format!("pid_{pid}_luid_0x00000000_0x{luid:08X}_phys_0_{parte}"),
                v,
            )
        };
        let v = [
            i(7, 1, "eng_0_engtype_3D", 40.0),
            i(77, 1, "eng_0_engtype_3D", 30.0),
            i(7, 1, "eng_1_engtype_Copy", 5.0),
            // outra placa não conta
            i(7, 2, "eng_0_engtype_3D", 90.0),
        ];
        let r = mais_ocupada(&v, 7, "luid_0x00000000_0x00000001");
        assert_eq!(r, Some((40.0, 70.0)));
        assert_eq!(mais_ocupada(&v, 7, "luid_0x00000000_0x00000009"), None);
    }

    #[test]
    fn leitura_de_verdade_nao_inventa_zero() {
        let l = Leitor::novo(Placa::default(), || {}).unwrap();
        // o uso de processador só existe a partir da segunda leitura, que demora com a máquina ocupada
        let fim = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while l.ultima().cpu_total.is_none() && std::time::Instant::now() < fim {
            std::thread::sleep(INTERVALO / 4);
        }
        let s = l.ultima();
        assert!(
            s.ram_jogo > Some(1 << 20) && s.ram_total > s.ram_jogo,
            "{s:?}"
        );
        assert!(
            s.cpu_total.is_some_and(|v| (0.0..=100.0).contains(&v)),
            "{s:?}"
        );
        // placa que não existe: sem número
        assert_eq!((s.vram_jogo, s.vram_total, s.gpu_jogo), (None, None, None));
    }
}
