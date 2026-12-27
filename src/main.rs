//! Umbral iPhone — Receptor AirPlay Mirroring ("Duplicar pantalla") hecho desde cero
//! en Rust puro (0 dependencias externas en Cargo.toml).
//!
//! Módulos incluidos:
//! - mDNS / Bonjour (UDP 5353 multicast `224.0.0.251`)
//! - Servidor AirPlay RTSP/HTTP (TCP 7000) + Mirroring Video H.264 (TCP 7100)
//! - Audio AirPlay RAOP (UDP 7011) + WinMM
//! - Apple Binary Plist (`bplist00`)
//! - Criptografía desde cero: SHA-512, AES-128-CTR/CBC, X25519 y Ed25519
//! - Interfaz `FairPlayProvider` enchufable para `/fp-setup` y descifrado `ekey`
//! - Decodificador H.264 nativo (Windows Media Foundation) + Ventana Win32 nativa

// Oculta la ventana negra de CMD en compilaciones `--release` (app de escritorio pura)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod airplay;
mod api;
mod audio;
mod bplist;
mod config;
mod crypto;
mod fairplay;
mod firewall;
mod h264_mf;
mod i18n;
mod mdns;
mod net;
mod win32_window;

use airplay::{AirPlayConfig, AirPlayEvent, FrontDesk};
use audio::AudioIssue;
use config::AppConfig;
use crypto::{sha512, to_hex, Ed25519Keypair};
use h264_mf::H264Decoder;
use mdns::{MdnsConfig, MdnsEvent};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use win32_window::{Issue, Progress, SharedUiState};

fn parse_cli() -> (String, Option<String>, u16) {
    let args: Vec<String> = std::env::args().collect();
    let mut name = "Umbral iPhone".to_string();
    let mut fairplay_dll = None;
    let mut api_port: u16 = 7200;
    for i in 1..args.len() {
        if (args[i] == "--name" || args[i] == "-n") && i + 1 < args.len() {
            name = args[i + 1].clone();
        } else if (args[i] == "--fairplay" || args[i] == "-f") && i + 1 < args.len() {
            fairplay_dll = Some(args[i + 1].clone());
        } else if args[i] == "--api-port" && i + 1 < args.len() {
            if let Ok(p) = args[i + 1].parse::<u16>() {
                api_port = p;
            }
        }
    }
    (name, fairplay_dll, api_port)
}

/// UUID AirPlay (`pi`) estable derivado de la clave pública de esta instalación.
fn uuid_from_key(public: &[u8; 32]) -> String {
    let h = sha512(&[b"Umbral-AirPlay-pi", public]);
    let mut b = [0u8; 16];
    b.copy_from_slice(&h[..16]);
    b[6] = (b[6] & 0x0F) | 0x40; // versión 4
    b[8] = (b[8] & 0x3F) | 0x80; // variante RFC 4122
    let x = to_hex(&b);
    format!("{}-{}-{}-{}-{}", &x[..8], &x[8..12], &x[12..16], &x[16..20], &x[20..])
}

/// Código de un error de Windows, sin su texto: en la ventana solo caben dos líneas.
fn short_error(e: &std::io::Error) -> String {
    e.raw_os_error()
        .map_or_else(|| e.to_string(), |code| format!("error {}", code))
}

/// Vigila lo que puede impedir que el iPhone llegue o que se oiga, y lo muestra en la ventana.
fn watch_health(ui: &SharedUiState, reached: &AtomicBool, running: &AtomicBool, control_port: u16) {
    if !audio::ffmpeg_available() {
        println!("[Audio] ffmpeg no encontrado: la duplicación de pantalla no tendrá sonido.");
        ui.report_issue(Issue::NoFfmpeg);
    }
    let Some(fw) = firewall::Firewall::open() else {
        return;
    };
    let mut was_blocked = false;
    while running.load(Ordering::Relaxed) {
        // Si ya entró otro equipo de la red, el Firewall no estorba: no hay nada que avisar
        let blocked = !reached.load(Ordering::Relaxed)
            && fw.blocks_us(control_port, mdns::MDNS_PORT).unwrap_or(false);
        if blocked != was_blocked {
            was_blocked = blocked;
            println!("[Firewall] Windows {} las conexiones a esta app", if blocked { "bloquea" } else { "permite" });
            if blocked {
                ui.report_issue(Issue::Firewall);
            } else {
                ui.resolve_issue(&Issue::Firewall);
            }
        }
        // Bloqueada, se revisa seguido: el aviso debe desaparecer en cuanto se permita
        for _ in 0..if blocked { 5 } else { 50 } {
            if running.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Carga `fairplay.dll`. Si falta o falla, lo muestra en la ventana y espera a que aparezca una que
/// sirva, sin necesidad de reiniciar. Devuelve `None` si la app se cierra antes.
fn wait_for_fairplay(
    explicit_path: Option<&str>,
    ui: &SharedUiState,
    running: &AtomicBool,
) -> Option<Box<dyn fairplay::FairPlayProvider>> {
    let mut finder = fairplay::Finder::new(explicit_path);
    let mut last_problem = None;
    while running.load(Ordering::Relaxed) {
        match finder.load() {
            Ok((provider, path)) => {
                println!("[FairPlay] Proveedor DLL cargado: {}", path.display());
                ui.resolve_issue(&Issue::NoFairplay);
                return Some(provider);
            }
            Err(problem) => {
                if last_problem.as_ref() != Some(&problem) {
                    println!("[FairPlay] fairplay.dll: {}", problem.as_deref().unwrap_or("no encontrada"));
                    ui.report_issue(problem.clone().map_or(Issue::NoFairplay, Issue::FairplayLoad));
                    last_problem = Some(problem);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    None
}

fn main() {
    // Copia con permisos de administrador que solo corrige el Firewall (ver `firewall.rs`)
    if std::env::args().nth(1).as_deref() == Some(firewall::FIX_ARG) {
        std::process::exit(firewall::allow_this_program());
    }

    // Antes de crear cualquier ventana
    win32_window::enable_dpi_awareness();

    let (service_name, fairplay_dll_arg, api_port) = parse_cli();
    let control_port: u16 = 7000;
    let video_port: u16 = 7100;
    // Lo primero: así el puerto ya atiende cuando el iPhone descubre este PC
    let listener = airplay::listen(control_port);
    let local_ip = Some(mdns::detect_local_ipv4()).filter(|ip| !ip.is_loopback());

    // Identidad propia de esta instalación: dos PC en la misma red no deben confundirse
    let keypair = Ed25519Keypair::from_seed(config::load_or_create_identity());
    let pk_hex = to_hex(&keypair.public);

    // MAC virtual consistente derivada de la clave pública
    let mac = [
        (keypair.public[0] & 0xFE) | 0x02,
        keypair.public[1],
        keypair.public[2],
        keypair.public[3],
        keypair.public[4],
        keypair.public[5],
    ];
    let mac_colon = format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    );
    let mac_plain = format!(
        "{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    );
    let pi_uuid = uuid_from_key(&keypair.public);
    let hostname = format!("umbral-iphone-{}", mac_plain[6..].to_ascii_lowercase());

    println!("================================================================");
    println!("  Umbral iPhone — Receptor AirPlay en Rust Puro (0 crates)");
    println!("================================================================");
    println!("  Nombre en Duplicar pantalla : {}", service_name);
    println!(
        "  IP Wi-Fi detectada          : {}",
        local_ip.map_or("(sin red)".to_string(), |ip| ip.to_string())
    );
    println!("  Puerto AirPlay / Video      : TCP {} / TCP {}", control_port, video_port);
    println!("  MAC AirPlay (deviceid)      : {}", mac_colon);
    println!("  Ed25519 pk                  : {}", pk_hex);
    println!("================================================================");

    let saved_cfg = AppConfig::load();
    let running = Arc::new(AtomicBool::new(true));
    let audio_delay_ms = Arc::new(AtomicU32::new(saved_cfg.audio_delay_ms));
    let local_volume_pct = Arc::new(AtomicU32::new(saved_cfg.volume_pct));
    let muted = Arc::new(AtomicBool::new(saved_cfg.muted));
    let shared_name = Arc::new(Mutex::new(service_name.clone()));
    // `ready`: el iPhone ya puede duplicar pantalla. `reached`: ya llegó una conexión de otro equipo.
    let ready = Arc::new(AtomicBool::new(false));
    let reached = Arc::new(AtomicBool::new(false));
    let ui_state = SharedUiState::new(
        shared_name.clone(),
        local_ip,
        running.clone(),
        audio_delay_ms.clone(),
        local_volume_pct.clone(),
        muted.clone(),
        saved_cfg,
    );

    // 1. Hilo mDNS / Bonjour (UDP 5353)
    let mdns_cfg = MdnsConfig {
        service_name,
        hostname,
        airplay_port: control_port,
        mac_colon: mac_colon.clone(),
        mac_plain,
        pk_hex,
        pi_uuid: pi_uuid.clone(),
    };
    let mdns_running = running.clone();
    let mdns_ready = ready.clone();
    let mdns_ui = ui_state.clone();
    let mdns_name = shared_name.clone();
    let mdns_thread = std::thread::spawn(move || {
        let on_event = |event| match event {
            MdnsEvent::NameChosen(name) => {
                if let Ok(mut n) = mdns_name.lock() {
                    *n = name;
                }
                mdns_ui.refresh();
            }
            MdnsEvent::NetworkChanged(ip) => mdns_ui.set_local_ip(ip),
        };
        if let Err(e) = mdns::run_mdns_responder(mdns_cfg, mdns_running, mdns_ready, &on_event) {
            eprintln!("[mDNS] Error iniciando mDNS (UDP 5353): {}", e);
            mdns_ui.report_issue(Issue::Discovery(short_error(&e)));
        }
    });

    // 1b. Hilo API local HTTP/JSON (127.0.0.1:7200) para conectar desde Python, JS, C#, Go, etc.
    let api_ui = ui_state.clone();
    let api_running = running.clone();
    let api_thread = std::thread::spawn(move || {
        if api_port > 0 {
            if let Err(e) = api::run_api_server(api_port, api_ui, api_running) {
                eprintln!("[API] No disponible en el puerto {}: {}", api_port, e);
            }
        }
    });

    // 2. Hilo de decodificación H.264 (Media Foundation COM) + Servidor AirPlay (TCP 7000)
    let airplay_cfg = Arc::new(AirPlayConfig {
        service_name: shared_name,
        video_port,
        mac_colon,
        pi_uuid,
        keypair,
        audio_delay_ms,
        local_volume_pct,
        muted,
        ready: ready.clone(),
        reached: reached.clone(),
    });

    let ap_running = running.clone();
    let ap_ui = ui_state.clone();

    let airplay_thread = std::thread::spawn(move || {
        let listener = match listener {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[AirPlay] Error abriendo TCP {}: {}", control_port, e);
                ap_ui.report_issue(Issue::Port(control_port, short_error(&e)));
                return;
            }
        };
        let desk = FrontDesk::open(listener, airplay_cfg.clone(), ap_running.clone());
        let Some(fairplay) = wait_for_fairplay(fairplay_dll_arg.as_deref(), &ap_ui, &ap_running) else {
            return desk.close();
        };
        // Desde aquí el iPhone nos ve; si conecta antes de que termine lo que sigue, espera un instante
        airplay_cfg.ready.store(true, Ordering::Relaxed);

        let decoder = match H264Decoder::new() {
            Ok(d) => Arc::new(Mutex::new(d)),
            Err(e) => {
                eprintln!("[H264] Error inicializando decodificador H.264: {}", e);
                airplay_cfg.ready.store(false, Ordering::Relaxed);
                ap_ui.report_issue(Issue::Decoder(e));
                return desk.close();
            }
        };

        struct Stats {
            fps_counter: u32,
            fps_start: Instant,
            last_res: (u32, u32),
            waiting_keyframe: bool,
            last_shown: Instant,
        }

        let stats = Arc::new(Mutex::new(Stats {
            fps_counter: 0,
            fps_start: Instant::now(),
            last_res: (0, 0),
            waiting_keyframe: true,
            last_shown: Instant::now(),
        }));

        // Al recuperar atraso se omiten cuadros viejos, pero la imagen nunca queda quieta más de esto
        const MAX_SKIP: Duration = Duration::from_millis(50);

        let ui_cb = ap_ui.clone();
        let dec_cb = decoder.clone();
        let stats_cb = stats.clone();

        let on_event: Arc<dyn Fn(AirPlayEvent) + Send + Sync> = Arc::new(move |event| match event {
            AirPlayEvent::ClientConnected(peer) => {
                println!("[AirPlay] iPhone conectado desde {}", peer);
                if let Ok(mut d) = dec_cb.lock() {
                    d.flush();
                }
                if let Ok(mut st) = stats_cb.lock() {
                    st.waiting_keyframe = true;
                    st.fps_counter = 0;
                    st.fps_start = Instant::now();
                }
                ui_cb.show_progress(Progress::Connected(peer));
            }
            AirPlayEvent::PairVerified => {
                ui_cb.show_progress(Progress::Verified);
            }
            AirPlayEvent::FairPlayRequired(detail) => {
                ui_cb.show_fairplay_failure(detail);
            }
            AirPlayEvent::MirroringStarted { video_port } => {
                println!("[AirPlay] Stream de video Mirroring activo en TCP {}", video_port);
                ui_cb.show_progress(Progress::Receiving);
            }
            AirPlayEvent::MirroringStopped => {
                ui_cb.clear_frame();
                ui_cb.show_idle();
            }
            AirPlayEvent::AudioUnavailable(issue) => {
                ui_cb.warn_no_audio(issue == AudioIssue::NoFfmpeg);
            }
            AirPlayEvent::Flush => {
                if let Ok(mut d) = dec_cb.lock() {
                    d.flush();
                }
                if let Ok(mut st) = stats_cb.lock() {
                    st.waiting_keyframe = true;
                }
            }
            AirPlayEvent::H264Frame {
                annex_b,
                timestamp_ms,
                is_keyframe,
                backlog,
            } => {
                let Ok(mut st) = stats_cb.lock() else {
                    return;
                };
                if st.waiting_keyframe {
                    if !is_keyframe {
                        return;
                    }
                    st.waiting_keyframe = false;
                }
                let Ok(mut d) = dec_cb.lock() else {
                    return;
                };
                let last_shown = st.last_shown;
                let is_stale = || last_shown.elapsed() < MAX_SKIP && backlog.newer_frame_ready();
                match d.decode(&annex_b, timestamp_ms, &is_stale) {
                    Ok(frames) => {
                        for frame in frames {
                            let w = frame.width;
                            let h = frame.height;
                            if let Some(buf) = ui_cb.push_frame(frame) {
                                d.recycle(buf);
                            }
                            st.last_shown = Instant::now();
                            ui_cb.clear_session_issue();

                            st.fps_counter += 1;
                            let elapsed = st.fps_start.elapsed();
                            if elapsed.as_secs_f32() >= 1.0 || (w, h) != st.last_res {
                                let fps = if elapsed.as_secs_f32() >= 0.2 {
                                    (st.fps_counter as f32 / elapsed.as_secs_f32()).round() as u32
                                } else {
                                    0
                                };
                                st.last_res = (w, h);
                                if elapsed.as_secs_f32() >= 1.0 {
                                    st.fps_counter = 0;
                                    st.fps_start = Instant::now();
                                }
                                ui_cb.set_fps(fps);
                                ui_cb.set_title_suffix(&format!("{}x{} @ {} FPS", w, h, fps));
                            }
                        }
                    }
                    Err(e) => eprintln!("[H264] Error decodificando frame: {}", e),
                }
            }
            AirPlayEvent::ClientDisconnected => {
                println!("[AirPlay] iPhone desconectado.");
                if let Ok(mut d) = dec_cb.lock() {
                    d.flush();
                }
                ui_cb.clear_frame();
                ui_cb.show_idle();
            }
        });

        if let Err(e) = desk.run_sessions(&airplay_cfg, fairplay, &ap_running, &on_event) {
            eprintln!("[AirPlay] Error abriendo los puertos de video y audio: {}", e);
            airplay_cfg.ready.store(false, Ordering::Relaxed);
            ap_ui.report_issue(Issue::Port(video_port, short_error(&e)));
        }
    });

    // 3. Hilo que vigila el Firewall y las piezas que faltan
    let health_ui = ui_state.clone();
    let health_running = running.clone();
    let health_thread = std::thread::spawn(move || {
        watch_health(&health_ui, &reached, &health_running, control_port);
    });

    if let Err(e) = win32_window::run_window_loop(ui_state) {
        eprintln!("Error en ventana Win32: {}", e);
    }

    running.store(false, Ordering::Relaxed);
    let _ = mdns_thread.join();
    let _ = api_thread.join();
    let _ = airplay_thread.join();
    let _ = health_thread.join();
}
