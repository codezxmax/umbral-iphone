//! Firewall de Windows (0 crates): saber si deja entrar al iPhone y, con permiso del usuario, corregirlo.
//!
//! Cuando un programa abre puertos sin tener permiso (aviso cerrado, cuenta sin privilegios, red
//! "Pública"), Windows le crea reglas de *bloqueo*, y un bloqueo gana a cualquier permiso posterior.
//! El iPhone igual ve el PC, porque los anuncios salen, pero se queda conectando sin fin.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::{null, null_mut};

/// Argumento con el que la app se abre a sí misma, como administrador, solo para corregir el Firewall.
pub const FIX_ARG: &str = "--allow-firewall";
/// El instalador usa el mismo nombre de regla.
const RULE_NAME: &str = "Umbral iPhone";

type HResult = i32;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

/// `HNetCfg.FwMgr`: responde por el programa completo, con las reglas y redes de este momento.
const CLSID_NET_FW_MGR: Guid = Guid(0x304C_E942, 0x6E39, 0x40D8, [0x94, 0x3A, 0xB9, 0x13, 0xC4, 0x0C, 0x9C, 0xD4]);
const IID_INET_FW_MGR: Guid = Guid(0xF789_8AF5, 0xCAC4, 0x4632, [0xA2, 0xEC, 0xDA, 0x06, 0xE5, 0x11, 0x1A, 0xF2]);

/// `VARIANT` de 64 bits: tipo, reservado y valor.
#[repr(C)]
#[derive(Default)]
struct Variant {
    kind: u16,
    reserved: [u16; 3],
    value: [u64; 2],
}

const VT_BOOL: u16 = 11;

type IsPortAllowed = unsafe extern "system" fn(
    this: *mut c_void,
    program: *const u16,
    ip_version: i32,
    port: i32,
    local_address: *const u16,
    protocol: i32,
    allowed: *mut Variant,
    restricted: *mut Variant,
) -> HResult;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, model: u32) -> HResult;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> HResult;
}

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: isize,
        verb: *const u16,
        file: *const u16,
        args: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Consulta al Firewall. Usarla siempre desde el hilo que la creó.
pub struct Firewall {
    manager: *mut c_void,
    program: *mut u16,
    any_address: *mut u16,
    com_ready: bool,
}

impl Firewall {
    /// `None` si este Windows no ofrece la consulta (servicio detenido o quitado).
    pub fn open() -> Option<Self> {
        const COINIT_MULTITHREADED: u32 = 0;
        const CLSCTX_INPROC_SERVER: u32 = 1;
        let exe = std::env::current_exe().ok()?;
        unsafe {
            let mut fw = Self {
                com_ready: CoInitializeEx(null_mut(), COINIT_MULTITHREADED) >= 0,
                manager: null_mut(),
                program: SysAllocString(wide(exe.as_os_str()).as_ptr()),
                any_address: SysAllocString([0u16].as_ptr()),
            };
            let hr = CoCreateInstance(
                &CLSID_NET_FW_MGR,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_INET_FW_MGR,
                &mut fw.manager,
            );
            (hr >= 0 && !fw.manager.is_null()).then_some(fw)
        }
    }

    fn allows(&self, protocol: i32, port: u16) -> Option<bool> {
        const IP_VERSION_ANY: i32 = 2;
        const SLOT_IS_PORT_ALLOWED: usize = 10; // IUnknown (3) + IDispatch (4) + 3 anteriores
        let (mut allowed, mut restricted) = (Variant::default(), Variant::default());
        let hr = unsafe {
            let vtable = *(self.manager as *const *const *const c_void);
            let call: IsPortAllowed = std::mem::transmute(*vtable.add(SLOT_IS_PORT_ALLOWED));
            call(
                self.manager,
                self.program,
                IP_VERSION_ANY,
                port as i32,
                self.any_address,
                protocol,
                &mut allowed,
                &mut restricted,
            )
        };
        (hr >= 0 && allowed.kind == VT_BOOL).then_some(allowed.value[0] as u16 != 0)
    }

    /// ¿Impide Windows que la red llegue a este programa? `None` si no se pudo averiguar.
    pub fn blocks_us(&self, tcp_port: u16, udp_port: u16) -> Option<bool> {
        const TCP: i32 = 6;
        const UDP: i32 = 17;
        Some(!(self.allows(TCP, tcp_port)? && self.allows(UDP, udp_port)?))
    }
}

impl Drop for Firewall {
    fn drop(&mut self) {
        unsafe {
            if !self.manager.is_null() {
                let vtable = *(self.manager as *const *const *const c_void);
                let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtable.add(2));
                release(self.manager);
            }
            SysFreeString(self.program);
            SysFreeString(self.any_address);
            if self.com_ready {
                CoUninitialize();
            }
        }
    }
}

/// Pide permiso de administrador (aviso de Windows) y corrige el Firewall en una copia aparte de la
/// app. Devuelve `false` si el usuario no lo autorizó. Espera la respuesta: no llamar desde la ventana.
pub fn ask_to_allow_us() -> bool {
    const SW_HIDE: i32 = 0;
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let (verb, file, args) = (wide("runas".as_ref()), wide(exe.as_os_str()), wide(FIX_ARG.as_ref()));
    unsafe {
        let com_ready = CoInitializeEx(null_mut(), 0x2 | 0x4) >= 0; // STA, sin OLE1/DDE
        let rc = ShellExecuteW(0, verb.as_ptr(), file.as_ptr(), args.as_ptr(), null(), SW_HIDE);
        if com_ready {
            CoUninitialize();
        }
        rc > 32
    }
}

/// Lo que hace la copia con permisos de administrador. Devuelve el código de salida del proceso.
pub fn allow_this_program() -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        return 1;
    };
    let program = format!("program={}", exe.display());
    // Primero quitar todo lo que haya de este programa: un bloqueo que quede ganaría al permiso
    netsh(&["delete", "rule", "name=all", "dir=in", &program]);
    let name = format!("name={}", RULE_NAME);
    let added = netsh(&["add", "rule", &name, "dir=in", "action=allow", &program, "enable=yes", "profile=any"]);
    i32::from(!added)
}

fn netsh(args: &[&str]) -> bool {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Ruta completa: con permisos de administrador no se busca nada en el PATH
    let mut dir = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    let Some(system) = dir.get(..len).filter(|d| !d.is_empty()) else {
        return false;
    };
    Command::new(PathBuf::from(String::from_utf16_lossy(system)).join("netsh.exe"))
        .args(["advfirewall", "firewall"])
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Necesita un Windows real y permisos de administrador, como los del CI.
    #[test]
    #[ignore = "cambia reglas del Firewall: corre en el CI con --include-ignored"]
    fn a_block_is_detected_and_fixed() {
        let Some(fw) = Firewall::open() else {
            return println!("Este sistema no permite consultar el Firewall");
        };
        let Some(_) = fw.blocks_us(7000, 5353) else {
            return println!("Este sistema no informa el estado del Firewall");
        };
        let program = format!("program={}", std::env::current_exe().unwrap().display());
        let blocked = || fw.blocks_us(7000, 5353);

        assert_eq!(allow_this_program(), 0);
        assert_eq!(blocked(), Some(false), "con permiso");
        // Lo que crea Windows al cerrar su aviso: el permiso anterior ya no sirve
        assert!(netsh(&["add", "rule", "name=umbral_test", "dir=in", "action=block", &program, "protocol=tcp"]));
        assert_eq!(blocked(), Some(true), "bloqueo de TCP");
        assert_eq!(allow_this_program(), 0);
        assert_eq!(blocked(), Some(false), "corregido");
        assert!(netsh(&["add", "rule", "name=umbral_test", "dir=in", "action=block", &program, "protocol=udp"]));
        assert_eq!(blocked(), Some(true), "bloqueo de UDP");

        // Sin reglas depende de cómo esté configurado cada equipo; aquí solo se deja todo limpio
        assert!(netsh(&["delete", "rule", "name=all", "dir=in", &program]));
    }
}
