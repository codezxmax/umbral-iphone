//! Persistencia ligera de preferencias en `umbral.ini` (junto al ejecutable), sin crates externos.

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

impl AppConfig {
    pub fn load() -> Self {
        let mut cfg = Self::default();
        let path = config_path();
        let Ok(text) = fs::read_to_string(path) else {
            return cfg;
        };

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
                            cfg.x = n.clamp(-2000, 8000);
                        }
                    }
                    "y" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.y = n.clamp(-1000, 4000);
                        }
                    }
                    "width" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.width = n.clamp(140, 3840);
                        }
                    }
                    "height" => {
                        if let Ok(n) = val.parse::<i32>() {
                            cfg.height = n.clamp(240, 2160);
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
                    _ => {}
                }
            }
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
             lang={}\n",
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
        );
        let _ = fs::write(config_path(), content);
    }
}
