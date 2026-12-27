//! Utilidades de red sobre WinSock2 (0 crates):
//! - Espera de sockets con `WSAPoll`. Se usa en lugar de `SO_RCVTIMEO` porque Windows documenta que
//!   un socket queda en estado indeterminado cuando vence ese plazo (se pueden perder bytes), y para
//!   reaccionar al instante a los datos sin `sleep` de por medio.
//! - Lectura completa de TCP que nunca descarta lo ya recibido.
//! - Lista de interfaces IPv4 activas.

use std::ffi::c_int;
use std::io::{self, Read};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::os::windows::io::{AsRawSocket, RawSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const POLLIN: i16 = 0x0300; // POLLRDNORM | POLLRDBAND
const POLLNVAL: i16 = 0x0004;

#[repr(C)]
struct WsaPollFd {
    fd: usize,
    events: i16,
    revents: i16,
}

#[link(name = "ws2_32")]
extern "system" {
    fn WSAPoll(fd_array: *mut WsaPollFd, fds: u32, timeout_ms: c_int) -> c_int;
    fn recv(s: usize, buf: *mut u8, len: c_int, flags: c_int) -> c_int;
    fn ioctlsocket(s: usize, cmd: i32, argp: *mut u32) -> c_int;
}

/// Fila de `MIB_IPADDRTABLE` (`GetIpAddrTable`). Las direcciones vienen en orden de red.
#[repr(C)]
#[derive(Clone, Copy)]
struct MibIpAddrRow {
    addr: u32,
    index: u32,
    mask: u32,
    bcast: u32,
    reasm_size: u32,
    unused1: u16,
    kind: u16,
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetIpAddrTable(table: *mut u8, size: *mut u32, order: i32) -> u32;
}

/// Espera hasta `timeout` a que alguno de los sockets tenga datos, una conexión entrante o un cierre.
/// Devuelve qué sockets están listos, en el mismo orden.
pub fn wait_any<const N: usize>(socks: [RawSocket; N], timeout: Duration) -> io::Result<[bool; N]> {
    let mut fds = socks.map(|s| WsaPollFd {
        fd: s as usize,
        events: POLLIN,
        revents: 0,
    });
    let rc = unsafe { WSAPoll(fds.as_mut_ptr(), N as u32, timeout.as_millis() as c_int) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    if fds.iter().any(|f| f.revents & POLLNVAL != 0) {
        return Err(io::Error::from(io::ErrorKind::NotConnected));
    }
    // POLLERR / POLLHUP cuentan como "listo": la lectura siguiente informa el error o el cierre.
    Ok(fds.map(|f| f.revents != 0))
}

pub fn wait_one(sock: RawSocket, timeout: Duration) -> io::Result<bool> {
    wait_any([sock], timeout).map(|r| r[0])
}

/// Mira, sin consumirlo, qué hay esperando en el socket de video.
#[derive(Debug, Clone, Copy)]
pub struct SocketProbe(RawSocket);

impl SocketProbe {
    pub fn new(s: &TcpStream) -> Self {
        Self(s.as_raw_socket())
    }

    /// `true` si ya llegó entero otro cuadro de video, es decir, si el actual quedó viejo.
    /// Con un cuadro a medio llegar devuelve `false`: el actual es lo más nuevo que se puede mostrar.
    pub fn newer_frame_ready(&self) -> bool {
        const MSG_PEEK: c_int = 0x2;
        const FIONREAD: i32 = 0x4004_667F;
        /// Un cuadro mayor que el buffer de recepción nunca se ve entero: esto ya es atraso.
        const PLENTY: usize = 60 * 1024;

        if !wait_one(self.0, Duration::ZERO).unwrap_or(false) {
            return false;
        }
        let mut hdr = [0u8; 128];
        let mut available = 0u32;
        unsafe {
            let n = recv(self.0 as usize, hdr.as_mut_ptr(), hdr.len() as c_int, MSG_PEEK);
            if n < hdr.len() as c_int
                || ioctlsocket(self.0 as usize, FIONREAD, &mut available) != 0
            {
                return false;
            }
        }
        let size = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let is_video = hdr[4] == 0 && size > 0;
        is_video && (available as usize) >= (hdr.len() + size).min(PLENTY)
    }
}

/// Momento de la última señal de vida de una sesión (control, video o audio).
pub struct Activity {
    start: Instant,
    last_ms: AtomicU64,
}

impl Activity {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            last_ms: AtomicU64::new(0),
        }
    }

    pub fn touch(&self) {
        self.last_ms
            .store(self.start.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub fn idle(&self) -> Duration {
        let now = self.start.elapsed().as_millis() as u64;
        Duration::from_millis(now.saturating_sub(self.last_ms.load(Ordering::Relaxed)))
    }
}

/// Llena `buf` por completo, conservando siempre los bytes parciales aunque la red se detenga.
/// Devuelve `Ok(false)` si el otro extremo cerró o si `keep_going` pasó a `false`.
pub fn read_full(
    stream: &mut TcpStream,
    buf: &mut [u8],
    poll: Duration,
    keep_going: &dyn Fn() -> bool,
    activity: &Activity,
) -> io::Result<bool> {
    let mut got = 0usize;
    while got < buf.len() {
        if !keep_going() {
            return Ok(false);
        }
        if !wait_one(stream.as_raw_socket(), poll)? {
            continue;
        }
        match stream.read(&mut buf[got..]) {
            Ok(0) => return Ok(false),
            Ok(n) => {
                got += n;
                activity.touch();
            }
            Err(e) if is_transient(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

pub fn is_transient(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

/// Abre el puerto TCP preferido o, si otro programa lo ocupa, uno libre asignado por Windows
/// (el puerto real se le comunica al iPhone en la respuesta de `SETUP`).
pub fn bind_tcp_or_any(port: u16) -> io::Result<(TcpListener, u16)> {
    let l = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
    l.set_nonblocking(true)?;
    let p = l.local_addr()?.port();
    Ok((l, p))
}

/// Igual que `bind_tcp_or_any`, para UDP.
pub fn bind_udp_or_any(port: u16) -> io::Result<(UdpSocket, u16)> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))
        .or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
    s.set_nonblocking(true)?;
    let p = s.local_addr()?.port();
    Ok((s, p))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ipv4Iface {
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
}

impl Ipv4Iface {
    pub fn contains(&self, other: Ipv4Addr) -> bool {
        let m = u32::from(self.mask);
        m != 0 && u32::from(self.ip) & m == u32::from(other) & m
    }
}

/// Direcciones IPv4 de las interfaces conectadas (sin loopback). Las autoasignadas `169.254.x.x`
/// solo se incluyen si no hay ninguna otra.
pub fn list_ipv4_ifaces() -> Vec<Ipv4Iface> {
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const DISCONNECTED_OR_GONE: u16 = 0x0008 | 0x0040 | 0x0080;

    let mut size = 0u32;
    // `u32` para garantizar la alineación de la tabla.
    let mut table: Vec<u32> = Vec::new();
    for _ in 0..4 {
        let rc = unsafe { GetIpAddrTable(table.as_mut_ptr() as *mut u8, &mut size, 0) };
        if rc == 0 {
            break;
        }
        if rc != ERROR_INSUFFICIENT_BUFFER {
            return Vec::new();
        }
        table = vec![0u32; (size as usize).div_ceil(4) + 8];
        size = (table.len() * 4) as u32;
    }
    let Some(&count) = table.first() else {
        return Vec::new();
    };

    let row_words = std::mem::size_of::<MibIpAddrRow>() / 4;
    let mut all = Vec::new();
    for words in table[1..].chunks_exact(row_words).take(count as usize) {
        let row = unsafe { std::ptr::read(words.as_ptr() as *const MibIpAddrRow) };
        let ip = Ipv4Addr::from(row.addr.to_ne_bytes());
        if ip.is_loopback() || ip.is_unspecified() || row.kind & DISCONNECTED_OR_GONE != 0 {
            continue;
        }
        all.push(Ipv4Iface {
            ip,
            mask: Ipv4Addr::from(row.mask.to_ne_bytes()),
        });
    }
    if all.iter().any(|i| !i.ip.is_link_local()) {
        all.retain(|i| !i.ip.is_link_local());
    }
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn read_full_keeps_partial_data_across_stalls() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut tx = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut rx, _) = l.accept().unwrap();
        let writer = std::thread::spawn(move || {
            for part in [&b"abc"[..], &b"de"[..], &b"fgh"[..]] {
                tx.write_all(part).unwrap();
                std::thread::sleep(Duration::from_millis(60));
            }
            tx
        });
        let mut buf = [0u8; 8];
        let act = Activity::new();
        let ok = read_full(&mut rx, &mut buf, Duration::from_millis(10), &|| true, &act).unwrap();
        assert!(ok);
        assert_eq!(&buf, b"abcdefgh");
        drop(writer.join().unwrap());
        // Con el otro extremo cerrado, informa cierre en vez de bloquearse
        assert!(!read_full(&mut rx, &mut buf, Duration::from_millis(10), &|| true, &act).unwrap());
    }

    #[test]
    fn probe_only_reports_complete_newer_frames() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut tx = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (rx, _) = l.accept().unwrap();
        let probe = SocketProbe::new(&rx);
        let settle = || std::thread::sleep(Duration::from_millis(50));
        assert!(!probe.newer_frame_ready(), "sin datos");
        let mut hdr = [0u8; 128];
        hdr[0] = 200; // 200 bytes, tipo 0 = video
        tx.write_all(&hdr).unwrap();
        tx.write_all(&[1; 150]).unwrap();
        settle();
        assert!(!probe.newer_frame_ready(), "cuadro incompleto");
        tx.write_all(&[1; 50]).unwrap();
        settle();
        assert!(probe.newer_frame_ready(), "cuadro completo");
        // Mirar no consume: siguen los 328 bytes
        let mut rx = rx;
        let mut all = [0u8; 328];
        rx.read_exact(&mut all).unwrap();
        hdr[4] = 2; // latido: no es un cuadro más nuevo
        tx.write_all(&hdr).unwrap();
        settle();
        assert!(!probe.newer_frame_ready(), "latido");
    }

    #[test]
    #[ignore = "abre puertos de red: corre en el CI con --include-ignored"]
    fn busy_port_falls_back_to_a_free_one() {
        let (a, pa) = bind_tcp_or_any(0).unwrap();
        let (_b, pb) = bind_tcp_or_any(pa).unwrap();
        assert_ne!(pa, pb);
        drop(a);
    }

    #[test]
    fn iface_subnet_match() {
        let i = Ipv4Iface {
            ip: Ipv4Addr::new(192, 168, 1, 50),
            mask: Ipv4Addr::new(255, 255, 255, 0),
        };
        assert!(i.contains(Ipv4Addr::new(192, 168, 1, 7)));
        assert!(!i.contains(Ipv4Addr::new(10, 0, 0, 7)));
        // No debe fallar en ningún equipo, tenga o no red
        let _ = list_ipv4_ifaces();
    }
}
