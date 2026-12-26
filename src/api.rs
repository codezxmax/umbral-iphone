//! API local HTTP/JSON (`http://127.0.0.1:7200`) en Rust puro (0 crates) para integrar
//! Umbral iPhone desde cualquier lenguaje (Python, JS/Node, C#, Go, Java, C++, curl, etc.).
//!
//! Endpoints:
//! - `GET /api/status`    -> JSON con estado en vivo (resolución, FPS, volumen, rotación, etc.)
//! - `GET /api/frame.bmp` -> Fotograma actual del iPhone en formato BMP 32-bit
//! - `GET|POST /api/cmd?<clave>=<valor>` -> Control remoto (volume, mute, pin, ghost, opacity,
//!   rotate, mirror, sharpen, brightness, contrast, audio_delay, screenshot, fullscreen, close)

use crate::win32_window::{ApiCommand, SharedUiState};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub fn run_api_server(
    port: u16,
    service_name: String,
    local_ip: String,
    ui: Arc<SharedUiState>,
    running: Arc<AtomicBool>,
) -> io::Result<()> {
    // Enlaza solo a localhost (127.0.0.1) por seguridad
    let listener = TcpListener::bind(format!("127.0.0.1:{}", port))?;
    listener.set_nonblocking(true)?;

    while running.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let _ = handle_http(&mut stream, &service_name, &local_ip, &ui);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

fn handle_http(
    stream: &mut TcpStream,
    service_name: &str,
    local_ip: &str,
    ui: &Arc<SharedUiState>,
) -> io::Result<()> {
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");

    if method == "OPTIONS" {
        return write_http(stream, 204, "No Content", "text/plain", &[]);
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };

    match path {
        "/" | "/api/status" => {
            let json = build_status_json(service_name, local_ip, ui);
            write_http(stream, 200, "OK", "application/json; charset=utf-8", json.as_bytes())
        }
        "/api/frame.bmp" => {
            if let Some(bmp) = ui.current_frame_bmp() {
                write_http(stream, 200, "OK", "image/bmp", &bmp)
            } else {
                write_http(
                    stream,
                    503,
                    "Service Unavailable",
                    "application/json; charset=utf-8",
                    br#"{"ok":false,"error":"no_video_frame"}"#,
                )
            }
        }
        "/api/cmd" => {
            let mut applied = 0usize;
            for pair in query.split('&').filter(|s| !s.is_empty()) {
                let (k, v) = pair.split_once('=').unwrap_or((pair, "1"));
                if apply_param(k, v, ui) {
                    applied += 1;
                }
            }
            let json = format!(
                "{{\"ok\":true,\"applied\":{},\"status\":{}}}",
                applied,
                build_status_json(service_name, local_ip, ui)
            );
            write_http(stream, 200, "OK", "application/json; charset=utf-8", json.as_bytes())
        }
        _ => write_http(
            stream,
            404,
            "Not Found",
            "application/json; charset=utf-8",
            br#"{"ok":false,"error":"not_found","endpoints":["/api/status","/api/frame.bmp","/api/cmd"]}"#,
        ),
    }
}

fn apply_param(key: &str, val: &str, ui: &Arc<SharedUiState>) -> bool {
    match key {
        "volume" => {
            if let Ok(pct) = val.parse::<u32>() {
                ui.set_volume_pct(pct.min(100));
                return true;
            }
        }
        "mute" => {
            match val {
                "toggle" => ui.toggle_mute(),
                "1" | "true" => ui.set_muted(true),
                "0" | "false" => ui.set_muted(false),
                _ => return false,
            }
            return true;
        }
        "pin" => {
            ui.send_api_command(ApiCommand::Pin(parse_opt_bool(val)));
            return true;
        }
        "ghost" => {
            ui.send_api_command(ApiCommand::Ghost(parse_opt_bool(val)));
            return true;
        }
        "fullscreen" => {
            ui.send_api_command(ApiCommand::Fullscreen);
            return true;
        }
        "opacity" => {
            if let Ok(a) = val.parse::<u8>() {
                ui.send_api_command(ApiCommand::Opacity(a.clamp(90, 255)));
                return true;
            }
        }
        "rotate" => {
            let step = match val {
                "left" | "-90" => Some(-1),
                "right" | "90" => Some(1),
                "0" => {
                    ui.send_api_command(ApiCommand::SetRotation(0));
                    return true;
                }
                "180" => {
                    ui.send_api_command(ApiCommand::SetRotation(2));
                    return true;
                }
                "270" => {
                    ui.send_api_command(ApiCommand::SetRotation(3));
                    return true;
                }
                _ => None,
            };
            if let Some(d) = step {
                ui.send_api_command(ApiCommand::RotateDelta(d));
                return true;
            }
        }
        "mirror" => {
            ui.send_api_command(ApiCommand::Mirror(parse_opt_bool(val)));
            return true;
        }
        "sharpen" => {
            ui.send_api_command(ApiCommand::Sharpen(parse_opt_bool(val)));
            return true;
        }
        "brightness" => {
            if let Ok(b) = val.parse::<i32>() {
                ui.send_api_command(ApiCommand::SetBrightness(b.clamp(-30, 40)));
                return true;
            }
        }
        "contrast" => {
            if let Ok(c) = val.parse::<i32>() {
                ui.send_api_command(ApiCommand::SetContrast(c.clamp(0, 30)));
                return true;
            }
        }
        "audio_delay" => {
            if let Ok(ms) = val.parse::<u32>() {
                ui.audio_delay_ms.store(ms.min(500), Ordering::Relaxed);
                return true;
            }
        }
        "screenshot" => {
            ui.send_api_command(ApiCommand::Screenshot);
            return true;
        }
        "close" => {
            ui.send_api_command(ApiCommand::Close);
            return true;
        }
        _ => {}
    }
    false
}

fn parse_opt_bool(v: &str) -> Option<bool> {
    match v {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn build_status_json(service_name: &str, local_ip: &str, ui: &SharedUiState) -> String {
    let snap = ui.snapshot();
    format!(
        "{{\"connected\":{},\"width\":{},\"height\":{},\"fps\":{},\"volume\":{},\"muted\":{},\"always_on_top\":{},\"ghost\":{},\"opacity\":{},\"rotation\":{},\"mirror\":{},\"sharpen\":{},\"brightness\":{},\"contrast\":{},\"audio_delay_ms\":{},\"lang\":\"{}\",\"airplay_name\":\"{}\",\"ip\":\"{}\"}}",
        snap.connected,
        snap.width,
        snap.height,
        snap.fps,
        snap.volume_pct,
        snap.muted,
        snap.always_on_top,
        snap.ghost_mode,
        snap.opacity,
        (snap.rotation as u32) * 90,
        snap.mirror_h,
        snap.sharpen,
        snap.brightness,
        snap.contrast,
        snap.audio_delay_ms,
        snap.lang_code,
        json_escape(service_name),
        json_escape(local_ip),
    )
}

fn write_http(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\n\
         Content-Type: {}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        code,
        reason,
        content_type,
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}
