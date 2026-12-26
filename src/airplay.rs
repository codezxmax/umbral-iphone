//! Servidor AirPlay RTSP/HTTP (puerto 7000) y receptor de video Mirroring H.264 (puerto 7100)
//! implementados desde cero en Rust puro (0 crates).

use crate::audio;
use crate::bplist::{self, Plist};
use crate::crypto::{
    ed25519_verify, random_bytes_32, sha512, x25519, x25519_base, Aes128Cbc, Aes128Ctr,
    Ed25519Keypair,
};
use crate::fairplay::FairPlayProvider;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub struct AirPlayConfig {
    pub service_name: String,
    pub control_port: u16,
    pub video_port: u16,
    pub mac_colon: String,
    pub pi_uuid: String,
    pub keypair: Ed25519Keypair,
    pub audio_delay_ms: Arc<AtomicU32>,
    pub local_volume_pct: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum AirPlayEvent {
    ClientConnected(String),
    PairVerified,
    FairPlayRequired(String),
    MirroringStarted { video_port: u16 },
    Flush,
    H264Frame {
        annex_b: Vec<u8>,
        timestamp_ms: u32,
        is_keyframe: bool,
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
    video_stop: Option<Arc<AtomicBool>>,
    audio_stop: Option<Arc<AtomicBool>>,
    volume_bits: Arc<AtomicU32>,
    timing_sock: Option<std::net::UdpSocket>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            pair_verify: None,
            ecdh_secret: None,
            aes_key: None,
            eiv: None,
            video_stop: None,
            audio_stop: None,
            volume_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            timing_sock: None,
        }
    }
}

/// Inicia el servidor de control AirPlay en `0.0.0.0:<control_port>`.
pub fn run_airplay_server<F>(
    cfg: Arc<AirPlayConfig>,
    mut fairplay: Box<dyn FairPlayProvider>,
    running: Arc<AtomicBool>,
    on_event: Arc<dyn Fn(AirPlayEvent) + Send + Sync>,
) -> io::Result<()>
where
    F: Fn(AirPlayEvent) + Send + Sync + 'static,
{
    let _ = std::marker::PhantomData::<F>;
    let listener = TcpListener::bind(format!("0.0.0.0:{}", cfg.control_port))?;
    listener.set_nonblocking(true)?;

    while running.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

                on_event(AirPlayEvent::ClientConnected(peer.to_string()));
                fairplay.reset();
                let _ = handle_control_connection(
                    stream,
                    &cfg,
                    fairplay.as_mut(),
                    &running,
                    &on_event,
                );
                on_event(AirPlayEvent::ClientDisconnected);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(100));
            }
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

fn read_request(reader: &mut BufReader<TcpStream>) -> io::Result<Option<ControlRequest>> {
    let mut first_line = String::new();
    let n = reader.read_line(&mut first_line)?;
    if n == 0 {
        return Ok(None);
    }

    let trimmed = first_line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let mut parts = trimmed.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let protocol = parts.next().unwrap_or("RTSP/1.0").to_string();

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let line_trim = line.trim_end_matches(['\r', '\n']);
        if line_trim.is_empty() {
            break;
        }
        if let Some((k, v)) = line_trim.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);

    let mut body = vec![0u8; content_len.min(4 * 1024 * 1024)];
    if !body.is_empty() {
        reader.read_exact(&mut body)?;
    }

    Ok(Some(ControlRequest {
        method,
        path,
        protocol,
        headers,
        body,
    }))
}

fn write_response(
    stream: &mut TcpStream,
    protocol: &str,
    status_code: u16,
    status_text: &str,
    cseq: Option<&str>,
    content_type: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> io::Result<()> {
    let proto = if protocol.starts_with("HTTP/") {
        "HTTP/1.1"
    } else {
        "RTSP/1.0"
    };
    let mut head = format!(
        "{} {} {}\r\nServer: AirTunes/220.68\r\n",
        proto, status_code, status_text
    );
    if let Some(seq) = cseq {
        head.push_str(&format!("CSeq: {}\r\n", seq));
    }
    if let Some(ct) = content_type {
        head.push_str(&format!("Content-Type: {}\r\n", ct));
    }
    for (k, v) in extra_headers {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));

    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn handle_control_connection(
    stream: TcpStream,
    cfg: &Arc<AirPlayConfig>,
    fairplay: &mut dyn FairPlayProvider,
    running: &Arc<AtomicBool>,
    on_event: &Arc<dyn Fn(AirPlayEvent) + Send + Sync>,
) -> io::Result<()> {
    let mut write_stream = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut session = SessionState::default();

    while running.load(Ordering::Relaxed) {
        let req = match read_request(&mut reader) {
            Ok(Some(r)) => r,
            Ok(None) => break,
            Err(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock => {
                continue;
            }
            Err(_) => break,
        };

        let cseq = req.headers.get("cseq").map(|s| s.as_str());
        println!("[AirPlay] {} {} ({} bytes)", req.method, req.path, req.body.len());

        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/info") => {
                let info_plist = build_info_plist(cfg);
                let body = bplist::encode(&info_plist);
                write_response(
                    &mut write_stream,
                    &req.protocol,
                    200,
                    "OK",
                    cseq,
                    Some("application/x-apple-binary-plist"),
                    &[],
                    &body,
                )?;
            }
            ("POST", "/pair-setup") => {
                write_response(
                    &mut write_stream,
                    &req.protocol,
                    200,
                    "OK",
                    cseq,
                    Some("application/octet-stream"),
                    &[],
                    &cfg.keypair.public,
                )?;
            }
            ("POST", "/pair-verify") => {
                match handle_pair_verify(&req.body, &cfg.keypair, &mut session) {
                    Ok((resp_body, verified)) => {
                        if verified {
                            println!("[AirPlay] Pair-Verify (X25519 + Ed25519) completado con éxito.");
                            on_event(AirPlayEvent::PairVerified);
                        }
                        write_response(
                            &mut write_stream,
                            &req.protocol,
                            200,
                            "OK",
                            cseq,
                            if resp_body.is_empty() {
                                None
                            } else {
                                Some("application/octet-stream")
                            },
                            &[],
                            &resp_body,
                        )?;
                    }
                    Err(e) => {
                        eprintln!("[AirPlay] Error en /pair-verify: {}", e);
                        write_response(
                            &mut write_stream,
                            &req.protocol,
                            401,
                            "Unauthorized",
                            cseq,
                            None,
                            &[],
                            &[],
                        )?;
                    }
                }
            }
            ("POST", "/fp-setup") => match fairplay.setup_stage(&req.body) {
                Ok(resp_body) => {
                    write_response(
                        &mut write_stream,
                        &req.protocol,
                        200,
                        "OK",
                        cseq,
                        Some("application/octet-stream"),
                        &[],
                        &resp_body,
                    )?;
                }
                Err(msg) => {
                    eprintln!("[AirPlay] {}", msg);
                    on_event(AirPlayEvent::FairPlayRequired(msg));
                    write_response(
                        &mut write_stream,
                        &req.protocol,
                        501,
                        "Not Implemented",
                        cseq,
                        None,
                        &[],
                        &[],
                    )?;
                }
            },
            ("SETUP", _) => {
                let resp_plist =
                    handle_setup(&req.body, cfg, fairplay, &mut session, running, on_event);
                let body = bplist::encode(&resp_plist);
                write_response(
                    &mut write_stream,
                    &req.protocol,
                    200,
                    "OK",
                    cseq,
                    Some("application/x-apple-binary-plist"),
                    &[],
                    &body,
                )?;
            }
            ("OPTIONS", _) => {
                write_response(
                    &mut write_stream,
                    &req.protocol,
                    200,
                    "OK",
                    cseq,
                    None,
                    &[(
                        "Public",
                        "ANNOUNCE, SETUP, RECORD, PAUSE, FLUSH, TEARDOWN, OPTIONS, GET_PARAMETER, SET_PARAMETER, POST, GET",
                    )],
                    &[],
                )?;
            }
            ("GET_PARAMETER", _) => {
                let req_text = String::from_utf8_lossy(&req.body);
                if req_text.contains("volume") {
                    let body = b"volume: 0.000000\r\n";
                    write_response(
                        &mut write_stream,
                        &req.protocol,
                        200,
                        "OK",
                        cseq,
                        Some("text/parameters"),
                        &[],
                        body,
                    )?;
                } else {
                    write_response(&mut write_stream, &req.protocol, 200, "OK", cseq, None, &[], &[])?;
                }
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
                write_response(&mut write_stream, &req.protocol, 200, "OK", cseq, None, &[], &[])?;
            }
            ("FLUSH", _) => {
                on_event(AirPlayEvent::Flush);
                write_response(&mut write_stream, &req.protocol, 200, "OK", cseq, None, &[], &[])?;
            }
            ("TEARDOWN", _) => {
                if let Some(stop) = session.video_stop.take() {
                    stop.store(false, Ordering::Relaxed);
                }
                if let Some(stop) = session.audio_stop.take() {
                    stop.store(false, Ordering::Relaxed);
                }
                write_response(&mut write_stream, &req.protocol, 200, "OK", cseq, None, &[], &[])?;
                break;
            }
            // RECORD, POST /feedback, FLUSH
            _ => {
                write_response(&mut write_stream, &req.protocol, 200, "OK", cseq, None, &[], &[])?;
            }
        }
    }

    if let Some(stop) = session.video_stop.take() {
        stop.store(false, Ordering::Relaxed);
    }
    if let Some(stop) = session.audio_stop.take() {
        stop.store(false, Ordering::Relaxed);
    }
    Ok(())
}

fn build_info_plist(cfg: &AirPlayConfig) -> Plist {
    let features: i64 = (0x1Ei64 << 32) | 0x5A7FFFF7i64;
    Plist::dict(&[
        ("deviceid", Plist::String(cfg.mac_colon.clone())),
        ("features", Plist::Int(features)),
        ("model", Plist::String("AppleTV3,2".into())),
        ("name", Plist::String(cfg.service_name.clone())),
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
    cfg: &Arc<AirPlayConfig>,
    fairplay: &mut dyn FairPlayProvider,
    session: &mut SessionState,
    running: &Arc<AtomicBool>,
    on_event: &Arc<dyn Fn(AirPlayEvent) + Send + Sync>,
) -> Plist {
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
                if stype == 110 {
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

                    if let Some(old_stop) = session.video_stop.take() {
                        old_stop.store(false, Ordering::Relaxed);
                    }
                    let stop_flag = Arc::new(AtomicBool::new(true));
                    session.video_stop = Some(stop_flag.clone());

                    let vport = cfg.video_port;
                    let app_running = running.clone();
                    let cb = on_event.clone();
                    std::thread::spawn(move || {
                        let _ = run_mirroring_video_receiver(
                            vport,
                            cipher,
                            stop_flag,
                            app_running,
                            cb,
                        );
                    });

                    on_event(AirPlayEvent::MirroringStarted { video_port: vport });
                    res_streams.push(Plist::dict(&[
                        ("type", Plist::Int(110)),
                        ("dataPort", Plist::Int(vport as i64)),
                    ]));
                } else if stype == 96 {
                    let ct = sd.get("ct").and_then(|v| v.as_i64()).unwrap_or(2) as u8;
                    let spf = sd.get("spf").and_then(|v| v.as_i64()).unwrap_or(352) as u32;
                    let audio_data_port: u16 = 7011;
                    let audio_ctrl_port: u16 = 7012;

                    let cipher = match (session.aes_key, session.eiv) {
                        (Some(k), Some(iv)) => Some(Aes128Cbc::new(&k, &iv)),
                        _ => None,
                    };

                    if let Some(old_stop) = session.audio_stop.take() {
                        old_stop.store(false, Ordering::Relaxed);
                    }
                    let stop_flag = Arc::new(AtomicBool::new(true));
                    session.audio_stop = Some(stop_flag.clone());

                    let vol = session.volume_bits.clone();
                    let local_vol = cfg.local_volume_pct.clone();
                    let muted = cfg.muted.clone();
                    let delay = cfg.audio_delay_ms.clone();
                    let app_running = running.clone();
                    std::thread::spawn(move || {
                        let _ = audio::run_audio_receiver(
                            audio_data_port,
                            ct,
                            spf,
                            cipher,
                            vol,
                            local_vol,
                            muted,
                            delay,
                            stop_flag,
                            app_running,
                        );
                    });

                    res_streams.push(Plist::dict(&[
                        ("type", Plist::Int(96)),
                        ("dataPort", Plist::Int(audio_data_port as i64)),
                        ("controlPort", Plist::Int(audio_ctrl_port as i64)),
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
fn run_mirroring_video_receiver(
    port: u16,
    initial_cipher: Option<Aes128Ctr>,
    session_active: Arc<AtomicBool>,
    app_running: Arc<AtomicBool>,
    on_event: Arc<dyn Fn(AirPlayEvent) + Send + Sync>,
) -> io::Result<()> {
    let listener = TcpListener::bind(format!("0.0.0.0:{}", port))?;
    listener.set_nonblocking(true)?;

    let mut frame_index: u32 = 0;

    while session_active.load(Ordering::Relaxed) && app_running.load(Ordering::Relaxed) {
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Err(e) => return Err(e),
        };

        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));

        let mut cipher = initial_cipher.clone();
        let mut hdr = [0u8; 128];
        let mut nal_length_size = 4usize;
        let mut sps_pps_annex_b: Vec<u8> = Vec::new();
        on_event(AirPlayEvent::Flush);

        while session_active.load(Ordering::Relaxed) && app_running.load(Ordering::Relaxed) {
            match stream.read_exact(&mut hdr) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == io::ErrorKind::TimedOut
                        || e.kind() == io::ErrorKind::WouldBlock =>
                {
                    continue;
                }
                Err(_) => break,
            }

            let payload_size = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            let payload_type = u16::from_le_bytes([hdr[4], hdr[5]]) & 0x00FF;

            if payload_size == 0 || payload_size > 16 * 1024 * 1024 {
                continue;
            }

            let mut payload = vec![0u8; payload_size];
            if stream.read_exact(&mut payload).is_err() {
                break;
            }

            match payload_type {
                // 1 = AVCDecoderConfigurationRecord (SPS + PPS sin cifrar)
                1 => {
                    if let Some((len_sz, sps_pps)) = parse_avc_decoder_config(&payload) {
                        nal_length_size = len_sz;
                        sps_pps_annex_b = sps_pps;
                        on_event(AirPlayEvent::Flush);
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
                        frame_index = frame_index.wrapping_add(16);
                        on_event(AirPlayEvent::H264Frame {
                            annex_b,
                            timestamp_ms: frame_index,
                            is_keyframe,
                        });
                    }
                }
                // 2 = Heartbeat / Keep-alive
                _ => {}
            }
        }
    }

    Ok(())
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
