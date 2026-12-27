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
mod h264_mf;
mod i18n;
mod mdns;
mod net;
mod win32_window;

use airplay::{AirPlayConfig, AirPlayEvent};
use audio::AudioIssue;
use config::AppConfig;
use crypto::{sha512, to_hex, Ed25519Keypair};
use h264_mf::H264Decoder;
use mdns::{MdnsConfig, MdnsEvent};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use win32_window::{Issue, SharedUiState};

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

fn main() {
    // Antes de crear cualquier ventana
    win32_window::enable_dpi_awareness();

    let (service_name, fairplay_dll_arg, api_port) = parse_cli();
    let local_ip = Some(mdns::detect_local_ipv4()).filter(|ip| !ip.is_loopback());
    let control_port: u16 = 7000;
    let video_port: u16 = 7100;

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
    let mdns_ui = ui_state.clone();
    let mdns_name = shared_name.clone();
    let mdns_thread = std::thread::spawn(move || {
        let on_event = |event| match event {
            MdnsEvent::NameChosen(name) => {
                if let Ok(mut n) = mdns_name.lock() {
                    *n = name;
                }
                mdns_ui.show_idle_status();
            }
            MdnsEvent::NetworkChanged(ip) => mdns_ui.set_local_ip(ip),
        };
        if let Err(e) = mdns::run_mdns_responder(mdns_cfg, mdns_running, &on_event) {
            let msg = format!("Error iniciando mDNS (UDP 5353): {}", e);
            eprintln!("[mDNS] {}", msg);
            mdns_ui.report_issue(Issue::Fatal(msg));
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
        control_port,
        video_port,
        mac_colon,
        pi_uuid,
        keypair,
        audio_delay_ms,
        local_volume_pct,
        muted,
    });

    let ap_running = running.clone();
    let ap_ui = ui_state.clone();

    let airplay_thread = std::thread::spawn(move || {
        let decoder = match H264Decoder::new() {
            Ok(d) => Arc::new(Mutex::new(d)),
            Err(e) => {
                let msg = format!("Error inicializando decodificador H.264: {}", e);
                eprintln!("[H264] {}", msg);
                ap_ui.report_issue(Issue::Fatal(msg));
                return;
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
                ui_cb.set_status(format!("iPhone conectado ({}) — autenticando...", peer));
                ui_cb.set_title("Umbral iPhone — Autenticando...");
            }
            AirPlayEvent::PairVerified => {
                ui_cb.set_status("Pair-Verify (X25519 + Ed25519) verificado OK. Esperando FairPlay...");
            }
            AirPlayEvent::FairPlayRequired(msg) => {
                ui_cb.report_issue(Issue::Session(msg));
                ui_cb.set_title("Umbral iPhone — Requiere proveedor FairPlay");
            }
            AirPlayEvent::MirroringStarted { video_port } => {
                println!("[AirPlay] Stream de video Mirroring activo en TCP {}", video_port);
                ui_cb.set_status("Recibiendo video Mirroring H.264...");
            }
            AirPlayEvent::MirroringStopped => {
                ui_cb.clear_frame();
                ui_cb.show_idle_status();
                ui_cb.set_title("Umbral iPhone — AirPlay listo");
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
                                ui_cb.set_title(format!(
                                    "Umbral iPhone — {}x{} @ {} FPS",
                                    w, h, fps
                                ));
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
                ui_cb.show_idle_status();
                ui_cb.set_title("Umbral iPhone — AirPlay listo");
            }
        });

        if !audio::ffmpeg_available() {
            println!("[Audio] ffmpeg no encontrado: la duplicación de pantalla no tendrá sonido.");
            ap_ui.report_issue(Issue::NoFfmpeg);
        }
        let (fairplay, loaded_dll) = fairplay::load_default_provider(fairplay_dll_arg.as_deref());
        match loaded_dll {
            Ok(path) => println!("[FairPlay] Proveedor DLL cargado: {}", path.display()),
            Err(None) => {
                println!("[FairPlay] fairplay.dll no encontrada (colócala junto al .exe o usa --fairplay <ruta>).");
                ap_ui.report_issue(Issue::NoFairplay);
            }
            Err(Some(reason)) => ap_ui.report_issue(Issue::Fatal(reason)),
        }

        if let Err(e) = airplay::run_airplay_server(
            airplay_cfg,
            fairplay,
            ap_running,
            on_event,
        ) {
            let msg = format!("Error abriendo servidor AirPlay TCP {}: {}", control_port, e);
            eprintln!("[AirPlay] {}", msg);
            ap_ui.report_issue(Issue::Fatal(msg));
        }
    });

    if let Err(e) = win32_window::run_window_loop(ui_state) {
        eprintln!("Error en ventana Win32: {}", e);
    }

    running.store(false, Ordering::Relaxed);
    let _ = mdns_thread.join();
    let _ = api_thread.join();
    let _ = airplay_thread.join();
}
