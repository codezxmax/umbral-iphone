//! Persistencia ligera de preferencias en `umbral.ini` (junto al ejecutable), sin crates externos.

use crate::crypto::{random_bytes_32, to_hex};
use crate::i18n::Lang;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub audio_delay_ms: u32,
    pub always_on_top: bool,
    pub opacity: u8,
    pub volume_pct: u32,
    pub muted: bool,
    pub sharpen: bool,
    pub brightness: i32, // -30..=40 (%)
    pub contrast: i32,   // 0, 15, 30 (%)
    pub rotation: u8,    // 0=0°, 1=90°, 2=180°, 3=270°
    pub mirror_h: bool,
    pub lang: Lang,
    /// Escala (DPI) de la pantalla con la que se guardaron las medidas de la ventana.
    /// `None` = archivo de una versión anterior, que medía en píxeles virtuales de 96 DPI.
    pub dpi: Option<u32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            x: 120,
            y: 60,
            width: 360,
            height: 780,
            audio_delay_ms: 85,
            always_on_top: false,
            opacity: 255,
            volume_pct: 100,
            muted: false,
            sharpen: false,
            brightness: 0,
            contrast: 0,
            rotation: 0,
            mirror_h: false,
            lang: Lang::detect_system(),
            dpi: Some(96),
        }
    }
}

pub fn appdata_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Umbral iPhone"))
}

pub fn config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let local_ini = dir.join("umbral.ini");
            if local_ini.exists() {
                return local_ini;
            }
            // En instalaciones bajo Program Files la carpeta del .exe es de solo lectura:
            // probar escritura y usar %APPDATA%\Umbral iPhone\umbral.ini si no es escribible.
            let probe = dir.join(".umbral_write_test");
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                return local_ini;
            }
        }
    }
    if let Some(app_dir) = appdata_dir() {
        let _ = fs::create_dir_all(&app_dir);
        return app_dir.join("umbral.ini");
    }
    PathBuf::from("umbral.ini")
}

/// Semilla Ed25519 propia de esta instalación, creada la primera vez con el azar de Windows.
///
/// Se guarda en `%APPDATA%` (no junto al .exe) para que copiar la carpeta portable a otro equipo
/// no duplique la identidad AirPlay.
pub fn load_or_create_identity() -> [u8; 32] {
    let path = match appdata_dir() {
        Some(dir) => {
            let _ = fs::create_dir_all(&dir);
            dir.join("identity.key")
        }
        None => config_path().with_file_name("identity.key"),
    };
    if let Some(seed) = fs::read_to_string(&path).ok().and_then(|t| parse_hex_32(t.trim())) {
        return seed;
    }
    let seed = random_bytes_32();
    if let Err(e) = fs::write(&path, to_hex(&seed)) {
        eprintln!("[Config] No se pudo guardar {}: {}", path.display(), e);
    }
    seed
}

fn parse_hex_32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

impl AppConfig {
    pub fn load() -> Self {
        match fs::read_to_string(config_path()) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    fn parse(text: &str) -> Self {
        let mut cfg = Self { dpi: None, ..Self::default() };
        // Windows aparca las ventanas minimizadas en -32000: versiones anteriores guardaban esa
        // posición (y su tamaño de 160 px) y la app reabría fuera de la pantalla.
        let mut was_minimized = false;

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "x" => {
                        if let Ok(n) = val.parse::<i32>() {
                            was_minimized |= n <= -30000;
                            cfg.x = n.clamp(-16000, 16000);
                        }
                    }
                    "y" => {
                        if let Ok(n) = val.parse::<i32>() {
                            was_minimized |= n <= -30000;
                            cfg.y = n.clamp(-16000, 16000);
                        }
                    }
                    "width" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.width = n.clamp(140, 7680);
                        }
                    }
                    "height" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.height = n.clamp(240, 7680);
                        }
                    }
                    "audio_delay_ms" => {
                        if let Ok(n) = val.parse::<u32>() {
                            cfg.audio_delay_ms = n.clamp(0, 500);
                        }
                    }
                    "always_on_top" => {
                        cfg.always_on_top = val == "1" || val.eq_ignore_ascii_case("true");
                    }
                    "opacity" => {
                        if let Ok(n) = val.parse::<u8>() {
                            cfg.opacity = n.clamp(90, 255);
                        }
                    }
                    "volume_pct" => {
                        if let Ok(n) = val.parse::<u32>() {
                            cfg.volume_pct = n.clamp(0, 100);
                        }
                    }
                    "muted" => {
                        cfg.muted = val == "1" || val.eq_ignore_ascii_case("true");
                    }
                    "sharpen" => {
                        cfg.sharpen = val == "1" || val.eq_ignore_ascii_case("true");
                    }
                    "brightness" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.brightness = n.clamp(-30, 40);
                        }
                    }
                    "contrast" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.contrast = n.clamp(0, 30);
                        }
                    }
                    "rotation" => {
                        if let Ok(n) = val.parse::<u8>() {
                            cfg.rotation = n % 4;
                        }
                    }
                    "mirror_h" => {
                        cfg.mirror_h = val == "1" || val.eq_ignore_ascii_case("true");
                    }
                    "lang" => {
                        if let Some(l) = Lang::from_code(val) {
                            cfg.lang = l;
                        }
                    }
                    "dpi" => {
                        cfg.dpi = val.parse::<u32>().ok().filter(|d| (48..=960).contains(d));
                    }
                    _ => {}
                }
            }
        }
        if was_minimized {
            let d = Self::default();
            (cfg.x, cfg.y, cfg.width, cfg.height, cfg.dpi) = (d.x, d.y, d.width, d.height, d.dpi);
        }
        cfg
    }

    pub fn save(&self) {
        let content = format!(
            "# Configuración automática de Umbral iPhone\n\
             x={}\n\
             y={}\n\
             width={}\n\
             height={}\n\
             audio_delay_ms={}\n\
             always_on_top={}\n\
             opacity={}\n\
             volume_pct={}\n\
             muted={}\n\
             sharpen={}\n\
             brightness={}\n\
             contrast={}\n\
             rotation={}\n\
             mirror_h={}\n\
             lang={}\n\
             dpi={}\n",
            self.x,
            self.y,
            self.width,
            self.height,
            self.audio_delay_ms,
            self.always_on_top,
            self.opacity,
            self.volume_pct,
            self.muted,
            self.sharpen,
            self.brightness,
            self.contrast,
            self.rotation,
            self.mirror_h,
            self.lang.code(),
            self.dpi.unwrap_or(96),
        );
        let _ = fs::write(config_path(), content);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_saved_while_minimized_is_repaired() {
        let c = AppConfig::parse("x=-32000\ny=-32000\nwidth=160\nheight=240\nvolume_pct=35\n");
        let d = AppConfig::default();
        assert_eq!((c.x, c.y, c.width, c.height), (d.x, d.y, d.width, d.height));
        assert_eq!(c.volume_pct, 35, "el resto de preferencias se conserva");
    }

    #[test]
    fn previous_version_files_are_recognized() {
        let c = AppConfig::parse("x=300\ny=80\nwidth=400\nheight=866\nrotation=1\n");
        assert_eq!((c.x, c.y, c.width, c.height, c.rotation), (300, 80, 400, 866, 1));
        assert_eq!(c.dpi, None);
        assert_eq!(AppConfig::parse("dpi=144\n").dpi, Some(144));
        assert_eq!(AppConfig::parse("dpi=7\n").dpi, None);
    }

    #[test]
    fn identity_hex_roundtrip() {
        let seed = random_bytes_32();
        assert_eq!(parse_hex_32(&to_hex(&seed)), Some(seed));
        assert_eq!(parse_hex_32("zz"), None);
        assert_eq!(parse_hex_32(&"ñ".repeat(32)), None);
    }
}
