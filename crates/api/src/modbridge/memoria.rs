//! Memória compartilhada com nome do Windows, para os mapeamentos que o SDK do ModBridge lê
//! (`Local\\ModBridge.Frames` e `Local\\ModBridge.Audio`). O nome é único por sessão do Windows: se já
//! existe, é de outro processo, e não se escreve na memória dele.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Mapeamento de memória com nome (só no Windows; fora dele a capacidade não é declarada).
#[cfg(windows)]
mod sistema {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileMappingW(
            arquivo: *mut c_void,
            seguranca: *const c_void,
            protecao: u32,
            alto: u32,
            baixo: u32,
            nome: *const u16,
        ) -> *mut c_void;
        fn MapViewOfFile(
            mapa: *mut c_void,
            acesso: u32,
            alto: u32,
            baixo: u32,
            bytes: usize,
        ) -> *mut c_void;
        fn UnmapViewOfFile(base: *const c_void) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    const PAGE_READWRITE: u32 = 4;
    const FILE_MAP_WRITE: u32 = 2;
    const FILE_MAP_READ: u32 = 4;
    const ERROR_ALREADY_EXISTS: u32 = 183;

    /// Memória compartilhada com nome, zerada. Soltar fecha.
    pub(super) struct Memoria {
        mapa: *mut c_void,
        base: NonNull<u8>,
    }

    // SAFETY: os ponteiros são do mapeamento, válido em qualquer thread até o `drop`; quem escreve
    // é um dono só (`Quadros` ou `Som`).
    unsafe impl Send for Memoria {}

    impl Memoria {
        pub(super) fn criar(nome: &str, bytes: usize) -> Result<Self, String> {
            let nome16: Vec<u16> = nome.encode_utf16().chain([0]).collect();
            // SAFETY: `nome16` termina em zero e vive até o fim das chamadas; o arquivo inválido
            // (−1) pede memória da paginação; os retornos são conferidos antes do uso e o erro é
            // lido logo depois da chamada.
            unsafe {
                let mapa = CreateFileMappingW(
                    -1isize as *mut c_void,
                    std::ptr::null(),
                    PAGE_READWRITE,
                    (bytes as u64 >> 32) as u32,
                    bytes as u32,
                    nome16.as_ptr(),
                );
                let erro = GetLastError();
                if mapa.is_null() {
                    return Err(format!("criar \"{nome}\": erro {erro} do Windows"));
                }
                if erro == ERROR_ALREADY_EXISTS {
                    CloseHandle(mapa);
                    return Err(format!(
                        "\"{nome}\" já está em uso (outro bridge capturando ou um leitor com a memória antiga aberta)"
                    ));
                }
                let base = MapViewOfFile(mapa, FILE_MAP_WRITE | FILE_MAP_READ, 0, 0, bytes);
                let Some(base) = NonNull::new(base.cast::<u8>()) else {
                    let erro = GetLastError();
                    CloseHandle(mapa);
                    return Err(format!("mapear \"{nome}\": erro {erro} do Windows"));
                };
                Ok(Self { mapa, base })
            }
        }

        pub(super) fn base(&self) -> *mut u8 {
            self.base.as_ptr()
        }
    }

    impl Drop for Memoria {
        fn drop(&mut self) {
            // SAFETY: os dois vieram de `criar` e são fechados uma vez só.
            unsafe {
                UnmapViewOfFile(self.base.as_ptr().cast());
                CloseHandle(self.mapa);
            }
        }
    }
}

#[cfg(not(windows))]
mod sistema {
    /// Fora do Windows não há o mapeamento que o SDK do host abre.
    pub(super) struct Memoria;

    impl Memoria {
        pub(super) fn criar(_nome: &str, _bytes: usize) -> Result<Self, String> {
            Err("a memória compartilhada do ModBridge só existe no Windows".into())
        }

        pub(super) fn base(&self) -> *mut u8 {
            std::ptr::null_mut()
        }
    }
}

/// Memória compartilhada zerada, com escritas conferidas. Soltar fecha.
pub(crate) struct Memoria {
    m: sistema::Memoria,
    bytes: usize,
}

impl Memoria {
    /// Cria o mapeamento; erro se o nome já existir.
    pub(crate) fn criar(nome: &str, bytes: usize) -> Result<Self, String> {
        Ok(Self {
            m: sistema::Memoria::criar(nome, bytes)?,
            bytes,
        })
    }

    /// Copia bytes para `em`.
    pub(crate) fn gravar(&self, em: usize, b: &[u8]) {
        assert!(em + b.len() <= self.bytes);
        // SAFETY: a faixa cabe no mapeamento (conferido acima), que vive em `self.m`; a origem é
        // memória do processo, então as faixas não se sobrepõem.
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), self.m.base().add(em), b.len()) }
    }

    /// Publica um inteiro de 32 bits (release): quem o lê vê tudo o que foi gravado antes.
    pub(crate) fn publicar32(&self, em: usize, v: u32) {
        assert!(em.is_multiple_of(4) && em + 4 <= self.bytes);
        // SAFETY: dentro do mapeamento, alinhado em 4 (ele começa numa página) e só acessado como
        // atômico por este processo.
        let a = unsafe { AtomicU32::from_ptr(self.m.base().add(em).cast()) };
        a.store(v.to_le(), Ordering::Release);
    }

    /// Como [`Memoria::publicar32`], de 64 bits.
    pub(crate) fn publicar64(&self, em: usize, v: u64) {
        assert!(em.is_multiple_of(8) && em + 8 <= self.bytes);
        // SAFETY: como em `publicar32`, alinhado em 8.
        let a = unsafe { AtomicU64::from_ptr(self.m.base().add(em).cast()) };
        a.store(v.to_le(), Ordering::Release);
    }

    /// Cópia de uma faixa, para os testes.
    #[cfg(all(test, windows))]
    pub(crate) fn ler(&self, em: usize, n: usize) -> Vec<u8> {
        assert!(em + n <= self.bytes);
        // SAFETY: a faixa cabe no mapeamento, sem escrita concorrente nos testes.
        unsafe { std::slice::from_raw_parts(self.m.base().add(em), n).to_vec() }
    }
}
