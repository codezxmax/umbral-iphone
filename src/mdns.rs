//! Responder mDNS / DNS-SD (Bonjour) implementado desde cero en Rust puro (0 crates).
//! Anuncia `_airplay._tcp.local` y `_raop._tcp.local` en multicast `224.0.0.251:5353`
//! usando WinSock2 `SO_REUSEADDR` para coexistir con el servicio mDNS nativo de Windows.

use crate::net::{self, Ipv4Iface};
use std::ffi::c_int;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::windows::io::{AsRawSocket, FromRawSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MDNS_PORT: u16 = 5353;
const MDNS_MULTICAST_IP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_SRV: u16 = 33;
const TYPE_ANY: u16 = 255;
const CLASS_IN: u16 = 1;
const CLASS_IN_FLUSH: u16 = 0x8001;

// WinSock2 FFI para crear un socket UDP con SO_REUSEADDR antes de bind(5353)
const AF_INET: c_int = 2;
const SOCK_DGRAM: c_int = 2;
const IPPROTO_UDP: c_int = 17;
const SOL_SOCKET: c_int = 0xFFFF;
const SO_REUSEADDR: c_int = 0x0004;
const IPPROTO_IP: c_int = 0;
const IP_MULTICAST_IF: c_int = 9;
const INVALID_SOCKET: usize = usize::MAX;

#[repr(C)]
struct SockAddrIn {
    sin_family: u16,
    sin_port: u16,
    sin_addr: u32,
    sin_zero: [u8; 8],
}

#[link(name = "ws2_32")]
extern "system" {
    fn socket(af: c_int, sock_type: c_int, protocol: c_int) -> usize;
    fn setsockopt(
        s: usize,
        level: c_int,
        optname: c_int,
        optval: *const u8,
        optlen: c_int,
    ) -> c_int;
    fn bind(s: usize, name: *const SockAddrIn, namelen: c_int) -> c_int;
    fn closesocket(s: usize) -> c_int;
}

#[derive(Clone)]
pub struct MdnsConfig {
    pub service_name: String,
    pub hostname: String,
    pub airplay_port: u16,
    pub mac_colon: String,
    pub mac_plain: String,
    pub pk_hex: String,
    pub pi_uuid: String,
}

/// Detecta la IPv4 local activa en la red Wi-Fi / LAN sin dependencias externas.
pub fn detect_local_ipv4() -> Ipv4Addr {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let IpAddr::V4(ip) = addr.ip() {
                    if !ip.is_loopback() {
                        return ip;
                    }
                }
            }
        }
    }
    Ipv4Addr::new(127, 0, 0, 1)
}

fn create_mdns_socket() -> io::Result<UdpSocket> {
    // Inicializar WinSock mediante un bind temporal de std::net
    let _init = UdpSocket::bind("0.0.0.0:0")?;

    unsafe {
        let raw = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
        if raw == INVALID_SOCKET {
            return Err(io::Error::last_os_error());
        }

        let opt: u32 = 1;
        if setsockopt(
            raw,
            SOL_SOCKET,
            SO_REUSEADDR,
            (&opt as *const u32) as *const u8,
            std::mem::size_of::<u32>() as c_int,
        ) != 0
        {
            let err = io::Error::last_os_error();
            closesocket(raw);
            return Err(err);
        }

        let addr = SockAddrIn {
            sin_family: AF_INET as u16,
            sin_port: MDNS_PORT.to_be(),
            sin_addr: 0, // INADDR_ANY
            sin_zero: [0; 8],
        };

        if bind(
            raw,
            &addr as *const SockAddrIn,
            std::mem::size_of::<SockAddrIn>() as c_int,
        ) != 0
        {
            let err = io::Error::last_os_error();
            closesocket(raw);
            return Err(err);
        }

        let udp = UdpSocket::from_raw_socket(raw as u64);
        let _ = udp.join_multicast_v4(&MDNS_MULTICAST_IP, &Ipv4Addr::UNSPECIFIED);
        let _ = udp.set_multicast_ttl_v4(255);
        let _ = udp.set_multicast_loop_v4(true);
        udp.set_nonblocking(true)?;
        Ok(udp)
    }
}

/// Socket mDNS que habla por *todas* las interfaces activas, anunciando en cada una su propia IP.
/// Así funciona aunque haya VPN, adaptadores virtuales, o cable y Wi-Fi a la vez.
struct Responder {
    sock: UdpSocket,
    ifaces: Vec<Ipv4Iface>,
}

impl Responder {
    fn current_ifaces() -> Vec<Ipv4Iface> {
        let list = net::list_ipv4_ifaces();
        if !list.is_empty() {
            return list;
        }
        // Sin tabla de interfaces: usar la de la ruta por defecto, si existe
        let ip = detect_local_ipv4();
        if ip.is_loopback() {
            return Vec::new();
        }
        vec![Ipv4Iface { ip, mask: Ipv4Addr::UNSPECIFIED }]
    }

    /// (Re)une el grupo multicast en cada interfaz. Repetirlo es inocuo si ya era miembro.
    fn join_all(&self) {
        for i in &self.ifaces {
            let _ = self.sock.join_multicast_v4(&MDNS_MULTICAST_IP, &i.ip);
        }
    }

    /// Relee las interfaces. Devuelve `true` si cambiaron.
    fn refresh(&mut self) -> bool {
        let now = Self::current_ifaces();
        if now == self.ifaces {
            return false;
        }
        for old in self.ifaces.iter().filter(|i| !now.contains(i)) {
            let _ = self.sock.leave_multicast_v4(&MDNS_MULTICAST_IP, &old.ip);
        }
        self.ifaces = now;
        self.join_all();
        true
    }

    fn multicast(&self, iface: &Ipv4Iface, pkt: &[u8]) {
        let addr = u32::from_ne_bytes(iface.ip.octets());
        let selected = unsafe {
            setsockopt(
                self.sock.as_raw_socket() as usize,
                IPPROTO_IP,
                IP_MULTICAST_IF,
                (&addr as *const u32) as *const u8,
                std::mem::size_of::<u32>() as c_int,
            )
        };
        // Si esa interfaz acaba de desaparecer, el paquete saldría por la anterior: el iPhone
        // recibiría una IP a la que no puede llegar.
        if selected == 0 {
            let _ = self.sock.send_to(pkt, SocketAddrV4::new(MDNS_MULTICAST_IP, MDNS_PORT));
        }
    }

    fn announce(&self, cfg: &MdnsConfig, ttl: u32) {
        for i in &self.ifaces {
            self.multicast(i, &build_announcement_packet(cfg, i.ip, ttl));
        }
    }

    /// Contesta por la interfaz desde la que preguntaron (o por todas, si no se puede saber).
    ///
    /// Si quien pregunta lo pidió (`direct_reply`, como hace el iPhone al abrir la lista), además se
    /// le contesta solo a él: por Wi-Fi el multicast tarda más y se pierde con facilidad.
    fn answer(&self, cfg: &MdnsConfig, src: SocketAddr, direct_reply: bool) {
        let from = match src.ip() {
            IpAddr::V4(ip) => ip,
            IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
        };
        let direct = self.ifaces.iter().find(|i| i.contains(from));
        match direct {
            Some(i) => self.multicast(i, &build_announcement_packet(cfg, i.ip, 120)),
            None => self.announce(cfg, 120),
        }
        if direct_reply || src.port() != MDNS_PORT {
            if let Some(i) = direct.or(self.ifaces.first()) {
                let _ = self.sock.send_to(&build_announcement_packet(cfg, i.ip, 120), src);
            }
        }
    }

    /// Próximo paquete recibido antes de `timeout`.
    fn recv(&self, buf: &mut [u8], timeout: Duration) -> Option<(usize, SocketAddr)> {
        match net::wait_one(self.sock.as_raw_socket(), timeout) {
            Ok(true) => self.sock.recv_from(buf).ok().filter(|(n, _)| *n >= 12),
            Ok(false) => None,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                None
            }
        }
    }

    /// Pregunta si otro equipo de la red ya usa `name` (con otro nombre de host).
    fn name_taken(&self, cfg: &MdnsConfig, name: &str) -> bool {
        let instance = format!("{}._airplay._tcp.local", name);
        let query = build_query_packet(&instance);
        let own_host = format!("{}.local", cfg.hostname);
        let mut buf = [0u8; 4096];
        for _ in 0..2 {
            for i in &self.ifaces {
                self.multicast(i, &query);
            }
            let until = Instant::now() + Duration::from_millis(200);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                if let Some((n, _)) = self.recv(&mut buf, left) {
                    if service_owner(&buf[..n], &instance)
                        .is_some_and(|host| !host.eq_ignore_ascii_case(&own_host))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Avisos del responder a la app.
pub enum MdnsEvent {
    /// Nombre definitivo con el que se ve este equipo en "Duplicar pantalla".
    NameChosen(String),
    /// La red cambió; `None` = sin red.
    NetworkChanged(Option<Ipv4Addr>),
}

/// IP que se muestra en la ventana: la de la ruta por defecto o, en su defecto, la primera activa.
fn display_ip(ifaces: &[Ipv4Iface]) -> Option<Ipv4Addr> {
    let main = detect_local_ipv4();
    ifaces
        .iter()
        .find(|i| i.ip == main)
        .or(ifaces.first())
        .map(|i| i.ip)
}

/// Pausas entre los primeros anuncios; después, uno cada `STEADY_ANNOUNCE`. Los del principio van
/// seguidos porque el Wi-Fi pierde multicast con facilidad.
const FIRST_ANNOUNCES: [Duration; 6] = [
    Duration::from_millis(250),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(5),
];
const STEADY_ANNOUNCE: Duration = Duration::from_secs(15);

/// Ejecuta el responder mDNS en segundo plano hasta que `running` sea `false`.
///
/// Solo se anuncia mientras `ready` sea `true`: el iPhone no debe ver un equipo al que no puede
/// conectar, porque se quedaría intentándolo sin fin.
pub fn run_mdns_responder(
    mut cfg: MdnsConfig,
    running: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    on_event: &dyn Fn(MdnsEvent),
) -> io::Result<()> {
    let mut resp = Responder {
        sock: create_mdns_socket()?,
        ifaces: Vec::new(),
    };
    resp.refresh();
    on_event(MdnsEvent::NetworkChanged(display_ip(&resp.ifaces)));

    let own_name = cfg.service_name.clone();
    let mut visible = false;
    let mut announces = 0usize;
    let mut next_announce = Instant::now();
    let mut next_refresh = Instant::now() + Duration::from_secs(3);
    let mut buf = [0u8; 4096];

    while running.load(Ordering::Relaxed) {
        if ready.load(Ordering::Relaxed) != visible {
            visible = !visible;
            if visible {
                // Dos equipos no pueden anunciar el mismo nombre: el segundo agrega el suyo propio
                cfg.service_name = own_name.clone();
                if resp.name_taken(&cfg, &own_name) {
                    let suffix = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "2".into());
                    cfg.service_name = format!("{} ({})", own_name, suffix);
                    println!("[mDNS] Nombre en uso por otro equipo; se usará \"{}\"", cfg.service_name);
                }
                on_event(MdnsEvent::NameChosen(cfg.service_name.clone()));
                announces = 0;
                next_announce = Instant::now();
            } else {
                resp.announce(&cfg, 0);
            }
        }

        let now = Instant::now();
        if now >= next_refresh {
            next_refresh = now + Duration::from_secs(3);
            if resp.refresh() {
                on_event(MdnsEvent::NetworkChanged(display_ip(&resp.ifaces)));
                announces = 0;
                next_announce = now;
            }
        }
        if visible && now >= next_announce {
            // Tras suspender el equipo Windows puede perder la suscripción sin cambiar de IP
            resp.join_all();
            resp.announce(&cfg, 120);
            next_announce = now + FIRST_ANNOUNCES.get(announces).copied().unwrap_or(STEADY_ANNOUNCE);
            announces += 1;
        }

        let next = if visible { next_announce.min(next_refresh) } else { next_refresh };
        let wait = next
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        if let Some((n, src)) = resp.recv(&mut buf, wait) {
            let is_query = buf[2] & 0x80 == 0;
            if is_query && visible {
                if let Some(q) = airplay_question(&buf[..n], &cfg) {
                    resp.answer(&cfg, src, q.wants_direct_reply);
                }
            }
        }
    }

    // Paquete Goodbye (TTL = 0) al cerrar la app
    if visible {
        resp.announce(&cfg, 0);
    }
    Ok(())
}

fn build_query_packet(name: &str) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    write_dns_name(&mut out, name);
    out.extend_from_slice(&TYPE_ANY.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    out
}

/// Host que declara (registro SRV vigente) ser dueño de `instance` en una respuesta mDNS.
fn service_owner(pkt: &[u8], instance: &str) -> Option<String> {
    let word = |p: usize| Some(u16::from_be_bytes([*pkt.get(p)?, *pkt.get(p + 1)?]));
    if word(2)? & 0x8000 == 0 {
        return None;
    }
    let records = word(6)? as usize + word(8)? as usize + word(10)? as usize;
    let mut pos = 12usize;
    for _ in 0..word(4)? {
        pos = parse_dns_name(pkt, pos)?.1 + 4;
    }
    for _ in 0..records.min(64) {
        let (name, p) = parse_dns_name(pkt, pos)?;
        let (rtype, len) = (word(p)?, word(p + 8)? as usize);
        let ttl_is_zero = word(p + 4)? == 0 && word(p + 6)? == 0;
        let data = p + 10;
        if rtype == TYPE_SRV && !ttl_is_zero && name.eq_ignore_ascii_case(instance) {
            return parse_dns_name(pkt, data + 6).map(|(host, _)| host);
        }
        pos = data + len;
    }
    None
}

/// Una consulta que nos incumbe.
#[derive(Debug, PartialEq, Eq)]
struct Question {
    /// Pide que se le conteste directo (bit QU, RFC 6762 §5.4).
    wants_direct_reply: bool,
}

/// Busca en una consulta mDNS alguna pregunta sobre este receptor.
fn airplay_question(pkt: &[u8], cfg: &MdnsConfig) -> Option<Question> {
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let mut pos = 12usize;
    let host_fqdn = format!("{}.local", cfg.hostname).to_ascii_lowercase();
    let mut found: Option<Question> = None;

    for _ in 0..qdcount.min(32) {
        let Some((name, next_pos)) = parse_dns_name(pkt, pos) else {
            break;
        };
        pos = next_pos;
        if pos + 4 > pkt.len() {
            break;
        }
        let qtype = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        let wants_direct_reply = pkt[pos + 2] & 0x80 != 0;
        pos += 4;

        let lower = name.to_ascii_lowercase();
        let is_ours = lower == "_airplay._tcp.local"
            || lower == "_raop._tcp.local"
            || lower == "_services._dns-sd._udp.local"
            || lower == host_fqdn
            || lower.ends_with("._airplay._tcp.local")
            || lower.ends_with("._raop._tcp.local");
        if is_ours && matches!(qtype, TYPE_PTR | TYPE_SRV | TYPE_TXT | TYPE_A | TYPE_ANY) {
            let before = found.is_some_and(|q| q.wants_direct_reply);
            found = Some(Question { wants_direct_reply: wants_direct_reply || before });
        }
    }
    found
}

fn parse_dns_name(pkt: &[u8], start: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut pos = start;
    let mut end_pos = None;
    let mut jumps = 0;

    loop {
        if pos >= pkt.len() || jumps > 16 {
            return None;
        }
        let len = pkt[pos];
        if len == 0 {
            let next = end_pos.unwrap_or(pos + 1);
            return Some((labels.join("."), next));
        }
        if (len & 0xC0) == 0xC0 {
            if pos + 1 >= pkt.len() {
                return None;
            }
            if end_pos.is_none() {
                end_pos = Some(pos + 2);
            }
            let offset = (((len & 0x3F) as usize) << 8) | (pkt[pos + 1] as usize);
            pos = offset;
            jumps += 1;
        } else {
            let l = len as usize;
            pos += 1;
            if pos + l > pkt.len() {
                return None;
            }
            labels.push(String::from_utf8_lossy(&pkt[pos..pos + l]).into_owned());
            pos += l;
        }
    }
}

fn write_dns_name(out: &mut Vec<u8>, fqdn: &str) {
    for label in fqdn.split('.').filter(|s| !s.is_empty()) {
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
}

fn write_rr(out: &mut Vec<u8>, name: &str, rtype: u16, rclass: u16, ttl: u32, rdata: &[u8]) {
    write_dns_name(out, name);
    out.extend_from_slice(&rtype.to_be_bytes());
    out.extend_from_slice(&rclass.to_be_bytes());
    out.extend_from_slice(&ttl.to_be_bytes());
    out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    out.extend_from_slice(rdata);
}

fn encode_txt(entries: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for e in entries {
        let bytes = e.as_bytes();
        let len = bytes.len().min(255);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out
}

fn encode_srv(port: u16, target_fqdn: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes()); // priority
    out.extend_from_slice(&0u16.to_be_bytes()); // weight
    out.extend_from_slice(&port.to_be_bytes());
    write_dns_name(&mut out, target_fqdn);
    out
}

/// Construye el paquete de respuesta mDNS con todos los registros `_airplay._tcp` y `_raop._tcp`.
pub fn build_announcement_packet(cfg: &MdnsConfig, ip: Ipv4Addr, ttl: u32) -> Vec<u8> {
    let host_fqdn = format!("{}.local", cfg.hostname);
    let airplay_instance = format!("{}._airplay._tcp.local", cfg.service_name);
    let raop_instance = format!("{}@{}._raop._tcp.local", cfg.mac_plain, cfg.service_name);

    let mut out = Vec::with_capacity(1024);
    // Header DNS: ID=0, Flags=0x8400 (Response + Authoritative), QD=0, AN=9, NS=0, AR=0
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0x8400u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&9u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());

    // 1. _services._dns-sd._udp.local PTR _airplay._tcp.local
    let mut ptr_svc_ap = Vec::new();
    write_dns_name(&mut ptr_svc_ap, "_airplay._tcp.local");
    write_rr(
        &mut out,
        "_services._dns-sd._udp.local",
        TYPE_PTR,
        CLASS_IN,
        ttl,
        &ptr_svc_ap,
    );

    // 2. _services._dns-sd._udp.local PTR _raop._tcp.local
    let mut ptr_svc_raop = Vec::new();
    write_dns_name(&mut ptr_svc_raop, "_raop._tcp.local");
    write_rr(
        &mut out,
        "_services._dns-sd._udp.local",
        TYPE_PTR,
        CLASS_IN,
        ttl,
        &ptr_svc_raop,
    );

    // 3. _airplay._tcp.local PTR <Name>._airplay._tcp.local
    let mut ptr_ap = Vec::new();
    write_dns_name(&mut ptr_ap, &airplay_instance);
    write_rr(&mut out, "_airplay._tcp.local", TYPE_PTR, CLASS_IN, ttl, &ptr_ap);

    // 4. <Name>._airplay._tcp.local SRV
    let srv_ap = encode_srv(cfg.airplay_port, &host_fqdn);
    write_rr(&mut out, &airplay_instance, TYPE_SRV, CLASS_IN_FLUSH, ttl, &srv_ap);

    // 5. <Name>._airplay._tcp.local TXT
    let txt_ap = encode_txt(&[
        format!("deviceid={}", cfg.mac_colon),
        "features=0x5A7FFFF7,0x1E".to_string(),
        "flags=0x4".to_string(),
        "model=AppleTV3,2".to_string(),
        format!("pi={}", cfg.pi_uuid),
        format!("pk={}", cfg.pk_hex),
        "srcvers=220.68".to_string(),
        "vv=2".to_string(),
    ]);
    write_rr(&mut out, &airplay_instance, TYPE_TXT, CLASS_IN_FLUSH, ttl, &txt_ap);

    // 6. _raop._tcp.local PTR <MAC>@<Name>._raop._tcp.local
    let mut ptr_raop = Vec::new();
    write_dns_name(&mut ptr_raop, &raop_instance);
    write_rr(&mut out, "_raop._tcp.local", TYPE_PTR, CLASS_IN, ttl, &ptr_raop);

    // 7. <MAC>@<Name>._raop._tcp.local SRV
    let srv_raop = encode_srv(cfg.airplay_port, &host_fqdn);
    write_rr(&mut out, &raop_instance, TYPE_SRV, CLASS_IN_FLUSH, ttl, &srv_raop);

    // 8. <MAC>@<Name>._raop._tcp.local TXT
    let txt_raop = encode_txt(&[
        "ch=2".to_string(),
        "cn=0,1,2,3".to_string(),
        "da=true".to_string(),
        "et=0,3,5".to_string(),
        "ft=0x5A7FFFF7,0x1E".to_string(),
        "md=0,1,2".to_string(),
        format!("pk={}", cfg.pk_hex),
        "sf=0x4".to_string(),
        "tp=UDP".to_string(),
        "vn=65537".to_string(),
        "vs=220.68".to_string(),
        "vv=2".to_string(),
    ]);
    write_rr(&mut out, &raop_instance, TYPE_TXT, CLASS_IN_FLUSH, ttl, &txt_raop);

    // 9. <hostname>.local A <IPv4>
    write_rr(
        &mut out,
        &host_fqdn,
        TYPE_A,
        CLASS_IN_FLUSH,
        ttl,
        &ip.octets(),
    );

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> MdnsConfig {
        MdnsConfig {
            service_name: "Umbral iPhone".into(),
            hostname: "umbral-iphone-ddeeff".into(),
            airplay_port: 7000,
            mac_colon: "AA:BB:CC:DD:EE:FF".into(),
            mac_plain: "AABBCCDDEEFF".into(),
            pk_hex: "00".repeat(32),
            pi_uuid: "b08f5a79-db29-4384-b456-a4784d9e6055".into(),
        }
    }

    #[test]
    fn builds_valid_mdns_airplay_packet() {
        let pkt = build_announcement_packet(&sample(), Ipv4Addr::new(192, 168, 1, 50), 120);
        assert!(pkt.len() > 200);
        assert_eq!(u16::from_be_bytes([pkt[2], pkt[3]]), 0x8400);
        assert_eq!(u16::from_be_bytes([pkt[6], pkt[7]]), 9);
        assert!(pkt.ends_with(&[192, 168, 1, 50]));
    }

    #[test]
    fn detects_who_owns_a_service_name() {
        let ip = Ipv4Addr::new(192, 168, 1, 50);
        let instance = "umbral iphone._airplay._tcp.local";
        let pkt = build_announcement_packet(&sample(), ip, 120);
        assert_eq!(service_owner(&pkt, instance).as_deref(), Some("umbral-iphone-ddeeff.local"));
        assert_eq!(service_owner(&pkt, "Otro._airplay._tcp.local"), None);
        // Un equipo que se despide (TTL 0) ya no es dueño; una consulta tampoco cuenta
        assert_eq!(service_owner(&build_announcement_packet(&sample(), ip, 0), instance), None);
        assert_eq!(service_owner(&build_query_packet(instance), instance), None);
        // Paquetes cortados: nunca debe fallar
        for n in 0..pkt.len() {
            let _ = service_owner(&pkt[..n], instance);
        }
    }

    #[test]
    fn answers_only_what_concerns_us_and_directly_when_asked() {
        let ask = |name: &str, direct: bool| {
            let mut q = build_query_packet(name);
            let class = q.len() - 2;
            q[class] |= if direct { 0x80 } else { 0 };
            airplay_question(&q, &sample()).map(|q| q.wants_direct_reply)
        };
        assert_eq!(ask("_airplay._tcp.local", false), Some(false));
        assert_eq!(ask("_airplay._tcp.local", true), Some(true), "así pregunta el iPhone al abrir la lista");
        assert_eq!(ask("Umbral-iPhone-DDEEFF.local", true), Some(true));
        assert_eq!(ask("_ipp._tcp.local", true), None);
        // Varias preguntas juntas: basta con que una de las nuestras lo pida
        let (a, b) = (build_query_packet("_ipp._tcp.local"), build_query_packet("_raop._tcp.local"));
        let mut both = [&a[..], &b[12..]].concat();
        both[5] = 2;
        *both.iter_mut().rev().nth(1).unwrap() |= 0x80;
        assert_eq!(airplay_question(&both, &sample()), Some(Question { wants_direct_reply: true }));
        for n in 12..both.len() {
            let _ = airplay_question(&both[..n], &sample());
        }
    }
}
