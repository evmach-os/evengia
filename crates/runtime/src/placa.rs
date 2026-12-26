//! Placa de vídeo da janela: a de `--placa` (erro claro se não existir), a das opções do jogador
//! (aviso e a mais potente, se ela saiu do computador) ou a mais potente. A escolha entre as
//! disponíveis é a do `render` ([`render::placa`]).

use render::placa::{Placa, descricao_do_dispositivo, escolher};
use std::sync::{Arc, Mutex};

/// O que foi escolhido (preenchido quando a janela cria o dispositivo).
#[derive(Clone, Debug, Default)]
pub struct Escolha {
    /// Nomes disponíveis, da mais potente à menos (sem repetição nem emulação na CPU).
    pub disponiveis: Vec<String>,
    /// Em uso.
    pub em_uso: String,
    /// A placa das opções não existe mais.
    pub aviso: Option<String>,
}

fn existe(placas: &[Placa], nome: &str) -> bool {
    let alvo = nome.trim().to_lowercase();
    placas.iter().any(|p| p.nome.to_lowercase().contains(&alvo))
}

/// Nomes para o menu, da mais potente à menos.
fn nomes(placas: &[Placa]) -> Vec<String> {
    let mut resto: Vec<Placa> = placas
        .iter()
        .filter(|p| p.tipo != wgpu::DeviceType::Cpu)
        .cloned()
        .collect();
    let mut out = Vec::new();
    while let Some(i) = escolher(&resto, None) {
        let nome = resto[i].nome.clone();
        resto.retain(|p| p.nome != nome);
        out.push(nome);
    }
    out
}

/// Decide a placa: índice e aviso.
fn decidir(
    placas: &[Placa],
    pedida: Option<&str>,
    das_opcoes: Option<&str>,
) -> Result<(usize, Option<String>), String> {
    let cheio = |s: Option<&str>| s.map(str::to_string).filter(|s| !s.trim().is_empty());
    let mut aviso = None;
    let nome = match (cheio(pedida), cheio(das_opcoes)) {
        (Some(p), _) if existe(placas, &p) => Some(p),
        (Some(p), _) => {
            return Err(format!(
                "--placa '{p}' não encontrada; disponíveis: {}",
                nomes(placas).join(", ")
            ));
        }
        (None, Some(o)) if existe(placas, &o) => Some(o),
        (None, Some(o)) => {
            aviso = Some(format!(
                "A placa \"{o}\" não foi encontrada; usando a mais potente."
            ));
            None
        }
        (None, None) => None,
    };
    escolher(placas, nome.as_deref())
        .map(|i| (i, aviso))
        .ok_or_else(|| "nenhuma placa de vídeo serve para a janela".into())
}

/// Configuração do wgpu da janela. O dispositivo serve também à simulação
/// (`render::contexto_da_janela`).
pub fn configurar(
    pedida: Option<String>,
    das_opcoes: Option<String>,
) -> (egui_wgpu::WgpuConfiguration, Arc<Mutex<Escolha>>) {
    let escolha = Arc::new(Mutex::new(Escolha::default()));
    let mut cfg = egui_wgpu::WgpuConfiguration::default();
    let egui_wgpu::WgpuSetup::CreateNew(c) = &mut cfg.wgpu_setup else {
        return (cfg, escolha);
    };
    // como em `sim_core::gpu::Contexto::instancia_padrao`: os despachos indiretos do solver já
    // são calculados dentro do limite, e a validação custa uma passada extra em cada um
    c.instance_descriptor
        .flags
        .remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    let guardar = escolha.clone();
    c.native_adapter_selector = Some(Arc::new(move |adaptadores, superficie| {
        let usaveis: Vec<&wgpu::Adapter> = adaptadores
            .iter()
            .filter(|a| superficie.is_none_or(|s| a.is_surface_supported(s)))
            .collect();
        let placas: Vec<Placa> = usaveis.iter().map(|a| Placa::from(&a.get_info())).collect();
        let (i, aviso) = decidir(&placas, pedida.as_deref(), das_opcoes.as_deref())?;
        if let Ok(mut g) = guardar.lock() {
            *g = Escolha {
                disponiveis: nomes(&placas),
                em_uso: placas[i].nome.clone(),
                aviso,
            };
        }
        Ok(usaveis[i].clone())
    }));
    c.device_descriptor = Arc::new(descricao_do_dispositivo);
    (cfg, escolha)
}

#[cfg(test)]
mod testes {
    use super::*;
    use wgpu::{Backend, DeviceType};

    fn lista() -> Vec<Placa> {
        let p = |nome: &str, tipo, backend| Placa {
            nome: nome.into(),
            backend,
            tipo,
        };
        vec![
            p(
                "Microsoft Basic Render Driver",
                DeviceType::Cpu,
                Backend::Dx12,
            ),
            p("Intel UHD", DeviceType::IntegratedGpu, Backend::Vulkan),
            p(
                "NVIDIA GeForce GTX 1660 SUPER",
                DeviceType::DiscreteGpu,
                Backend::Vulkan,
            ),
            p(
                "NVIDIA GeForce RTX 3080 Ti",
                DeviceType::DiscreteGpu,
                Backend::Dx12,
            ),
            p(
                "NVIDIA GeForce RTX 3080 Ti",
                DeviceType::DiscreteGpu,
                Backend::Vulkan,
            ),
        ]
    }

    #[test]
    fn linha_de_comando_errada_e_erro_e_opcao_antiga_e_aviso() {
        assert!(
            decidir(&lista(), Some("Radeon"), None)
                .unwrap_err()
                .contains("3080")
        );
        let (i, aviso) = decidir(&lista(), None, Some("Radeon")).unwrap();
        assert!(i == 4 && aviso.is_some());
        assert_eq!(decidir(&lista(), None, None).unwrap(), (4, None));
        assert_eq!(decidir(&lista(), Some("1660"), Some("3080")).unwrap().0, 2);
        assert!(decidir(&[], None, None).is_err());
    }

    #[test]
    fn menu_sem_repeticao_nem_cpu() {
        assert_eq!(
            nomes(&lista()),
            [
                "NVIDIA GeForce RTX 3080 Ti",
                "NVIDIA GeForce GTX 1660 SUPER",
                "Intel UHD"
            ]
        );
    }
}
