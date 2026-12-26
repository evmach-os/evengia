//! Escolha da placa de vídeo e criação do dispositivo.
//!
//! O wgpu não informa a memória nem a velocidade da placa, e a ordem de enumeração varia entre
//! máquinas. Sem um nome pedido, vale a mais potente pela classe (dedicada antes de integrada) e
//! pela série do modelo no nome; com um nome ([`VAR_PLACA`] ou o argumento), a que o contém.

use crate::error::RenderError;
use sim_core::gpu::Contexto;
use std::sync::Arc;

/// Variável de ambiente com o nome (ou parte dele) da placa a usar.
pub const VAR_PLACA: &str = "EVENGIA_PLACA";

/// Placa disponível.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placa {
    /// Nome como o driver informa.
    pub nome: String,
    /// Interface (Vulkan, DirectX 12...).
    pub backend: wgpu::Backend,
    /// Classe.
    pub tipo: wgpu::DeviceType,
}

impl From<&wgpu::AdapterInfo> for Placa {
    fn from(i: &wgpu::AdapterInfo) -> Self {
        Self {
            nome: i.name.clone(),
            backend: i.backend,
            tipo: i.device_type,
        }
    }
}

/// Nota do modelo pelo nome: classe da série (60, 70, 80, 90) e um pouco da geração.
fn nota_do_nome(nome: &str) -> u32 {
    let n = nome.to_uppercase();
    let numero = n
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| (3..=5).contains(&s.len()))
        .find_map(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let base = if n.contains("RTX") || n.contains("GTX") {
        // RTX 3080 → geração 30, classe 80; GTX 1660 → geração 16, classe 60
        let (geracao, classe) = (numero / 100, numero % 100);
        classe * 10 + geracao * 9
    } else if n.contains("RX") || n.contains("RADEON") {
        // RX 6800 → geração 6, classe 8; RX 580 → geração 5, classe 8
        let (geracao, classe) = if numero >= 1000 {
            (numero / 1000, numero / 100 % 10)
        } else {
            (numero / 100, numero / 10 % 10)
        };
        classe * 100 + geracao * 40
    } else if n.contains("ARC") {
        numero
    } else {
        numero.min(300)
    };
    let sufixo = if n.contains("TI") && n.contains("TX") {
        60
    } else if n.contains("SUPER") || n.contains(" XT") {
        40
    } else {
        0
    };
    base + sufixo
}

fn nota(p: &Placa) -> (u32, u32, u32) {
    let classe = match p.tipo {
        wgpu::DeviceType::DiscreteGpu => 4,
        wgpu::DeviceType::IntegratedGpu => 3,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 1,
        wgpu::DeviceType::Cpu => 0,
    };
    // a mesma placa aparece uma vez por interface: prefere a nativa mais testada
    let interface = match p.backend {
        wgpu::Backend::Vulkan => 3,
        wgpu::Backend::Dx12 | wgpu::Backend::Metal => 2,
        _ => 0,
    };
    (classe, nota_do_nome(&p.nome), interface)
}

/// Índice da placa a usar: a primeira melhor entre as que contêm `nome` (sem diferenciar
/// maiúsculas) ou, sem nome ou sem nenhuma que o contenha, a mais potente de todas.
pub fn escolher(placas: &[Placa], nome: Option<&str>) -> Option<usize> {
    let melhor = |filtro: &dyn Fn(&Placa) -> bool| {
        placas
            .iter()
            .enumerate()
            .filter(|(_, p)| filtro(p))
            .max_by(|(ia, a), (ib, b)| nota(a).cmp(&nota(b)).then(ib.cmp(ia)))
            .map(|(i, _)| i)
    };
    if let Some(nome) = nome.map(str::trim).filter(|n| !n.is_empty()) {
        let alvo = nome.to_lowercase();
        if let Some(i) = melhor(&|p| p.nome.to_lowercase().contains(&alvo)) {
            return Some(i);
        }
        tracing::warn!("placa de vídeo \"{nome}\" não encontrada; usando a mais potente");
    }
    melhor(&|_| true)
}

/// Nome pedido pelo ambiente ([`VAR_PLACA`]).
pub fn nome_do_ambiente() -> Option<String> {
    std::env::var(VAR_PLACA)
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// Placas da instância.
pub fn listar(instance: &wgpu::Instance) -> Vec<Placa> {
    pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
        .iter()
        .map(|a| Placa::from(&a.get_info()))
        .collect()
}

/// Escolhe entre adaptadores já enumerados. Serve ao `native_adapter_selector` do eframe; com
/// `surface`, só entram os que conseguem apresentar nela. Sem `nome`, vale [`VAR_PLACA`].
pub fn escolher_adaptador(
    adaptadores: &[wgpu::Adapter],
    nome: Option<&str>,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    let servem: Vec<&wgpu::Adapter> = adaptadores
        .iter()
        .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
        .collect();
    let placas: Vec<Placa> = servem.iter().map(|a| Placa::from(&a.get_info())).collect();
    let ambiente = nome_do_ambiente();
    let i = escolher(&placas, nome.or(ambiente.as_deref()))
        .ok_or_else(|| "nenhuma placa de vídeo serve para a janela".to_string())?;
    tracing::info!(
        "placa de vídeo: {} ({:?})",
        placas[i].nome,
        placas[i].backend
    );
    Ok(servem[i].clone())
}

/// Recursos opcionais do dispositivo que o render aproveita quando existem.
pub fn recursos_opcionais() -> wgpu::Features {
    wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
}

/// Descrição do dispositivo para a engine inteira (render e solver na mesma placa). Serve ao
/// `device_descriptor` do eframe.
pub fn descricao_do_dispositivo(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor {
        label: Some("evengia"),
        required_features: adapter.features() & recursos_opcionais(),
        required_limits: Contexto::limites(adapter),
        ..Default::default()
    }
}

/// Cria o contexto de GPU sem janela na placa `nome` (ou [`VAR_PLACA`], ou a mais potente).
/// Respeita `WGPU_BACKEND`. Não o entrega ao solver: para isso, [`entregar`].
pub fn criar_contexto(nome: Option<&str>) -> Result<Arc<Contexto>, RenderError> {
    let instance = Contexto::instancia_padrao();
    let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
    let adaptadores = pollster::block_on(instance.enumerate_adapters(backends));
    let adapter =
        escolher_adaptador(&adaptadores, nome, None).map_err(RenderError::SemAdaptador)?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&descricao_do_dispositivo(&adapter)))
            .map_err(|e| RenderError::Dispositivo(e.to_string()))?;
    Ok(Contexto::de_partes(
        instance,
        adapter,
        Arc::new(device),
        Arc::new(queue),
    ))
}

/// Contexto sobre o dispositivo do eframe (`instance`, `adapter`, `device` e `queue` do
/// `egui_wgpu::RenderState`), já entregue ao solver. Crie o dispositivo com
/// [`descricao_do_dispositivo`] e chame isto antes de abrir a cena.
pub fn contexto_da_janela(
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Arc<Contexto> {
    let c = Contexto::de_partes(
        instance.clone(),
        adapter.clone(),
        Arc::new(device.clone()),
        Arc::new(queue.clone()),
    );
    entregar(&c);
    c
}

/// Faz o solver usar este contexto nos mundos abertos daqui em diante.
pub fn entregar(c: &Arc<Contexto>) {
    Contexto::definir_compartilhado(c.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(nome: &str, tipo: wgpu::DeviceType, backend: wgpu::Backend) -> Placa {
        Placa {
            nome: nome.into(),
            backend,
            tipo,
        }
    }

    #[test]
    fn mais_potente_nao_depende_da_ordem() {
        use wgpu::Backend::Vulkan;
        use wgpu::DeviceType::{DiscreteGpu, IntegratedGpu};
        let a = p("NVIDIA GeForce GTX 1660 SUPER", DiscreteGpu, Vulkan);
        let b = p("NVIDIA GeForce RTX 3080 Ti", DiscreteGpu, Vulkan);
        let c = p("Intel(R) UHD Graphics 770", IntegratedGpu, Vulkan);
        assert_eq!(escolher(&[a.clone(), b.clone(), c.clone()], None), Some(1));
        assert_eq!(escolher(&[b.clone(), c.clone(), a.clone()], None), Some(0));
        assert_eq!(escolher(&[c, a, b], Some("1660")), Some(1));
    }

    #[test]
    fn nome_errado_cai_na_mais_potente() {
        use wgpu::Backend::Dx12;
        use wgpu::DeviceType::{DiscreteGpu, IntegratedGpu};
        let v = [
            p("Intel(R) UHD Graphics", IntegratedGpu, Dx12),
            p("AMD Radeon RX 6800 XT", DiscreteGpu, Dx12),
        ];
        assert_eq!(escolher(&v, Some("voodoo")), Some(1));
        assert_eq!(escolher(&[], None), None);
    }
}
