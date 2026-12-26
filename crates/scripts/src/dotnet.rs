//! O .NET dentro do processo, pela API nativa de hospedagem (`hostfxr`): serve a instalação autocontida (o .NET ao lado
//! do `evengia-scripthost`, como na distribuição e no jogo exportado) e a do sistema (.NET 10). Só um .NET por processo:
//! sobe na primeira vez e fica até o fim.

use libloading::Library;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;

#[cfg(windows)]
type Letra = u16;
#[cfg(not(windows))]
type Letra = u8;

#[cfg(windows)]
const HOSTFXR: &str = "hostfxr.dll";
#[cfg(target_os = "linux")]
const HOSTFXR: &str = "libhostfxr.so";
#[cfg(target_os = "macos")]
const HOSTFXR: &str = "libhostfxr.dylib";

/// `hdt_get_function_pointer`.
const PEDE_FUNCAO: i32 = 6;
/// `UNMANAGEDCALLERSONLY_METHOD`.
const NAO_GERENCIADO: *const Letra = usize::MAX as *const Letra;

#[repr(C)]
struct Parametros {
    tamanho: usize,
    host: *const Letra,
    raiz: *const Letra,
}

type Inicializar =
    unsafe extern "C" fn(i32, *const *const Letra, *const Parametros, *mut *mut c_void) -> i32;
type PedirDelegado = unsafe extern "C" fn(*mut c_void, i32, *mut *mut c_void) -> i32;
type DefinirAviso = unsafe extern "C" fn(Option<extern "C" fn(*const Letra)>) -> *mut c_void;
type PedirFuncao = unsafe extern "system" fn(
    *const Letra,
    *const Letra,
    *const Letra,
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
) -> i32;

/// O .NET no ar, com o `evengia-scripthost` carregado.
pub struct DotNet {
    pasta: PathBuf,
    pedir_funcao: PedirFuncao,
}

static NO_AR: OnceLock<Result<DotNet, String>> = OnceLock::new();

/// Sobe o .NET com o host da pasta dada, ou devolve o que já está no ar.
pub fn ligar(pasta: &Path) -> Result<&'static DotNet, String> {
    let d = NO_AR
        .get_or_init(|| subir(pasta))
        .as_ref()
        .map_err(Clone::clone)?;
    if d.pasta != pasta {
        tracing::debug!(
            "o .NET deste processo já usa o host de {}; o de {} não entra",
            d.pasta.display(),
            pasta.display()
        );
    }
    Ok(d)
}

impl DotNet {
    /// Ponteiro de um método `[UnmanagedCallersOnly]`.
    pub fn funcao(&self, tipo: &str, metodo: &str) -> Result<*mut c_void, String> {
        let (t, m) = (texto(tipo), texto(metodo));
        let mut f = null_mut();
        // SAFETY: textos terminados em zero, vivos durante a chamada; a função é a do runtime no ar.
        let r = unsafe {
            (self.pedir_funcao)(
                t.as_ptr(),
                m.as_ptr(),
                NAO_GERENCIADO,
                null_mut(),
                null_mut(),
                &mut f,
            )
        };
        if r < 0 || f.is_null() {
            return Err(format!(
                "{tipo}.{metodo} não encontrado no host C# (0x{r:08x})"
            ));
        }
        Ok(f)
    }
}

fn texto(s: &str) -> Vec<Letra> {
    #[cfg(windows)]
    let mut v: Vec<Letra> = s.encode_utf16().collect();
    #[cfg(not(windows))]
    let mut v: Vec<Letra> = s.bytes().collect();
    v.push(0);
    v
}

fn caminho(p: &Path) -> Vec<Letra> {
    texto(&p.to_string_lossy())
}

/// Mensagens de erro do hostfxr (por exemplo, falta do .NET 10).
extern "C" fn aviso(m: *const Letra) {
    if m.is_null() {
        return;
    }
    // SAFETY: o hostfxr passa um texto terminado em zero, válido durante a chamada.
    let s = unsafe {
        let mut n = 0;
        while *m.add(n) != 0 {
            n += 1;
        }
        std::slice::from_raw_parts(m, n)
    };
    #[cfg(windows)]
    let s = String::from_utf16_lossy(s);
    #[cfg(not(windows))]
    let s = String::from_utf8_lossy(s);
    if !s.trim().is_empty() {
        tracing::warn!(".NET: {}", s.trim());
    }
}

/// Versão numérica de uma pasta (`10.0.13`), para escolher a maior.
fn versao(p: &Path) -> Vec<u32> {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .split(['.', '-'])
        .map_while(|x| x.parse().ok())
        .collect()
}

/// `hostfxr` e a raiz do .NET dele.
fn procurar(pasta: &Path) -> Result<(PathBuf, PathBuf), String> {
    let ao_lado = pasta.join(HOSTFXR);
    if ao_lado.is_file() {
        return Ok((ao_lado, pasta.to_path_buf()));
    }
    let mut raizes: Vec<PathBuf> = std::env::var_os("DOTNET_ROOT")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if let Some(p) = std::env::var_os("ProgramFiles") {
        raizes.push(PathBuf::from(p).join("dotnet"));
    }
    raizes.extend(
        [
            "/usr/share/dotnet",
            "/usr/lib/dotnet",
            "/usr/local/share/dotnet",
        ]
        .map(PathBuf::from),
    );
    if let Some(p) = std::env::var_os("PATH") {
        raizes.extend(
            std::env::split_paths(&p)
                .filter(|d| d.join("dotnet.exe").is_file() || d.join("dotnet").is_file()),
        );
    }
    for raiz in raizes {
        let Ok(versoes) = std::fs::read_dir(raiz.join("host").join("fxr")) else {
            continue;
        };
        let maior = versoes
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join(HOSTFXR).is_file())
            .max_by_key(|p| versao(p));
        if let Some(p) = maior {
            return Ok((p.join(HOSTFXR), raiz));
        }
    }
    Err("o .NET 10 não está nesta máquina, e o host de scripts não o traz (https://dotnet.microsoft.com/download)".into())
}

fn subir(pasta: &Path) -> Result<DotNet, String> {
    let dll = pasta.join("evengia-scripthost.dll");
    let (hostfxr, raiz) = procurar(pasta)?;
    // SAFETY: biblioteca oficial do .NET; as assinaturas são as de `hostfxr.h`.
    unsafe {
        let lib = Library::new(&hostfxr).map_err(|e| format!("{}: {e}", hostfxr.display()))?;
        let falta = |e: libloading::Error| format!("{}: {e}", hostfxr.display());
        let inicializar: Inicializar = *lib
            .get(b"hostfxr_initialize_for_dotnet_command_line\0")
            .map_err(falta)?;
        let delegado: PedirDelegado = *lib.get(b"hostfxr_get_runtime_delegate\0").map_err(falta)?;
        let definir_aviso: DefinirAviso = *lib.get(b"hostfxr_set_error_writer\0").map_err(falta)?;
        // o .NET não descarrega: a biblioteca fica até o fim do processo
        std::mem::forget(lib);
        definir_aviso(Some(aviso));

        let (app, host, raiz) = (
            caminho(&dll),
            caminho(&dll.with_extension("exe")),
            caminho(&raiz),
        );
        let parametros = Parametros {
            tamanho: size_of::<Parametros>(),
            host: host.as_ptr(),
            raiz: raiz.as_ptr(),
        };
        let argumentos = [app.as_ptr()];
        let mut contexto = null_mut();
        let r = inicializar(1, argumentos.as_ptr(), &parametros, &mut contexto);
        if r < 0 || contexto.is_null() {
            return Err(format!(
                "o .NET não subiu com {} (0x{r:08x}); precisa do .NET 10",
                dll.display()
            ));
        }
        let mut f: *mut c_void = null_mut();
        let r = delegado(contexto, PEDE_FUNCAO, &mut f);
        if r < 0 || f.is_null() {
            return Err(format!("o .NET não carregou {} (0x{r:08x})", dll.display()));
        }
        Ok(DotNet {
            pasta: pasta.to_path_buf(),
            pedir_funcao: std::mem::transmute::<*mut c_void, PedirFuncao>(f),
        })
    }
}
