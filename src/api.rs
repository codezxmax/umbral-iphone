//! API local HTTP/JSON (`http://127.0.0.1:7200`) en Rust puro (0 crates) para integrar
//! Umbral iPhone desde cualquier lenguaje (Python, JS/Node, C#, Go, Java, C++, curl, etc.).
//!
//! Endpoints:
//! - `GET /api/status`    -> JSON con estado en vivo (resolución, FPS, volumen, rotación, etc.)
//! - `GET /api/frame.bmp` -> Fotograma actual del iPhone en formato BMP 32-bit
//! - `GET|POST /api/cmd?<clave>=<valor>` -> Control remoto (volume, mute, pin, ghost, opacity,
//!   rotate, mirror, sharpen, brightness, contrast, audio_delay, screenshot, fullscreen, close)

//!
//! Seguridad: solo escucha en `127.0.0.1` y rechaza las peticiones que un navegador hace en nombre
//! de una página web externa. Sin eso, cualquier sitio abierto en el PC podría ver la pantalla del
//! iPhone. Los programas (Python, C#, curl...) y las páginas servidas desde `localhost` no cambian.

use crate::net;
use crate::win32_window::{ApiCommand, SharedUiState};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn run_api_server(
    port: u16,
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
                let _ = handle_http(&mut stream, &ui);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                net::wait_one(listener.as_raw_socket(), Duration::from_millis(250))?;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

/// Lee hasta el final de las cabeceras. Devuelve `None` si no llegan completas a tiempo.
fn read_head(stream: &mut TcpStream) -> io::Result<Option<String>> {
    const MAX_HEAD: usize = 32 * 1024;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut head = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(end);
            return Ok(Some(String::from_utf8_lossy(&head).into_owned()));
        }
        if head.len() > MAX_HEAD || Instant::now() >= deadline {
            return Ok(None);
        }
        match stream.read(&mut buf)? {
            0 => return Ok(None),
            n => head.extend_from_slice(&buf[..n]),
        }
    }
}

/// `true` si `authority` (`host[:puerto]`) apunta a este mismo equipo.
fn is_local_authority(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

/// `true` si la URL u origen (`http://host:puerto/...`) es una página servida desde este equipo.
fn is_local_page(url: &str) -> bool {
    url.strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(is_local_authority)
}

#[derive(Debug, PartialEq, Eq)]
enum Access {
    /// Programa local, o navegador sin página de origen (barra de direcciones).
    Direct,
    /// Página web servida desde este equipo: se le permite leer la respuesta (CORS).
    LocalPage(String),
    Denied,
}

/// Decide quién puede usar la API a partir de las cabeceras que el navegador no deja falsificar.
fn check_access(head: &str) -> Access {
    let header = |name: &str| {
        head.split("\r\n")
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    };
    // Un dominio externo que resuelva a 127.0.0.1 (DNS rebinding) llega con su propio Host
    if header("host").is_some_and(|h| !is_local_authority(h)) {
        return Access::Denied;
    }
    if let Some(origin) = header("origin") {
        return if is_local_page(origin) {
            Access::LocalPage(origin.to_string())
        } else {
            Access::Denied
        };
    }
    match header("referer") {
        Some(page) if is_local_page(page) => Access::Direct,
        Some(_) => Access::Denied,
        // Imagen, enlace o iframe de otro sitio que además oculta su dirección
        None if header("sec-fetch-site").is_some_and(|v| v.eq_ignore_ascii_case("cross-site")) => {
            Access::Denied
        }
        None => Access::Direct,
    }
}

fn handle_http(stream: &mut TcpStream, ui: &Arc<SharedUiState>) -> io::Result<()> {
    let Some(head) = read_head(stream)? else {
        return Ok(());
    };
    let first_line = head.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");

    let allow_origin = match check_access(&head) {
        Access::Direct => None,
        Access::LocalPage(origin) => Some(origin),
        Access::Denied => {
            return write_http(
                stream,
                403,
                "Forbidden",
                "application/json; charset=utf-8",
                None,
                br#"{"ok":false,"error":"external_origin_not_allowed"}"#,
            );
        }
    };
    let origin = allow_origin.as_deref();

    if method == "OPTIONS" {
        return write_http(stream, 204, "No Content", "text/plain", origin, &[]);
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };

    match path {
        "/" | "/api/status" => {
            let json = build_status_json(ui);
            write_http(stream, 200, "OK", "application/json; charset=utf-8", origin, json.as_bytes())
        }
        "/api/frame.bmp" => {
            if let Some(bmp) = ui.current_frame_bmp() {
                write_http(stream, 200, "OK", "image/bmp", origin, &bmp)
            } else {
                write_http(
                    stream,
                    503,
                    "Service Unavailable",
                    "application/json; charset=utf-8",
                    origin,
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
                build_status_json(ui)
            );
            write_http(stream, 200, "OK", "application/json; charset=utf-8", origin, json.as_bytes())
        }
        _ => write_http(
            stream,
            404,
            "Not Found",
            "application/json; charset=utf-8",
            origin,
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

fn build_status_json(ui: &SharedUiState) -> String {
    let ip = ui.local_ip().map(|ip| ip.to_string()).unwrap_or_default();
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
        json_escape(&ui.service_name()),
        ip,
    )
}

fn write_http(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    allow_origin: Option<&str>,
    body: &[u8],
) -> io::Result<()> {
    let cors = match allow_origin {
        Some(o) => format!(
            "Access-Control-Allow-Origin: {}\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\n",
            o
        ),
        None => String::new(),
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\n\
         Content-Type: {}\r\n\
         Content-Length: {}\r\n\
         {}\
         Vary: Origin\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        code,
        reason,
        content_type,
        body.len(),
        cors
    );
    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(headers: &[&str]) -> Access {
        check_access(&format!("GET /api/frame.bmp HTTP/1.1\r\n{}", headers.join("\r\n")))
    }

    #[test]
    fn programs_and_local_pages_are_allowed() {
        assert_eq!(access(&["Host: 127.0.0.1:7200", "User-Agent: Python-urllib/3"]), Access::Direct);
        assert_eq!(access(&[]), Access::Direct); // HTTP/1.0 sin Host
        assert_eq!(access(&["Host: localhost:7200", "Sec-Fetch-Site: none"]), Access::Direct);
        assert_eq!(
            access(&["Host: 127.0.0.1:7200", "Origin: http://localhost:3000", "Sec-Fetch-Site: cross-site"]),
            Access::LocalPage("http://localhost:3000".into())
        );
        assert_eq!(
            access(&["Host: 127.0.0.1:7200", "Referer: http://localhost:3000/panel", "Sec-Fetch-Site: cross-site"]),
            Access::Direct
        );
    }

    #[test]
    fn external_websites_are_denied() {
        for h in [
            &["Host: 127.0.0.1:7200", "Origin: https://evil.example"][..],
            &["Host: 127.0.0.1:7200", "origin: null"][..],
            &["Host: 127.0.0.1:7200", "Origin: http://localhost.evil.example"][..],
            &["Host: 127.0.0.1:7200", "Origin: http://127.0.0.1.evil.example:80"][..],
            &["Host: 127.0.0.1:7200", "Referer: https://evil.example/x?http://localhost/"][..],
            &["Host: 127.0.0.1:7200", "Sec-Fetch-Site: cross-site"][..],
            &["Host: evil.example:7200"][..],
            &["HOST: evil.example", "Origin: http://localhost"][..],
        ] {
            assert_eq!(access(h), Access::Denied, "{:?}", h);
        }
    }
}
