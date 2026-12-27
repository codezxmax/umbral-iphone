//! Interfaz limpia y enchufable para el proveedor FairPlay (`/fp-setup` y descifrado de `ekey`).
//!
//! Soporta dos modos sin dependencias externas:
//! 1. `DllFairPlayProvider`: carga automáticamente `fairplay.dll` mediante Win32
//!    `LoadLibraryW` / `GetProcAddress` (ver `fairplay_abi.h` para la ABI C).
//! 2. `UnconfiguredFairPlay`: modo de respaldo cuando `fairplay.dll` no está presente.

use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};

pub trait FairPlayProvider: Send {
    /// Procesa una petición `POST /fp-setup` (etapa 1: 16 bytes -> 142 bytes; etapa 2: 164 bytes -> 32 bytes).
    fn setup_stage(&mut self, request: &[u8]) -> Result<Vec<u8>, String>;

    /// Descifra la clave `ekey` (72 bytes) recibida en `SETUP` y devuelve la clave AES-128 de 16 bytes.
    fn decrypt_ekey(&self, ekey: &[u8]) -> Result<[u8; 16], String>;

    /// Reinicia el estado interno al desconectarse el cliente.
    fn reset(&mut self);
}

/// Implementación por defecto cuando no hay un proveedor FairPlay conectado.
#[derive(Default)]
pub struct UnconfiguredFairPlay;

impl FairPlayProvider for UnconfiguredFairPlay {
    fn setup_stage(&mut self, request: &[u8]) -> Result<Vec<u8>, String> {
        let stage = request.get(6).copied().unwrap_or(0);
        Err(format!(
            "El iPhone solicitó FairPlay DRM (/fp-setup etapa {}, {} bytes). \
             Coloca `fairplay.dll` junto al ejecutable (ver fairplay_abi.h) para activar el video.",
            stage,
            request.len()
        ))
    }

    fn decrypt_ekey(&self, _ekey: &[u8]) -> Result<[u8; 16], String> {
        Err("fairplay.dll no cargada: no se puede descifrar ekey.".into())
    }

    fn reset(&mut self) {}
}

// ============================================================================
// Cargador dinámico de `fairplay.dll` mediante Win32 FFI (0 crates)
// ============================================================================

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> isize;
    fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    fn FreeLibrary(h_lib_module: isize) -> i32;
}

type FnFpCreate = unsafe extern "C" fn() -> *mut c_void;
type FnFpDestroy = unsafe extern "C" fn(*mut c_void);
type FnFpReset = unsafe extern "C" fn(*mut c_void);
type FnFpSetup = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u8, usize) -> c_int;
type FnFpDecryptEkey = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u8) -> c_int;

pub struct DllFairPlayProvider {
    module: isize,
    ctx: *mut c_void,
    fn_destroy: FnFpDestroy,
    fn_reset: Option<FnFpReset>,
    fn_setup: FnFpSetup,
    fn_decrypt_ekey: FnFpDecryptEkey,
    loaded_path: PathBuf,
}

unsafe impl Send for DllFairPlayProvider {}

impl DllFairPlayProvider {
    pub fn loaded_path(&self) -> &Path {
        &self.loaded_path
    }

    /// Intenta cargar una DLL con la ABI definida en `fairplay_abi.h`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let module = LoadLibraryW(wide.as_ptr());
            if module == 0 {
                return Err(format!("No se pudo cargar '{}'", path.display()));
            }

            let load_sym = |name: &[u8]| -> Result<*const c_void, String> {
                let ptr = GetProcAddress(module, name.as_ptr());
                if ptr.is_null() {
                    let sym = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]);
                    Err(format!(
                        "La DLL '{}' no exporta el símbolo requerido '{}'",
                        path.display(),
                        sym
                    ))
                } else {
                    Ok(ptr)
                }
            };

            let p_create = match load_sym(b"fp_create\0") {
                Ok(p) => p,
                Err(e) => {
                    FreeLibrary(module);
                    return Err(e);
                }
            };
            let p_destroy = match load_sym(b"fp_destroy\0") {
                Ok(p) => p,
                Err(e) => {
                    FreeLibrary(module);
                    return Err(e);
                }
            };
            let p_setup = match load_sym(b"fp_setup\0") {
                Ok(p) => p,
                Err(e) => {
                    FreeLibrary(module);
                    return Err(e);
                }
            };
            let p_decrypt = match load_sym(b"fp_decrypt_ekey\0") {
                Ok(p) => p,
                Err(e) => {
                    FreeLibrary(module);
                    return Err(e);
                }
            };
            let p_reset = GetProcAddress(module, b"fp_reset\0".as_ptr());

            let fn_create: FnFpCreate = std::mem::transmute(p_create);
            let fn_destroy: FnFpDestroy = std::mem::transmute(p_destroy);
            let fn_setup: FnFpSetup = std::mem::transmute(p_setup);
            let fn_decrypt_ekey: FnFpDecryptEkey = std::mem::transmute(p_decrypt);
            let fn_reset: Option<FnFpReset> = if p_reset.is_null() {
                None
            } else {
                Some(std::mem::transmute(p_reset))
            };

            let ctx = fn_create();
            if ctx.is_null() {
                FreeLibrary(module);
                return Err(format!("fp_create() devolvió NULL en '{}'", path.display()));
            }

            Ok(Self {
                module,
                ctx,
                fn_destroy,
                fn_reset,
                fn_setup,
                fn_decrypt_ekey,
                loaded_path: path.to_path_buf(),
            })
        }
    }
}

impl FairPlayProvider for DllFairPlayProvider {
    fn setup_stage(&mut self, request: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = vec![0u8; 512];
        let written = unsafe {
            (self.fn_setup)(
                self.ctx,
                request.as_ptr(),
                request.len(),
                out.as_mut_ptr(),
                out.len(),
            )
        };
        if written <= 0 || (written as usize) > out.len() {
            return Err(format!("fp_setup() devolvió código de error {}", written));
        }
        out.truncate(written as usize);
        Ok(out)
    }

    fn decrypt_ekey(&self, ekey: &[u8]) -> Result<[u8; 16], String> {
        let mut key = [0u8; 16];
        let rc = unsafe {
            (self.fn_decrypt_ekey)(self.ctx, ekey.as_ptr(), ekey.len(), key.as_mut_ptr())
        };
        if rc != 0 {
            return Err(format!("fp_decrypt_ekey() devolvió código de error {}", rc));
        }
        Ok(key)
    }

    fn reset(&mut self) {
        if let Some(f) = self.fn_reset {
            unsafe { f(self.ctx) };
        }
    }
}

impl Drop for DllFairPlayProvider {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                (self.fn_destroy)(self.ctx);
                self.ctx = std::ptr::null_mut();
            }
            if self.module != 0 {
                FreeLibrary(self.module);
                self.module = 0;
            }
        }
    }
}

/// Busca y carga `fairplay.dll` automáticamente (por CLI, junto al `.exe` o en el directorio actual).
///
/// Sin DLL utilizable devuelve el proveedor de respaldo y, si había una pero no cargó, el motivo.
pub fn load_default_provider(
    explicit_path: Option<&str>,
) -> (Box<dyn FairPlayProvider>, Result<PathBuf, Option<String>>) {
    let mut failure = None;
    let mut candidates = Vec::new();
    if let Some(p) = explicit_path {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("fairplay.dll"));
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("Umbral iPhone").join("fairplay.dll"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Umbral iPhone").join("fairplay.dll"));
    }
    candidates.push(PathBuf::from("fairplay.dll"));

    for path in candidates {
        if path.exists() {
            match DllFairPlayProvider::load(&path) {
                Ok(prov) => {
                    let loaded = prov.loaded_path().to_path_buf();
                    return (Box::new(prov), Ok(loaded));
                }
                Err(e) => {
                    eprintln!("[FairPlay] Error cargando {}: {}", path.display(), e);
                    failure.get_or_insert(e);
                }
            }
        }
    }

    (Box::new(UnconfiguredFairPlay), Err(failure))
}
