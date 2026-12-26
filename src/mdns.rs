//! Responder mDNS / DNS-SD (Bonjour) implementado desde cero en Rust puro (0 crates).
//! Anuncia `_airplay._tcp.local` y `_raop._tcp.local` en multicast `224.0.0.251:5353`
//! usando WinSock2 `SO_REUSEADDR` para coexistir con el servicio mDNS nativo de Windows.

use std::ffi::c_int;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, UdpSocket};
use std::os::windows::io::FromRawSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MDNS_PORT: u16 = 5353;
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

pub struct MdnsConfig {
    pub service_name: String,
    pub hostname: String,
    pub local_ip: Ipv4Addr,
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

fn create_mdns_socket(local_ip: Ipv4Addr) -> io::Result<UdpSocket> {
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
        let _ = udp.join_multicast_v4(&MDNS_MULTICAST_IP, &local_ip);
        let _ = udp.join_multicast_v4(&MDNS_MULTICAST_IP, &Ipv4Addr::UNSPECIFIED);
        let _ = udp.set_multicast_ttl_v4(255);
        let _ = udp.set_multicast_loop_v4(true);
        let _ = udp.set_read_timeout(Some(Duration::from_millis(200)));
        Ok(udp)
    }
}

/// Ejecuta el responder mDNS en segundo plano hasta que `running` sea `false`.
pub fn run_mdns_responder(cfg: MdnsConfig, running: Arc<AtomicBool>) -> io::Result<()> {
    let sock = create_mdns_socket(cfg.local_ip)?;
    let multicast_dest = SocketAddrV4::new(MDNS_MULTICAST_IP, MDNS_PORT);

    let announce_pkt = build_announcement_packet(&cfg, 120);
    // Ráfaga inicial de 3 anuncios para que el iPhone lo detecte al instante
    for _ in 0..3 {
        let _ = sock.send_to(&announce_pkt, multicast_dest);
        std::thread::sleep(Duration::from_millis(250));
    }

    let mut last_periodic = Instant::now();
    let mut buf = [0u8; 4096];

    while running.load(Ordering::Relaxed) {
        if last_periodic.elapsed() >= Duration::from_secs(20) {
            let _ = sock.send_to(&announce_pkt, multicast_dest);
            last_periodic = Instant::now();
        }

        match sock.recv_from(&mut buf) {
            Ok((n, src)) if n >= 12 => {
                let flags = u16::from_be_bytes([buf[2], buf[3]]);
                let is_query = (flags & 0x8000) == 0;
                if is_query && query_matches_airplay(&buf[..n], &cfg) {
                    // Responder por multicast y también unicast si viene de puerto != 5353
                    let _ = sock.send_to(&announce_pkt, multicast_dest);
                    if src.port() != MDNS_PORT {
                        let _ = sock.send_to(&announce_pkt, src);
                    }
                }
            }
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut => {}
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(_) => {}
        }
    }

    // Paquete Goodbye (TTL = 0) al cerrar la app
    let goodbye = build_announcement_packet(&cfg, 0);
    let _ = sock.send_to(&goodbye, multicast_dest);
    Ok(())
}

fn query_matches_airplay(pkt: &[u8], cfg: &MdnsConfig) -> bool {
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let mut pos = 12usize;
    let host_fqdn = format!("{}.local", cfg.hostname).to_ascii_lowercase();

    for _ in 0..qdcount.min(32) {
        let Some((name, next_pos)) = parse_dns_name(pkt, pos) else {
            break;
        };
        pos = next_pos;
        if pos + 4 > pkt.len() {
            break;
        }
        let qtype = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        pos += 4;

        let lower = name.to_ascii_lowercase();
        if lower == "_airplay._tcp.local"
            || lower == "_raop._tcp.local"
            || lower == "_services._dns-sd._udp.local"
            || lower == host_fqdn
            || lower.ends_with("._airplay._tcp.local")
            || lower.ends_with("._raop._tcp.local")
        {
            if matches!(qtype, TYPE_PTR | TYPE_SRV | TYPE_TXT | TYPE_A | TYPE_ANY) {
                return true;
            }
        }
    }
    false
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
pub fn build_announcement_packet(cfg: &MdnsConfig, ttl: u32) -> Vec<u8> {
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
        &cfg.local_ip.octets(),
    );

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_mdns_airplay_packet() {
        let cfg = MdnsConfig {
            service_name: "Umbral iPhone".into(),
            hostname: "umbral-iphone".into(),
            local_ip: Ipv4Addr::new(192, 168, 1, 50),
            airplay_port: 7000,
            mac_colon: "AA:BB:CC:DD:EE:FF".into(),
            mac_plain: "AABBCCDDEEFF".into(),
            pk_hex: "00".repeat(32),
            pi_uuid: "b08f5a79-db29-4384-b456-a4784d9e6055".into(),
        };
        let pkt = build_announcement_packet(&cfg, 120);
        assert!(pkt.len() > 200);
        assert_eq!(u16::from_be_bytes([pkt[2], pkt[3]]), 0x8400);
        assert_eq!(u16::from_be_bytes([pkt[6], pkt[7]]), 9);
    }
}
