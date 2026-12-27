//! Internacionalización (i18n) ligera en Rust puro (0 crates).
//! Detecta automáticamente el idioma de Windows vía `GetUserDefaultUILanguage()`
//! y permite cambiarlo en vivo desde el menú clic derecho.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
    Pt,
    Fr,
    De,
    It,
    Ja,
    Zh,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

impl Lang {
    pub fn detect_system() -> Self {
        let lang_id = unsafe { GetUserDefaultUILanguage() } & 0x03FF; // Primary language ID
        match lang_id {
            0x0A => Lang::Es, // Spanish
            0x09 => Lang::En, // English
            0x16 => Lang::Pt, // Portuguese
            0x0C => Lang::Fr, // French
            0x07 => Lang::De, // German
            0x10 => Lang::It, // Italian
            0x11 => Lang::Ja, // Japanese
            0x04 => Lang::Zh, // Chinese
            _ => Lang::En,
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "es" => Some(Lang::Es),
            "en" => Some(Lang::En),
            "pt" => Some(Lang::Pt),
            "fr" => Some(Lang::Fr),
            "de" => Some(Lang::De),
            "it" => Some(Lang::It),
            "ja" => Some(Lang::Ja),
            "zh" => Some(Lang::Zh),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
            Lang::Pt => "pt",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::It => "it",
            Lang::Ja => "ja",
            Lang::Zh => "zh",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Lang::Es => "Español",
            Lang::En => "English",
            Lang::Pt => "Português",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::It => "Italiano",
            Lang::Ja => "日本語",
            Lang::Zh => "中文",
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Lang::Es => 0,
            Lang::En => 1,
            Lang::Pt => 2,
            Lang::Fr => 3,
            Lang::De => 4,
            Lang::It => 5,
            Lang::Ja => 6,
            Lang::Zh => 7,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Lang::Es,
            1 => Lang::En,
            2 => Lang::Pt,
            3 => Lang::Fr,
            4 => Lang::De,
            5 => Lang::It,
            6 => Lang::Ja,
            7 => Lang::Zh,
            _ => Lang::En,
        }
    }
}

pub struct Strings {
    pub waiting_status: &'static str,
    pub no_fairplay: &'static str,
    pub no_ffmpeg: &'static str,
    pub toast_no_ffmpeg: &'static str,
    pub toast_no_audio: &'static str,
    pub no_network: &'static str,
    pub toast_cap_not_saved: &'static str,
    pub toast_cap_failed: &'static str,
    pub st_connected: &'static str,
    pub st_verified: &'static str,
    pub st_receiving: &'static str,
    pub title_auth: &'static str,
    pub title_ready: &'static str,
    pub title_fairplay: &'static str,
    pub err_fairplay: &'static str,
    pub err_decoder: &'static str,
    pub err_discovery: &'static str,
    pub err_port: &'static str,
    pub guide_body: &'static str,
    pub menu_pin: &'static str,
    pub menu_ghost: &'static str,
    pub menu_capture: &'static str,
    pub menu_mute: &'static str,
    pub menu_fullscreen: &'static str,
    pub menu_minimize: &'static str,
    pub menu_rotate_left: &'static str,
    pub menu_rotate_right: &'static str,
    pub menu_mirror: &'static str,
    pub menu_image_sub: &'static str,
    pub menu_sharpen: &'static str,
    pub menu_bright_down: &'static str,
    pub menu_bright_up: &'static str,
    pub menu_contrast_up: &'static str,
    pub menu_image_reset: &'static str,
    pub menu_opacity_sub: &'static str,
    pub menu_sync_sub: &'static str,
    pub menu_sync_plus: &'static str,
    pub menu_sync_minus: &'static str,
    pub menu_sync_reset: &'static str,
    pub menu_lang_sub: &'static str,
    pub menu_close: &'static str,
    pub toast_pinned: &'static str,
    pub toast_unpinned: &'static str,
    pub toast_ghost_on: &'static str,
    pub toast_ghost_off: &'static str,
    pub toast_muted: &'static str,
    pub toast_vol: &'static str,
    pub toast_cap_copied: &'static str,
    pub toast_cap_saved: &'static str,
    pub toast_no_video: &'static str,
    pub toast_sharpen_on: &'static str,
    pub toast_sharpen_off: &'static str,
    pub toast_mirror_on: &'static str,
    pub toast_mirror_off: &'static str,
    pub toast_image_reset: &'static str,
    pub toast_sync: &'static str,
    pub toast_opacity: &'static str,
    pub toast_bright: &'static str,
    pub toast_contrast: &'static str,
    pub toast_rot: &'static str,
    pub btn_pin: &'static str,
    pub btn_cap: &'static str,
    pub btn_vol: &'static str,
    pub btn_mute: &'static str,
}

/// Reemplaza cada `{}` de `template`, en orden, por los valores dados.
pub fn fill(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut parts = template.split("{}");
    out.push_str(parts.next().unwrap_or(""));
    for (i, part) in parts.enumerate() {
        out.push_str(args.get(i).copied().unwrap_or(""));
        out.push_str(part);
    }
    out
}

pub fn tr(lang: Lang) -> &'static Strings {
    match lang {
        Lang::Es => &ES,
        Lang::En => &EN,
        Lang::Pt => &PT,
        Lang::Fr => &FR,
        Lang::De => &DE,
        Lang::It => &IT,
        Lang::Ja => &JA,
        Lang::Zh => &ZH,
    }
}

static ES: Strings = Strings {
    waiting_status: "AirPlay listo — esperando iPhone...",
    no_fairplay: "Falta fairplay.dll: el iPhone no podrá conectar. Cópiala junto al .exe y reinicia.",
    no_ffmpeg: "AirPlay listo, pero sin audio: falta ffmpeg.",
    toast_no_ffmpeg: "Sin audio: falta ffmpeg",
    toast_no_audio: "Sin audio",
    no_network: "sin red",
    toast_cap_not_saved: "Copiada (Ctrl+V); no se pudo guardar",
    toast_cap_failed: "No se pudo guardar la captura",
    st_connected: "iPhone conectado ({}) — autenticando...",
    st_verified: "iPhone verificado. Esperando FairPlay...",
    st_receiving: "Recibiendo video...",
    title_auth: "Autenticando...",
    title_ready: "AirPlay listo",
    title_fairplay: "Requiere FairPlay",
    err_fairplay: "fairplay.dll falló: {}",
    err_decoder: "No se pudo iniciar el decodificador de video: {}",
    err_discovery: "No se pudo anunciar este PC en la red (UDP 5353): {}",
    err_port: "No se pudo abrir el puerto TCP {} de AirPlay ({}). ¿Hay otro receptor abierto?",
    guide_body: "1. Conecta tu iPhone al mismo Wi-Fi.\n\
                 2. Centro de Control → Duplicar pantalla.\n\
                 3. Selecciona \"Umbral iPhone\".\n\n\
                 Rueda: Volumen · V: Silencio · S: Captura\n\
                 Q/E: Rotar · H: Espejo · N: Nitidez\n\
                 G / Ctrl+Alt+G: Modo Fantasma · T: Fijar",
    menu_pin: "Fijar siempre arriba (T)",
    menu_ghost: "Modo Fantasma — atravesar clics (G / Ctrl+Alt+G)",
    menu_capture: "Tomar captura y copiar (S)",
    menu_mute: "Silenciar audio (V)",
    menu_fullscreen: "Pantalla completa (F11)",
    menu_minimize: "Minimizar (M)",
    menu_rotate_left: "Rotar -90° (Q)",
    menu_rotate_right: "Rotar +90° (E)",
    menu_mirror: "Modo Espejo horizontal (H)",
    menu_image_sub: "Imagen (Nitidez / Brillo / Contraste)",
    menu_sharpen: "Filtro Nitidez HD (N)",
    menu_bright_down: "Bajar brillo (-10%)",
    menu_bright_up: "Subir brillo (+10%)",
    menu_contrast_up: "Alternar contraste (Normal / +15% / +30%)",
    menu_image_reset: "Restaurar imagen por defecto",
    menu_opacity_sub: "Opacidad",
    menu_sync_sub: "Sincronización de audio",
    menu_sync_plus: "Retrasar audio +25 ms (+)",
    menu_sync_minus: "Adelantar audio -25 ms (-)",
    menu_sync_reset: "Por defecto (85 ms)",
    menu_lang_sub: "Idioma / Language",
    menu_close: "Cerrar (Esc)",
    toast_pinned: "Fijado siempre arriba",
    toast_unpinned: "Ventana normal",
    toast_ghost_on: "Fantasma ON (Ctrl+Alt+G salir)",
    toast_ghost_off: "Modo Fantasma OFF",
    toast_muted: "Audio silenciado",
    toast_vol: "Volumen",
    toast_cap_copied: "Captura copiada (Ctrl+V)",
    toast_cap_saved: "Captura guardada",
    toast_no_video: "Sin video para capturar",
    toast_sharpen_on: "Nitidez HD: ON",
    toast_sharpen_off: "Nitidez HD: OFF",
    toast_mirror_on: "Espejo: ON",
    toast_mirror_off: "Espejo: OFF",
    toast_image_reset: "Imagen restaurada",
    toast_sync: "Sync audio",
    toast_opacity: "Opacidad",
    toast_bright: "Brillo",
    toast_contrast: "Contraste",
    toast_rot: "Rotación",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "MUTE",
};

static EN: Strings = Strings {
    waiting_status: "AirPlay ready — waiting for iPhone...",
    no_fairplay: "fairplay.dll is missing: the iPhone can't connect. Copy it next to the .exe and restart.",
    no_ffmpeg: "AirPlay ready, but no audio: ffmpeg is missing.",
    toast_no_ffmpeg: "No audio: ffmpeg is missing",
    toast_no_audio: "No audio",
    no_network: "no network",
    toast_cap_not_saved: "Copied (Ctrl+V); couldn't save the file",
    toast_cap_failed: "Couldn't save the screenshot",
    st_connected: "iPhone connected ({}) — authenticating...",
    st_verified: "iPhone verified. Waiting for FairPlay...",
    st_receiving: "Receiving video...",
    title_auth: "Authenticating...",
    title_ready: "AirPlay ready",
    title_fairplay: "FairPlay required",
    err_fairplay: "fairplay.dll failed: {}",
    err_decoder: "Couldn't start the video decoder: {}",
    err_discovery: "Couldn't announce this PC on the network (UDP 5353): {}",
    err_port: "Couldn't open AirPlay TCP port {} ({}). Is another receiver running?",
    guide_body: "1. Connect your iPhone to the same Wi-Fi.\n\
                 2. Open Control Center → Screen Mirroring.\n\
                 3. Select \"Umbral iPhone\".\n\n\
                 Wheel: Volume · V: Mute · S: Screenshot\n\
                 Q/E: Rotate · H: Mirror · N: Sharpen\n\
                 G / Ctrl+Alt+G: Ghost Mode · T: Pin on top",
    menu_pin: "Always on top (T)",
    menu_ghost: "Ghost Mode — click-through (G / Ctrl+Alt+G)",
    menu_capture: "Screenshot & copy (S)",
    menu_mute: "Mute audio (V)",
    menu_fullscreen: "Fullscreen (F11)",
    menu_minimize: "Minimize (M)",
    menu_rotate_left: "Rotate -90° (Q)",
    menu_rotate_right: "Rotate +90° (E)",
    menu_mirror: "Horizontal Mirror (H)",
    menu_image_sub: "Image (Sharpen / Brightness / Contrast)",
    menu_sharpen: "HD Sharpen Filter (N)",
    menu_bright_down: "Brightness -10%",
    menu_bright_up: "Brightness +10%",
    menu_contrast_up: "Cycle Contrast (Normal / +15% / +30%)",
    menu_image_reset: "Reset image defaults",
    menu_opacity_sub: "Opacity",
    menu_sync_sub: "Audio Sync",
    menu_sync_plus: "Delay audio +25 ms (+)",
    menu_sync_minus: "Advance audio -25 ms (-)",
    menu_sync_reset: "Default (85 ms)",
    menu_lang_sub: "Language",
    menu_close: "Close (Esc)",
    toast_pinned: "Pinned on top",
    toast_unpinned: "Normal window",
    toast_ghost_on: "Ghost ON (Ctrl+Alt+G to exit)",
    toast_ghost_off: "Ghost Mode OFF",
    toast_muted: "Audio muted",
    toast_vol: "Volume",
    toast_cap_copied: "Screenshot copied (Ctrl+V)",
    toast_cap_saved: "Screenshot saved",
    toast_no_video: "No video to capture",
    toast_sharpen_on: "HD Sharpen: ON",
    toast_sharpen_off: "HD Sharpen: OFF",
    toast_mirror_on: "Mirror: ON",
    toast_mirror_off: "Mirror: OFF",
    toast_image_reset: "Image reset",
    toast_sync: "Audio sync",
    toast_opacity: "Opacity",
    toast_bright: "Brightness",
    toast_contrast: "Contrast",
    toast_rot: "Rotation",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "MUTE",
};

static PT: Strings = Strings {
    waiting_status: "AirPlay pronto — aguardando iPhone...",
    no_fairplay: "Falta fairplay.dll: o iPhone não conseguirá conectar. Copie-a para junto do .exe e reinicie.",
    no_ffmpeg: "AirPlay pronto, mas sem áudio: falta o ffmpeg.",
    toast_no_ffmpeg: "Sem áudio: falta o ffmpeg",
    toast_no_audio: "Sem áudio",
    no_network: "sem rede",
    toast_cap_not_saved: "Copiada (Ctrl+V); falha ao salvar",
    toast_cap_failed: "Não foi possível salvar a captura",
    st_connected: "iPhone conectado ({}) — autenticando...",
    st_verified: "iPhone verificado. Aguardando FairPlay...",
    st_receiving: "Recebendo vídeo...",
    title_auth: "Autenticando...",
    title_ready: "AirPlay pronto",
    title_fairplay: "Requer FairPlay",
    err_fairplay: "fairplay.dll falhou: {}",
    err_decoder: "Não foi possível iniciar o decodificador de vídeo: {}",
    err_discovery: "Não foi possível anunciar este PC na rede (UDP 5353): {}",
    err_port: "Não foi possível abrir a porta TCP {} do AirPlay ({}). Há outro receptor aberto?",
    guide_body: "1. Conecte seu iPhone ao mesmo Wi-Fi.\n\
                 2. Central de Controle → Espelhar Tela.\n\
                 3. Selecione \"Umbral iPhone\".\n\n\
                 Roda: Volume · V: Mudo · S: Captura\n\
                 Q/E: Girar · H: Espelho · N: Nitidez\n\
                 G / Ctrl+Alt+G: Modo Fantasma · T: Fixar",
    menu_pin: "Sempre no topo (T)",
    menu_ghost: "Modo Fantasma — cliques atravessam (G / Ctrl+Alt+G)",
    menu_capture: "Capturar tela e copiar (S)",
    menu_mute: "Silenciar áudio (V)",
    menu_fullscreen: "Tela cheia (F11)",
    menu_minimize: "Minimizar (M)",
    menu_rotate_left: "Girar -90° (Q)",
    menu_rotate_right: "Girar +90° (E)",
    menu_mirror: "Espelho horizontal (H)",
    menu_image_sub: "Imagem (Nitidez / Brilho / Contraste)",
    menu_sharpen: "Filtro Nitidez HD (N)",
    menu_bright_down: "Brilho -10%",
    menu_bright_up: "Brilho +10%",
    menu_contrast_up: "Contraste (Normal / +15% / +30%)",
    menu_image_reset: "Restaurar imagem padrão",
    menu_opacity_sub: "Opacidade",
    menu_sync_sub: "Sincronização de áudio",
    menu_sync_plus: "Atrasar áudio +25 ms (+)",
    menu_sync_minus: "Adiantar áudio -25 ms (-)",
    menu_sync_reset: "Padrão (85 ms)",
    menu_lang_sub: "Idioma / Language",
    menu_close: "Fechar (Esc)",
    toast_pinned: "Fixado no topo",
    toast_unpinned: "Janela normal",
    toast_ghost_on: "Fantasma ON (Ctrl+Alt+G sair)",
    toast_ghost_off: "Modo Fantasma OFF",
    toast_muted: "Áudio silenciado",
    toast_vol: "Volume",
    toast_cap_copied: "Captura copiada (Ctrl+V)",
    toast_cap_saved: "Captura salva",
    toast_no_video: "Sem vídeo para capturar",
    toast_sharpen_on: "Nitidez HD: ON",
    toast_sharpen_off: "Nitidez HD: OFF",
    toast_mirror_on: "Espelho: ON",
    toast_mirror_off: "Espelho: OFF",
    toast_image_reset: "Imagem restaurada",
    toast_sync: "Sync áudio",
    toast_opacity: "Opacidade",
    toast_bright: "Brilho",
    toast_contrast: "Contraste",
    toast_rot: "Rotação",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "MUDO",
};

static FR: Strings = Strings {
    waiting_status: "AirPlay prêt — en attente d'un iPhone...",
    no_fairplay: "fairplay.dll manquante : l'iPhone ne pourra pas se connecter. Copiez-la près du .exe et relancez.",
    no_ffmpeg: "AirPlay prêt, mais sans son : ffmpeg manquant.",
    toast_no_ffmpeg: "Pas de son : ffmpeg manquant",
    toast_no_audio: "Pas de son",
    no_network: "hors réseau",
    toast_cap_not_saved: "Copiée (Ctrl+V), mais non enregistrée",
    toast_cap_failed: "Capture non enregistrée",
    st_connected: "iPhone connecté ({}) — authentification...",
    st_verified: "iPhone vérifié. En attente de FairPlay...",
    st_receiving: "Réception de la vidéo...",
    title_auth: "Authentification...",
    title_ready: "AirPlay prêt",
    title_fairplay: "FairPlay requis",
    err_fairplay: "Échec de fairplay.dll : {}",
    err_decoder: "Impossible de démarrer le décodeur vidéo : {}",
    err_discovery: "Impossible d'annoncer ce PC sur le réseau (UDP 5353) : {}",
    err_port: "Impossible d'ouvrir le port TCP {} d'AirPlay ({}). Un autre récepteur est-il ouvert ?",
    guide_body: "1. Connectez votre iPhone au même Wi-Fi.\n\
                 2. Centre de contrôle → Recopie de l'écran.\n\
                 3. Sélectionnez \"Umbral iPhone\".\n\n\
                 Molette: Volume · V: Muet · S: Capture\n\
                 Q/E: Pivoter · H: Miroir · N: Netteté\n\
                 G / Ctrl+Alt+G: Mode Fantôme · T: Épingler",
    menu_pin: "Toujours au premier plan (T)",
    menu_ghost: "Mode Fantôme — clics traversants (G / Ctrl+Alt+G)",
    menu_capture: "Capture d'écran et copier (S)",
    menu_mute: "Couper le son (V)",
    menu_fullscreen: "Plein écran (F11)",
    menu_minimize: "Réduire (M)",
    menu_rotate_left: "Pivoter -90° (Q)",
    menu_rotate_right: "Pivoter +90° (E)",
    menu_mirror: "Miroir horizontal (H)",
    menu_image_sub: "Image (Netteté / Luminosité / Contraste)",
    menu_sharpen: "Filtre Netteté HD (N)",
    menu_bright_down: "Luminosité -10%",
    menu_bright_up: "Luminosité +10%",
    menu_contrast_up: "Contraste (Normal / +15% / +30%)",
    menu_image_reset: "Réinitialiser l'image",
    menu_opacity_sub: "Opacité",
    menu_sync_sub: "Synchronisation audio",
    menu_sync_plus: "Retarder l'audio +25 ms (+)",
    menu_sync_minus: "Avancer l'audio -25 ms (-)",
    menu_sync_reset: "Par défaut (85 ms)",
    menu_lang_sub: "Langue / Language",
    menu_close: "Fermer (Esc)",
    toast_pinned: "Épinglé au premier plan",
    toast_unpinned: "Fenêtre normale",
    toast_ghost_on: "Fantôme ON (Ctrl+Alt+G quitter)",
    toast_ghost_off: "Mode Fantôme OFF",
    toast_muted: "Son coupé",
    toast_vol: "Volume",
    toast_cap_copied: "Capture copiée (Ctrl+V)",
    toast_cap_saved: "Capture enregistrée",
    toast_no_video: "Aucune vidéo à capturer",
    toast_sharpen_on: "Netteté HD: ON",
    toast_sharpen_off: "Netteté HD: OFF",
    toast_mirror_on: "Miroir: ON",
    toast_mirror_off: "Miroir: OFF",
    toast_image_reset: "Image réinitialisée",
    toast_sync: "Sync audio",
    toast_opacity: "Opacité",
    toast_bright: "Luminosité",
    toast_contrast: "Contraste",
    toast_rot: "Rotation",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "MUET",
};

static DE: Strings = Strings {
    waiting_status: "AirPlay bereit — warte auf iPhone...",
    no_fairplay: "fairplay.dll fehlt: Das iPhone kann sich nicht verbinden. Neben die .exe kopieren und neu starten.",
    no_ffmpeg: "AirPlay bereit, aber ohne Ton: ffmpeg fehlt.",
    toast_no_ffmpeg: "Kein Ton: ffmpeg fehlt",
    toast_no_audio: "Kein Ton",
    no_network: "kein Netzwerk",
    toast_cap_not_saved: "Kopiert (Ctrl+V), nicht gespeichert",
    toast_cap_failed: "Screenshot nicht gespeichert",
    st_connected: "iPhone verbunden ({}) — Authentifizierung...",
    st_verified: "iPhone verifiziert. Warte auf FairPlay...",
    st_receiving: "Video wird empfangen...",
    title_auth: "Authentifizierung...",
    title_ready: "AirPlay bereit",
    title_fairplay: "FairPlay erforderlich",
    err_fairplay: "fairplay.dll fehlgeschlagen: {}",
    err_decoder: "Video-Decoder konnte nicht gestartet werden: {}",
    err_discovery: "Dieser PC konnte im Netzwerk nicht angekündigt werden (UDP 5353): {}",
    err_port: "AirPlay-Port TCP {} konnte nicht geöffnet werden ({}). Läuft ein anderer Empfänger?",
    guide_body: "1. Verbinde dein iPhone mit demselben WLAN.\n\
                 2. Kontrollzentrum → Bildschirmsynchronisierung.\n\
                 3. Wähle \"Umbral iPhone\".\n\n\
                 Mausrad: Lautstärke · V: Stumm · S: Screenshot\n\
                 Q/E: Drehen · H: Spiegeln · N: Schärfe\n\
                 G / Ctrl+Alt+G: Geist-Modus · T: Anpinnen",
    menu_pin: "Immer im Vordergrund (T)",
    menu_ghost: "Geist-Modus — Klicks durchlassen (G / Ctrl+Alt+G)",
    menu_capture: "Screenshot & kopieren (S)",
    menu_mute: "Ton aus (V)",
    menu_fullscreen: "Vollbild (F11)",
    menu_minimize: "Minimieren (M)",
    menu_rotate_left: "Drehen -90° (Q)",
    menu_rotate_right: "Drehen +90° (E)",
    menu_mirror: "Horizontal spiegeln (H)",
    menu_image_sub: "Bild (Schärfe / Helligkeit / Kontrast)",
    menu_sharpen: "HD-Schärfefilter (N)",
    menu_bright_down: "Helligkeit -10%",
    menu_bright_up: "Helligkeit +10%",
    menu_contrast_up: "Kontrast (Normal / +15% / +30%)",
    menu_image_reset: "Bild zurücksetzen",
    menu_opacity_sub: "Deckkraft",
    menu_sync_sub: "Audio-Sync",
    menu_sync_plus: "Audio verzögern +25 ms (+)",
    menu_sync_minus: "Audio vorziehen -25 ms (-)",
    menu_sync_reset: "Standard (85 ms)",
    menu_lang_sub: "Sprache / Language",
    menu_close: "Schließen (Esc)",
    toast_pinned: "Immer im Vordergrund",
    toast_unpinned: "Normales Fenster",
    toast_ghost_on: "Geist AN (Ctrl+Alt+G aus)",
    toast_ghost_off: "Geist-Modus AUS",
    toast_muted: "Ton aus",
    toast_vol: "Lautstärke",
    toast_cap_copied: "Screenshot kopiert (Ctrl+V)",
    toast_cap_saved: "Screenshot gespeichert",
    toast_no_video: "Kein Video zum Aufnehmen",
    toast_sharpen_on: "HD-Schärfe: AN",
    toast_sharpen_off: "HD-Schärfe: AUS",
    toast_mirror_on: "Spiegel: AN",
    toast_mirror_off: "Spiegel: AUS",
    toast_image_reset: "Bild zurückgesetzt",
    toast_sync: "Audio-Sync",
    toast_opacity: "Deckkraft",
    toast_bright: "Helligkeit",
    toast_contrast: "Kontrast",
    toast_rot: "Drehung",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "AUS",
};

static IT: Strings = Strings {
    waiting_status: "AirPlay pronto — in attesa di iPhone...",
    no_fairplay: "Manca fairplay.dll: l'iPhone non potrà connettersi. Copiala accanto al .exe e riavvia.",
    no_ffmpeg: "AirPlay pronto, ma senza audio: manca ffmpeg.",
    toast_no_ffmpeg: "Senza audio: manca ffmpeg",
    toast_no_audio: "Senza audio",
    no_network: "nessuna rete",
    toast_cap_not_saved: "Copiato (Ctrl+V), ma non salvato",
    toast_cap_failed: "Screenshot non salvato",
    st_connected: "iPhone connesso ({}) — autenticazione...",
    st_verified: "iPhone verificato. In attesa di FairPlay...",
    st_receiving: "Ricezione video...",
    title_auth: "Autenticazione...",
    title_ready: "AirPlay pronto",
    title_fairplay: "FairPlay richiesto",
    err_fairplay: "Errore di fairplay.dll: {}",
    err_decoder: "Impossibile avviare il decodificatore video: {}",
    err_discovery: "Impossibile annunciare questo PC in rete (UDP 5353): {}",
    err_port: "Impossibile aprire la porta TCP {} di AirPlay ({}). C'è un altro ricevitore aperto?",
    guide_body: "1. Collega l'iPhone allo stesso Wi-Fi.\n\
                 2. Centro di Controllo → Duplica schermo.\n\
                 3. Seleziona \"Umbral iPhone\".\n\n\
                 Rotella: Volume · V: Muto · S: Screenshot\n\
                 Q/E: Ruota · H: Specchio · N: Nitidezza\n\
                 G / Ctrl+Alt+G: Modalità Fantasma · T: Fissa",
    menu_pin: "Sempre in primo piano (T)",
    menu_ghost: "Modalità Fantasma — click passanti (G / Ctrl+Alt+G)",
    menu_capture: "Cattura schermo e copia (S)",
    menu_mute: "Disattiva audio (V)",
    menu_fullscreen: "Schermo intero (F11)",
    menu_minimize: "Riduci a icona (M)",
    menu_rotate_left: "Ruota -90° (Q)",
    menu_rotate_right: "Ruota +90° (E)",
    menu_mirror: "Specchio orizzontale (H)",
    menu_image_sub: "Immagine (Nitidezza / Luminosità / Contrasto)",
    menu_sharpen: "Filtro Nitidezza HD (N)",
    menu_bright_down: "Luminosità -10%",
    menu_bright_up: "Luminosità +10%",
    menu_contrast_up: "Contrasto (Normale / +15% / +30%)",
    menu_image_reset: "Ripristina immagine",
    menu_opacity_sub: "Opacità",
    menu_sync_sub: "Sincronizzazione audio",
    menu_sync_plus: "Ritarda audio +25 ms (+)",
    menu_sync_minus: "Anticipa audio -25 ms (-)",
    menu_sync_reset: "Predefinito (85 ms)",
    menu_lang_sub: "Lingua / Language",
    menu_close: "Chiudi (Esc)",
    toast_pinned: "Fissato in primo piano",
    toast_unpinned: "Finestra normale",
    toast_ghost_on: "Fantasma ON (Ctrl+Alt+G esci)",
    toast_ghost_off: "Modalità Fantasma OFF",
    toast_muted: "Audio disattivato",
    toast_vol: "Volume",
    toast_cap_copied: "Screenshot copiato (Ctrl+V)",
    toast_cap_saved: "Screenshot salvato",
    toast_no_video: "Nessun video da catturare",
    toast_sharpen_on: "Nitidezza HD: ON",
    toast_sharpen_off: "Nitidezza HD: OFF",
    toast_mirror_on: "Specchio: ON",
    toast_mirror_off: "Specchio: OFF",
    toast_image_reset: "Immagine ripristinata",
    toast_sync: "Sync audio",
    toast_opacity: "Opacità",
    toast_bright: "Luminosità",
    toast_contrast: "Contrasto",
    toast_rot: "Rotazione",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "MUTO",
};

static JA: Strings = Strings {
    waiting_status: "AirPlay 待機中 — iPhone を接続してください...",
    no_fairplay: "fairplay.dll がないため iPhone は接続できません。.exe と同じ場所に置いて再起動してください。",
    no_ffmpeg: "AirPlay 準備完了（音声なし: ffmpeg が必要）",
    toast_no_ffmpeg: "音声なし: ffmpeg が必要",
    toast_no_audio: "音声なし",
    no_network: "ネットワークなし",
    toast_cap_not_saved: "コピー済み (Ctrl+V)、保存は失敗しました",
    toast_cap_failed: "保存できませんでした",
    st_connected: "iPhone が接続しました ({}) — 認証中...",
    st_verified: "iPhone を確認しました。FairPlay を待っています...",
    st_receiving: "映像を受信中...",
    title_auth: "認証中...",
    title_ready: "AirPlay 待機中",
    title_fairplay: "FairPlay が必要です",
    err_fairplay: "fairplay.dll のエラー: {}",
    err_decoder: "映像デコーダーを開始できません: {}",
    err_discovery: "この PC をネットワークに公開できません (UDP 5353): {}",
    err_port: "AirPlay の TCP ポート {} を開けません ({})。他の受信アプリが起動していませんか？",
    guide_body: "1. iPhone を同じ Wi-Fi に接続します。\n\
                 2. コントロールセンター → 画面ミラーリング。\n\
                 3. \"Umbral iPhone\" を選択します。\n\n\
                 ホイール: 音量 · V: ミュート · S: スクショ\n\
                 Q/E: 回転 · H: 反転 · N: シャープ\n\
                 G / Ctrl+Alt+G: ゴースト · T: 最前面",
    menu_pin: "常に最前面 (T)",
    menu_ghost: "ゴーストモード — クリック透過 (G / Ctrl+Alt+G)",
    menu_capture: "スクリーンショット (S)",
    menu_mute: "ミュート (V)",
    menu_fullscreen: "全画面 (F11)",
    menu_minimize: "最小化 (M)",
    menu_rotate_left: "左に90°回転 (Q)",
    menu_rotate_right: "右に90°回転 (E)",
    menu_mirror: "左右反転 (H)",
    menu_image_sub: "画質 (シャープ / 明るさ / コントラスト)",
    menu_sharpen: "HD シャープフィルター (N)",
    menu_bright_down: "明るさ -10%",
    menu_bright_up: "明るさ +10%",
    menu_contrast_up: "コントラスト切替 (標準 / +15% / +30%)",
    menu_image_reset: "画質をリセット",
    menu_opacity_sub: "不透明度",
    menu_sync_sub: "音声同期",
    menu_sync_plus: "音声遅延 +25 ms (+)",
    menu_sync_minus: "音声遅延 -25 ms (-)",
    menu_sync_reset: "デフォルト (85 ms)",
    menu_lang_sub: "言語 / Language",
    menu_close: "閉じる (Esc)",
    toast_pinned: "最前面に固定",
    toast_unpinned: "通常ウィンドウ",
    toast_ghost_on: "ゴースト ON (Ctrl+Alt+G 解除)",
    toast_ghost_off: "ゴースト OFF",
    toast_muted: "ミュート中",
    toast_vol: "音量",
    toast_cap_copied: "コピーしました (Ctrl+V)",
    toast_cap_saved: "保存しました",
    toast_no_video: "映像がありません",
    toast_sharpen_on: "HDシャープ: ON",
    toast_sharpen_off: "HDシャープ: OFF",
    toast_mirror_on: "左右反転: ON",
    toast_mirror_off: "左右反転: OFF",
    toast_image_reset: "画質をリセットしました",
    toast_sync: "音声同期",
    toast_opacity: "不透明度",
    toast_bright: "明るさ",
    toast_contrast: "コントラスト",
    toast_rot: "回転",
    btn_pin: "PIN",
    btn_cap: "CAP",
    btn_vol: "VOL",
    btn_mute: "MUTE",
};

static ZH: Strings = Strings {
    waiting_status: "AirPlay 就绪 — 等待 iPhone 连接...",
    no_fairplay: "缺少 fairplay.dll，iPhone 无法连接。请将其放在 .exe 旁边并重新启动。",
    no_ffmpeg: "AirPlay 已就绪，但没有声音：缺少 ffmpeg。",
    toast_no_ffmpeg: "没有声音：缺少 ffmpeg",
    toast_no_audio: "没有声音",
    no_network: "无网络",
    toast_cap_not_saved: "已复制 (Ctrl+V)，但保存失败",
    toast_cap_failed: "截图保存失败",
    st_connected: "iPhone 已连接 ({}) — 正在验证...",
    st_verified: "iPhone 已验证，正在等待 FairPlay...",
    st_receiving: "正在接收视频...",
    title_auth: "正在验证...",
    title_ready: "AirPlay 就绪",
    title_fairplay: "需要 FairPlay",
    err_fairplay: "fairplay.dll 出错：{}",
    err_decoder: "无法启动视频解码器：{}",
    err_discovery: "无法在网络上公布此电脑 (UDP 5353)：{}",
    err_port: "无法打开 AirPlay 的 TCP 端口 {} ({})。是否有其他接收端正在运行？",
    guide_body: "1. 将 iPhone 连接到同一 Wi-Fi。\n\
                 2. 打开控制中心 → 屏幕镜像。\n\
                 3. 选择 \"Umbral iPhone\"。\n\n\
                 滚轮: 音量 · V: 静音 · S: 截图\n\
                 Q/E: 旋转 · H: 镜像 · N: 锐化\n\
                 G / Ctrl+Alt+G: 穿透模式 · T: 置顶",
    menu_pin: "窗口置顶 (T)",
    menu_ghost: "穿透模式 — 鼠标穿透 (G / Ctrl+Alt+G)",
    menu_capture: "截图并复制 (S)",
    menu_mute: "静音 (V)",
    menu_fullscreen: "全屏 (F11)",
    menu_minimize: "最小化 (M)",
    menu_rotate_left: "逆时针旋转 90° (Q)",
    menu_rotate_right: "顺时针旋转 90° (E)",
    menu_mirror: "水平镜像 (H)",
    menu_image_sub: "画面增强 (锐化 / 亮度 / 对比度)",
    menu_sharpen: "HD 锐化滤镜 (N)",
    menu_bright_down: "亮度 -10%",
    menu_bright_up: "亮度 +10%",
    menu_contrast_up: "对比度 (默认 / +15% / +30%)",
    menu_image_reset: "恢复默认画面",
    menu_opacity_sub: "不透明度",
    menu_sync_sub: "音画同步",
    menu_sync_plus: "音频延迟 +25 ms (+)",
    menu_sync_minus: "音频提前 -25 ms (-)",
    menu_sync_reset: "默认 (85 ms)",
    menu_lang_sub: "语言 / Language",
    menu_close: "关闭 (Esc)",
    toast_pinned: "已置顶",
    toast_unpinned: "普通窗口",
    toast_ghost_on: "穿透开启 (Ctrl+Alt+G 退出)",
    toast_ghost_off: "穿透已关闭",
    toast_muted: "已静音",
    toast_vol: "音量",
    toast_cap_copied: "截图已复制 (Ctrl+V)",
    toast_cap_saved: "截图已保存",
    toast_no_video: "暂无画面",
    toast_sharpen_on: "HD 锐化: 开",
    toast_sharpen_off: "HD 锐化: 关",
    toast_mirror_on: "镜像: 开",
    toast_mirror_off: "镜像: 关",
    toast_image_reset: "已恢复默认画面",
    toast_sync: "音画同步",
    toast_opacity: "不透明度",
    toast_bright: "亮度",
    toast_contrast: "对比度",
    toast_rot: "旋转",
    btn_pin: "置顶",
    btn_cap: "截图",
    btn_vol: "音量",
    btn_mute: "静音",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_placeholders_in_order() {
        assert_eq!(fill("TCP {}: {}", &["7000", "ocupado"]), "TCP 7000: ocupado");
        // Un valor que contenga "{}" no debe volver a interpretarse
        assert_eq!(fill("a {} b {}", &["{}", "x"]), "a {} b x");
        assert_eq!(fill("sin huecos", &["x"]), "sin huecos");
        assert_eq!(fill("falta {}", &[]), "falta ");
    }

    #[test]
    fn every_language_uses_the_same_placeholders() {
        let count = |t: &str| t.matches("{}").count();
        for code in ["es", "en", "pt", "fr", "de", "it", "ja", "zh"] {
            let s = tr(Lang::from_code(code).unwrap());
            for (text, holes) in [
                (s.st_connected, 1),
                (s.err_fairplay, 1),
                (s.err_decoder, 1),
                (s.err_discovery, 1),
                (s.err_port, 2),
                (s.st_verified, 0),
                (s.st_receiving, 0),
                (s.title_auth, 0),
                (s.title_ready, 0),
                (s.title_fairplay, 0),
                (s.toast_cap_not_saved, 0),
                (s.toast_cap_failed, 0),
            ] {
                assert!(!text.is_empty(), "{}", code);
                assert_eq!(count(text), holes, "{}: {}", code, text);
            }
        }
    }
}
