//! Interfaz limpia y enchufable para el proveedor FairPlay (`/fp-setup` y descifrado de `ekey`).
//!
//! `DllFairPlayProvider` carga `fairplay.dll` mediante Win32 `LoadLibraryW` / `GetProcAddress`, sin
//! dependencias externas (ver `fairplay_abi.h` para la ABI C). `Finder` la busca, e `install` guarda
//! la que elija el usuario.

use crate::config::appdata_dir;
use std::ffi::{c_int, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Los errores de `fairplay.dll` son un detalle técnico corto, sin idioma (ej. `fp_setup() = -3`): la
/// ventana les agrega la explicación traducida.
pub trait FairPlayProvider: Send {
    /// Procesa una petición `POST /fp-setup` (etapa 1: 16 bytes -> 142 bytes; etapa 2: 164 bytes -> 32 bytes).
    fn setup_stage(&mut self, request: &[u8]) -> Result<Vec<u8>, String>;

    /// Descifra la clave `ekey` (72 bytes) recibida en `SETUP` y devuelve la clave AES-128 de 16 bytes.
    fn decrypt_ekey(&self, ekey: &[u8]) -> Result<[u8; 16], String>;

    /// Reinicia el estado interno al desconectarse el cliente.
    fn reset(&mut self);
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
}

unsafe impl Send for DllFairPlayProvider {}

impl DllFairPlayProvider {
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
                return Err(format!("LoadLibrary: {}", std::io::Error::last_os_error()));
            }

            let load_sym = |name: &[u8]| -> Result<*const c_void, String> {
                let ptr = GetProcAddress(module, name.as_ptr());
                if ptr.is_null() {
                    let sym = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]);
                    Err(format!("GetProcAddress: {}", sym))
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
                return Err("fp_create() = NULL".into());
            }

            Ok(Self {
                module,
                ctx,
                fn_destroy,
                fn_reset,
                fn_setup,
                fn_decrypt_ekey,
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
            return Err(format!("fp_setup() = {}", written));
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
            return Err(format!("fp_decrypt_ekey() = {}", rc));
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

const DLL_NAME: &str = "fairplay.dll";

/// Busca `fairplay.dll` tantas veces como haga falta: puede aparecer con la app ya abierta.
pub struct Finder {
    places: Vec<PathBuf>,
    /// Las que ya fallaron, con su tamaño y fecha: no se reintentan mientras no cambien.
    rejected: Vec<(PathBuf, (u64, Option<SystemTime>), String)>,
}

impl Finder {
    /// Lugares, en orden: el indicado al abrir la app, junto al `.exe`, los datos de usuario de la app
    /// y la carpeta desde la que se abrió. Se fijan aquí: la carpeta actual cambia mientras el usuario
    /// navega en un diálogo de Windows, y no hay que cargar una DLL solo porque pasó por su carpeta.
    pub fn new(explicit_path: Option<&str>) -> Self {
        let beside_exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(DLL_NAME)));
        let local = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Umbral iPhone").join(DLL_NAME));
        let places = explicit_path
            .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.into()))
            .into_iter()
            .chain(beside_exe)
            .chain(appdata_dir().map(|d| d.join(DLL_NAME)))
            .chain(local)
            .chain(std::env::current_dir().ok().map(|d| d.join(DLL_NAME)))
            .collect();
        Self { places, rejected: Vec::new() }
    }

    /// Carga la primera que sirva. El error es `None` si no hay ninguna, o el motivo por el que falló
    /// la que hay.
    pub fn load(&mut self) -> Result<(Box<dyn FairPlayProvider>, PathBuf), Option<String>> {
        let mut problem = None;
        for path in &self.places {
            let Ok(meta) = fs::metadata(path) else {
                continue;
            };
            let stamp = (meta.len(), meta.modified().ok());
            if let Some((.., reason)) = self.rejected.iter().find(|(p, s, _)| p == path && *s == stamp) {
                problem.get_or_insert_with(|| reason.clone());
                continue;
            }
            self.rejected.retain(|(p, ..)| p != path);
            match DllFairPlayProvider::load(path) {
                Ok(provider) => return Ok((Box::new(provider), path.clone())),
                Err(e) => {
                    eprintln!("[FairPlay] Error cargando {}: {}", path.display(), e);
                    self.rejected.push((path.clone(), stamp, e.clone()));
                    problem.get_or_insert(e);
                }
            }
        }
        Err(problem)
    }
}

/// Guarda la DLL que eligió el usuario entre los datos de la app, donde `Finder` la encuentra y donde
/// sobrevive a las actualizaciones. Antes comprueba que sirva.
pub fn install(chosen: &Path) -> Result<(), String> {
    drop(DllFairPlayProvider::load(chosen)?);
    let dir = appdata_dir().ok_or("%APPDATA%")?;
    let target = dir.join(DLL_NAME);
    if fs::canonicalize(chosen).ok() == fs::canonicalize(&target).ok() {
        return Ok(());
    }
    fs::create_dir_all(&dir)
        .and_then(|_| fs::copy(chosen, &target))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_looks_in_places_fixed_at_start() {
        let finder = Finder::new(Some("mi.dll"));
        assert!(finder.places.iter().all(|p| p.is_absolute()), "{:?}", finder.places);
        assert!(finder.places[0].ends_with("mi.dll"));
    }

    #[test]
    fn a_dll_that_does_not_work_is_reported_until_it_is_replaced() {
        let dir = std::env::temp_dir().join(format!("umbral_fairplay_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dll = dir.join(DLL_NAME);
        let mut finder = Finder { places: vec![dir.join("no-existe.dll"), dll.clone()], rejected: Vec::new() };
        assert_eq!(finder.load().err(), Some(None), "no hay ninguna");

        fs::write(&dll, b"esto no es una DLL").unwrap();
        let reason = finder.load().err().unwrap().expect("hay una, pero no sirve");
        assert!(reason.starts_with("LoadLibrary: "), "{}", reason);
        assert_eq!(finder.load().err(), Some(Some(reason)));
        assert_eq!(finder.rejected.len(), 1);
        assert!(install(&dll).is_err(), "no se guarda una que no sirve");

        // Una DLL de verdad, pero de otra cosa: tampoco sirve, y se vuelve a revisar porque cambió
        let other = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("version.dll");
        fs::copy(other, &dll).unwrap();
        assert_eq!(finder.load().err(), Some(Some("GetProcAddress: fp_create".into())));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(finder.load().err(), Some(None));
    }
}
