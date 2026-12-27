//! Servidor AirPlay RTSP/HTTP (puerto 7000) y receptor de video Mirroring H.264 (puerto 7100)
//! implementados desde cero en Rust puro (0 crates).

use crate::audio::{self, AudioControls, AudioIssue, AudioSockets};
use crate::bplist::{self, Plist};
use crate::crypto::{
    ed25519_verify, random_bytes_32, sha512, x25519, x25519_base, Aes128Cbc, Aes128Ctr,
    Ed25519Keypair,
};
use crate::fairplay::FairPlayProvider;
use crate::net::{self, Activity, SocketProbe};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Cada cuánto se revisa si hay que detener un hilo de red. No añade latencia a los datos.
const STOP_POLL: Duration = Duration::from_millis(50);
/// Sin ninguna señal (control, video ni audio) durante este lapso, la sesión se da por muerta.
/// El iPhone manda `/feedback` cada 2 s mientras duplica pantalla.
const DEAD_SESSION: Duration = Duration::from_secs(30);
/// Si además hay otra conexión esperando turno, se libera antes.
const DEAD_IF_SAME_PHONE_WAITS: Duration = Duration::from_millis(3500);
const DEAD_IF_OTHER_WAITS: Duration = Duration::from_secs(6);
/// Sesión que aún no abrió video ni audio y calla mientras otra espera.
const IDLE_IF_OTHER_WAITS: Duration = Duration::from_secs(2);
/// Conexiones abiertas a la vez. De sobra para todos los aparatos Apple de una casa.
const MAX_GUESTS: usize = 64;

type EventSink = Arc<dyn Fn(AirPlayEvent) + Send + Sync>;

pub struct AirPlayConfig {
    /// Compartido con mDNS, que puede ajustarlo si otro equipo ya usa el mismo nombre.
    pub service_name: Arc<Mutex<String>>,
    pub video_port: u16,
    pub mac_colon: String,
    pub pi_uuid: String,
    pub keypair: Ed25519Keypair,
    pub audio_delay_ms: Arc<AtomicU32>,
    pub local_volume_pct: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
    /// Está todo lo necesario para duplicar pantalla. Mientras no, se rechaza al iPhone al instante
    /// en vez de dejarlo esperando.
    pub ready: Arc<AtomicBool>,
    /// Ya entró una conexión de otro equipo: la red y el Firewall la dejan pasar.
    pub reached: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum AirPlayEvent {
    ClientConnected(String),
    PairVerified,
    FairPlayRequired(String),
    MirroringStarted { video_port: u16 },
    /// El iPhone cerró solo el video; la conexión sigue abierta.
    MirroringStopped,
    AudioUnavailable(AudioIssue),
    /// Reinicio del stream de *video* (conexión o formato nuevos).
    Flush,
    H264Frame {
        annex_b: Vec<u8>,
        timestamp_ms: u32,
        is_keyframe: bool,
        /// Permite saber, ya decodificado el cuadro, si hay otro más nuevo esperando.
        backlog: SocketProbe,
    },
    ClientDisconnected,
}

struct PairVerifyState {
    server_ecdh_pub: [u8; 32],
    client_ecdh_pub: [u8; 32],
    client_ed_pub: [u8; 32],
    ecdh_secret: [u8; 32],
    aes_ctr: Aes128Ctr,
}

struct SessionState {
    pair_verify: Option<PairVerifyState>,
    ecdh_secret: Option<[u8; 32]>,
    aes_key: Option<[u8; 16]>,
    eiv: Option<[u8; 16]>,
    volume_bits: Arc<AtomicU32>,
    timing_sock: Option<UdpSocket>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            pair_verify: None,
            ecdh_secret: None,
            aes_key: None,
            eiv: None,
            volume_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            timing_sock: None,
        }
    }
}

struct MediaThread {
    active: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

/// Puertos de video y audio (abiertos durante toda la vida de la app) y los hilos que los atienden.
///
/// Al mantener los puertos abiertos, el iPhone siempre puede conectar en cuanto recibe la respuesta
/// de `SETUP`, y reiniciar un stream nunca choca con el puerto del anterior.
struct MediaStreams {
    video_listener: Arc<TcpListener>,
    video_port: u16,
    audio_sock: Arc<UdpSocket>,
    audio_port: u16,
    audio_control: Arc<UdpSocket>,
    audio_control_port: u16,
    video: Option<MediaThread>,
    audio: Option<MediaThread>,
    /// Hilo de audio ya detenido que quizá aún está cerrando ffmpeg.
    retiring_audio: Option<JoinHandle<()>>,
    audio_flush: Arc<AtomicU32>,
}

impl MediaStreams {
    fn open(video_port: u16) -> io::Result<Self> {
        let (video_listener, vport) = net::bind_tcp_or_any(video_port)?;
        let (audio_sock, aport) = net::bind_udp_or_any(AUDIO_DATA_PORT)?;
        let (audio_control, cport) = net::bind_udp_or_any(AUDIO_CTRL_PORT)?;
        if (vport, aport, cport) != (video_port, AUDIO_DATA_PORT, AUDIO_CTRL_PORT) {
            println!(
                "[AirPlay] Puertos alternativos: video TCP {}, audio UDP {}, control de audio UDP {}",
                vport, aport, cport
            );
        }
        Ok(Self {
            video_listener: Arc::new(video_listener),
            video_port: vport,
            audio_sock: Arc::new(audio_sock),
            audio_port: aport,
            audio_control: Arc::new(audio_control),
            audio_control_port: cport,
            video: None,
            audio: None,
            retiring_audio: None,
            audio_flush: Arc::new(AtomicU32::new(0)),
        })
    }

    fn any_active(&self) -> bool {
        self.video.is_some() || self.audio.is_some()
    }

    /// Detiene el video y espera a su hilo, para que no llegue ningún cuadro después.
    fn stop_video(&mut self) {
        if let Some(t) = self.video.take() {
            t.active.store(false, Ordering::Relaxed);
            let _ = t.handle.join();
        }
        // Descartar conexiones que quedaron en cola del stream anterior
        while self.video_listener.accept().is_ok() {}
    }

    /// Detiene el audio sin esperar el cierre de ffmpeg (lo espera el siguiente hilo de audio).
    fn stop_audio(&mut self) {
        if let Some(t) = self.audio.take() {
            t.active.store(false, Ordering::Relaxed);
            self.retiring_audio = Some(t.handle);
        }
    }

    /// Descarta paquetes rezagados del audio anterior: van con otra clave y sonarían a ruido.
    fn discard_old_audio(&self) {
        let mut scrap = [0u8; 2048];
        for sock in [&self.audio_sock, &self.audio_control] {
            for _ in 0..10_000 {
                match sock.recv(&mut scrap) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    _ => {}
                }
            }
        }
    }

    fn stop_all(&mut self) {
        self.stop_audio();
        self.stop_video();
    }
}

const AUDIO_DATA_PORT: u16 = 7011;
const AUDIO_CTRL_PORT: u16 = 7012;

/// Abre el puerto de control. Conviene hacerlo antes que nada: desde que el iPhone ve este PC, ya
/// puede conectar, y lo que llegue antes de tiempo espera en la cola de Windows.
pub fn listen(port: u16) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Conexión que pidió empezar una sesión y pasa al hilo que maneja FairPlay, el video y el audio.
struct Handoff {
    stream: TcpStream,
    peer: SocketAddr,
    parser: RequestParser,
    session: SessionState,
    /// La petición con la que empieza, aún sin contestar.
    first: ControlRequest,
}

impl Handoff {
    /// El iPhone se cansó de esperar y cerró. (No manda nada más mientras espera la respuesta.)
    fn hung_up(&self) -> bool {
        net::wait_one(self.stream.as_raw_socket(), Duration::ZERO).unwrap_or(true)
            && !matches!(self.stream.peek(&mut [0]), Ok(n) if n > 0)
    }
}

/// Recibe todas las conexiones, cada una en su hilo.
///
/// Los aparatos Apple de la casa consultan `/info` y dejan la conexión abierta: si se atendiera de a
/// una, cada iPad o Mac haría esperar al iPhone que quiere duplicar pantalla.
pub struct FrontDesk {
    sessions: mpsc::Receiver<Handoff>,
    thread: JoinHandle<()>,
}

impl FrontDesk {
    pub fn open(listener: TcpListener, cfg: Arc<AirPlayConfig>, running: Arc<AtomicBool>) -> Self {
        let (to_session, sessions) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut guests: Vec<JoinHandle<()>> = Vec::new();
            while running.load(Ordering::Relaxed) {
                let Some((stream, peer)) = accept_control(&listener) else {
                    if net::wait_one(listener.as_raw_socket(), Duration::from_millis(250)).is_err() {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    continue;
                };
                if !cfg.reached.load(Ordering::Relaxed) && !is_this_computer(peer.ip()) {
                    cfg.reached.store(true, Ordering::Relaxed);
                }
                guests.retain(|g| !g.is_finished());
                if guests.len() >= MAX_GUESTS {
                    continue;
                }
                let (cfg, running, to_session) = (cfg.clone(), running.clone(), to_session.clone());
                guests.push(std::thread::spawn(move || {
                    if let Err(e) = greet(stream, peer, &cfg, &running, &to_session) {
                        eprintln!("[AirPlay] Conexión con {} terminada: {}", peer, e);
                    }
                }));
            }
            for g in guests {
                let _ = g.join();
            }
        });
        Self { sessions, thread }
    }

    /// Atiende las sesiones, de a una, hasta que la app se cierre.
    pub fn run_sessions(
        self,
        cfg: &AirPlayConfig,
        mut fairplay: Box<dyn FairPlayProvider>,
        running: &Arc<AtomicBool>,
        on_event: &EventSink,
    ) -> io::Result<()> {
        let mut media = MediaStreams::open(cfg.video_port)?;
        let ctx = SessionCtx { cfg, sessions: &self.sessions, running, on_event };
        let mut waiting: Option<Handoff> = None;

        while running.load(Ordering::Relaxed) {
            let next = waiting.take();
            let Some(next) = next.or_else(|| self.sessions.recv_timeout(Duration::from_millis(250)).ok()) else {
                continue;
            };
            if next.hung_up() {
                continue;
            }
            let peer = next.peer;
            on_event(AirPlayEvent::ClientConnected(peer.to_string()));
            if next.session.ecdh_secret.is_some() {
                on_event(AirPlayEvent::PairVerified);
            }
            fairplay.reset();

            // Un mensaje inesperado nunca debe dejar el receptor fuera de servicio.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_session(next, &ctx, fairplay.as_mut(), &mut media, &mut waiting)
            }));
            match result {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("[AirPlay] Sesión con {} terminada: {}", peer, e),
                Err(_) => eprintln!("[AirPlay] Error interno atendiendo a {}; se cierra esa sesión", peer),
            }

            media.stop_all();
            on_event(AirPlayEvent::ClientDisconnected);
        }

        if let Some(h) = media.retiring_audio.take() {
            let _ = h.join();
        }
        self.close();
        Ok(())
    }

    /// Deja de atender sesiones: suelta a quien esperaba una y, cuando la app termina, cierra el resto.
    pub fn close(self) {
        drop(self.sessions);
        let _ = self.thread.join();
    }
}

/// Lo que necesita una sesión del servidor.
struct SessionCtx<'a> {
    cfg: &'a AirPlayConfig,
    sessions: &'a mpsc::Receiver<Handoff>,
    running: &'a Arc<AtomicBool>,
    on_event: &'a EventSink,
}

fn accept_control(listener: &TcpListener) -> Option<(TcpStream, SocketAddr)> {
    let (stream, peer) = listener.accept().ok()?;
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    Some((stream, peer))
}

fn is_this_computer(ip: IpAddr) -> bool {
    ip.is_loopback() || net::list_ipv4_ifaces().iter().any(|i| IpAddr::V4(i.ip) == ip)
}

/// Contesta lo que no compite con nadie (información y verificación) hasta que la conexión pide
/// empezar una sesión. FairPlay y los puertos de video y audio son uno solo: ahí pasa a su hilo.
fn greet(
    mut stream: TcpStream,
    peer: SocketAddr,
    cfg: &AirPlayConfig,
    running: &AtomicBool,
    to_session: &mpsc::Sender<Handoff>,
) -> io::Result<()> {
    let mut parser = RequestParser::default();
    let mut session = SessionState::default();
    let mut last_data = Instant::now();
    let mut chunk = [0u8; 16 * 1024];

    while running.load(Ordering::Relaxed) && last_data.elapsed() < DEAD_SESSION {
        let Some(req) = parser.next()? else {
            if net::wait_one(stream.as_raw_socket(), Duration::from_millis(250))? {
                match stream.read(&mut chunk) {
                    Ok(0) => return Ok(()),
                    Ok(n) => {
                        last_data = Instant::now();
                        parser.feed(&chunk[..n]);
                    }
                    Err(e) if net::is_transient(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            continue;
        };
        println!("[AirPlay] {} {} ({} bytes) de {}", req.method, req.path, req.body.len(), peer);

        if req.path != "/fp-setup" && req.method != "SETUP" {
            answer_common(&mut stream, &req, cfg, &mut session)?;
        } else if cfg.ready.load(Ordering::Relaxed) {
            // Si la sesión ya no existe (la app se cierra), la conexión se suelta sola
            let _ = to_session.send(Handoff { stream, peer, parser, session, first: req });
            return Ok(());
        } else {
            reply(&mut stream, &req, 501, "Not Implemented", None, &[])?;
        }
    }
    Ok(())
}

struct ControlRequest {
    method: String,
    path: String,
    protocol: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// Separa peticiones RTSP/HTTP de un flujo TCP sin perder datos parciales entre lecturas.
#[derive(Default)]
struct RequestParser {
    buf: Vec<u8>,
}

impl RequestParser {
    const MAX_HEAD: usize = 64 * 1024;
    const MAX_BODY: usize = 4 * 1024 * 1024;

    fn feed(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Devuelve la siguiente petición completa, `None` si faltan datos, o error si es inválida.
    fn next(&mut self) -> io::Result<Option<ControlRequest>> {
        let invalid = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());

        let blank = self.buf.iter().take_while(|b| matches!(b, b'\r' | b'\n')).count();
        self.buf.drain(..blank);

        let Some(head_len) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            if self.buf.len() > Self::MAX_HEAD {
                return Err(invalid("cabecera demasiado grande"));
            }
            return Ok(None);
        };

        let head = String::from_utf8_lossy(&self.buf[..head_len]).into_owned();
        let mut lines = head.split("\r\n");
        let mut parts = lines.next().unwrap_or("").split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("/").to_string();
        let protocol = parts.next().unwrap_or("RTSP/1.0").to_string();
        let headers: HashMap<String, String> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .collect();

        let content_len = headers
            .get("content-length")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        if content_len > Self::MAX_BODY {
            return Err(invalid("cuerpo demasiado grande"));
        }
        let body_start = head_len + 4;
        let end = body_start + content_len;
        if self.buf.len() < end {
            return Ok(None);
        }
        let body = self.buf[body_start..end].to_vec();
        self.buf.drain(..end);

        Ok(Some(ControlRequest {
            method,
            path,
            protocol,
            headers,
            body,
        }))
    }
}

const PLIST: Option<&str> = Some("application/x-apple-binary-plist");
const BINARY: Option<&str> = Some("application/octet-stream");

fn reply(
    stream: &mut TcpStream,
    req: &ControlRequest,
    status_code: u16,
    status_text: &str,
    content_type: Option<&str>,
    body: &[u8],
) -> io::Result<()> {
    let proto = if req.protocol.starts_with("HTTP/") {
        "HTTP/1.1"
    } else {
        "RTSP/1.0"
    };
    let mut head = format!(
        "{} {} {}\r\nServer: AirTunes/220.68\r\n",
        proto, status_code, status_text
    );
    if let Some(seq) = req.headers.get("cseq") {
        head.push_str(&format!("CSeq: {}\r\n", seq));
    }
    if let Some(ct) = content_type {
        head.push_str(&format!("Content-Type: {}\r\n", ct));
    }
    if req.method == "OPTIONS" {
        head.push_str(
            "Public: ANNOUNCE, SETUP, RECORD, PAUSE, FLUSH, TEARDOWN, OPTIONS, GET_PARAMETER, SET_PARAMETER, POST, GET\r\n",
        );
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));

    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

/// Espera la siguiente petición. Devuelve `None` cuando la sesión terminó: porque el iPhone cerró,
/// porque la app se cierra, o porque dejó de dar señales (Wi-Fi caído) y hay que liberar el turno.
fn wait_request(
    stream: &mut TcpStream,
    peer: SocketAddr,
    parser: &mut RequestParser,
    ctx: &SessionCtx,
    media_active: bool,
    activity: &Activity,
    last_request: Instant,
    waiting: &mut Option<Handoff>,
) -> io::Result<Option<ControlRequest>> {
    let mut chunk = [0u8; 16 * 1024];
    while ctx.running.load(Ordering::Relaxed) {
        if let Some(req) = parser.next()? {
            return Ok(Some(req));
        }

        if waiting.as_ref().is_some_and(Handoff::hung_up) {
            *waiting = None;
        }
        if waiting.is_none() {
            *waiting = ctx.sessions.try_recv().ok();
        }

        if net::wait_one(stream.as_raw_socket(), Duration::from_millis(100))? {
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(None),
                Ok(n) => {
                    activity.touch();
                    parser.feed(&chunk[..n]);
                    continue;
                }
                Err(e) if net::is_transient(&e) => {}
                Err(e) => return Err(e),
            }
        }

        let limit = match waiting {
            Some(w) if media_active && w.peer.ip() == peer.ip() => DEAD_IF_SAME_PHONE_WAITS,
            Some(_) if media_active => DEAD_IF_OTHER_WAITS,
            Some(_) if last_request.elapsed() >= IDLE_IF_OTHER_WAITS => Duration::ZERO,
            _ => DEAD_SESSION,
        };
        if activity.idle() >= limit {
            println!("[AirPlay] {} dejó de responder; se libera la conexión", peer);
            return Ok(None);
        }
    }
    Ok(None)
}

/// Peticiones que no dependen de la sesión en curso; las desconocidas se aceptan sin más.
/// Devuelve `true` si con esta el iPhone terminó de verificarse.
fn answer_common(
    stream: &mut TcpStream,
    req: &ControlRequest,
    cfg: &AirPlayConfig,
    session: &mut SessionState,
) -> io::Result<bool> {
    let mut verified = false;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/info") => {
            reply(stream, req, 200, "OK", PLIST, &bplist::encode(&build_info_plist(cfg)))?;
        }
        ("POST", "/pair-setup") => reply(stream, req, 200, "OK", BINARY, &cfg.keypair.public)?,
        ("POST", "/pair-verify") => match handle_pair_verify(&req.body, &cfg.keypair, session) {
            Ok((body, done)) => {
                verified = done;
                if done {
                    println!("[AirPlay] Pair-Verify (X25519 + Ed25519) completado con éxito.");
                }
                reply(stream, req, 200, "OK", BINARY.filter(|_| !body.is_empty()), &body)?;
            }
            Err(e) => {
                eprintln!("[AirPlay] Error en /pair-verify: {}", e);
                reply(stream, req, 401, "Unauthorized", None, &[])?;
            }
        },
        ("GET_PARAMETER", _) if String::from_utf8_lossy(&req.body).contains("volume") => {
            reply(stream, req, 200, "OK", Some("text/parameters"), b"volume: 0.000000\r\n")?;
        }
        // OPTIONS, RECORD, POST /feedback, etc.
        _ => reply(stream, req, 200, "OK", None, &[])?,
    }
    Ok(verified)
}

/// Atiende una sesión de duplicación, de principio a fin.
fn run_session(
    start: Handoff,
    ctx: &SessionCtx,
    fairplay: &mut dyn FairPlayProvider,
    media: &mut MediaStreams,
    waiting: &mut Option<Handoff>,
) -> io::Result<()> {
    let SessionCtx { cfg, on_event, .. } = *ctx;
    let Handoff { mut stream, peer, mut parser, mut session, first } = start;
    let activity = Arc::new(Activity::new());
    // Última petición real (los latidos `/feedback` no cuentan)
    let mut last_request = Instant::now();
    let mut next = Some(first);

    while let Some(req) = next {
        if req.path != "/feedback" {
            last_request = Instant::now();
        }

        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/fp-setup") => match fairplay.setup_stage(&req.body) {
                Ok(body) => reply(&mut stream, &req, 200, "OK", BINARY, &body)?,
                Err(msg) => {
                    eprintln!("[AirPlay] {}", msg);
                    on_event(AirPlayEvent::FairPlayRequired(msg));
                    reply(&mut stream, &req, 501, "Not Implemented", None, &[])?;
                }
            },
            ("SETUP", _) => {
                let plist = handle_setup(&req.body, peer, ctx, fairplay, &mut session, media, &activity);
                reply(&mut stream, &req, 200, "OK", PLIST, &bplist::encode(&plist))?;
            }
            ("SET_PARAMETER", _) => {
                let req_text = String::from_utf8_lossy(&req.body);
                for line in req_text.lines() {
                    if let Some(rest) = line.strip_prefix("volume:") {
                        if let Ok(db) = rest.trim().parse::<f32>() {
                            let gain = audio::airplay_db_to_gain(db);
                            session
                                .volume_bits
                                .store(gain.to_bits(), Ordering::Relaxed);
                        }
                    }
                }
                reply(&mut stream, &req, 200, "OK", None, &[])?;
            }
            // FLUSH es del audio (pausa, salto de pista). El video tiene su propia conexión y no se
            // toca: vaciarlo aquí lo congelaba hasta el siguiente cuadro clave.
            ("FLUSH", _) => {
                media.audio_flush.fetch_add(1, Ordering::Relaxed);
                reply(&mut stream, &req, 200, "OK", None, &[])?;
            }
            ("TEARDOWN", _) => {
                let streams = teardown_streams(&req.body);
                if streams.contains(&STREAM_AUDIO) {
                    media.stop_audio();
                }
                if streams.contains(&STREAM_VIDEO) {
                    media.stop_video();
                    on_event(AirPlayEvent::MirroringStopped);
                }
                if streams.is_empty() {
                    media.stop_all();
                }
                reply(&mut stream, &req, 200, "OK", None, &[])?;
                // Solo un TEARDOWN sin lista de streams termina la sesión completa
                if streams.is_empty() {
                    break;
                }
            }
            _ => {
                if answer_common(&mut stream, &req, cfg, &mut session)? {
                    on_event(AirPlayEvent::PairVerified);
                }
            }
        }

        next = wait_request(
            &mut stream,
            peer,
            &mut parser,
            ctx,
            media.any_active(),
            &activity,
            last_request,
            waiting,
        )?;
        if let Some(req) = &next {
            println!("[AirPlay] {} {} ({} bytes)", req.method, req.path, req.body.len());
        }
    }

    Ok(())
}

const STREAM_AUDIO: i64 = 96;
const STREAM_VIDEO: i64 = 110;

/// Tipos de stream que nombra un `TEARDOWN` (vacío = cerrar toda la sesión).
fn teardown_streams(body: &[u8]) -> Vec<i64> {
    let Ok(plist) = bplist::decode(body) else {
        return Vec::new();
    };
    plist
        .as_dict()
        .and_then(|d| d.get("streams"))
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|s| s.as_dict()?.get("type")?.as_i64())
                .collect()
        })
        .unwrap_or_default()
}

fn build_info_plist(cfg: &AirPlayConfig) -> Plist {
    let features: i64 = (0x1Ei64 << 32) | 0x5A7FFFF7i64;
    Plist::dict(&[
        ("deviceid", Plist::String(cfg.mac_colon.clone())),
        ("features", Plist::Int(features)),
        ("model", Plist::String("AppleTV3,2".into())),
        (
            "name",
            Plist::String(cfg.service_name.lock().map(|n| n.clone()).unwrap_or_default()),
        ),
        ("pi", Plist::String(cfg.pi_uuid.clone())),
        ("pk", Plist::Data(cfg.keypair.public.to_vec())),
        ("sourceVersion", Plist::String("220.68".into())),
        ("statusFlags", Plist::Int(68)),
        ("vv", Plist::Int(2)),
        ("keepAliveLowPower", Plist::Bool(true)),
        ("keepAliveSendStatsAsBody", Plist::Bool(true)),
        ("initialVolume", Plist::Real(0.0)),
        (
            "audioLatencies",
            Plist::Array(vec![
                Plist::dict(&[
                    ("type", Plist::Int(100)),
                    ("audioType", Plist::String("default".into())),
                    ("inputLatencyMicros", Plist::Int(0)),
                    ("outputLatencyMicros", Plist::Bool(false)),
                ]),
                Plist::dict(&[
                    ("type", Plist::Int(101)),
                    ("audioType", Plist::String("default".into())),
                    ("inputLatencyMicros", Plist::Int(0)),
                    ("outputLatencyMicros", Plist::Bool(false)),
                ]),
            ]),
        ),
        (
            "audioFormats",
            Plist::Array(vec![
                Plist::dict(&[
                    ("type", Plist::Int(100)),
                    ("audioInputFormats", Plist::Int(0x3fffffc)),
                    ("audioOutputFormats", Plist::Int(0x3fffffc)),
                ]),
                Plist::dict(&[
                    ("type", Plist::Int(101)),
                    ("audioInputFormats", Plist::Int(0x3fffffc)),
                    ("audioOutputFormats", Plist::Int(0x3fffffc)),
                ]),
            ]),
        ),
        (
            "displays",
            Plist::Array(vec![Plist::dict(&[
                ("features", Plist::Int(14)),
                // Anunciar lienzo 4K UHD (3840x2160) para que iOS envíe el iPhone vertical en alta nitidez (~996x2160)
                ("height", Plist::Int(2160)),
                ("heightPhysical", Plist::Int(0)),
                ("heightPixels", Plist::Int(2160)),
                ("maxFPS", Plist::Int(60)),
                ("overscanned", Plist::Bool(false)),
                ("refreshRate", Plist::Real(1.0 / 60.0)),
                ("rotation", Plist::Bool(false)),
                ("uuid", Plist::String("e0ff8a27-6738-3d56-8a16-cc53aacee925".into())),
                ("width", Plist::Int(3840)),
                ("widthPhysical", Plist::Int(0)),
                ("widthPixels", Plist::Int(3840)),
            ])]),
        ),
    ])
}

/// Handshake criptográfico `/pair-verify` en 2 etapas (X25519 + Ed25519 + SHA-512 + AES-128-CTR).
fn handle_pair_verify(
    body: &[u8],
    keypair: &Ed25519Keypair,
    session: &mut SessionState,
) -> Result<(Vec<u8>, bool), String> {
    if body.len() < 68 {
        return Err(format!("Cuerpo /pair-verify demasiado corto: {} bytes", body.len()));
    }
    let stage = body[0];

    if stage == 1 {
        let mut client_ecdh_pub = [0u8; 32];
        let mut client_ed_pub = [0u8; 32];
        client_ecdh_pub.copy_from_slice(&body[4..36]);
        client_ed_pub.copy_from_slice(&body[36..68]);

        let server_ecdh_priv = random_bytes_32();
        let server_ecdh_pub = x25519_base(&server_ecdh_priv);
        let shared_secret = x25519(&server_ecdh_priv, &client_ecdh_pub);

        let key_hash = sha512(&[b"Pair-Verify-AES-Key", &shared_secret]);
        let iv_hash = sha512(&[b"Pair-Verify-AES-IV", &shared_secret]);
        let mut aes_key = [0u8; 16];
        let mut aes_iv = [0u8; 16];
        aes_key.copy_from_slice(&key_hash[..16]);
        aes_iv.copy_from_slice(&iv_hash[..16]);

        let mut msg = [0u8; 64];
        msg[..32].copy_from_slice(&server_ecdh_pub);
        msg[32..64].copy_from_slice(&client_ecdh_pub);
        let mut sig = keypair.sign(&msg);

        let mut aes_ctr = Aes128Ctr::new(&aes_key, &aes_iv);
        aes_ctr.apply_keystream(&mut sig);

        session.pair_verify = Some(PairVerifyState {
            server_ecdh_pub,
            client_ecdh_pub,
            client_ed_pub,
            ecdh_secret: shared_secret,
            aes_ctr,
        });

        let mut resp = Vec::with_capacity(96);
        resp.extend_from_slice(&server_ecdh_pub);
        resp.extend_from_slice(&sig);
        Ok((resp, false))
    } else {
        let pv = session
            .pair_verify
            .as_mut()
            .ok_or("Etapa 2 de /pair-verify recibida antes de etapa 1")?;

        let mut client_sig = [0u8; 64];
        client_sig.copy_from_slice(&body[4..68]);
        pv.aes_ctr.apply_keystream(&mut client_sig);

        let mut msg = [0u8; 64];
        msg[..32].copy_from_slice(&pv.client_ecdh_pub);
        msg[32..64].copy_from_slice(&pv.server_ecdh_pub);

        if !ed25519_verify(&pv.client_ed_pub, &msg, &client_sig) {
            return Err("Firma Ed25519 del iPhone inválida en /pair-verify".into());
        }

        session.ecdh_secret = Some(pv.ecdh_secret);
        Ok((Vec::new(), true))
    }
}

fn handle_setup(
    body: &[u8],
    peer: SocketAddr,
    ctx: &SessionCtx,
    fairplay: &mut dyn FairPlayProvider,
    session: &mut SessionState,
    media: &mut MediaStreams,
    activity: &Arc<Activity>,
) -> Plist {
    let SessionCtx { cfg, running, on_event, .. } = *ctx;
    let Ok(plist) = bplist::decode(body) else {
        return Plist::dict(&[("eventPort", Plist::Int(0)), ("timingPort", Plist::Int(0))]);
    };

    let Some(dict) = plist.as_dict() else {
        return Plist::dict(&[("eventPort", Plist::Int(0)), ("timingPort", Plist::Int(0))]);
    };

    // Primer SETUP: trae ekey y eiv
    if let (Some(ekey), Some(eiv)) = (
        dict.get("ekey").and_then(|v| v.as_bytes()),
        dict.get("eiv").and_then(|v| v.as_bytes()),
    ) {
        if eiv.len() >= 16 {
            let mut iv = [0u8; 16];
            iv.copy_from_slice(&eiv[..16]);
            session.eiv = Some(iv);
        }
        match fairplay.decrypt_ekey(ekey) {
            Ok(mut key) => {
                // Si hubo Pair-Verify, AirPlay exige hashear aeskey || ecdh_secret con SHA-512
                if let Some(ecdh_secret) = session.ecdh_secret {
                    let h = sha512(&[&key, &ecdh_secret]);
                    key.copy_from_slice(&h[..16]);
                }
                session.aes_key = Some(key);
            }
            Err(e) => {
                eprintln!("[AirPlay] {}", e);
                on_event(AirPlayEvent::FairPlayRequired(e));
            }
        }

        // Abrir puerto UDP real para timingPort
        let timing_port = if let Ok(udp) = std::net::UdpSocket::bind("0.0.0.0:0") {
            let port = udp.local_addr().map(|a| a.port()).unwrap_or(0);
            session.timing_sock = Some(udp);
            port
        } else {
            0
        };

        return Plist::dict(&[
            ("eventPort", Plist::Int(0)),
            ("timingPort", Plist::Int(timing_port as i64)),
        ]);
    }

    // Segundo SETUP: solicita stream tipo 110 (Mirroring Video) o 96 (Audio)
    if let Some(streams) = dict.get("streams").and_then(|v| v.as_array()) {
        let mut res_streams = Vec::new();
        for s in streams {
            if let Some(sd) = s.as_dict() {
                let stype = sd.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
                if stype == STREAM_VIDEO {
                    let conn_id = sd
                        .get("streamConnectionID")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0) as u64;

                    let cipher = session.aes_key.map(|aes_key| {
                        let key_label = format!("AirPlayStreamKey{}", conn_id);
                        let iv_label = format!("AirPlayStreamIV{}", conn_id);
                        let kh = sha512(&[key_label.as_bytes(), &aes_key]);
                        let ih = sha512(&[iv_label.as_bytes(), &aes_key]);
                        let mut sk = [0u8; 16];
                        let mut siv = [0u8; 16];
                        sk.copy_from_slice(&kh[..16]);
                        siv.copy_from_slice(&ih[..16]);
                        Aes128Ctr::new(&sk, &siv)
                    });

                    media.stop_video();
                    let active = Arc::new(AtomicBool::new(true));
                    let vport = media.video_port;
                    let rx = VideoReceiver {
                        listener: media.video_listener.clone(),
                        cipher,
                        session_active: active.clone(),
                        app_running: running.clone(),
                        activity: activity.clone(),
                        on_event: on_event.clone(),
                    };
                    let handle = std::thread::spawn(move || {
                        if let Err(e) = rx.run() {
                            eprintln!("[AirPlay] Receptor de video terminado: {}", e);
                        }
                    });
                    media.video = Some(MediaThread { active, handle });

                    on_event(AirPlayEvent::MirroringStarted { video_port: vport });
                    res_streams.push(Plist::dict(&[
                        ("type", Plist::Int(STREAM_VIDEO)),
                        ("dataPort", Plist::Int(vport as i64)),
                    ]));
                } else if stype == STREAM_AUDIO {
                    let ct = sd.get("ct").and_then(|v| v.as_i64()).unwrap_or(2) as u8;
                    let spf = sd.get("spf").and_then(|v| v.as_i64()).unwrap_or(352) as u32;
                    let cipher = match (session.aes_key, session.eiv) {
                        (Some(k), Some(iv)) => Some(Aes128Cbc::new(&k, &iv)),
                        _ => None,
                    };

                    media.stop_audio();
                    let previous = media.retiring_audio.take();
                    media.discard_old_audio();

                    let phone_control = sd
                        .get("controlPort")
                        .and_then(|v| v.as_i64())
                        .and_then(|p| u16::try_from(p).ok())
                        .filter(|&p| p != 0)
                        .map(|p| SocketAddr::new(peer.ip(), p));
                    let socks = AudioSockets {
                        data: media.audio_sock.clone(),
                        control: media.audio_control.clone(),
                        phone_control,
                    };

                    let active = Arc::new(AtomicBool::new(true));
                    let ctl = AudioControls {
                        airplay_volume_bits: session.volume_bits.clone(),
                        local_volume_pct: cfg.local_volume_pct.clone(),
                        muted: cfg.muted.clone(),
                        delay_ms: cfg.audio_delay_ms.clone(),
                        flush_gen: media.audio_flush.clone(),
                        session_active: active.clone(),
                        app_running: running.clone(),
                    };
                    let activity = activity.clone();
                    let cb = on_event.clone();
                    let handle = std::thread::spawn(move || {
                        if let Some(h) = previous {
                            let _ = h.join();
                        }
                        if let Err(issue) =
                            audio::run_audio_receiver(socks, ct, spf, cipher, ctl, &activity)
                        {
                            cb(AirPlayEvent::AudioUnavailable(issue));
                        }
                    });
                    media.audio = Some(MediaThread { active, handle });

                    res_streams.push(Plist::dict(&[
                        ("type", Plist::Int(STREAM_AUDIO)),
                        ("dataPort", Plist::Int(media.audio_port as i64)),
                        ("controlPort", Plist::Int(media.audio_control_port as i64)),
                    ]));
                }
            }
        }
        if !res_streams.is_empty() {
            return Plist::dict(&[("streams", Plist::Array(res_streams))]);
        }
    }

    Plist::dict(&[("eventPort", Plist::Int(0)), ("timingPort", Plist::Int(0))])
}

/// Receptor TCP del stream de video AirPlay Mirroring (puerto 7100, cabeceras de 128 bytes).
/// Soporta recuperación automática si iOS pausa/reinicia la conexión (ej. al entrar/salir de Netflix).
struct VideoReceiver {
    listener: Arc<TcpListener>,
    cipher: Option<Aes128Ctr>,
    session_active: Arc<AtomicBool>,
    app_running: Arc<AtomicBool>,
    activity: Arc<Activity>,
    on_event: EventSink,
}

impl VideoReceiver {
    fn keep_going(&self) -> bool {
        self.session_active.load(Ordering::Relaxed) && self.app_running.load(Ordering::Relaxed)
    }

    fn run(&self) -> io::Result<()> {
        let mut frame_index: u32 = 0;
        while self.keep_going() {
            if !net::wait_one(self.listener.as_raw_socket(), STOP_POLL)? {
                continue;
            }
            match self.listener.accept() {
                Ok((stream, _)) => self.receive(stream, &mut frame_index),
                Err(e) if net::is_transient(&e) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        Ok(())
    }

    /// Atiende una conexión de video hasta que se cierre o termine la sesión.
    fn receive(&self, mut stream: TcpStream, frame_index: &mut u32) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);
        let backlog = SocketProbe::new(&stream);

        let mut cipher = self.cipher.clone();
        let mut hdr = [0u8; 128];
        let mut nal_length_size = 4usize;
        let mut sps_pps_annex_b: Vec<u8> = Vec::new();
        (self.on_event)(AirPlayEvent::Flush);

        let mut read = |buf: &mut [u8]| {
            net::read_full(&mut stream, buf, STOP_POLL, &|| self.keep_going(), &self.activity)
                .unwrap_or(false)
        };

        while read(&mut hdr) {
            let payload_size = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            let payload_type = u16::from_le_bytes([hdr[4], hdr[5]]) & 0x00FF;

            if payload_size == 0 {
                continue;
            }
            if payload_size > 16 * 1024 * 1024 {
                // Cabecera sin sentido: ya no hay forma de saber dónde empieza el siguiente cuadro
                eprintln!("[AirPlay] Cabecera de video inválida ({} bytes)", payload_size);
                return;
            }

            let mut payload = vec![0u8; payload_size];
            if !read(&mut payload) {
                return;
            }

            match payload_type {
                // 1 = AVCDecoderConfigurationRecord (SPS + PPS sin cifrar)
                1 => {
                    if let Some((len_sz, sps_pps)) = parse_avc_decoder_config(&payload) {
                        nal_length_size = len_sz;
                        sps_pps_annex_b = sps_pps;
                        (self.on_event)(AirPlayEvent::Flush);
                    }
                }
                // 0 = H.264 NALU(s) cifrados con AES-128-CTR
                0 => {
                    if let Some(ref mut ctr) = cipher {
                        ctr.apply_keystream(&mut payload);
                    }
                    let (annex_b, is_keyframe) =
                        avcc_to_annex_b_with_sps(&payload, nal_length_size, &sps_pps_annex_b);
                    if !annex_b.is_empty() {
                        *frame_index = frame_index.wrapping_add(16);
                        (self.on_event)(AirPlayEvent::H264Frame {
                            annex_b,
                            timestamp_ms: *frame_index,
                            is_keyframe,
                            backlog,
                        });
                    }
                }
                // 2 = Heartbeat / Keep-alive
                _ => {}
            }
        }
    }
}

fn parse_avc_decoder_config(data: &[u8]) -> Option<(usize, Vec<u8>)> {
    if data.len() < 7 {
        return None;
    }
    let nal_length_size = ((data[4] & 0x03) + 1) as usize;
    let num_sps = (data[5] & 0x1F) as usize;
    let mut pos = 6usize;
    let mut out = Vec::new();

    for _ in 0..num_sps {
        if pos + 2 > data.len() {
            return None;
        }
        let len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        pos += 2;
        if pos + len > data.len() {
            return None;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&data[pos..pos + len]);
        pos += len;
    }

    if pos < data.len() {
        let num_pps = data[pos] as usize;
        pos += 1;
        for _ in 0..num_pps {
            if pos + 2 > data.len() {
                break;
            }
            let len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
            pos += 2;
            if pos + len > data.len() {
                break;
            }
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(&data[pos..pos + len]);
            pos += len;
        }
    }

    Some((nal_length_size, out))
}

fn avcc_to_annex_b_with_sps(
    data: &[u8],
    nal_length_size: usize,
    sps_pps: &[u8],
) -> (Vec<u8>, bool) {
    let mut pos = 0usize;
    let mut is_keyframe = false;
    let mut body = Vec::with_capacity(data.len() + 32);

    while pos + nal_length_size <= data.len() {
        let mut nal_len = 0usize;
        for i in 0..nal_length_size {
            nal_len = (nal_len << 8) | (data[pos + i] as usize);
        }
        pos += nal_length_size;
        if nal_len == 0 || pos + nal_len > data.len() {
            break;
        }
        let nal_type = data[pos] & 0x1F;
        if nal_type == 5 {
            is_keyframe = true;
        }
        body.extend_from_slice(&[0, 0, 0, 1]);
        body.extend_from_slice(&data[pos..pos + nal_len]);
        pos += nal_len;
    }

    if is_keyframe && !sps_pps.is_empty() {
        let mut full = Vec::with_capacity(sps_pps.len() + body.len());
        full.extend_from_slice(sps_pps);
        full.extend_from_slice(&body);
        (full, true)
    } else {
        (body, is_keyframe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn first16(hash: [u8; 64]) -> [u8; 16] {
        hash[..16].try_into().unwrap()
    }

    /// Proveedor de prueba: la clave AES son los primeros 16 bytes de `ekey`.
    struct StubFairPlay;

    impl FairPlayProvider for StubFairPlay {
        fn setup_stage(&mut self, _request: &[u8]) -> Result<Vec<u8>, String> {
            Ok(vec![0; 32])
        }
        fn decrypt_ekey(&self, ekey: &[u8]) -> Result<[u8; 16], String> {
            ekey[..16].try_into().map_err(|_| "ekey".to_string())
        }
        fn reset(&mut self) {}
    }

    /// Servidor AirPlay real en un puerto libre; lo que ocurre se lee por `events`.
    struct TestServer {
        port: u16,
        running: Arc<AtomicBool>,
        ready: Arc<AtomicBool>,
        events: mpsc::Receiver<AirPlayEvent>,
        thread: Option<JoinHandle<()>>,
    }

    impl TestServer {
        fn start() -> Self {
            Self::start_with(|desk, (cfg, running, on_event)| {
                // Como en la app: el puerto atiende antes de que esté listo lo demás
                std::thread::sleep(Duration::from_millis(100));
                desk.run_sessions(&cfg, Box::new(StubFairPlay), &running, &on_event).unwrap();
            })
        }

        fn start_with(
            sessions: impl FnOnce(FrontDesk, (Arc<AirPlayConfig>, Arc<AtomicBool>, EventSink)) + Send + 'static,
        ) -> Self {
            let listener = listen(0).unwrap();
            let port = listener.local_addr().unwrap().port();
            let ready = Arc::new(AtomicBool::new(true));
            let cfg = Arc::new(AirPlayConfig {
                service_name: Arc::new(Mutex::new("Prueba".into())),
                video_port: 0,
                mac_colon: "02:00:00:00:00:01".into(),
                pi_uuid: "prueba".into(),
                keypair: Ed25519Keypair::from_seed([7; 32]),
                audio_delay_ms: Arc::new(AtomicU32::new(85)),
                local_volume_pct: Arc::new(AtomicU32::new(100)),
                muted: Arc::new(AtomicBool::new(false)),
                ready: ready.clone(),
                reached: Arc::default(),
            });
            let running = Arc::new(AtomicBool::new(true));
            let (tx, events) = mpsc::channel();
            let tx = Mutex::new(tx);
            let on_event: EventSink = Arc::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
            });
            let desk = FrontDesk::open(listener, cfg.clone(), running.clone());
            let parts = (cfg, running.clone(), on_event);
            let thread = std::thread::spawn(move || sessions(desk, parts));
            Self { port, running, ready, events, thread: Some(thread) }
        }

        fn next_event(&self) -> AirPlayEvent {
            self.events.recv_timeout(Duration::from_secs(10)).expect("se esperaba un evento")
        }

        /// El siguiente evento debe ser un cuadro de video; devuelve su contenido.
        fn next_frame(&self) -> (Vec<u8>, bool) {
            match self.next_event() {
                AirPlayEvent::H264Frame { annex_b, is_keyframe, .. } => (annex_b, is_keyframe),
                other => panic!("se esperaba un cuadro y llegó {:?}", other),
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.running.store(false, Ordering::Relaxed);
            if let Some(Err(e)) = self.thread.take().map(|t| t.join()) {
                if !std::thread::panicking() {
                    std::panic::resume_unwind(e);
                }
            }
        }
    }

    /// iPhone simulado: habla el protocolo real, cifrado incluido.
    struct FakePhone {
        sock: TcpStream,
        replies: RequestParser,
        stream_key: [u8; 16],
    }

    struct FakeVideo {
        sock: TcpStream,
        cipher: Aes128Ctr,
    }

    impl FakePhone {
        fn connect(server: &TestServer) -> Self {
            let sock = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            Self { sock, replies: RequestParser::default(), stream_key: [0; 16] }
        }

        /// Envía una petición que debe salir bien y devuelve el cuerpo de la respuesta, o `None` si
        /// cerraron la conexión.
        fn request(&mut self, method: &str, path: &str, body: &[u8]) -> Option<Vec<u8>> {
            let reply = self.send(method, path, body)?;
            assert_eq!(reply.path, "200", "{} {}", method, path);
            Some(reply.body)
        }

        /// Envía una petición y devuelve la respuesta. En "RTSP/1.0 200 OK" el código ocupa el lugar
        /// de la ruta.
        fn send(&mut self, method: &str, path: &str, body: &[u8]) -> Option<ControlRequest> {
            let head = format!("{} {} RTSP/1.0\r\nCSeq: 1\r\nContent-Length: {}\r\n\r\n", method, path, body.len());
            self.sock.write_all(&[head.as_bytes(), body].concat()).ok()?;
            let mut buf = [0u8; 4096];
            loop {
                if let Some(reply) = self.replies.next().unwrap() {
                    return Some(reply);
                }
                match self.sock.read(&mut buf) {
                    Ok(n) if n > 0 => self.replies.feed(&buf[..n]),
                    _ => return None,
                }
            }
        }

        fn setup(&mut self, entries: &[(&str, Plist)]) -> Plist {
            let reply = self.request("SETUP", "/1", &bplist::encode(&Plist::dict(entries))).unwrap();
            bplist::decode(&reply).unwrap()
        }

        /// Verificación mutua (X25519 + Ed25519) y entrega de la clave del stream.
        fn pair(&mut self) {
            let server_id: [u8; 32] = self.request("POST", "/pair-setup", &[0; 32]).unwrap().try_into().unwrap();
            let identity = Ed25519Keypair::from_seed(random_bytes_32());
            let secret = random_bytes_32();
            let public = x25519_base(&secret);

            let hello = [&[1, 0, 0, 0][..], &public, &identity.public].concat();
            let reply = self.request("POST", "/pair-verify", &hello).unwrap();
            let server_public: [u8; 32] = reply[..32].try_into().unwrap();
            let shared = x25519(&secret, &server_public);
            let mut cipher = Aes128Ctr::new(
                &first16(sha512(&[b"Pair-Verify-AES-Key", &shared])),
                &first16(sha512(&[b"Pair-Verify-AES-IV", &shared])),
            );
            let mut signature: [u8; 64] = reply[32..].try_into().unwrap();
            cipher.apply_keystream(&mut signature);
            assert!(ed25519_verify(&server_id, &[server_public, public].concat(), &signature));

            let mut signature = identity.sign(&[public, server_public].concat());
            cipher.apply_keystream(&mut signature);
            self.request("POST", "/pair-verify", &[&[0; 4][..], &signature].concat()).unwrap();

            let ekey: Vec<u8> = (0..72).collect();
            self.stream_key = first16(sha512(&[&ekey[..16], &shared]));
            self.setup(&[("ekey", Plist::Data(ekey)), ("eiv", Plist::Data(vec![9; 16]))]);
        }

        /// Pide un stream de video y conecta al instante: el puerto ya tiene que estar abierto.
        fn open_video(&mut self, id: i64) -> FakeVideo {
            let stream = Plist::dict(&[("type", Plist::Int(STREAM_VIDEO)), ("streamConnectionID", Plist::Int(id))]);
            let reply = self.setup(&[("streams", Plist::Array(vec![stream]))]);
            let streams = reply.as_dict().unwrap()["streams"].as_array().unwrap();
            let port = streams[0].as_dict().unwrap()["dataPort"].as_i64().unwrap() as u16;
            // El identificador se escribe sin signo al derivar la clave
            let label = |name: &str| first16(sha512(&[format!("{}{}", name, id as u64).as_bytes(), &self.stream_key]));
            FakeVideo {
                sock: TcpStream::connect(("127.0.0.1", port)).unwrap(),
                cipher: Aes128Ctr::new(&label("AirPlayStreamKey"), &label("AirPlayStreamIV")),
            }
        }

        fn teardown(&mut self, stream: i64) {
            let stream = Plist::dict(&[("type", Plist::Int(stream))]);
            let body = bplist::encode(&Plist::dict(&[("streams", Plist::Array(vec![stream]))]));
            self.request("TEARDOWN", "/1", &body).unwrap();
        }
    }

    impl FakeVideo {
        fn send(&mut self, kind: u8, payload: &[u8]) {
            let mut header = [0u8; 128];
            header[..4].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            header[4] = kind;
            self.sock.write_all(&[&header[..], payload].concat()).unwrap();
        }

        /// SPS y PPS de mentira: `[0x67, 1, 2, 3]` y `[0x68, 4]`.
        fn send_format(&mut self) {
            self.send(1, &[1, 1, 2, 3, 0xFF, 0xE1, 0, 4, 0x67, 1, 2, 3, 1, 0, 2, 0x68, 4]);
        }

        fn send_nal(&mut self, nal: &[u8]) {
            let mut data = [&(nal.len() as u32).to_be_bytes()[..], nal].concat();
            self.cipher.apply_keystream(&mut data);
            self.send(0, &data);
        }
    }

    const START: [u8; 4] = [0, 0, 0, 1];

    #[test]
    #[ignore = "abre puertos de red: corre en el CI con --include-ignored"]
    fn a_session_survives_everything_an_iphone_does() {
        let server = TestServer::start();
        let mut phone = FakePhone::connect(&server);
        phone.pair();
        assert!(matches!(server.next_event(), AirPlayEvent::ClientConnected(_)));
        assert!(matches!(server.next_event(), AirPlayEvent::PairVerified));

        let mut video = phone.open_video(-5);
        assert!(matches!(server.next_event(), AirPlayEvent::MirroringStarted { .. }));
        assert!(matches!(server.next_event(), AirPlayEvent::Flush), "conexión de video nueva");
        video.send_format();
        assert!(matches!(server.next_event(), AirPlayEvent::Flush), "formato nuevo");
        // Largos que no son múltiplo de 16: el cifrado debe seguir alineado entre cuadros
        let (key, delta) = ([0x65; 37], [0x41; 1003]);
        video.send_nal(&key);
        let headers = [&START[..], &[0x67, 1, 2, 3], &START, &[0x68, 4], &START].concat();
        assert_eq!(server.next_frame(), ([&headers[..], &key].concat(), true));
        video.send_nal(&delta);
        assert_eq!(server.next_frame(), ([&START[..], &delta].concat(), false));

        // FLUSH y cierre del audio: el video no se entera
        phone.request("FLUSH", "/1", b"").unwrap();
        phone.teardown(STREAM_AUDIO);
        phone.request("POST", "/feedback", b"").unwrap();
        video.send_nal(&delta);
        assert_eq!(server.next_frame(), ([&START[..], &delta].concat(), false));

        // Reiniciar el video sin cortar la sesión: clave nueva, mismo puerto
        let mut again = phone.open_video(77);
        assert!(matches!(server.next_event(), AirPlayEvent::MirroringStarted { .. }));
        assert!(matches!(server.next_event(), AirPlayEvent::Flush));
        again.send_nal(&key);
        assert_eq!(server.next_frame(), ([&START[..], &key].concat(), true));

        phone.teardown(STREAM_VIDEO);
        assert!(matches!(server.next_event(), AirPlayEvent::MirroringStopped));
        phone.request("TEARDOWN", "/1", b"").unwrap();
        assert!(matches!(server.next_event(), AirPlayEvent::ClientDisconnected));

        // Mensajes sin sentido: esa conexión se cierra o se ignora, pero el servidor sigue atendiendo
        let huge = [&b"bplist00\x4F\x13"[..], &[0xFF; 8], &[8, 0, 0, 0, 0, 0, 0, 1, 1], &1u64.to_be_bytes(), &0u64.to_be_bytes(), &18u64.to_be_bytes()].concat();
        for bad in [&huge[..], &[0xFF; 300], b"bplist00"] {
            let _ = FakePhone::connect(&server).request("SETUP", "/1", bad);
        }
        let mut noise = FakePhone::connect(&server);
        let _ = noise.sock.write_all(&[0xFF; 100_000]);
        drop(noise);
        assert!(FakePhone::connect(&server).request("GET", "/info", b"").is_some());
    }

    #[test]
    #[ignore = "abre puertos de red: corre en el CI con --include-ignored"]
    fn a_phone_that_lost_wifi_can_reconnect() {
        let server = TestServer::start();
        let mut lost = FakePhone::connect(&server);
        lost.pair();
        let _video = lost.open_video(1);

        // Mientras da señales de vida, otra conexión no le quita el turno
        let mut back = FakePhone::connect(&server);
        let waiting = std::thread::spawn(move || {
            back.pair();
            (back, Instant::now())
        });
        let alive_until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < alive_until {
            assert!(lost.request("POST", "/feedback", b"").is_some(), "se cortó una sesión sana");
            std::thread::sleep(Duration::from_secs(1));
        }
        assert!(!waiting.is_finished(), "dos sesiones a la vez");
        // Desde aquí calla sin cerrar, como al perder el Wi-Fi
        let start = Instant::now();
        let (mut back, taken) = waiting.join().expect("la reconexión no fue atendida");
        assert!(taken < start + Duration::from_secs(6), "tardó {:?}", taken - start);
        back.open_video(2);
    }

    #[test]
    #[ignore = "abre puertos de red: corre en el CI con --include-ignored"]
    fn other_devices_never_delay_the_phone() {
        let server = TestServer::start();
        // iPads y Macs que consultan y dejan la conexión abierta, y uno que se verifica y calla
        let mut others: Vec<FakePhone> = (0..8).map(|_| FakePhone::connect(&server)).collect();
        for o in &mut others {
            assert!(o.request("GET", "/info", b"").is_some());
        }
        others[0].request("POST", "/pair-setup", &[0; 32]).unwrap();

        let start = Instant::now();
        let mut phone = FakePhone::connect(&server);
        phone.pair();
        let mut video = phone.open_video(3);
        video.send_format();
        assert!(start.elapsed() < Duration::from_millis(700), "tardó {:?}", start.elapsed());
        assert!(matches!(server.next_event(), AirPlayEvent::ClientConnected(_)));

        // Con el video en marcha también se les contesta, y no lo interrumpen
        for o in &mut others {
            assert!(o.request("GET", "/info", b"").is_some());
        }
        assert!(phone.request("POST", "/feedback", b"").is_some());
        while !matches!(server.next_event(), AirPlayEvent::MirroringStarted { .. }) {}
        video.send_nal(&[0x65; 20]);
        assert!(matches!(server.next_event(), AirPlayEvent::Flush));
        assert!(matches!(server.next_event(), AirPlayEvent::Flush));
        assert!(server.next_frame().1);
    }

    #[test]
    #[ignore = "abre puertos de red: corre en el CI con --include-ignored"]
    fn nobody_is_left_waiting_when_sessions_are_impossible() {
        let server = TestServer::start_with(|desk, _| {
            // Como cuando el decodificador de video no arranca con un iPhone ya en la fila
            std::thread::sleep(Duration::from_millis(400));
            desk.close();
        });
        let mut phone = FakePhone::connect(&server);
        let start = Instant::now();
        assert!(phone.send("POST", "/fp-setup", &[0; 16]).is_none(), "debía cerrarse la conexión");
        assert!(start.elapsed() < Duration::from_secs(2), "tardó {:?}", start.elapsed());
    }

    #[test]
    #[ignore = "abre puertos de red: corre en el CI con --include-ignored"]
    fn without_fairplay_the_phone_gets_an_answer_at_once() {
        let server = TestServer::start();
        server.ready.store(false, Ordering::Relaxed);
        let mut phone = FakePhone::connect(&server);
        assert!(phone.request("GET", "/info", b"").is_some());
        let start = Instant::now();
        assert_eq!(phone.send("POST", "/fp-setup", &[0; 16]).unwrap().path, "501");
        assert!(start.elapsed() < Duration::from_secs(1));
        // Al llegar fairplay.dll, la misma conexión ya puede empezar
        server.ready.store(true, Ordering::Relaxed);
        assert!(phone.request("POST", "/fp-setup", &[0; 16]).is_some());
    }

    #[test]
    fn requests_survive_any_fragmentation() {
        let wire = b"GET /info RTSP/1.0\r\nCSeq: 1\r\n\r\n\
                     SETUP /x RTSP/1.0\r\nCSeq: 2\r\nContent-Length: 5\r\n\r\nab\r\nc\
                     POST /feedback RTSP/1.0\r\nCSeq: 3\r\n\r\n";
        for step in 1..wire.len() {
            let mut p = RequestParser::default();
            let mut got = Vec::new();
            for part in wire.chunks(step) {
                p.feed(part);
                while let Some(r) = p.next().unwrap() {
                    got.push((r.method, r.path, r.headers["cseq"].clone(), r.body));
                }
            }
            assert_eq!(got.len(), 3, "fragmentos de {}", step);
            assert_eq!(got[1].0, "SETUP");
            assert_eq!(got[1].3, b"ab\r\nc");
            assert_eq!(got[2].1, "/feedback");
            assert_eq!(got[2].2, "3");
        }
    }

    #[test]
    fn oversized_requests_are_rejected() {
        let mut p = RequestParser::default();
        p.feed(b"SETUP /x RTSP/1.0\r\nContent-Length: 99999999\r\n\r\n");
        assert!(p.next().is_err());
        let mut p = RequestParser::default();
        p.feed(&vec![b'a'; RequestParser::MAX_HEAD + 1]);
        assert!(p.next().is_err());
    }

    #[test]
    fn teardown_distinguishes_streams_from_full_session() {
        let one = |t| {
            bplist::encode(&Plist::dict(&[(
                "streams",
                Plist::Array(vec![Plist::dict(&[("type", Plist::Int(t))])]),
            )]))
        };
        assert_eq!(teardown_streams(&one(96)), vec![STREAM_AUDIO]);
        assert_eq!(teardown_streams(&one(110)), vec![STREAM_VIDEO]);
        assert!(teardown_streams(b"").is_empty());
        assert!(teardown_streams(&bplist::encode(&Plist::dict(&[]))).is_empty());
    }
}
