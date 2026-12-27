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
use crate::win32_window::{ApiCommand, SharedUiState, Switch};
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
            // Los comandos los ejecuta la ventana: responder cuando ya se vean en el estado
            ui.wait_api_commands(Duration::from_secs(1));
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

/// Lo que pide un parámetro de `/api/cmd`.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Volume(u32),
    Mute(Switch),
    AudioDelay(u32),
    /// Lo ejecuta el hilo de la ventana.
    Window(ApiCommand),
}

/// Interpreta un parámetro. Devuelve `None` si no existe o si su valor no es válido: en ese caso no
/// se hace nada, en vez de adivinar.
fn parse_param(key: &str, val: &str) -> Option<Action> {
    let pressed = || parse_switch(val) == Some(Switch::On);
    let cmd = match key {
        "volume" => return Some(Action::Volume(val.parse::<u32>().ok()?.min(100))),
        "mute" => return Some(Action::Mute(parse_switch(val)?)),
        "audio_delay" => return Some(Action::AudioDelay(val.parse::<u32>().ok()?.min(500))),
        "pin" => ApiCommand::Pin(parse_switch(val)?),
        "ghost" => ApiCommand::Ghost(parse_switch(val)?),
        "fullscreen" => ApiCommand::Fullscreen(parse_switch(val)?),
        "mirror" => ApiCommand::Mirror(parse_switch(val)?),
        "sharpen" => ApiCommand::Sharpen(parse_switch(val)?),
        "opacity" => ApiCommand::Opacity(val.parse::<u8>().ok()?.max(90)),
        "brightness" => ApiCommand::SetBrightness(val.parse::<i32>().ok()?.clamp(-30, 40)),
        "contrast" => ApiCommand::SetContrast(val.parse::<i32>().ok()?.clamp(0, 30)),
        "rotate" => match val {
            "0" => ApiCommand::SetRotation(0),
            "90" => ApiCommand::SetRotation(1),
            "180" => ApiCommand::SetRotation(2),
            "270" => ApiCommand::SetRotation(3),
            "left" | "-90" => ApiCommand::RotateDelta(-1),
            "right" => ApiCommand::RotateDelta(1),
            _ => return None,
        },
        // `close=0` o `screenshot=false` no deben cerrar ni capturar nada
        "screenshot" if pressed() => ApiCommand::Screenshot,
        "close" if pressed() => ApiCommand::Close,
        _ => return None,
    };
    Some(Action::Window(cmd))
}

fn apply_param(key: &str, val: &str, ui: &Arc<SharedUiState>) -> bool {
    match parse_param(key, val) {
        Some(Action::Volume(pct)) => ui.set_volume_pct(pct),
        Some(Action::Mute(Switch::Toggle)) => ui.toggle_mute(),
        Some(Action::Mute(sw)) => ui.set_muted(sw == Switch::On),
        Some(Action::AudioDelay(ms)) => ui.audio_delay_ms.store(ms, Ordering::Relaxed),
        Some(Action::Window(cmd)) => ui.send_api_command(cmd),
        None => return false,
    }
    true
}

/// `true`/`1`, `false`/`0` o `toggle`, sin distinguir mayúsculas (Python escribe `True`).
fn parse_switch(v: &str) -> Option<Switch> {
    match v.to_ascii_lowercase().as_str() {
        "1" | "true" => Some(Switch::On),
        "0" | "false" => Some(Switch::Off),
        "toggle" => Some(Switch::Toggle),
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
        "{{\"connected\":{},\"width\":{},\"height\":{},\"fps\":{},\"volume\":{},\"muted\":{},\"always_on_top\":{},\"ghost\":{},\"opacity\":{},\"rotation\":{},\"mirror\":{},\"sharpen\":{},\"brightness\":{},\"contrast\":{},\"audio_delay_ms\":{},\"lang\":\"{}\",\"airplay_name\":\"{}\",\"ip\":\"{}\",\"problem\":{},\"version\":\"{}\"}}",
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
        snap.problem.map_or("null".to_string(), |p| format!("\"{}\"", p)),
        env!("CARGO_PKG_VERSION"),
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
    fn valid_parameters_are_understood() {
        use ApiCommand as C;
        let window = |k, v| match parse_param(k, v) {
            Some(Action::Window(c)) => c,
            other => panic!("{}={}: {:?}", k, v, other),
        };
        assert_eq!(window("pin", "true"), C::Pin(Switch::On));
        assert_eq!(window("pin", "False"), C::Pin(Switch::Off));
        assert_eq!(window("ghost", "toggle"), C::Ghost(Switch::Toggle));
        assert_eq!(window("fullscreen", "toggle"), C::Fullscreen(Switch::Toggle));
        assert_eq!(window("fullscreen", "0"), C::Fullscreen(Switch::Off));
        // Los grados son una posición; left/right son un giro
        assert_eq!(window("rotate", "90"), C::SetRotation(1));
        assert_eq!(window("rotate", "270"), C::SetRotation(3));
        assert_eq!(window("rotate", "right"), C::RotateDelta(1));
        assert_eq!(window("rotate", "left"), C::RotateDelta(-1));
        assert_eq!(window("opacity", "10"), C::Opacity(90));
        assert_eq!(window("brightness", "-99"), C::SetBrightness(-30));
        assert_eq!(window("close", "1"), C::Close);
        assert_eq!(parse_param("volume", "250"), Some(Action::Volume(100)));
        assert_eq!(parse_param("mute", "toggle"), Some(Action::Mute(Switch::Toggle)));
        assert_eq!(parse_param("audio_delay", "9999"), Some(Action::AudioDelay(500)));
    }

    #[test]
    fn invalid_values_do_nothing() {
        for key in ["pin", "ghost", "fullscreen", "mirror", "sharpen", "mute", "screenshot", "close"] {
            for val in ["off", "no", "2", "", "tru", "-1"] {
                assert_eq!(parse_param(key, val), None, "{}={}", key, val);
            }
        }
        for (key, val) in [
            ("close", "0"),
            ("close", "false"),
            ("close", "toggle"),
            ("screenshot", "0"),
            ("rotate", "45"),
            ("rotate", "true"),
            ("volume", "alto"),
            ("volume", "-5"),
            ("opacity", "300"),
            ("inexistente", "1"),
        ] {
            assert_eq!(parse_param(key, val), None, "{}={}", key, val);
        }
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
