//! Instância, adaptador, dispositivo e fila compartilháveis entre o solver e o render.
//!
//! O render pode criar o contexto (com a superfície da janela) e entregá-lo com
//! [`Contexto::definir_compartilhado`] antes de abrir a cena; sem isso o solver cria o próprio na
//! primeira vez e o render pode pegá-lo com [`Contexto::compartilhado`]. Quem cria o dispositivo por
//! fora (eframe) usa [`Contexto::limites`] para pedir os limites de que o solver precisa e
//! [`Contexto::de_partes`].

use super::GpuError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// O que pedir ao criar um [`Contexto`].
#[derive(Debug, Default)]
pub struct OpcoesContexto<'a> {
    /// Trecho do nome da placa (sem diferenciar maiúsculas). `None` = a de alto desempenho.
    pub placa: Option<String>,
    /// Recursos ligados quando a placa os tem (ex.: carimbos de tempo do render).
    pub recursos: wgpu::Features,
    /// Superfície com que o adaptador precisa ser compatível.
    pub superficie: Option<&'a wgpu::Surface<'a>>,
    /// Instância já criada (obrigatória quando há superfície: ela pertence à instância).
    pub instancia: Option<wgpu::Instance>,
}

/// Placa em uso, com tudo o que o solver e o render precisam para dividi-la.
#[derive(Debug)]
pub struct Contexto {
    /// Instância.
    pub instancia: wgpu::Instance,
    /// Adaptador.
    pub adaptador: wgpu::Adapter,
    /// Dispositivo.
    pub dispositivo: Arc<wgpu::Device>,
    /// Fila (a mesma para o passo e o quadro: a ordem de envio é a de execução).
    pub fila: Arc<wgpu::Queue>,
    /// Dados do adaptador (nome, backend, tipo).
    pub info: wgpu::AdapterInfo,
    perdido: Arc<AtomicBool>,
}

static COMPARTILHADO: Mutex<Option<Arc<Contexto>>> = Mutex::new(None);
/// O contexto do processo foi entregue por quem desenha.
static DO_DESENHO: AtomicBool = AtomicBool::new(false);

impl Contexto {
    /// Instância sem a validação de despacho indireto do wgpu (uma passada extra por despacho): os
    /// argumentos indiretos do solver são calculados aqui e nunca passam do limite.
    pub fn instancia_padrao() -> wgpu::Instance {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        desc.flags
            .remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        wgpu::Instance::new(desc)
    }

    /// Limites a pedir ao criar o dispositivo: os do adaptador (o solver usa mais buffers por
    /// estágio e buffers maiores que o padrão).
    pub fn limites(adaptador: &wgpu::Adapter) -> wgpu::Limits {
        adaptador.limits()
    }

    /// Nomes das placas disponíveis, na ordem do sistema.
    pub fn placas() -> Vec<String> {
        pollster::block_on(Self::instancia_padrao().enumerate_adapters(wgpu::Backends::PRIMARY))
            .iter()
            .map(|a| a.get_info().name)
            .collect()
    }

    /// Cria o contexto (bloqueia até pronto). Sem placa, devolve [`GpuError::NoAdapter`].
    pub fn novo(op: OpcoesContexto<'_>) -> Result<Arc<Self>, GpuError> {
        let instancia = op.instancia.unwrap_or_else(Self::instancia_padrao);
        let adaptador = match &op.placa {
            Some(nome) => {
                let alvo = nome.to_lowercase();
                let todos =
                    pollster::block_on(instancia.enumerate_adapters(wgpu::Backends::PRIMARY));
                todos
                    .into_iter()
                    .find(|a| {
                        a.get_info().name.to_lowercase().contains(&alvo)
                            && op.superficie.is_none_or(|s| a.is_surface_supported(s))
                    })
                    .ok_or_else(|| {
                        GpuError::NoAdapter(format!("placa \"{nome}\" não encontrada"))
                    })?
            }
            None => pollster::block_on(instancia.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: op.superficie,
                apply_limit_buckets: false,
            }))
            .map_err(|e| GpuError::NoAdapter(e.to_string()))?,
        };
        let (dispositivo, fila) =
            pollster::block_on(adaptador.request_device(&wgpu::DeviceDescriptor {
                label: Some("evengia"),
                required_features: adaptador.features() & op.recursos,
                required_limits: Self::limites(&adaptador),
                ..Default::default()
            }))
            .map_err(|e| GpuError::Device(e.to_string()))?;
        Ok(Self::de_partes(
            instancia,
            adaptador,
            Arc::new(dispositivo),
            Arc::new(fila),
        ))
    }

    /// Contexto sobre um dispositivo criado por fora (eframe, janela própria).
    pub fn de_partes(
        instancia: wgpu::Instance,
        adaptador: wgpu::Adapter,
        dispositivo: Arc<wgpu::Device>,
        fila: Arc<wgpu::Queue>,
    ) -> Arc<Self> {
        let perdido = Arc::new(AtomicBool::new(false));
        let p = perdido.clone();
        dispositivo.set_device_lost_callback(move |motivo, texto| {
            if !matches!(motivo, wgpu::DeviceLostReason::Destroyed) {
                tracing::error!("placa perdida ({motivo:?}): {texto}");
            }
            p.store(true, Ordering::SeqCst);
        });
        let info = adaptador.get_info();
        Arc::new(Self {
            instancia,
            adaptador,
            dispositivo,
            fila,
            info,
            perdido,
        })
    }

    /// A placa foi perdida (driver reiniciado, removida): o contexto não serve mais.
    pub fn perdido(&self) -> bool {
        self.perdido.load(Ordering::SeqCst)
    }

    /// Contexto do processo, se alguém já o criou ou entregou.
    pub fn compartilhado() -> Option<Arc<Self>> {
        COMPARTILHADO
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Entrega o contexto do processo (o do render). Mundos já enviados continuam no contexto em que
    /// foram criados; chame antes de [`super::enable_shared`].
    pub fn definir_compartilhado(ctx: Arc<Self>) {
        *COMPARTILHADO.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
        DO_DESENHO.store(true, Ordering::SeqCst);
    }

    /// A placa do processo também desenha: quem desenha entregou o contexto.
    pub fn do_desenho() -> bool {
        DO_DESENHO.load(Ordering::SeqCst)
    }

    /// Contexto do processo, criado com as opções padrão se ainda não houver (ou se o anterior
    /// tiver sido perdido).
    pub fn compartilhado_ou_novo() -> Result<Arc<Self>, GpuError> {
        let mut g = COMPARTILHADO.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = g.as_ref().filter(|c| !c.perdido()) {
            return Ok(c.clone());
        }
        let c = Self::novo(OpcoesContexto::default())?;
        *g = Some(c.clone());
        Ok(c)
    }
}
