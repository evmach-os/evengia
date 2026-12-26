//! Quem controla o jogo ainda está lá? Um jogo aberto por um programa não pode sobrar na tela depois que ele
//! morre: sem conexão, ou com o processo dono encerrado, por mais de [`TOLERANCIA`], ele fecha sozinho.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Quanto tempo o jogo espera por quem o controla.
pub const TOLERANCIA: Duration = Duration::from_secs(30);

#[derive(Debug)]
struct Estado {
    conectados: usize,
    /// Desde quando não há ninguém (o começo conta: quem abriu tem de se apresentar).
    vazio_desde: Instant,
}

/// Clientes identificados no canal agora.
#[derive(Clone, Debug)]
pub struct Presenca(Arc<Mutex<Estado>>);

impl Default for Presenca {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Estado {
            conectados: 0,
            vazio_desde: Instant::now(),
        })))
    }
}

/// Uma conexão identificada, até sair de escopo.
#[derive(Debug)]
pub(super) struct Presente(Presenca);

impl Presenca {
    fn estado(&self) -> MutexGuard<'_, Estado> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn entrar(&self) -> Presente {
        self.estado().conectados += 1;
        Presente(self.clone())
    }

    /// Há quanto tempo não há cliente (zero com algum ligado).
    pub fn ausente_ha(&self) -> Duration {
        let e = self.estado();
        if e.conectados > 0 {
            Duration::ZERO
        } else {
            e.vazio_desde.elapsed()
        }
    }
}

impl Drop for Presente {
    fn drop(&mut self) {
        let mut e = self.0.estado();
        e.conectados -= 1;
        e.vazio_desde = Instant::now();
    }
}

/// O processo que abriu o jogo. Guarda o próprio processo, e não só o número, que o sistema reaproveita.
#[derive(Debug)]
pub struct Dono {
    #[cfg(windows)]
    processo: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn OpenProcess(acesso: u32, herdar: i32, pid: u32) -> *mut c_void;
        pub fn WaitForSingleObject(objeto: *mut c_void, ms: u32) -> u32;
    }
    pub const SYNCHRONIZE: u32 = 0x0010_0000;
    pub const WAIT_OBJECT_0: u32 = 0;
}

impl Dono {
    /// O processo `pid`; `None` se ele não existe.
    #[cfg(windows)]
    pub fn novo(pid: u32) -> Option<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        // SAFETY: argumentos por valor; o objeto devolvido é nosso e o `OwnedHandle` o fecha.
        unsafe {
            let h = win32::OpenProcess(win32::SYNCHRONIZE, 0, pid);
            (!h.is_null()).then(|| Self {
                processo: OwnedHandle::from_raw_handle(h.cast()),
            })
        }
    }

    /// Fora do Windows, a conexão é o único sinal.
    #[cfg(not(windows))]
    pub fn novo(_pid: u32) -> Option<Self> {
        Some(Self {})
    }

    /// Ainda roda.
    pub fn vivo(&self) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: o objeto está aberto enquanto `self` existe; sem espera.
            let r = unsafe { win32::WaitForSingleObject(self.processo.as_raw_handle().cast(), 0) };
            r != win32::WAIT_OBJECT_0
        }
        #[cfg(not(windows))]
        {
            true
        }
    }
}

/// Espera, na thread de quem chama, até o jogo ficar sem dono por `tolerancia`; devolve o motivo.
pub fn esperar_abandono(
    presenca: &Presenca,
    pid_dono: Option<u32>,
    tolerancia: Duration,
) -> &'static str {
    let dono = pid_dono.map(Dono::novo);
    let mut morto_desde: Option<Instant> = None;
    let passo = (tolerancia / 20).clamp(Duration::from_millis(10), Duration::from_secs(1));
    loop {
        if presenca.ausente_ha() >= tolerancia {
            return "quem controlava o jogo se desligou";
        }
        let morto = dono
            .as_ref()
            .is_some_and(|d| !d.as_ref().is_some_and(Dono::vivo));
        if !morto {
            morto_desde = None;
        } else if morto_desde.get_or_insert_with(Instant::now).elapsed() >= tolerancia {
            return "o programa que abriu o jogo terminou";
        }
        std::thread::sleep(passo);
    }
}
