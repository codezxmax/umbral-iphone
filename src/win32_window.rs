//! Ventana nativa sin bordes (frameless) de Windows 11 estilo iPhone flotante:
//! - Sin barra de título (`WM_NCCALCSIZE`), con esquinas redondeadas nativas DWM
//! - Doble buffer GDI (`CreateCompatibleDC` + `BitBlt`) para CERO parpadeo
//! - Escalado bilineal HD + Rotación 90° (`Q`/`E`) + Espejo (`H`) + Nitidez/Brillo/Contraste (`N`)
//! - Modo Fantasma / Atravesar clics (`G` + hotkey global `Ctrl+Alt+G`)
//! - Mini barra flotante auto-ocultable, captura al portapapeles (`S`), rueda = volumen, opacidad
//! - Multi-idioma automático (8 idiomas) + persistencia automática en `umbral.ini`

use crate::config::AppConfig;
use crate::h264_mf::DecodedFrame;
use crate::i18n::{tr, Lang};
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const CS_DBLCLKS: u32 = 0x0008;

const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_POPUP: u32 = 0x8000_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const LWA_ALPHA: u32 = 0x0000_0002;

const SW_SHOW: i32 = 5;
const SW_MINIMIZE: i32 = 6;

const WM_DESTROY: u32 = 0x0002;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
const WM_NCRBUTTONUP: u32 = 0x00A5;
const WM_KEYDOWN: u32 = 0x0100;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_SIZING: u32 = 0x0214;
const WM_HOTKEY: u32 = 0x0312;

const WM_APP_UPDATE_FRAME: u32 = 0x8000 + 1;
const WM_APP_UPDATE_TITLE: u32 = 0x8000 + 2;
const WM_APP_FIT_ASPECT: u32 = 0x8000 + 3;
const WM_APP_API_CMD: u32 = 0x8000 + 4;

const TIMER_UI_POLL: usize = 1;
const HOTKEY_GHOST: i32 = 1;
const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;

const HTCLIENT: isize = 1;
const HTCAPTION: isize = 2;
const HTLEFT: isize = 10;
const HTRIGHT: isize = 11;
const HTTOP: isize = 12;
const HTTOPLEFT: isize = 13;
const HTTOPRIGHT: isize = 14;
const HTBOTTOM: isize = 15;
const HTBOTTOMLEFT: isize = 16;
const HTBOTTOMRIGHT: isize = 17;

const WMSZ_LEFT: usize = 1;
const WMSZ_RIGHT: usize = 2;
const WMSZ_TOP: usize = 3;
const WMSZ_TOPLEFT: usize = 4;
const WMSZ_TOPRIGHT: usize = 5;
const WMSZ_BOTTOM: usize = 6;
const WMSZ_BOTTOMLEFT: usize = 7;
const WMSZ_BOTTOMRIGHT: usize = 8;

const VK_ESCAPE: usize = 0x1B;
const VK_E: usize = 0x45;
const VK_F: usize = 0x46;
const VK_G: usize = 0x47;
const VK_H: usize = 0x48;
const VK_M: usize = 0x4D;
const VK_N: usize = 0x4E;
const VK_Q: usize = 0x51;
const VK_S: usize = 0x53;
const VK_T: usize = 0x54;
const VK_V: usize = 0x56;
const VK_F11: usize = 0x7A;
const VK_OEM_PLUS: usize = 0xBB;
const VK_OEM_MINUS: usize = 0xBD;
const VK_ADD: usize = 0x6B;
const VK_SUBTRACT: usize = 0x6D;

const IDC_ARROW: usize = 32512;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_NOOWNERZORDER: u32 = 0x0200;
const HWND_TOPMOST: isize = -1;
const HWND_NOTOPMOST: isize = -2;

const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;
const TRANSPARENT: i32 = 1;
const PS_SOLID: i32 = 0;

const DT_CENTER: u32 = 0x0001;
const DT_VCENTER: u32 = 0x0004;
const DT_WORDBREAK: u32 = 0x0010;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0800;

const FW_NORMAL: i32 = 400;
const FW_MEDIUM: i32 = 500;
const FW_SEMIBOLD: i32 = 600;
const DEFAULT_CHARSET: u32 = 1;
const OUT_DEFAULT_PRECIS: u32 = 0;
const CLIP_DEFAULT_PRECIS: u32 = 0;
const CLEARTYPE_QUALITY: u32 = 5;
const DEFAULT_PITCH: u32 = 0;

// Clipboard
const CF_DIB: u32 = 8;
const GMEM_MOVEABLE: u32 = 0x0002;

// Context menu
const MF_STRING: u32 = 0x0000_0000;
const MF_CHECKED: u32 = 0x0000_0008;
const MF_POPUP: u32 = 0x0000_0010;
const MF_SEPARATOR: u32 = 0x0000_0800;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;

const CMD_PIN: u32 = 1001;
const CMD_FULLSCREEN: u32 = 1002;
const CMD_MINIMIZE: u32 = 1003;
const CMD_CLOSE: u32 = 1004;
const CMD_SYNC_PLUS: u32 = 1005;
const CMD_SYNC_MINUS: u32 = 1006;
const CMD_SYNC_RESET: u32 = 1007;
const CMD_CAPTURE: u32 = 1008;
const CMD_MUTE: u32 = 1009;
const CMD_OPACITY_100: u32 = 1010;
const CMD_OPACITY_85: u32 = 1011;
const CMD_OPACITY_70: u32 = 1012;
const CMD_OPACITY_50: u32 = 1013;
const CMD_GHOST: u32 = 1014;
const CMD_ROT_LEFT: u32 = 1015;
const CMD_ROT_RIGHT: u32 = 1016;
const CMD_MIRROR: u32 = 1017;
const CMD_SHARPEN: u32 = 1018;
const CMD_BRIGHT_DOWN: u32 = 1019;
const CMD_BRIGHT_UP: u32 = 1020;
const CMD_CONTRAST_CYCLE: u32 = 1021;
const CMD_IMAGE_RESET: u32 = 1022;
const CMD_LANG_BASE: u32 = 1100; // 1100..=1107

// Windows 11 DWM attributes
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_ROUND: u32 = 2;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: isize,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[repr(C)]
struct MinMaxInfo {
    pt_reserved: Point,
    pt_max_size: Point,
    pt_max_position: Point,
    pt_min_track_size: Point,
    pt_max_track_size: Point,
}

#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct PaintStruct {
    hdc: isize,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    bmi_header: BitmapInfoHeader,
    bmi_colors: [u32; 1],
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    dw_flags: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> isize;
    fn GlobalLock(h_mem: isize) -> *mut u8;
    fn GlobalUnlock(h_mem: isize) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: isize,
        h_menu: isize,
        h_instance: isize,
        lp_param: *mut c_void,
    ) -> isize;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn UpdateWindow(hwnd: isize) -> i32;
    fn GetMessageW(lp_msg: *mut Msg, hwnd: isize, w_msg_filter_min: u32, w_msg_filter_max: u32) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    fn PostQuitMessage(n_exit_code: i32);
    fn DefWindowProcW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn LoadCursorW(h_instance: isize, lp_cursor_name: *const u16) -> isize;
    fn LoadIconW(h_instance: isize, lp_icon_name: *const u16) -> isize;
    fn BeginPaint(hwnd: isize, lp_paint: *mut PaintStruct) -> isize;
    fn EndPaint(hwnd: isize, lp_paint: *const PaintStruct) -> i32;
    fn GetClientRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
    fn GetCursorPos(lp_point: *mut Point) -> i32;
    fn ScreenToClient(hwnd: isize, lp_point: *mut Point) -> i32;
    fn InvalidateRect(hwnd: isize, lp_rect: *const Rect, b_erase: i32) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> i32;
    fn SetWindowTextW(hwnd: isize, lp_string: *const u16) -> i32;
    fn FillRect(hdc: isize, lprc: *const Rect, hbr: isize) -> i32;
    fn DrawTextW(hdc: isize, lpch_text: *const u16, cch_text: i32, lprc: *mut Rect, format: u32) -> i32;
    fn GetWindowLongW(hwnd: isize, n_index: i32) -> i32;
    fn SetWindowLongW(hwnd: isize, n_index: i32, dw_new_long: i32) -> i32;
    fn MonitorFromWindow(hwnd: isize, dw_flags: u32) -> isize;
    fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfo) -> i32;
    fn SetWindowPos(
        hwnd: isize,
        hwnd_insert_after: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        u_flags: u32,
    ) -> i32;
    fn SetLayeredWindowAttributes(hwnd: isize, cr_key: u32, b_alpha: u8, dw_flags: u32) -> i32;
    fn SetTimer(hwnd: isize, id_event: usize, u_elapse: u32, lp_timer_func: *const c_void) -> usize;
    fn KillTimer(hwnd: isize, id_event: usize) -> i32;
    fn RegisterHotKey(hwnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(h_menu: isize, u_flags: u32, u_id_new_item: usize, lp_new_item: *const u16) -> i32;
    fn TrackPopupMenu(
        h_menu: isize,
        u_flags: u32,
        x: i32,
        y: i32,
        n_reserved: i32,
        hwnd: isize,
        prc_rect: *const Rect,
    ) -> u32;
    fn DestroyMenu(h_menu: isize) -> i32;
    fn OpenClipboard(hwnd: isize) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(u_format: u32, h_mem: isize) -> isize;
    fn CloseClipboard() -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn CreatePen(i_style: i32, c_width: i32, color: u32) -> isize;
    fn DeleteObject(ho: isize) -> i32;
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn CreateCompatibleBitmap(hdc: isize, cx: i32, cy: i32) -> isize;
    fn BitBlt(
        hdc: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdc_src: isize,
        x1: i32,
        y1: i32,
        rop: u32,
    ) -> i32;
    fn RoundRect(
        hdc: isize,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn SetDIBitsToDevice(
        hdc: isize,
        x_dest: i32,
        y_dest: i32,
        w: u32,
        h: u32,
        x_src: i32,
        y_src: i32,
        start_scan: u32,
        c_lines: u32,
        lpv_bits: *const c_void,
        lpbmi: *const BitmapInfo,
        color_use: u32,
    ) -> i32;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
    fn CreateFontW(
        c_height: i32,
        c_width: i32,
        c_escapement: i32,
        c_orientation: i32,
        c_weight: i32,
        b_italic: u32,
        b_underline: u32,
        b_strike_out: u32,
        i_char_set: u32,
        i_out_precision: u32,
        i_clip_precision: u32,
        i_quality: u32,
        i_pitch_and_family: u32,
        psz_face_name: *const u16,
    ) -> isize;
    fn SelectObject(hdc: isize, h: isize) -> isize;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Default)]
struct FullscreenState {
    active: bool,
    saved_style: i32,
    saved_rect: Rect,
}

struct ToastState {
    text: String,
    expires_at: Instant,
}

#[derive(Clone, Copy)]
struct OverlayButtons {
    bar: Rect,
    btn_pin: Rect,
    btn_cap: Rect,
    btn_mute: Rect,
    btn_close: Rect,
}

fn compute_overlay_buttons(cw: i32) -> OverlayButtons {
    let bar_h = 30;
    let bar_w = (cw - 24).clamp(132, 224);
    let x0 = (cw - bar_w) / 2;
    let y0 = 10;
    let bar = Rect {
        left: x0,
        top: y0,
        right: x0 + bar_w,
        bottom: y0 + bar_h,
    };
    let bw = bar_w / 4;
    OverlayButtons {
        bar,
        btn_pin: Rect {
            left: x0 + 3,
            top: y0 + 3,
            right: x0 + bw - 2,
            bottom: y0 + bar_h - 3,
        },
        btn_cap: Rect {
            left: x0 + bw + 2,
            top: y0 + 3,
            right: x0 + bw * 2 - 2,
            bottom: y0 + bar_h - 3,
        },
        btn_mute: Rect {
            left: x0 + bw * 2 + 2,
            top: y0 + 3,
            right: x0 + bw * 3 - 2,
            bottom: y0 + bar_h - 3,
        },
        btn_close: Rect {
            left: x0 + bw * 3 + 2,
            top: y0 + 3,
            right: x0 + bar_w - 3,
            bottom: y0 + bar_h - 3,
        },
    }
}

pub enum ApiCommand {
    Pin(Option<bool>),
    Ghost(Option<bool>),
    Fullscreen,
    Opacity(u8),
    RotateDelta(i32),
    SetRotation(u8),
    Mirror(Option<bool>),
    Sharpen(Option<bool>),
    SetBrightness(i32),
    SetContrast(i32),
    Screenshot,
    Close,
}

pub struct UiSnapshot {
    pub connected: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub volume_pct: u32,
    pub muted: bool,
    pub always_on_top: bool,
    pub ghost_mode: bool,
    pub opacity: u8,
    pub rotation: u8,
    pub mirror_h: bool,
    pub sharpen: bool,
    pub brightness: i32,
    pub contrast: i32,
    pub audio_delay_ms: u32,
    pub lang_code: &'static str,
}

pub struct SharedUiState {
    pub display_banner: String,
    pub status_text: Mutex<String>,
    pub window_title: Mutex<String>,
    pub latest_frame: Mutex<Option<Arc<DecodedFrame>>>,
    pub hwnd: AtomicIsize,
    pub running: Arc<AtomicBool>,
    fullscreen: Mutex<FullscreenState>,
    always_on_top: AtomicBool,
    ghost_mode: AtomicBool,
    opacity: AtomicU8,
    sharpen: AtomicBool,
    brightness: AtomicI32,
    contrast: AtomicI32,
    rotation: AtomicU8,
    mirror_h: AtomicBool,
    lang: AtomicU8,
    current_fps: AtomicU32,
    scaled_scratch: Mutex<Vec<u8>>,
    sharpen_scratch: Mutex<Vec<u8>>,
    aspect_bits: AtomicU32,
    last_video_dims: Mutex<(u32, u32)>,
    pub audio_delay_ms: Arc<AtomicU32>,
    pub local_volume_pct: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
    overlay_visible: AtomicBool,
    toast: Mutex<Option<ToastState>>,
    api_queue: Mutex<Vec<ApiCommand>>,
    initial_cfg: AppConfig,
}

impl SharedUiState {
    pub fn new(
        display_banner: String,
        running: Arc<AtomicBool>,
        audio_delay_ms: Arc<AtomicU32>,
        local_volume_pct: Arc<AtomicU32>,
        muted: Arc<AtomicBool>,
        cfg: AppConfig,
    ) -> Arc<Self> {
        let default_aspect: f32 = (cfg.width as f32 / cfg.height.max(1) as f32).clamp(0.3, 2.5);
        let init_status = tr(cfg.lang).waiting_status.to_string();
        Arc::new(Self {
            display_banner,
            status_text: Mutex::new(init_status),
            window_title: Mutex::new("Umbral iPhone".to_string()),
            latest_frame: Mutex::new(None),
            hwnd: AtomicIsize::new(0),
            running,
            fullscreen: Mutex::new(FullscreenState::default()),
            always_on_top: AtomicBool::new(cfg.always_on_top),
            ghost_mode: AtomicBool::new(false),
            opacity: AtomicU8::new(cfg.opacity),
            sharpen: AtomicBool::new(cfg.sharpen),
            brightness: AtomicI32::new(cfg.brightness),
            contrast: AtomicI32::new(cfg.contrast),
            rotation: AtomicU8::new(cfg.rotation),
            mirror_h: AtomicBool::new(cfg.mirror_h),
            lang: AtomicU8::new(cfg.lang.to_u8()),
            current_fps: AtomicU32::new(0),
            scaled_scratch: Mutex::new(Vec::new()),
            sharpen_scratch: Mutex::new(Vec::new()),
            aspect_bits: AtomicU32::new(default_aspect.to_bits()),
            last_video_dims: Mutex::new((0, 0)),
            audio_delay_ms,
            local_volume_pct,
            muted,
            overlay_visible: AtomicBool::new(false),
            toast: Mutex::new(None),
            api_queue: Mutex::new(Vec::new()),
            initial_cfg: cfg,
        })
    }

    pub fn set_fps(&self, fps: u32) {
        self.current_fps.store(fps, Ordering::Relaxed);
    }

    pub fn set_volume_pct(&self, pct: u32) {
        let clamped = pct.min(100);
        self.local_volume_pct.store(clamped, Ordering::Relaxed);
        if clamped > 0 {
            self.muted.store(false, Ordering::Relaxed);
        }
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
    }

    pub fn send_api_command(&self, cmd: ApiCommand) {
        if let Ok(mut q) = self.api_queue.lock() {
            q.push(cmd);
        }
        let hwnd = self.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_API_CMD, 0, 0);
            }
        }
    }

    pub fn snapshot(&self) -> UiSnapshot {
        let (w, h) = self.last_video_dims.lock().map(|d| *d).unwrap_or((0, 0));
        UiSnapshot {
            connected: w > 0 && h > 0,
            width: w,
            height: h,
            fps: self.current_fps.load(Ordering::Relaxed),
            volume_pct: self.local_volume_pct.load(Ordering::Relaxed),
            muted: self.muted.load(Ordering::Relaxed),
            always_on_top: self.always_on_top.load(Ordering::Relaxed),
            ghost_mode: self.ghost_mode.load(Ordering::Relaxed),
            opacity: self.opacity.load(Ordering::Relaxed),
            rotation: self.rotation.load(Ordering::Relaxed),
            mirror_h: self.mirror_h.load(Ordering::Relaxed),
            sharpen: self.sharpen.load(Ordering::Relaxed),
            brightness: self.brightness.load(Ordering::Relaxed),
            contrast: self.contrast.load(Ordering::Relaxed),
            audio_delay_ms: self.audio_delay_ms.load(Ordering::Relaxed),
            lang_code: self.lang().code(),
        }
    }

    /// Devuelve el fotograma actual del iPhone como archivo BMP 32-bit listo para HTTP `/api/frame.bmp`.
    pub fn current_frame_bmp(&self) -> Option<Vec<u8>> {
        let frame = self.latest_frame.lock().ok().and_then(|g| g.clone())?;
        let w = frame.width as usize;
        let h = frame.height as usize;
        if w == 0 || h == 0 || frame.bgra.len() < w * h * 4 {
            return None;
        }
        let img_bytes = w * h * 4;
        let hdr_size = std::mem::size_of::<BitmapInfoHeader>();
        let dib_hdr = BitmapInfoHeader {
            bi_size: hdr_size as u32,
            bi_width: w as i32,
            bi_height: h as i32,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: img_bytes as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        };
        let file_size = (14 + hdr_size + img_bytes) as u32;
        let pixel_offset = (14 + hdr_size) as u32;
        let mut bmp = Vec::with_capacity(file_size as usize);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&file_size.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&pixel_offset.to_le_bytes());
        unsafe {
            let hdr_slice = std::slice::from_raw_parts(
                (&dib_hdr as *const BitmapInfoHeader) as *const u8,
                hdr_size,
            );
            bmp.extend_from_slice(hdr_slice);
        }
        for y in (0..h).rev() {
            bmp.extend_from_slice(&frame.bgra[y * w * 4..(y + 1) * w * 4]);
        }
        Some(bmp)
    }

    pub fn lang(&self) -> Lang {
        Lang::from_u8(self.lang.load(Ordering::Relaxed))
    }

    pub fn set_status(&self, status: impl Into<String>) {
        if let Ok(mut st) = self.status_text.lock() {
            *st = status.into();
        }
        self.notify_redraw();
    }

    pub fn set_title(&self, title: impl Into<String>) {
        if let Ok(mut t) = self.window_title.lock() {
            *t = title.into();
        }
        let hwnd = self.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_UPDATE_TITLE, 0, 0);
            }
        }
    }

    pub fn show_toast(&self, text: impl Into<String>) {
        if let Ok(mut t) = self.toast.lock() {
            *t = Some(ToastState {
                text: text.into(),
                expires_at: Instant::now() + Duration::from_millis(1600),
            });
        }
        self.notify_redraw();
    }

    fn effective_aspect_for(&self, w: u32, h: u32) -> f32 {
        let rot = self.rotation.load(Ordering::Relaxed) % 4;
        if rot == 1 || rot == 3 {
            h as f32 / w.max(1) as f32
        } else {
            w as f32 / h.max(1) as f32
        }
    }

    pub fn push_frame(&self, frame: DecodedFrame) {
        let w = frame.width;
        let h = frame.height;
        if w > 0 && h > 0 {
            let aspect = self.effective_aspect_for(w, h);
            self.aspect_bits.store(aspect.to_bits(), Ordering::Relaxed);

            let dims_changed = if let Ok(mut dims) = self.last_video_dims.lock() {
                if *dims != (w, h) {
                    *dims = (w, h);
                    true
                } else {
                    false
                }
            } else {
                false
            };

            if let Ok(mut slot) = self.latest_frame.lock() {
                *slot = Some(Arc::new(frame));
            }
            if dims_changed {
                let hwnd = self.hwnd.load(Ordering::Relaxed);
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd, WM_APP_FIT_ASPECT, 0, 0);
                    }
                }
            }
            self.notify_redraw();
        }
    }

    pub fn clear_frame(&self) {
        if let Ok(mut slot) = self.latest_frame.lock() {
            *slot = None;
        }
        if let Ok(mut dims) = self.last_video_dims.lock() {
            *dims = (0, 0);
        }
        self.notify_redraw();
    }

    pub fn adjust_audio_delay(&self, delta_ms: i32) {
        let cur = self.audio_delay_ms.load(Ordering::Relaxed) as i32;
        let next = (cur + delta_ms).clamp(0, 500) as u32;
        self.audio_delay_ms.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        self.show_toast(format!("{}: {} ms", s.toast_sync, next));
    }

    pub fn adjust_volume(&self, delta_pct: i32) {
        let cur = self.local_volume_pct.load(Ordering::Relaxed) as i32;
        let next = (cur + delta_pct).clamp(0, 100) as u32;
        self.local_volume_pct.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        if next > 0 {
            self.muted.store(false, Ordering::Relaxed);
            self.show_toast(format!("{}: {}%", s.toast_vol, next));
        } else {
            self.muted.store(true, Ordering::Relaxed);
            self.show_toast(s.toast_muted);
        }
    }

    pub fn toggle_mute(&self) {
        let next = !self.muted.load(Ordering::Relaxed);
        self.muted.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        if next {
            self.show_toast(s.toast_muted);
        } else {
            let v = self.local_volume_pct.load(Ordering::Relaxed);
            self.show_toast(format!("{}: {}%", s.toast_vol, v));
        }
    }

    pub fn rotate_step(&self, hwnd: isize, delta: i32) {
        let cur = self.rotation.load(Ordering::Relaxed) as i32;
        let next = ((cur + delta).rem_euclid(4)) as u8;
        self.rotation.store(next, Ordering::Relaxed);

        if let Ok(dims) = self.last_video_dims.lock() {
            if dims.0 > 0 && dims.1 > 0 {
                let aspect = self.effective_aspect_for(dims.0, dims.1);
                self.aspect_bits.store(aspect.to_bits(), Ordering::Relaxed);
            }
        }
        unsafe {
            fit_window_to_aspect(hwnd, self);
        }
        let s = tr(self.lang());
        self.show_toast(format!("{}: {}°", s.toast_rot, (next as u32) * 90));
        self.save_config(hwnd);
    }

    pub fn toggle_mirror(&self, hwnd: isize) {
        let next = !self.mirror_h.load(Ordering::Relaxed);
        self.mirror_h.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        self.show_toast(if next {
            s.toast_mirror_on
        } else {
            s.toast_mirror_off
        });
        self.save_config(hwnd);
    }

    pub fn toggle_sharpen(&self, hwnd: isize) {
        let next = !self.sharpen.load(Ordering::Relaxed);
        self.sharpen.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        self.show_toast(if next {
            s.toast_sharpen_on
        } else {
            s.toast_sharpen_off
        });
        self.save_config(hwnd);
    }

    pub fn adjust_brightness(&self, hwnd: isize, delta: i32) {
        let cur = self.brightness.load(Ordering::Relaxed);
        let next = (cur + delta).clamp(-30, 40);
        self.brightness.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        self.show_toast(format!("{}: {:+}%", s.toast_bright, next));
        self.save_config(hwnd);
    }

    pub fn cycle_contrast(&self, hwnd: isize) {
        let cur = self.contrast.load(Ordering::Relaxed);
        let next = match cur {
            0 => 15,
            15 => 30,
            _ => 0,
        };
        self.contrast.store(next, Ordering::Relaxed);
        let s = tr(self.lang());
        self.show_toast(format!("{}: +{}%", s.toast_contrast, next));
        self.save_config(hwnd);
    }

    pub fn reset_image(&self, hwnd: isize) {
        self.sharpen.store(false, Ordering::Relaxed);
        self.brightness.store(0, Ordering::Relaxed);
        self.contrast.store(0, Ordering::Relaxed);
        let s = tr(self.lang());
        self.show_toast(s.toast_image_reset);
        self.save_config(hwnd);
    }

    pub fn set_lang(&self, hwnd: isize, lang: Lang) {
        self.lang.store(lang.to_u8(), Ordering::Relaxed);
        if self.latest_frame.lock().ok().and_then(|g| g.clone()).is_none() {
            self.set_status(tr(lang).waiting_status);
        }
        self.show_toast(lang.display_name());
        self.save_config(hwnd);
    }

    pub fn save_config(&self, hwnd: isize) {
        let mut r = Rect::default();
        let (x, y, w, h) = unsafe {
            let is_fs = self.fullscreen.lock().map(|f| f.active).unwrap_or(false);
            if is_fs {
                let fs = self.fullscreen.lock().unwrap();
                (
                    fs.saved_rect.left,
                    fs.saved_rect.top,
                    (fs.saved_rect.right - fs.saved_rect.left).max(140),
                    (fs.saved_rect.bottom - fs.saved_rect.top).max(240),
                )
            } else if hwnd != 0 && GetWindowRect(hwnd, &mut r) != 0 {
                (
                    r.left,
                    r.top,
                    (r.right - r.left).max(140),
                    (r.bottom - r.top).max(240),
                )
            } else {
                (
                    self.initial_cfg.x,
                    self.initial_cfg.y,
                    self.initial_cfg.width,
                    self.initial_cfg.height,
                )
            }
        };

        let cfg = AppConfig {
            x,
            y,
            width: w,
            height: h,
            audio_delay_ms: self.audio_delay_ms.load(Ordering::Relaxed),
            always_on_top: self.always_on_top.load(Ordering::Relaxed),
            opacity: self.opacity.load(Ordering::Relaxed),
            volume_pct: self.local_volume_pct.load(Ordering::Relaxed),
            muted: self.muted.load(Ordering::Relaxed),
            sharpen: self.sharpen.load(Ordering::Relaxed),
            brightness: self.brightness.load(Ordering::Relaxed),
            contrast: self.contrast.load(Ordering::Relaxed),
            rotation: self.rotation.load(Ordering::Relaxed),
            mirror_h: self.mirror_h.load(Ordering::Relaxed),
            lang: self.lang(),
        };
        cfg.save();
    }

    fn current_aspect(&self) -> f64 {
        let a = f32::from_bits(self.aspect_bits.load(Ordering::Relaxed)) as f64;
        if a > 0.2 && a < 5.0 {
            a
        } else {
            9.0 / 19.5
        }
    }

    fn notify_redraw(&self) {
        let hwnd = self.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_UPDATE_FRAME, 0, 0);
            }
        }
    }
}

static GLOBAL_STATE: Mutex<Option<Arc<SharedUiState>>> = Mutex::new(None);

fn get_state() -> Option<Arc<SharedUiState>> {
    GLOBAL_STATE.lock().ok().and_then(|g| g.clone())
}

unsafe fn toggle_ghost_mode(hwnd: isize, state: &SharedUiState) {
    let next = !state.ghost_mode.load(Ordering::Relaxed);
    state.ghost_mode.store(next, Ordering::Relaxed);

    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let new_ex = if next {
        ex | WS_EX_LAYERED | WS_EX_TRANSPARENT
    } else {
        (ex | WS_EX_LAYERED) & !WS_EX_TRANSPARENT
    };
    SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);

    let s = tr(state.lang());
    if next {
        // Activar siempre arriba automáticamente y bajar opacidad si está en 100%
        if !state.always_on_top.load(Ordering::Relaxed) {
            state.always_on_top.store(true, Ordering::Relaxed);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
        if state.opacity.load(Ordering::Relaxed) >= 245 {
            state.opacity.store(178, Ordering::Relaxed);
            SetLayeredWindowAttributes(hwnd, 0, 178, LWA_ALPHA);
        }
        state.overlay_visible.store(false, Ordering::Relaxed);
        state.show_toast(s.toast_ghost_on);
    } else {
        state.show_toast(s.toast_ghost_off);
    }
    SetWindowPos(
        hwnd,
        0,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
    );
}

unsafe fn capture_screenshot(hwnd: isize, state: &SharedUiState) {
    let s = tr(state.lang());
    let Some(frame) = state.latest_frame.lock().ok().and_then(|g| g.clone()) else {
        state.show_toast(s.toast_no_video);
        return;
    };

    let w = frame.width as usize;
    let h = frame.height as usize;
    if w == 0 || h == 0 || frame.bgra.len() < w * h * 4 {
        return;
    }

    let img_bytes = w * h * 4;
    let dib_hdr = BitmapInfoHeader {
        bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
        bi_width: w as i32,
        bi_height: h as i32,
        bi_planes: 1,
        bi_bit_count: 32,
        bi_compression: 0,
        bi_size_image: img_bytes as u32,
        bi_x_pels_per_meter: 0,
        bi_y_pels_per_meter: 0,
        bi_clr_used: 0,
        bi_clr_important: 0,
    };

    let hdr_size = std::mem::size_of::<BitmapInfoHeader>();
    let mut dib = Vec::with_capacity(hdr_size + img_bytes);
    let hdr_slice =
        std::slice::from_raw_parts((&dib_hdr as *const BitmapInfoHeader) as *const u8, hdr_size);
    dib.extend_from_slice(hdr_slice);
    for y in (0..h).rev() {
        let row = &frame.bgra[y * w * 4..(y + 1) * w * 4];
        dib.extend_from_slice(row);
    }

    let mut copied = false;
    if OpenClipboard(hwnd) != 0 {
        EmptyClipboard();
        let h_mem = GlobalAlloc(GMEM_MOVEABLE, dib.len());
        if h_mem != 0 {
            let ptr = GlobalLock(h_mem);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr, dib.len());
                GlobalUnlock(h_mem);
                if SetClipboardData(CF_DIB, h_mem) != 0 {
                    copied = true;
                }
            }
        }
        CloseClipboard();
    }

    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dir = PathBuf::from(profile).join("Pictures").join("Umbral iPhone");
        if fs::create_dir_all(&dir).is_ok() {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let file_path = dir.join(format!("captura_{}.bmp", ts));
            let file_size = (14 + dib.len()) as u32;
            let pixel_offset = (14 + hdr_size) as u32;
            let mut bmp = Vec::with_capacity(file_size as usize);
            bmp.extend_from_slice(b"BM");
            bmp.extend_from_slice(&file_size.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&pixel_offset.to_le_bytes());
            bmp.extend_from_slice(&dib);
            let _ = fs::write(file_path, bmp);
        }
    }

    state.show_toast(if copied {
        s.toast_cap_copied
    } else {
        s.toast_cap_saved
    });
}

unsafe fn set_opacity(hwnd: isize, state: &SharedUiState, alpha: u8) {
    state.opacity.store(alpha, Ordering::Relaxed);
    SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
    let pct = ((alpha as u32 * 100) + 127) / 255;
    let s = tr(state.lang());
    state.show_toast(format!("{}: {}%", s.toast_opacity, pct));
    state.save_config(hwnd);
}

pub fn run_window_loop(state: Arc<SharedUiState>) -> Result<(), String> {
    {
        let mut g = GLOBAL_STATE
            .lock()
            .map_err(|_| "Error bloqueando estado UI".to_string())?;
        *g = Some(state.clone());
    }

    unsafe {
        let h_instance = GetModuleHandleW(null());
        let class_name = to_wide("UmbralIphoneWindowClass");
        let title = to_wide("Umbral iPhone");
        let bg_brush = CreateSolidBrush(rgb(10, 12, 18));
        let h_icon = LoadIconW(h_instance, 1 as *const u16);

        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfn_wnd_proc: wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon,
            h_cursor: LoadCursorW(0, IDC_ARROW as *const u16),
            hbr_background: bg_brush,
            lpsz_menu_name: null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: h_icon,
        };

        if RegisterClassExW(&wc) == 0 {
            DeleteObject(bg_brush);
            return Err("RegisterClassExW falló".into());
        }

        let cfg = &state.initial_cfg;
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_VISIBLE,
            cfg.x,
            cfg.y,
            cfg.width,
            cfg.height,
            0,
            0,
            h_instance,
            null_mut(),
        );

        if hwnd == 0 {
            DeleteObject(bg_brush);
            return Err("CreateWindowExW falló".into());
        }

        SetLayeredWindowAttributes(hwnd, 0, cfg.opacity, LWA_ALPHA);
        if cfg.always_on_top {
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }

        let dark_mode: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode as *const u32) as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let corner_pref: u32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_pref as *const u32) as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let border_color: u32 = rgb(58, 66, 82);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_color as *const u32) as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );

        // Registrar atajo global Ctrl+Alt+G para salir/entrar de Modo Fantasma desde cualquier app
        let _ = RegisterHotKey(hwnd, HOTKEY_GHOST, MOD_CONTROL | MOD_ALT, VK_G as u32);
        SetTimer(hwnd, TIMER_UI_POLL, 120, null());

        state.hwnd.store(hwnd, Ordering::Relaxed);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg = std::mem::zeroed::<Msg>();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        state.hwnd.store(0, Ordering::Relaxed);
        state.running.store(false, Ordering::Relaxed);
        DeleteObject(bg_brush);
    }

    if let Ok(mut g) = GLOBAL_STATE.lock() {
        *g = None;
    }

    Ok(())
}

unsafe fn fit_window_to_aspect(hwnd: isize, state: &SharedUiState) {
    let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
    if is_fs {
        return;
    }
    let mut r = Rect::default();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return;
    }
    let aspect = state.current_aspect();
    let cur_h = (r.bottom - r.top).max(240);
    let mut new_w = ((cur_h as f64 * aspect).round() as i32).max(140);
    let mut new_h = cur_h;

    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        rc_monitor: Rect::default(),
        rc_work: Rect::default(),
        dw_flags: 0,
    };
    if GetMonitorInfoW(monitor, &mut mi) != 0 {
        let max_w = ((mi.rc_work.right - mi.rc_work.left) as f64 * 0.85) as i32;
        let max_h = ((mi.rc_work.bottom - mi.rc_work.top) as f64 * 0.92) as i32;
        if new_w > max_w {
            new_w = max_w;
            new_h = ((new_w as f64 / aspect).round() as i32).max(140);
        }
        if new_h > max_h {
            new_h = max_h;
            new_w = ((new_h as f64 * aspect).round() as i32).max(140);
        }
    }

    SetWindowPos(hwnd, 0, r.left, r.top, new_w, new_h, SWP_NOZORDER | SWP_NOOWNERZORDER);
}

unsafe fn toggle_always_on_top(hwnd: isize, state: &SharedUiState) {
    let next = !state.always_on_top.load(Ordering::Relaxed);
    state.always_on_top.store(next, Ordering::Relaxed);
    let insert_after = if next { HWND_TOPMOST } else { HWND_NOTOPMOST };
    SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    let s = tr(state.lang());
    state.show_toast(if next {
        s.toast_pinned
    } else {
        s.toast_unpinned
    });
    state.save_config(hwnd);
}

unsafe fn toggle_fullscreen(hwnd: isize, state: &SharedUiState) {
    let Ok(mut fs) = state.fullscreen.lock() else {
        return;
    };

    if !fs.active {
        fs.saved_style = GetWindowLongW(hwnd, GWL_STYLE);
        GetWindowRect(hwnd, &mut fs.saved_rect);

        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect::default(),
            rc_work: Rect::default(),
            dw_flags: 0,
        };
        if GetMonitorInfoW(monitor, &mut mi) != 0 {
            SetWindowLongW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as i32);
            SetWindowPos(
                hwnd,
                0,
                mi.rc_monitor.left,
                mi.rc_monitor.top,
                mi.rc_monitor.right - mi.rc_monitor.left,
                mi.rc_monitor.bottom - mi.rc_monitor.top,
                SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            );
            fs.active = true;
        }
    } else {
        SetWindowLongW(hwnd, GWL_STYLE, fs.saved_style);
        SetWindowPos(
            hwnd,
            0,
            fs.saved_rect.left,
            fs.saved_rect.top,
            fs.saved_rect.right - fs.saved_rect.left,
            fs.saved_rect.bottom - fs.saved_rect.top,
            SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
        );
        fs.active = false;
    }
}

unsafe fn show_context_menu(hwnd: isize, state: &SharedUiState) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }
    let s = tr(state.lang());
    let pinned = state.always_on_top.load(Ordering::Relaxed);
    let ghost = state.ghost_mode.load(Ordering::Relaxed);
    let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
    let muted = state.muted.load(Ordering::Relaxed);
    let vol = state.local_volume_pct.load(Ordering::Relaxed);
    let cur_delay = state.audio_delay_ms.load(Ordering::Relaxed);
    let alpha = state.opacity.load(Ordering::Relaxed);
    let sharp = state.sharpen.load(Ordering::Relaxed);
    let bright = state.brightness.load(Ordering::Relaxed);
    let contrast = state.contrast.load(Ordering::Relaxed);
    let mirror = state.mirror_h.load(Ordering::Relaxed);
    let cur_lang = state.lang();

    // Submenú Imagen
    let img_menu = CreatePopupMenu();
    let t_sharp = to_wide(s.menu_sharpen);
    let t_bdown = to_wide(&format!("{} ({:+}%)", s.menu_bright_down, bright));
    let t_bup = to_wide(&format!("{} ({:+}%)", s.menu_bright_up, bright));
    let t_cont = to_wide(&format!("{} (+{}%)", s.menu_contrast_up, contrast));
    let t_ires = to_wide(s.menu_image_reset);
    AppendMenuW(img_menu, MF_STRING | if sharp { MF_CHECKED } else { 0 }, CMD_SHARPEN as usize, t_sharp.as_ptr());
    AppendMenuW(img_menu, MF_STRING, CMD_BRIGHT_UP as usize, t_bup.as_ptr());
    AppendMenuW(img_menu, MF_STRING, CMD_BRIGHT_DOWN as usize, t_bdown.as_ptr());
    AppendMenuW(img_menu, MF_STRING, CMD_CONTRAST_CYCLE as usize, t_cont.as_ptr());
    AppendMenuW(img_menu, MF_SEPARATOR, 0, null());
    AppendMenuW(img_menu, MF_STRING, CMD_IMAGE_RESET as usize, t_ires.as_ptr());

    // Submenú Opacidad
    let op_menu = CreatePopupMenu();
    let op100 = to_wide("100%");
    let op85 = to_wide("85%");
    let op70 = to_wide("70%");
    let op50 = to_wide("50%");
    AppendMenuW(op_menu, MF_STRING | if alpha >= 250 { MF_CHECKED } else { 0 }, CMD_OPACITY_100 as usize, op100.as_ptr());
    AppendMenuW(op_menu, MF_STRING | if (205..250).contains(&alpha) { MF_CHECKED } else { 0 }, CMD_OPACITY_85 as usize, op85.as_ptr());
    AppendMenuW(op_menu, MF_STRING | if (160..205).contains(&alpha) { MF_CHECKED } else { 0 }, CMD_OPACITY_70 as usize, op70.as_ptr());
    AppendMenuW(op_menu, MF_STRING | if alpha < 160 { MF_CHECKED } else { 0 }, CMD_OPACITY_50 as usize, op50.as_ptr());

    // Submenú Sync Audio
    let sync_menu = CreatePopupMenu();
    let sp = to_wide(&format!("{} [{} ms]", s.menu_sync_plus, cur_delay));
    let sm = to_wide(s.menu_sync_minus);
    let sr = to_wide(s.menu_sync_reset);
    AppendMenuW(sync_menu, MF_STRING, CMD_SYNC_PLUS as usize, sp.as_ptr());
    AppendMenuW(sync_menu, MF_STRING, CMD_SYNC_MINUS as usize, sm.as_ptr());
    AppendMenuW(sync_menu, MF_STRING, CMD_SYNC_RESET as usize, sr.as_ptr());

    // Submenú Idioma
    let lang_menu = CreatePopupMenu();
    let all_langs = [
        Lang::Es,
        Lang::En,
        Lang::Pt,
        Lang::Fr,
        Lang::De,
        Lang::It,
        Lang::Ja,
        Lang::Zh,
    ];
    for l in all_langs {
        let lt = to_wide(l.display_name());
        AppendMenuW(
            lang_menu,
            MF_STRING | if l == cur_lang { MF_CHECKED } else { 0 },
            (CMD_LANG_BASE + l.to_u8() as u32) as usize,
            lt.as_ptr(),
        );
    }

    // Menú principal
    let pin_txt = to_wide(s.menu_pin);
    let ghost_txt = to_wide(s.menu_ghost);
    let cap_txt = to_wide(s.menu_capture);
    let mute_txt = to_wide(&format!("{} [{}%]", s.menu_mute, vol));
    let fs_txt = to_wide(s.menu_fullscreen);
    let min_txt = to_wide(s.menu_minimize);
    let rl_txt = to_wide(s.menu_rotate_left);
    let rr_txt = to_wide(s.menu_rotate_right);
    let mir_txt = to_wide(s.menu_mirror);
    let img_sub_txt = to_wide(s.menu_image_sub);
    let op_sub_txt = to_wide(s.menu_opacity_sub);
    let sync_sub_txt = to_wide(s.menu_sync_sub);
    let lang_sub_txt = to_wide(s.menu_lang_sub);
    let close_txt = to_wide(s.menu_close);

    AppendMenuW(menu, MF_STRING | if pinned { MF_CHECKED } else { 0 }, CMD_PIN as usize, pin_txt.as_ptr());
    AppendMenuW(menu, MF_STRING | if ghost { MF_CHECKED } else { 0 }, CMD_GHOST as usize, ghost_txt.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_CAPTURE as usize, cap_txt.as_ptr());
    AppendMenuW(menu, MF_STRING | if muted { MF_CHECKED } else { 0 }, CMD_MUTE as usize, mute_txt.as_ptr());
    AppendMenuW(menu, MF_STRING | if is_fs { MF_CHECKED } else { 0 }, CMD_FULLSCREEN as usize, fs_txt.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_MINIMIZE as usize, min_txt.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, CMD_ROT_LEFT as usize, rl_txt.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_ROT_RIGHT as usize, rr_txt.as_ptr());
    AppendMenuW(menu, MF_STRING | if mirror { MF_CHECKED } else { 0 }, CMD_MIRROR as usize, mir_txt.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_POPUP, img_menu as usize, img_sub_txt.as_ptr());
    AppendMenuW(menu, MF_POPUP, op_menu as usize, op_sub_txt.as_ptr());
    AppendMenuW(menu, MF_POPUP, sync_menu as usize, sync_sub_txt.as_ptr());
    AppendMenuW(menu, MF_POPUP, lang_menu as usize, lang_sub_txt.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, CMD_CLOSE as usize, close_txt.as_ptr());

    let mut pt = Point::default();
    GetCursorPos(&mut pt);
    let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, 0, hwnd, null());
    DestroyMenu(menu);

    match cmd {
        CMD_PIN => toggle_always_on_top(hwnd, state),
        CMD_GHOST => toggle_ghost_mode(hwnd, state),
        CMD_CAPTURE => capture_screenshot(hwnd, state),
        CMD_MUTE => {
            state.toggle_mute();
            state.save_config(hwnd);
        }
        CMD_FULLSCREEN => toggle_fullscreen(hwnd, state),
        CMD_MINIMIZE => {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
        CMD_ROT_LEFT => state.rotate_step(hwnd, -1),
        CMD_ROT_RIGHT => state.rotate_step(hwnd, 1),
        CMD_MIRROR => state.toggle_mirror(hwnd),
        CMD_SHARPEN => state.toggle_sharpen(hwnd),
        CMD_BRIGHT_UP => state.adjust_brightness(hwnd, 10),
        CMD_BRIGHT_DOWN => state.adjust_brightness(hwnd, -10),
        CMD_CONTRAST_CYCLE => state.cycle_contrast(hwnd),
        CMD_IMAGE_RESET => state.reset_image(hwnd),
        CMD_OPACITY_100 => set_opacity(hwnd, state, 255),
        CMD_OPACITY_85 => set_opacity(hwnd, state, 217),
        CMD_OPACITY_70 => set_opacity(hwnd, state, 178),
        CMD_OPACITY_50 => set_opacity(hwnd, state, 128),
        CMD_SYNC_PLUS => {
            state.adjust_audio_delay(25);
            state.save_config(hwnd);
        }
        CMD_SYNC_MINUS => {
            state.adjust_audio_delay(-25);
            state.save_config(hwnd);
        }
        CMD_SYNC_RESET => {
            state.audio_delay_ms.store(85, Ordering::Relaxed);
            state.show_toast(format!("{}: 85 ms", s.toast_sync));
            state.save_config(hwnd);
        }
        CMD_CLOSE => {
            DestroyWindow(hwnd);
        }
        c if (CMD_LANG_BASE..CMD_LANG_BASE + 8).contains(&c) => {
            state.set_lang(hwnd, Lang::from_u8((c - CMD_LANG_BASE) as u8));
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: isize,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_NCCALCSIZE => 0,
        WM_HOTKEY => {
            if w_param == HOTKEY_GHOST as usize {
                if let Some(state) = get_state() {
                    toggle_ghost_mode(hwnd, &state);
                }
            }
            0
        }
        WM_TIMER => {
            if w_param == TIMER_UI_POLL {
                if let Some(state) = get_state() {
                    let mut pt = Point::default();
                    let mut client = Rect::default();
                    let mut need_redraw = false;

                    if !state.ghost_mode.load(Ordering::Relaxed)
                        && GetCursorPos(&mut pt) != 0
                        && GetClientRect(hwnd, &mut client) != 0
                    {
                        let mut local = pt;
                        ScreenToClient(hwnd, &mut local);
                        let cw = client.right - client.left;
                        let ch = client.bottom - client.top;
                        let in_top_zone = local.x >= 0
                            && local.x < cw
                            && local.y >= 0
                            && local.y < 54.min(ch);

                        let was_vis = state.overlay_visible.swap(in_top_zone, Ordering::Relaxed);
                        if was_vis != in_top_zone {
                            need_redraw = true;
                        }
                    }

                    if let Ok(mut t) = state.toast.lock() {
                        if let Some(ref ts) = *t {
                            if Instant::now() >= ts.expires_at {
                                *t = None;
                                need_redraw = true;
                            }
                        }
                    }

                    if need_redraw {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            }
            0
        }
        WM_NCHITTEST => {
            let x = (l_param as i32) << 16 >> 16;
            let y = (l_param as i32) >> 16;

            if let Some(state) = get_state() {
                if state.overlay_visible.load(Ordering::Relaxed) {
                    let mut client = Rect::default();
                    if GetClientRect(hwnd, &mut client) != 0 {
                        let mut local = Point { x, y };
                        ScreenToClient(hwnd, &mut local);
                        let btns = compute_overlay_buttons(client.right - client.left);
                        if btns.bar.contains(local.x, local.y) {
                            return HTCLIENT;
                        }
                    }
                }

                let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
                if is_fs {
                    return HTCLIENT;
                }
            }

            let mut r = Rect::default();
            GetWindowRect(hwnd, &mut r);

            let grip = 8;
            let left = x < r.left + grip;
            let right = x >= r.right - grip;
            let top = y < r.top + grip;
            let bottom = y >= r.bottom - grip;

            if top && left {
                HTTOPLEFT
            } else if top && right {
                HTTOPRIGHT
            } else if bottom && left {
                HTBOTTOMLEFT
            } else if bottom && right {
                HTBOTTOMRIGHT
            } else if left {
                HTLEFT
            } else if right {
                HTRIGHT
            } else if top {
                HTTOP
            } else if bottom {
                HTBOTTOM
            } else {
                HTCAPTION
            }
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state() {
                if state.overlay_visible.load(Ordering::Relaxed) {
                    let x = (l_param as i32) << 16 >> 16;
                    let y = (l_param as i32) >> 16;
                    let mut client = Rect::default();
                    if GetClientRect(hwnd, &mut client) != 0 {
                        let btns = compute_overlay_buttons(client.right - client.left);
                        if btns.btn_pin.contains(x, y) {
                            toggle_always_on_top(hwnd, &state);
                            return 0;
                        } else if btns.btn_cap.contains(x, y) {
                            capture_screenshot(hwnd, &state);
                            return 0;
                        } else if btns.btn_mute.contains(x, y) {
                            state.toggle_mute();
                            state.save_config(hwnd);
                            return 0;
                        } else if btns.btn_close.contains(x, y) {
                            DestroyWindow(hwnd);
                            return 0;
                        }
                    }
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = get_state() {
                let delta = ((w_param >> 16) as u16) as i16;
                if delta > 0 {
                    state.adjust_volume(5);
                } else if delta < 0 {
                    state.adjust_volume(-5);
                }
                state.save_config(hwnd);
            }
            0
        }
        WM_GETMINMAXINFO => {
            if l_param != 0 {
                let mmi = &mut *(l_param as *mut MinMaxInfo);
                mmi.pt_min_track_size.x = 140;
                mmi.pt_min_track_size.y = 140;
            }
            0
        }
        WM_SIZING => {
            if l_param != 0 {
                if let Some(state) = get_state() {
                    let r = &mut *(l_param as *mut Rect);
                    let aspect = state.current_aspect();
                    let w = (r.right - r.left).max(140) as f64;
                    let h = (r.bottom - r.top).max(140) as f64;

                    match w_param {
                        WMSZ_LEFT | WMSZ_RIGHT => {
                            let new_h = (w / aspect).round() as i32;
                            r.bottom = r.top + new_h.max(140);
                        }
                        WMSZ_TOP | WMSZ_BOTTOM => {
                            let new_w = (h * aspect).round() as i32;
                            r.right = r.left + new_w.max(140);
                        }
                        WMSZ_TOPLEFT | WMSZ_TOPRIGHT => {
                            let new_h = (w / aspect).round() as i32;
                            r.top = r.bottom - new_h.max(140);
                        }
                        WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
                            let new_h = (w / aspect).round() as i32;
                            r.bottom = r.top + new_h.max(140);
                        }
                        _ => {}
                    }
                    return 1;
                }
            }
            0
        }
        WM_APP_FIT_ASPECT => {
            if let Some(state) = get_state() {
                fit_window_to_aspect(hwnd, &state);
            }
            0
        }
        WM_APP_API_CMD => {
            if let Some(state) = get_state() {
                let cmds: Vec<ApiCommand> = state
                    .api_queue
                    .lock()
                    .map(|mut q| std::mem::take(&mut *q))
                    .unwrap_or_default();
                for cmd in cmds {
                    match cmd {
                        ApiCommand::Pin(opt) => {
                            let cur = state.always_on_top.load(Ordering::Relaxed);
                            if opt.map(|v| v != cur).unwrap_or(true) {
                                toggle_always_on_top(hwnd, &state);
                            }
                        }
                        ApiCommand::Ghost(opt) => {
                            let cur = state.ghost_mode.load(Ordering::Relaxed);
                            if opt.map(|v| v != cur).unwrap_or(true) {
                                toggle_ghost_mode(hwnd, &state);
                            }
                        }
                        ApiCommand::Fullscreen => toggle_fullscreen(hwnd, &state),
                        ApiCommand::Opacity(a) => set_opacity(hwnd, &state, a),
                        ApiCommand::RotateDelta(d) => state.rotate_step(hwnd, d),
                        ApiCommand::SetRotation(r) => {
                            state.rotation.store(r % 4, Ordering::Relaxed);
                            state.rotate_step(hwnd, 0);
                        }
                        ApiCommand::Mirror(opt) => {
                            let cur = state.mirror_h.load(Ordering::Relaxed);
                            if opt.map(|v| v != cur).unwrap_or(true) {
                                state.toggle_mirror(hwnd);
                            }
                        }
                        ApiCommand::Sharpen(opt) => {
                            let cur = state.sharpen.load(Ordering::Relaxed);
                            if opt.map(|v| v != cur).unwrap_or(true) {
                                state.toggle_sharpen(hwnd);
                            }
                        }
                        ApiCommand::SetBrightness(b) => {
                            state.brightness.store(b.clamp(-30, 40), Ordering::Relaxed);
                            state.notify_redraw();
                            state.save_config(hwnd);
                        }
                        ApiCommand::SetContrast(c) => {
                            state.contrast.store(c.clamp(0, 30), Ordering::Relaxed);
                            state.notify_redraw();
                            state.save_config(hwnd);
                        }
                        ApiCommand::Screenshot => capture_screenshot(hwnd, &state),
                        ApiCommand::Close => {
                            DestroyWindow(hwnd);
                        }
                    }
                }
            }
            0
        }
        WM_APP_UPDATE_FRAME => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_APP_UPDATE_TITLE => {
            if let Some(state) = get_state() {
                if let Ok(title) = state.window_title.lock() {
                    let wide = to_wide(&title);
                    SetWindowTextW(hwnd, wide.as_ptr());
                }
            }
            0
        }
        WM_LBUTTONDBLCLK | WM_NCLBUTTONDBLCLK => {
            if let Some(state) = get_state() {
                toggle_fullscreen(hwnd, &state);
            }
            0
        }
        WM_RBUTTONUP | WM_NCRBUTTONUP => {
            if let Some(state) = get_state() {
                show_context_menu(hwnd, &state);
            }
            0
        }
        WM_KEYDOWN => {
            if let Some(state) = get_state() {
                if w_param == VK_F || w_param == VK_F11 {
                    toggle_fullscreen(hwnd, &state);
                    return 0;
                } else if w_param == VK_T {
                    toggle_always_on_top(hwnd, &state);
                    return 0;
                } else if w_param == VK_G {
                    toggle_ghost_mode(hwnd, &state);
                    return 0;
                } else if w_param == VK_Q {
                    state.rotate_step(hwnd, -1);
                    return 0;
                } else if w_param == VK_E {
                    state.rotate_step(hwnd, 1);
                    return 0;
                } else if w_param == VK_H {
                    state.toggle_mirror(hwnd);
                    return 0;
                } else if w_param == VK_N {
                    state.toggle_sharpen(hwnd);
                    return 0;
                } else if w_param == VK_S {
                    capture_screenshot(hwnd, &state);
                    return 0;
                } else if w_param == VK_V {
                    state.toggle_mute();
                    state.save_config(hwnd);
                    return 0;
                } else if w_param == VK_M {
                    ShowWindow(hwnd, SW_MINIMIZE);
                    return 0;
                } else if w_param == VK_OEM_PLUS || w_param == VK_ADD {
                    state.adjust_audio_delay(25);
                    state.save_config(hwnd);
                    return 0;
                } else if w_param == VK_OEM_MINUS || w_param == VK_SUBTRACT {
                    state.adjust_audio_delay(-25);
                    state.save_config(hwnd);
                    return 0;
                } else if w_param == VK_ESCAPE {
                    let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
                    if is_fs {
                        toggle_fullscreen(hwnd, &state);
                    } else {
                        DestroyWindow(hwnd);
                    }
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PaintStruct>();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(state) = get_state() {
                paint_window_double_buffered(hwnd, hdc, &state);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_UI_POLL);
            UnregisterHotKey(hwnd, HOTKEY_GHOST);
            if let Some(state) = get_state() {
                state.save_config(hwnd);
                state.running.store(false, Ordering::Relaxed);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

/// Escalador bilineal HD con soporte integrado de rotación (0/90/180/270°) y espejo horizontal.
fn scale_bgra_transformed(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst: &mut Vec<u8>,
    dst_w: usize,
    dst_h: usize,
    rotation: u8,
    mirror_h: bool,
) {
    let needed = dst_w * dst_h * 4;
    if dst.len() != needed {
        dst.resize(needed, 0);
    }

    let rot = rotation % 4;
    if rot == 0 && !mirror_h && src_w == dst_w && src_h == dst_h {
        dst.copy_from_slice(&src[..needed]);
        return;
    }

    // Camino rápido para rot == 0 (caso más común)
    if rot == 0 {
        let x_step = (((src_w - 1) as u64) << 16) / (dst_w.max(2) - 1) as u64;
        let y_step = (((src_h - 1) as u64) << 16) / (dst_h.max(2) - 1) as u64;

        let mut x_idx = Vec::with_capacity(dst_w);
        let mut x_wx = Vec::with_capacity(dst_w);
        for dx in 0..dst_w {
            let sample_dx = if mirror_h { dst_w - 1 - dx } else { dx };
            let sx_fp = sample_dx as u64 * x_step;
            let x0 = (sx_fp >> 16) as usize;
            let wx = ((sx_fp >> 8) & 0xFF) as u32;
            x_idx.push(x0.min(src_w - 2));
            x_wx.push(wx);
        }

        for dy in 0..dst_h {
            let sy_fp = dy as u64 * y_step;
            let y0 = ((sy_fp >> 16) as usize).min(src_h - 2);
            let wy = ((sy_fp >> 8) & 0xFF) as u32;
            let iwy = 256 - wy;

            let row0 = &src[y0 * src_w * 4..(y0 + 1) * src_w * 4];
            let row1 = &src[(y0 + 1) * src_w * 4..(y0 + 2) * src_w * 4];
            let dst_row = &mut dst[dy * dst_w * 4..(dy + 1) * dst_w * 4];

            for dx in 0..dst_w {
                let x0 = x_idx[dx] * 4;
                let x1 = x0 + 4;
                let wx = x_wx[dx];
                let iwx = 256 - wx;

                let w00 = iwx * iwy;
                let w10 = wx * iwy;
                let w01 = iwx * wy;
                let w11 = wx * wy;

                let o = dx * 4;
                dst_row[o] = ((row0[x0] as u32 * w00
                    + row0[x1] as u32 * w10
                    + row1[x0] as u32 * w01
                    + row1[x1] as u32 * w11
                    + 32768)
                    >> 16) as u8;
                dst_row[o + 1] = ((row0[x0 + 1] as u32 * w00
                    + row0[x1 + 1] as u32 * w10
                    + row1[x0 + 1] as u32 * w01
                    + row1[x1 + 1] as u32 * w11
                    + 32768)
                    >> 16) as u8;
                dst_row[o + 2] = ((row0[x0 + 2] as u32 * w00
                    + row0[x1 + 2] as u32 * w10
                    + row1[x0 + 2] as u32 * w01
                    + row1[x1 + 2] as u32 * w11
                    + 32768)
                    >> 16) as u8;
                dst_row[o + 3] = 255;
            }
        }
        return;
    }

    // Camino general para rotaciones 90° / 180° / 270° (+ espejo opcional)
    let dw_max = (dst_w.max(2) - 1) as f32;
    let dh_max = (dst_h.max(2) - 1) as f32;
    let sw_max = (src_w - 1) as f32;
    let sh_max = (src_h - 1) as f32;

    for dy in 0..dst_h {
        let v = dy as f32 / dh_max;
        let dst_row = &mut dst[dy * dst_w * 4..(dy + 1) * dst_w * 4];
        for dx in 0..dst_w {
            let mut u = dx as f32 / dw_max;
            if mirror_h {
                u = 1.0 - u;
            }
            let (su, sv) = match rot {
                1 => (v, 1.0 - u),       // +90° horario
                2 => (1.0 - u, 1.0 - v), // 180°
                3 => (1.0 - v, u),       // -90° / 270°
                _ => (u, v),
            };

            let fx = (su * sw_max).clamp(0.0, (src_w - 2) as f32);
            let fy = (sv * sh_max).clamp(0.0, (src_h - 2) as f32);
            let x0 = fx as usize;
            let y0 = fy as usize;
            let wx = ((fx - x0 as f32) * 256.0) as u32;
            let wy = ((fy - y0 as f32) * 256.0) as u32;
            let iwx = 256 - wx;
            let iwy = 256 - wy;

            let w00 = iwx * iwy;
            let w10 = wx * iwy;
            let w01 = iwx * wy;
            let w11 = wx * wy;

            let i00 = (y0 * src_w + x0) * 4;
            let i10 = i00 + 4;
            let i01 = i00 + src_w * 4;
            let i11 = i01 + 4;

            let o = dx * 4;
            dst_row[o] = ((src[i00] as u32 * w00
                + src[i10] as u32 * w10
                + src[i01] as u32 * w01
                + src[i11] as u32 * w11
                + 32768)
                >> 16) as u8;
            dst_row[o + 1] = ((src[i00 + 1] as u32 * w00
                + src[i10 + 1] as u32 * w10
                + src[i01 + 1] as u32 * w01
                + src[i11 + 1] as u32 * w11
                + 32768)
                >> 16) as u8;
            dst_row[o + 2] = ((src[i00 + 2] as u32 * w00
                + src[i10 + 2] as u32 * w10
                + src[i01 + 2] as u32 * w01
                + src[i11 + 2] as u32 * w11
                + 32768)
                >> 16) as u8;
            dst_row[o + 3] = 255;
        }
    }
}

/// Aplica Brillo y Contraste mediante una LUT de 256 bytes (ultra rápido).
fn apply_brightness_contrast(buf: &mut [u8], brightness_pct: i32, contrast_pct: i32) {
    if brightness_pct == 0 && contrast_pct == 0 {
        return;
    }
    let b_add = (brightness_pct as f32) * 2.55;
    let c_mul = 1.0 + (contrast_pct as f32) / 100.0;
    let mut lut = [0u8; 256];
    for i in 0..256 {
        let v = ((i as f32 - 128.0) * c_mul + 128.0 + b_add).clamp(0.0, 255.0);
        lut[i] = v as u8;
    }
    for px in buf.chunks_exact_mut(4) {
        px[0] = lut[px[0] as usize];
        px[1] = lut[px[1] as usize];
        px[2] = lut[px[2] as usize];
    }
}

/// Filtro rápido de nitidez HD (realce suave de bordes 5-tap sin artefactos).
fn apply_hd_sharpen(src: &[u8], dst: &mut Vec<u8>, w: usize, h: usize) {
    if w < 3 || h < 3 {
        return;
    }
    dst.resize(src.len(), 0);
    dst.copy_from_slice(src);
    let stride = w * 4;

    for y in 1..h - 1 {
        let row = y * stride;
        let up = (y - 1) * stride;
        let dn = (y + 1) * stride;
        for x in 1..w - 1 {
            let i = row + x * 4;
            for c in 0..3 {
                let center = src[i + c] as i32;
                let neighbors = src[i - 4 + c] as i32
                    + src[i + 4 + c] as i32
                    + src[up + x * 4 + c] as i32
                    + src[dn + x * 4 + c] as i32;
                // Unsharp mask ligero: center + 0.375 * (4*center - neighbors)
                let diff = (center * 4) - neighbors;
                let val = (center + ((diff * 3) >> 5)).clamp(0, 255);
                dst[i + c] = val as u8;
            }
        }
    }
}

unsafe fn paint_window_double_buffered(hwnd: isize, hdc: isize, state: &SharedUiState) {
    let mut client = Rect::default();
    GetClientRect(hwnd, &mut client);
    let cw = (client.right - client.left).max(1);
    let ch = (client.bottom - client.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, cw, ch);
    if mem_dc == 0 || mem_bmp == 0 {
        if mem_bmp != 0 {
            DeleteObject(mem_bmp);
        }
        if mem_dc != 0 {
            DeleteDC(mem_dc);
        }
        paint_scene(hdc, cw, ch, state);
        return;
    }

    let old_bmp = SelectObject(mem_dc, mem_bmp);
    paint_scene(mem_dc, cw, ch, state);
    BitBlt(hdc, 0, 0, cw, ch, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp);
    DeleteDC(mem_dc);
}

unsafe fn paint_scene(hdc: isize, cw: i32, ch: i32, state: &SharedUiState) {
    let mut drew_video = false;
    let frame_opt = state.latest_frame.lock().ok().and_then(|g| g.clone());

    if let Some(frame) = frame_opt {
        let fw = frame.width as i32;
        let fh = frame.height as i32;
        if fw > 1 && fh > 1 && frame.bgra.len() >= (fw as usize * fh as usize * 4) {
            let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
            let rot = state.rotation.load(Ordering::Relaxed);
            let mirror = state.mirror_h.load(Ordering::Relaxed);
            let eff_fw = if rot % 2 == 1 { fh } else { fw };
            let eff_fh = if rot % 2 == 1 { fw } else { fh };

            let (dst_x, dst_y, dst_w, dst_h) = if is_fs {
                let scale = (cw as f64 / eff_fw as f64).min(ch as f64 / eff_fh as f64);
                let dw = ((eff_fw as f64 * scale).round() as i32).max(2).min(cw);
                let dh = ((eff_fh as f64 * scale).round() as i32).max(2).min(ch);
                ((cw - dw) / 2, (ch - dh) / 2, dw, dh)
            } else {
                (0, 0, cw, ch)
            };

            if is_fs {
                let black = CreateSolidBrush(rgb(0, 0, 0));
                FillRect(hdc, &Rect { left: 0, top: 0, right: cw, bottom: ch }, black);
                DeleteObject(black);
            }

            if let Ok(mut scratch) = state.scaled_scratch.lock() {
                scale_bgra_transformed(
                    &frame.bgra,
                    fw as usize,
                    fh as usize,
                    &mut scratch,
                    dst_w as usize,
                    dst_h as usize,
                    rot,
                    mirror,
                );

                let bright = state.brightness.load(Ordering::Relaxed);
                let contrast = state.contrast.load(Ordering::Relaxed);
                apply_brightness_contrast(&mut scratch, bright, contrast);

                let use_sharpen = state.sharpen.load(Ordering::Relaxed);
                let mut sharp_guard = state.sharpen_scratch.lock().ok();
                let pixels_ptr = if use_sharpen {
                    if let Some(ref mut sb) = sharp_guard {
                        apply_hd_sharpen(&scratch, sb, dst_w as usize, dst_h as usize);
                        sb.as_ptr()
                    } else {
                        scratch.as_ptr()
                    }
                } else {
                    scratch.as_ptr()
                };

                let bmi = BitmapInfo {
                    bmi_header: BitmapInfoHeader {
                        bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        bi_width: dst_w,
                        bi_height: -dst_h,
                        bi_planes: 1,
                        bi_bit_count: 32,
                        bi_compression: 0,
                        bi_size_image: 0,
                        bi_x_pels_per_meter: 0,
                        bi_y_pels_per_meter: 0,
                        bi_clr_used: 0,
                        bi_clr_important: 0,
                    },
                    bmi_colors: [0],
                };

                SetDIBitsToDevice(
                    hdc,
                    dst_x,
                    dst_y,
                    dst_w as u32,
                    dst_h as u32,
                    0,
                    0,
                    0,
                    dst_h as u32,
                    pixels_ptr as *const c_void,
                    &bmi,
                    DIB_RGB_COLORS,
                );
                drew_video = true;
            }
        }
    }

    if !drew_video {
        paint_waiting_screen(hdc, cw, ch, state);
    }

    if state.overlay_visible.load(Ordering::Relaxed) && !state.ghost_mode.load(Ordering::Relaxed) {
        paint_floating_bar(hdc, cw, state);
    }

    let toast_text = state.toast.lock().ok().and_then(|t| {
        t.as_ref()
            .filter(|ts| Instant::now() < ts.expires_at)
            .map(|ts| ts.text.clone())
    });
    if let Some(txt) = toast_text {
        paint_toast(hdc, cw, ch, &txt);
    }
}

unsafe fn paint_floating_bar(hdc: isize, cw: i32, state: &SharedUiState) {
    let btns = compute_overlay_buttons(cw);
    let s = tr(state.lang());
    SetBkMode(hdc, TRANSPARENT);

    let bar_br = CreateSolidBrush(rgb(16, 20, 28));
    let bar_pen = CreatePen(PS_SOLID, 1, rgb(66, 78, 98));
    let old_br = SelectObject(hdc, bar_br);
    let old_pen = SelectObject(hdc, bar_pen);
    RoundRect(
        hdc,
        btns.bar.left,
        btns.bar.top,
        btns.bar.right,
        btns.bar.bottom,
        14,
        14,
    );

    let font_face = to_wide("Segoe UI");
    let btn_font = CreateFontW(
        -12, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let old_font = SelectObject(hdc, btn_font);

    let pinned = state.always_on_top.load(Ordering::Relaxed);
    let muted = state.muted.load(Ordering::Relaxed);

    let draw_btn = |r: Rect, label: &str, fill: u32, text_col: u32| {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, fill);
        SelectObject(hdc, br);
        SelectObject(hdc, pen);
        RoundRect(hdc, r.left, r.top, r.right, r.bottom, 10, 10);
        SetTextColor(hdc, text_col);
        let w = to_wide(label);
        let mut rr = r;
        DrawTextW(hdc, w.as_ptr(), -1, &mut rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        DeleteObject(br);
        DeleteObject(pen);
    };

    draw_btn(
        btns.btn_pin,
        s.btn_pin,
        if pinned { rgb(32, 128, 114) } else { rgb(28, 34, 46) },
        if pinned { rgb(245, 255, 252) } else { rgb(200, 210, 226) },
    );
    draw_btn(btns.btn_cap, s.btn_cap, rgb(28, 34, 46), rgb(200, 210, 226));
    draw_btn(
        btns.btn_mute,
        if muted { s.btn_mute } else { s.btn_vol },
        if muted { rgb(148, 42, 52) } else { rgb(28, 34, 46) },
        rgb(240, 244, 250),
    );
    draw_btn(btns.btn_close, "X", rgb(92, 34, 42), rgb(255, 230, 232));

    SelectObject(hdc, old_font);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(btn_font);
    DeleteObject(bar_br);
    DeleteObject(bar_pen);
}

unsafe fn paint_toast(hdc: isize, cw: i32, ch: i32, text: &str) {
    SetBkMode(hdc, TRANSPARENT);
    let tw = (cw - 24).clamp(110, 260);
    let th = 28;
    let x0 = (cw - tw) / 2;
    let y0 = (ch - th - 26).max(48);

    let br = CreateSolidBrush(rgb(18, 24, 34));
    let pen = CreatePen(PS_SOLID, 1, rgb(56, 217, 185));
    let old_br = SelectObject(hdc, br);
    let old_pen = SelectObject(hdc, pen);
    RoundRect(hdc, x0, y0, x0 + tw, y0 + th, 14, 14);

    let font_face = to_wide("Segoe UI");
    let f = CreateFontW(
        -12, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let old_font = SelectObject(hdc, f);
    SetTextColor(hdc, rgb(240, 250, 248));
    let mut r = Rect {
        left: x0 + 6,
        top: y0,
        right: x0 + tw - 6,
        bottom: y0 + th,
    };
    let w = to_wide(text);
    DrawTextW(hdc, w.as_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

    SelectObject(hdc, old_font);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(f);
    DeleteObject(br);
    DeleteObject(pen);
}

unsafe fn paint_waiting_screen(hdc: isize, cw: i32, ch: i32, state: &SharedUiState) {
    let s = tr(state.lang());
    let wait_bg = CreateSolidBrush(rgb(10, 12, 18));
    FillRect(hdc, &Rect { left: 0, top: 0, right: cw, bottom: ch }, wait_bg);
    DeleteObject(wait_bg);
    SetBkMode(hdc, TRANSPARENT);

    let compact = cw < 250 || ch < 430;
    let font_face = to_wide("Segoe UI");

    let title_font = CreateFontW(
        if compact { -18 } else { -24 },
        0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let badge_font = CreateFontW(
        if compact { -11 } else { -13 },
        0, 0, 0, FW_MEDIUM, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let url_font = CreateFontW(
        if compact { -14 } else { -18 },
        0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let body_font = CreateFontW(
        if compact { -11 } else { -13 },
        0, 0, 0, FW_NORMAL, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );

    let pad = if compact { 14 } else { 24 };
    let center_x = cw / 2;
    let top_y = (ch / 2 - if compact { 115 } else { 190 }).max(48);

    let phone_w = if compact { 42 } else { 62 };
    let phone_h = if compact { 72 } else { 108 };
    let px0 = center_x - phone_w / 2;
    let py0 = top_y;
    let phone_br = CreateSolidBrush(rgb(18, 25, 38));
    let phone_pen = CreatePen(PS_SOLID, 2, rgb(56, 217, 185));
    let old_br = SelectObject(hdc, phone_br);
    let old_pen = SelectObject(hdc, phone_pen);
    RoundRect(hdc, px0, py0, px0 + phone_w, py0 + phone_h, 16, 16);

    let isl_w = phone_w / 3;
    let isl_h = if compact { 4 } else { 6 };
    let isl_br = CreateSolidBrush(rgb(10, 12, 18));
    let isl_pen = CreatePen(PS_SOLID, 1, rgb(32, 42, 60));
    SelectObject(hdc, isl_br);
    SelectObject(hdc, isl_pen);
    RoundRect(hdc, center_x - isl_w / 2, py0 + 8, center_x + isl_w / 2, py0 + 8 + isl_h, 4, 4);

    let card_y = py0 + phone_h + if compact { 54 } else { 84 };
    let card_h = if compact { 34 } else { 44 };
    let card_br = CreateSolidBrush(rgb(18, 24, 34));
    let card_pen = CreatePen(PS_SOLID, 1, rgb(42, 64, 78));
    SelectObject(hdc, card_br);
    SelectObject(hdc, card_pen);
    RoundRect(hdc, pad, card_y, cw - pad, card_y + card_h, 12, 12);

    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(phone_br);
    DeleteObject(phone_pen);
    DeleteObject(isl_br);
    DeleteObject(isl_pen);
    DeleteObject(card_br);
    DeleteObject(card_pen);

    let old_font = SelectObject(hdc, title_font);
    SetTextColor(hdc, rgb(245, 248, 255));
    let mut r_title = Rect {
        left: pad,
        top: py0 + phone_h + 12,
        right: cw - pad,
        bottom: py0 + phone_h + 44,
    };
    let title_txt = to_wide("Umbral iPhone");
    DrawTextW(hdc, title_txt.as_ptr(), -1, &mut r_title, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);

    SelectObject(hdc, badge_font);
    SetTextColor(hdc, rgb(125, 195, 255));
    let status = state.status_text.lock().map(|st| st.clone()).unwrap_or_default();
    let status_w = to_wide(&status);
    let mut r_status = Rect {
        left: pad,
        top: py0 + phone_h + if compact { 34 } else { 46 },
        right: cw - pad,
        bottom: card_y - 4,
    };
    DrawTextW(hdc, status_w.as_ptr(), -1, &mut r_status, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);

    SelectObject(hdc, url_font);
    SetTextColor(hdc, rgb(74, 232, 185));
    let banner_w = to_wide(&state.display_banner);
    let mut r_url = Rect {
        left: pad + 8,
        top: card_y,
        right: cw - pad - 8,
        bottom: card_y + card_h,
    };
    DrawTextW(hdc, banner_w.as_ptr(), -1, &mut r_url, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

    if !compact {
        SelectObject(hdc, body_font);
        SetTextColor(hdc, rgb(160, 170, 188));
        let guide = to_wide(s.guide_body);
        let mut r_guide = Rect {
            left: pad,
            top: card_y + card_h + 18,
            right: cw - pad,
            bottom: ch - 14,
        };
        DrawTextW(hdc, guide.as_ptr(), -1, &mut r_guide, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
    }

    SelectObject(hdc, old_font);
    DeleteObject(title_font);
    DeleteObject(badge_font);
    DeleteObject(url_font);
    DeleteObject(body_font);
}
