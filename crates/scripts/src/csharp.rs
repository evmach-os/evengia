//! C# no processo: o `evengia-scripthost` (compilação, recarga, `Evengia.Sdk`) carregado por [`crate::dotnet`]. As
//! estruturas daqui são as de `scripting/src/Evengia.Sdk/InProcessInvoker.cs`.

use crate::dotnet;
use api::EngineEvent;
use api::scripts::{
    Ambiente, Chamadas, Falha, MotorDeScripts, Resto, codificar_eventos, find_script_host,
};
use parking_lot::Mutex;
use std::ffi::c_void;
use std::path::PathBuf;
use std::time::Duration;

const TIPO: &str = "Evengia.ScriptHost.InProcessHost, evengia-scripthost";
/// `Unavailable` do gRPC.
const FORA_DO_AR: i32 = 14;

#[repr(C)]
struct Resposta {
    dados: *mut u8,
    tamanho: usize,
    capacidade: usize,
}

#[repr(C)]
struct Nativo {
    contexto: *const Contexto,
    metodo: extern "system" fn(*const u8, i32) -> i32,
    chamar: extern "system" fn(*const Contexto, i32, *const u8, i32, i32, *mut Resposta) -> i32,
    soltar: extern "system" fn(*mut Resposta),
    acordar: extern "system" fn(*const Contexto),
    comecar: extern "system" fn(*const Contexto, i32, *const u8, i32, i32) -> *mut Resto,
    terminar: extern "system" fn(*mut Resto, *mut Resposta) -> i32,
}

/// O que o C# recebe de volta em cada chamada. Fica na memória até o fim do processo (poucos bytes por projeto aberto):
/// uma tarefa esquecida por um script pode chamar depois do fim, e aí ouve que a engine fechou.
struct Contexto(Mutex<Option<Chamadas>>);

impl Contexto {
    fn chamadas(p: *const Contexto) -> Option<Chamadas> {
        // SAFETY: `p` vem de `Box::leak` e nunca é solto.
        unsafe { &*p }.0.lock().clone()
    }
}

/// # Safety
/// `p` aponta para `n` bytes legíveis durante o uso (ou `n` é 0).
unsafe fn bytes<'a>(p: *const u8, n: i32) -> &'a [u8] {
    if p.is_null() || n <= 0 {
        &[]
    } else {
        // SAFETY: garantido por quem chama.
        unsafe { std::slice::from_raw_parts(p, n as usize) }
    }
}

extern "system" fn metodo(nome: *const u8, n: i32) -> i32 {
    // SAFETY: o C# fixa o texto durante a chamada.
    std::str::from_utf8(unsafe { bytes(nome, n) })
        .ok()
        .and_then(Chamadas::metodo)
        .map_or(-1, |i| i as i32)
}

extern "system" fn chamar(
    contexto: *const Contexto,
    metodo: i32,
    pedido: *const u8,
    n: i32,
    prazo_ms: i32,
    resposta: *mut Resposta,
) -> i32 {
    responder(comecada(contexto, metodo, pedido, n, prazo_ms)(), resposta)
}

fn comecada(
    contexto: *const Contexto,
    metodo: i32,
    pedido: *const u8,
    n: i32,
    prazo_ms: i32,
) -> Resto {
    let Some(c) = Contexto::chamadas(contexto) else {
        return Box::new(|| {
            Err(Falha {
                codigo: FORA_DO_AR,
                mensagem: "a engine fechou".into(),
            })
        });
    };
    c.comecar(
        metodo.max(0) as usize,
        // SAFETY: o C# fixa o pedido durante a chamada.
        unsafe { bytes(pedido, n) },
        Duration::from_millis(prazo_ms.max(1) as u64),
    )
}

/// Primeira parte de uma chamada ([`Chamadas::comecar`]). O C# passa o que volta a [`terminar`], uma vez.
extern "system" fn comecar(
    contexto: *const Contexto,
    metodo: i32,
    pedido: *const u8,
    n: i32,
    prazo_ms: i32,
) -> *mut Resto {
    Box::into_raw(Box::new(comecada(contexto, metodo, pedido, n, prazo_ms)))
}

extern "system" fn terminar(resto: *mut Resto, resposta: *mut Resposta) -> i32 {
    // SAFETY: vem de `comecar` e é usado uma vez.
    let resto = unsafe { Box::from_raw(resto) };
    responder(resto(), resposta)
}

fn responder(r: Result<Vec<u8>, Falha>, resposta: *mut Resposta) -> i32 {
    let (codigo, corpo) = match r {
        Ok(b) => (0, b),
        Err(f) => (f.codigo, f.mensagem.into_bytes()),
    };
    let mut corpo = std::mem::ManuallyDrop::new(corpo);
    // SAFETY: `resposta` é uma variável do C#, viva durante a chamada.
    unsafe {
        *resposta = Resposta {
            dados: corpo.as_mut_ptr(),
            tamanho: corpo.len(),
            capacidade: corpo.capacity(),
        };
    }
    codigo
}

extern "system" fn soltar(r: *mut Resposta) {
    // SAFETY: a resposta é a de `chamar`, ou a zerada de quem falhou antes dela, e é solta uma vez.
    unsafe {
        if !(*r).dados.is_null() {
            drop(Vec::from_raw_parts(
                (*r).dados,
                (*r).tamanho,
                (*r).capacidade,
            ));
            (*r).dados = std::ptr::null_mut();
        }
    }
}

extern "system" fn acordar(contexto: *const Contexto) {
    if let Some(c) = Contexto::chamadas(contexto) {
        c.acordar();
    }
}

type Abrir = unsafe extern "system" fn(*const Nativo, *const u8, i32, i32) -> isize;
type Rodar = unsafe extern "system" fn(isize, *const u8, i32, i32);
type Fechar = unsafe extern "system" fn(isize);

/// Scripts C# de um projeto.
pub struct CSharp {
    host: isize,
    rodar: Rodar,
    fechar: Fechar,
    contexto: &'static Contexto,
    eventos: Vec<u8>,
}

impl CSharp {
    /// Sobe o .NET (na primeira vez) e começa a carregar os scripts, sem esperar.
    pub fn abrir(a: Ambiente) -> Result<Self, String> {
        let d = dotnet::ligar(&pasta_do_host(&a.pasta)?)?;
        // SAFETY: as assinaturas são as dos métodos de `InProcessHost`.
        let (abrir, rodar, fechar) = unsafe {
            (
                std::mem::transmute::<*mut c_void, Abrir>(d.funcao(TIPO, "Open")?),
                std::mem::transmute::<*mut c_void, Rodar>(d.funcao(TIPO, "Run")?),
                std::mem::transmute::<*mut c_void, Fechar>(d.funcao(TIPO, "Close")?),
            )
        };
        std::fs::create_dir_all(&a.pasta).map_err(|e| format!("{}: {e}", a.pasta.display()))?;
        let contexto: &'static Contexto =
            Box::leak(Box::new(Contexto(Mutex::new(Some(a.chamadas)))));
        let nativo = Nativo {
            contexto,
            metodo,
            chamar,
            soltar,
            acordar,
            comecar,
            terminar,
        };
        let pasta = a.pasta.to_string_lossy();
        // SAFETY: o C# copia a estrutura e o texto antes de voltar.
        let host = unsafe {
            abrir(
                &nativo,
                pasta.as_ptr(),
                pasta.len() as i32,
                a.tempo_maximo.as_millis() as i32,
            )
        };
        if host == 0 {
            contexto.0.lock().take();
            return Err("o host de scripts C# não abriu".into());
        }
        Ok(Self {
            host,
            rodar,
            fechar,
            contexto,
            eventos: Vec::new(),
        })
    }
}

impl MotorDeScripts for CSharp {
    fn nome(&self) -> String {
        "scripts C#".into()
    }

    fn rodar(&mut self, eventos: &[EngineEvent], orcamento: Option<Duration>) {
        self.eventos.clear();
        codificar_eventos(eventos, &mut self.eventos);
        // SAFETY: host aberto; o C# copia os eventos antes de voltar.
        unsafe {
            (self.rodar)(
                self.host,
                self.eventos.as_ptr(),
                self.eventos.len() as i32,
                orcamento.map_or(-1, |o| o.as_micros() as i32),
            )
        };
    }

    fn parar(&mut self) {
        if self.host != 0 {
            // SAFETY: host aberto, fechado uma vez.
            unsafe { (self.fechar)(self.host) };
            self.host = 0;
            self.contexto.0.lock().take();
        }
    }
}

impl Drop for CSharp {
    fn drop(&mut self) {
        self.parar();
    }
}

/// Pasta com `evengia-scripthost.dll`: a dos próprios scripts (jogo exportado) ou a da instalação.
fn pasta_do_host(scripts: &std::path::Path) -> Result<PathBuf, String> {
    let dll = |p: &std::path::Path| p.join("evengia-scripthost.dll").is_file();
    if dll(scripts) {
        return Ok(scripts.to_path_buf());
    }
    find_script_host()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .filter(|p| dll(p))
        .ok_or_else(|| {
            "host de scripts C# (evengia-scripthost.dll) não encontrado: compile scripting/ ou defina EVENGIA_SCRIPTHOST"
                .into()
        })
}
