//! Firewall de Windows (0 crates): saber si deja entrar al iPhone y, con permiso del usuario, corregirlo.
//!
//! Cuando un programa abre puertos sin tener permiso (aviso cerrado, cuenta sin privilegios, red
//! "Pública"), Windows le crea reglas de *bloqueo*, y un bloqueo gana a cualquier permiso posterior.
//! El iPhone igual ve el PC, porque los anuncios salen, pero se queda conectando sin fin.

use std::ffi::{c_void, OsStr};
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

/// `HNetCfg.FwMgr`: sabe si hay un bloqueo expreso para un programa.
const CLSID_NET_FW_MGR: Guid = Guid(0x304C_E942, 0x6E39, 0x40D8, [0x94, 0x3A, 0xB9, 0x13, 0xC4, 0x0C, 0x9C, 0xD4]);
const IID_INET_FW_MGR: Guid = Guid(0xF789_8AF5, 0xCAC4, 0x4632, [0xA2, 0xEC, 0xDA, 0x06, 0xE5, 0x11, 0x1A, 0xF2]);
/// `HNetCfg.FwPolicy2`: redes activas y qué hace el Firewall en cada una.
const CLSID_NET_FW_POLICY2: Guid = Guid(0xE2B3_C97F, 0x6AE1, 0x41AC, [0x81, 0x7A, 0xF6, 0xF9, 0x21, 0x66, 0xD7, 0xDD]);
const IID_INET_FW_POLICY2: Guid = Guid(0x9832_5047, 0xC671, 0x4174, [0x8D, 0x81, 0xDE, 0xFC, 0xD3, 0xF0, 0x31, 0x86]);
/// `HNetCfg.FwProducts`: firewalls de otras marcas que reemplazan al de Windows.
const CLSID_NET_FW_PRODUCTS: Guid = Guid(0xCC19_079B, 0x8272, 0x4D73, [0xBB, 0x70, 0xCD, 0xB5, 0x33, 0x52, 0x7B, 0x61]);
const IID_INET_FW_PRODUCTS: Guid = Guid(0x39EB_36E0, 0x2097, 0x40BD, [0x8A, 0xF2, 0x63, 0xA1, 0x3B, 0x52, 0x53, 0x62]);

const TCP: i32 = 6;
const UDP: i32 = 17;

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
type GetLong = unsafe extern "system" fn(this: *mut c_void, out: *mut i32) -> HResult;
type GetLongFor = unsafe extern "system" fn(this: *mut c_void, profile: i32, out: *mut i32) -> HResult;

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
    fn ExpandEnvironmentStringsW(src: *const u16, dst: *mut u16, size: u32) -> u32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(key: isize, sub_key: *const u16, options: u32, access: u32, out: *mut isize) -> i32;
    fn RegEnumValueW(
        key: isize,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Objeto COM con sus métodos por posición (IUnknown ocupa 0..3 e IDispatch 3..7).
struct Com(*mut c_void);

impl Com {
    fn create(clsid: &Guid, iid: &Guid) -> Option<Self> {
        const CLSCTX_INPROC_SERVER: u32 = 1;
        let mut out = null_mut();
        let hr = unsafe { CoCreateInstance(clsid, null_mut(), CLSCTX_INPROC_SERVER, iid, &mut out) };
        // `then`, no `then_some`: sin objeto no debe existir un `Self` que al soltarse lo libere
        (hr >= 0 && !out.is_null()).then(|| Self(out))
    }

    /// # Safety
    /// `F` debe ser la firma real del método en esa posición.
    unsafe fn method<F: Copy>(&self, slot: usize) -> F {
        let vtable = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*vtable.add(slot))
    }

    fn long(&self, slot: usize) -> Option<i32> {
        let mut out = 0;
        (unsafe { self.method::<GetLong>(slot)(self.0, &mut out) } >= 0).then_some(out)
    }

    fn long_for(&self, slot: usize, profile: i32) -> Option<i32> {
        let mut out = 0;
        (unsafe { self.method::<GetLongFor>(slot)(self.0, profile, &mut out) } >= 0).then_some(out)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.method::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
    }
}

/// Consulta al Firewall. Usarla siempre desde el hilo que la creó.
pub struct Firewall {
    // Los objetos COM se liberan antes que `_com`
    manager: Com,
    policy: Option<Com>,
    products: Option<Com>,
    program: String,
    _com: ComRuntime,
}

struct ComRuntime(bool);

impl Drop for ComRuntime {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

impl Firewall {
    /// `None` si este Windows no ofrece la consulta (servicio detenido o quitado).
    pub fn open() -> Option<Self> {
        const COINIT_MULTITHREADED: u32 = 0;
        let program = std::env::current_exe().ok()?.to_string_lossy().into_owned();
        let com = ComRuntime(unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) } >= 0);
        Some(Self {
            manager: Com::create(&CLSID_NET_FW_MGR, &IID_INET_FW_MGR)?,
            policy: Com::create(&CLSID_NET_FW_POLICY2, &IID_INET_FW_POLICY2),
            products: Com::create(&CLSID_NET_FW_PRODUCTS, &IID_INET_FW_PRODUCTS),
            program,
            _com: com,
        })
    }

    /// ¿Impide Windows que la red llegue a este programa? `None` si no se pudo averiguar.
    ///
    /// Ante la duda responde que no: un aviso falso molesta en un equipo que funciona.
    pub fn blocks_us(&self, tcp_port: u16, udp_port: u16) -> Option<bool> {
        if self.has_explicit_block(TCP, tcp_port)? || self.has_explicit_block(UDP, udp_port)? {
            return Some(true);
        }
        Some(self.lacks_permission(tcp_port).unwrap_or(false))
    }

    /// Una regla bloquea a este programa, o Windows está rechazando todo lo entrante.
    fn has_explicit_block(&self, protocol: i32, port: u16) -> Option<bool> {
        const IP_VERSION_ANY: i32 = 2;
        const IS_PORT_ALLOWED: usize = 10;
        let (mut allowed, mut restricted) = (Variant::default(), Variant::default());
        let hr = unsafe {
            let program = SysAllocString(wide(&self.program).as_ptr());
            let any_address = SysAllocString([0u16].as_ptr());
            let hr = self.manager.method::<IsPortAllowed>(IS_PORT_ALLOWED)(
                self.manager.0,
                program,
                IP_VERSION_ANY,
                port as i32,
                any_address,
                protocol,
                &mut allowed,
                &mut restricted,
            );
            SysFreeString(program);
            SysFreeString(any_address);
            hr
        };
        (hr >= 0 && allowed.kind == VT_BOOL).then_some(allowed.value[0] as u16 == 0)
    }

    /// Nadie nos bloquea, pero tampoco nos permite: Windows descarta en silencio lo que llega. Pasa si
    /// tiene los avisos desactivados, o si el permiso es para otro tipo de red.
    fn lacks_permission(&self, tcp_port: u16) -> Option<bool> {
        const PRODUCTS_COUNT: usize = 7;
        const CURRENT_PROFILES: usize = 7;
        const FIREWALL_ENABLED: usize = 8;
        const DEFAULT_INBOUND_ACTION: usize = 23;
        const ACTION_BLOCK: i32 = 0;
        // Con un firewall de otra marca, las reglas del de Windows no dicen nada
        if self.products.as_ref().and_then(|p| p.long(PRODUCTS_COUNT)).unwrap_or(0) > 0 {
            return Some(false);
        }
        let policy = self.policy.as_ref()?;
        let active = policy.long(CURRENT_PROFILES)?;
        let rules = stored_rules();
        // Con varias redes a la vez no se sabe por cuál llegará el iPhone: basta con que una lo deje
        let mut closed = false;
        for profile in [1, 2, 4].into_iter().filter(|p| active & p != 0) {
            let filters = policy.long_for(FIREWALL_ENABLED, profile)? as i16 != 0
                && policy.long_for(DEFAULT_INBOUND_ACTION, profile)? == ACTION_BLOCK;
            if !filters || rules.iter().any(|r| rule_allows(r, &self.program, profile, tcp_port)) {
                return Some(false);
            }
            closed = true;
        }
        Some(closed)
    }
}

/// Reglas del Firewall tal como las guarda Windows: las del equipo y las de directiva de grupo.
fn stored_rules() -> Vec<String> {
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    const KEY_READ: u32 = 0x2_0019;
    const ERROR_MORE_DATA: i32 = 234;
    let mut rules = Vec::new();
    for path in [
        r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules",
        r"SOFTWARE\Policies\Microsoft\WindowsFirewall\FirewallRules",
    ] {
        let mut key = 0;
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(path).as_ptr(), 0, KEY_READ, &mut key) } != 0 {
            continue;
        }
        let mut data = vec![0u16; 4096];
        for index in 0.. {
            let mut name = [0u16; 512];
            let (mut name_len, mut bytes) = (name.len() as u32, (data.len() * 2) as u32);
            let rc = unsafe {
                RegEnumValueW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    null_mut(),
                    null_mut(),
                    data.as_mut_ptr() as *mut u8,
                    &mut bytes,
                )
            };
            match rc {
                0 => {
                    let text = String::from_utf16_lossy(&data[..(bytes as usize / 2).min(data.len())]);
                    rules.push(text.trim_end_matches('\0').to_string());
                }
                ERROR_MORE_DATA => {} // demasiado larga para ser una de las nuestras
                _ => break,
            }
        }
        unsafe { RegCloseKey(key) };
    }
    rules
}

/// ¿Permite esta regla que lleguen conexiones a `program` por ese puerto TCP, en ese tipo de red?
///
/// Formato (MS-GPFAS §2.2.2.19): `v2.33|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Public|App=...|`.
/// Lo que no se menciona no se restringe.
fn rule_allows(rule: &str, program: &str, profile: i32, port: u16) -> bool {
    let fields: Vec<(&str, &str)> = rule.split('|').filter_map(|f| f.split_once('=')).collect();
    let all = |key: &str| -> Vec<&str> {
        fields.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| *v).collect()
    };
    let is = |key: &str, value: &str| all(key).iter().any(|v| v.eq_ignore_ascii_case(value));
    let unset_or = |key: &str, ok: &dyn Fn(&str) -> bool| {
        let values = all(key);
        values.is_empty() || values.into_iter().any(ok)
    };
    let profile_name = match profile {
        1 => "Domain",
        2 => "Private",
        _ => "Public",
    };
    let covers_port = |v: &str| match v.split_once('-') {
        Some((from, to)) => from.parse().is_ok_and(|a: u16| a <= port) && to.parse().is_ok_and(|b: u16| port <= b),
        None => v.parse() == Ok(port),
    };
    let ports: Vec<&str> = [all("LPort"), all("LPort2_10")].concat();

    is("Action", "Allow")
        && is("Active", "TRUE")
        && is("Dir", "In")
        && unset_or("Protocol", &|v| v == "6")
        && unset_or("Profile", &|v| v.eq_ignore_ascii_case(profile_name))
        && (ports.is_empty() || ports.into_iter().any(covers_port))
        && unset_or("App", &|v| expand(v).to_lowercase() == program.to_lowercase())
        // De un servicio o de una app de la Tienda: no es para nosotros
        && ["Svc", "AppPkgId", "PFN"].iter().all(|k| all(k).is_empty())
}

/// Reemplaza variables como `%ProgramFiles%`.
fn expand(path: &str) -> String {
    if !path.contains('%') {
        return path.to_string();
    }
    let mut out = [0u16; 1024];
    let len = unsafe { ExpandEnvironmentStringsW(wide(path).as_ptr(), out.as_mut_ptr(), out.len() as u32) } as usize;
    match out.get(..len.saturating_sub(1)) {
        Some(text) if !text.is_empty() => String::from_utf16_lossy(text),
        _ => path.to_string(),
    }
}

/// Pide permiso de administrador (aviso de Windows) y corrige el Firewall en una copia aparte de la
/// app. Devuelve `false` si el usuario no lo autorizó. Espera la respuesta: no llamar desde la ventana.
pub fn ask_to_allow_us() -> bool {
    const SW_HIDE: i32 = 0;
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let (verb, file, args) = (wide("runas"), wide(&exe), wide(FIX_ARG));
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

    #[test]
    fn understands_the_rules_windows_stores() {
        const DOMAIN: i32 = 1;
        const PRIVATE: i32 = 2;
        const PUBLIC: i32 = 4;
        let me = r"C:\Program Files\Umbral iPhone\umbral-iphone.exe";
        let ours = |extra: &str| format!("v2.33|Action=Allow|Active=TRUE|Dir=In|{}App={}|Name=Umbral iPhone|", extra, me);
        let allows = |rule: &str, profile| rule_allows(rule, me, profile, 7000);

        // La del instalador actual y la de los primeros, que solo valía en redes privadas
        assert!([DOMAIN, PRIVATE, PUBLIC].iter().all(|p| allows(&ours(""), *p)));
        let first = ours("Profile=Domain|Profile=Private|");
        assert_eq!([DOMAIN, PRIVATE, PUBLIC].map(|p| allows(&first, p)), [true, true, false]);

        assert!(allows(&ours("Protocol=6|"), PUBLIC) && !allows(&ours("Protocol=17|"), PUBLIC));
        assert!(allows(&ours("Protocol=6|LPort=80|LPort=7000|"), PUBLIC));
        assert!(allows(&ours("Protocol=6|LPort2_10=6000-7100|"), PUBLIC));
        assert!(!allows(&ours("Protocol=6|LPort=7100|"), PUBLIC));
        assert!(allows(&ours("").to_lowercase(), PUBLIC), "Windows a veces guarda la ruta en minúsculas");
        for (from, to) in [("Action=Allow", "Action=Block"), ("Active=TRUE", "Active=FALSE"), ("Dir=In", "Dir=Out"), ("umbral-iphone.exe", "otra.exe")] {
            assert!(!allows(&ours("").replace(from, to), PUBLIC), "{}", to);
        }
        // Reglas por puerto, sin programa; y las de servicios o apps de la Tienda, que no son para nosotros
        let any_app = "v2.33|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort=7000|Name=AirPlay|";
        assert!(allows(any_app, PUBLIC));
        assert!(!allows(&format!("{}Svc=mDNS|", any_app), PUBLIC));
        assert!(!allows("v2.33|Action=Allow|Active=TRUE|Dir=In|AppPkgId=S-1-15-2-1|Name=Tienda|", PUBLIC));
        assert!(!allows("", PUBLIC) && !allows("|||=|", PUBLIC));
        assert!(expand(r"%SystemRoot%\x.exe").ends_with(r"\x.exe") && !expand(r"%SystemRoot%\x.exe").contains('%'));
    }

    #[test]
    fn a_windows_without_these_services_does_not_crash() {
        let unknown = Guid(0x1234_5678, 0x9ABC, 0xDEF0, [0; 8]);
        let _com = ComRuntime(unsafe { CoInitializeEx(null_mut(), 0) } >= 0);
        assert!(Com::create(&unknown, &IID_INET_FW_MGR).is_none());
        // Y en este equipo, con lo que tenga, la consulta completa termina bien
        let _ = Firewall::open().and_then(|fw| fw.blocks_us(7000, 5353));
    }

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

        // Sin bloqueo ni permiso, Windows descarta en silencio (el Firewall debe estar encendido)
        assert!(netsh(&["delete", "rule", "name=all", "dir=in", &program]));
        assert_eq!(blocked(), Some(true), "sin ninguna regla");
    }
}
