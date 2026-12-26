//! CPU ou GPU ao abrir a cena: pedido por [`ENV_MOTOR`], ou pela medida da cena. A medida fica guardada no
//! cache desta máquina, e a mesma cena abre sempre com o mesmo motor, sem medir de novo.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sim_core::gpu::Contexto;
use sim_core::{MedidaMotor, Motor, OrigemMotor, Sim};

/// `0` força a CPU; `1`, a GPU (para medidas).
const ENV_MOTOR: &str = "EVENGIA_SIM_GPU";
const ARQUIVO: &str = "motor-da-simulacao.json";
/// Aumente quando o custo do passo mudar sem mudar a versão do programa.
const VERSAO: u32 = 1;
/// Cenas guardadas. Ao passar disto o arquivo recomeça.
const MAXIMO: usize = 500;

/// Motor pedido por [`ENV_MOTOR`].
pub(super) fn pedido() -> Option<Motor> {
    match std::env::var(ENV_MOTOR).ok()?.trim() {
        "0" => Some(Motor::Cpu),
        "1" => Some(Motor::Gpu),
        _ => None,
    }
}

/// Medidas já feitas, pela cena na máquina.
#[derive(Default, Serialize, Deserialize)]
struct Guardadas {
    medidas: BTreeMap<String, MedidaMotor>,
}

impl Guardadas {
    fn ler(arquivo: &Path) -> Self {
        std::fs::read(arquivo)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Junta a medida ao arquivo. Outro programa pode ter gravado entretanto: lê de novo antes, e troca o
    /// arquivo de uma vez.
    fn guardar(arquivo: &Path, chave: String, m: MedidaMotor) -> std::io::Result<()> {
        let mut g = Self::ler(arquivo);
        if g.medidas.len() >= MAXIMO {
            g.medidas.clear();
        }
        g.medidas.insert(chave, m);
        if let Some(p) = arquivo.parent() {
            std::fs::create_dir_all(p)?;
        }
        let novo = arquivo.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&novo, serde_json::to_vec_pretty(&g)?)?;
        std::fs::rename(&novo, arquivo)
    }
}

/// A cena, a placa, o processador e a versão. Mudou um deles, mede de novo.
fn chave(sim: &Sim, ctx: &Contexto) -> String {
    let nucleos = std::thread::available_parallelism().map_or(0, usize::from);
    format!(
        "{:016x}|{}|{}|{nucleos}|{}.{VERSAO}",
        sim.state_hash(),
        ctx.info.name,
        ctx.info.driver_info,
        world::ENGINE_VERSION,
    )
}

/// A medida guardada em `arquivo`, ou uma nova, que passa a ser a guardada.
fn medida(sim: &Sim, chave: &str, arquivo: &Path) -> Option<(MedidaMotor, bool)> {
    if let Some(m) = Guardadas::ler(arquivo).medidas.get(chave) {
        return Some((*m, true));
    }
    let m = sim.medir_motor()?;
    if let Err(e) = Guardadas::guardar(arquivo, chave.to_string(), m) {
        tracing::warn!("medida do motor não guardada em {}: {e}", arquivo.display());
    }
    Some((m, false))
}

/// Escolhe o motor do mundo recém-montado. Snapshot, replay e escolha imposta ficam como estão.
pub(super) fn escolher(sim: &mut Sim) {
    if sim.motor.origem != OrigemMotor::Indefinida {
        tracing::info!("simulação: {:?} (já escolhido)", sim.motor.motor);
        return;
    }
    if let Some(m) = pedido() {
        sim.definir_motor(m);
        tracing::info!("simulação: {m:?} ({ENV_MOTOR})");
        return;
    }
    let t = Instant::now();
    let poucas = sim.particles.alive_count() < sim_core::gpu::SHARED_MIN_PARTICLES;
    if !poucas {
        sim_core::gpu::esperar_preparo();
    }
    // só o programa que desenha guarda: testes e servidores medem a cada vez
    let guardar: Option<(PathBuf, String)> = (!poucas && Contexto::do_desenho())
        .then(|| {
            let ctx = Contexto::compartilhado()?;
            Some((pastas::cache()?.join(ARQUIVO), chave(sim, &ctx)))
        })
        .flatten();
    let m = match &guardar {
        Some((arquivo, chave)) => medida(sim, chave, arquivo),
        None => sim.medir_motor().map(|m| (m, false)),
    };
    sim.usar_medida(m.map(|m| m.0));
    match m {
        Some((m, guardada)) => tracing::info!(
            "simulação: {:?}, {} (CPU {:.1} ms, GPU {:.1} ms, placa {}, {} em {:.2} s)",
            m.motor(),
            m.motivo(),
            m.cpu_ms,
            m.gpu_ms,
            if m.dividida {
                "dividida com o desenho"
            } else {
                "livre"
            },
            if guardada {
                "medida guardada lida"
            } else {
                "medido"
            },
            t.elapsed().as_secs_f32()
        ),
        None if poucas => tracing::info!("simulação: Cpu, a cena tem poucas partículas"),
        None => tracing::info!("simulação: Cpu, sem GPU"),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_medida_guardada_vale_nas_aberturas_seguintes() {
        let pasta = std::env::temp_dir().join(format!("evengia-motor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pasta);
        let arquivo = pasta.join("cache").join(ARQUIVO);
        let m = |cpu_ms, gpu_ms| MedidaMotor {
            cpu_ms,
            gpu_ms,
            dividida: true,
        };
        Guardadas::guardar(&arquivo, "a".into(), m(30.0, 10.0)).unwrap();
        Guardadas::guardar(&arquivo, "b".into(), m(10.0, 30.0)).unwrap();
        // um mundo vazio não mede nada: o que voltar é o guardado
        let sim = Sim::new(sim_core::SimConfig::default());
        assert_eq!(medida(&sim, "a", &arquivo), Some((m(30.0, 10.0), true)));
        assert_eq!(medida(&sim, "b", &arquivo), Some((m(10.0, 30.0), true)));
        assert_eq!(medida(&sim, "c", &arquivo), None);
        // estragado, mede de novo em vez de falhar
        std::fs::write(&arquivo, "{").unwrap();
        assert_eq!(medida(&sim, "a", &arquivo), None);
        std::fs::remove_dir_all(&pasta).unwrap();
    }
}
