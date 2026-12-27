//! Ventana nativa sin bordes (frameless) de Windows 11 estilo iPhone flotante:
//! - Sin barra de título (`WM_NCCALCSIZE`), con esquinas redondeadas nativas DWM
//! - Doble buffer GDI (`CreateCompatibleDC` + `BitBlt`) para CERO parpadeo
//! - Escalado bilineal HD + Rotación 90° (`Q`/`E`) + Espejo (`H`) + Nitidez/Brillo/Contraste (`N`)
//! - Modo Fantasma / Atravesar clics (`G` + hotkey global `Ctrl+Alt+G`)
//! - Mini barra flotante auto-ocultable, captura al portapapeles (`S`), rueda = volumen, opacidad
//! - Consciente de DPI por monitor: se dibuja en píxeles reales, sin el estirado borroso de Windows
//! - Multi-idioma automático (8 idiomas) + persistencia automática en `umbral.ini`

use crate::config::AppConfig;
use crate::h264_mf::DecodedFrame;
use crate::i18n::{fill, tr, Lang, Strings};
use std::ffi::{c_void, OsString};
use std::fs;
use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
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
const WS_POPUP_FRAMELESS: u32 = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
const LWA_ALPHA: u32 = 0x0000_0002;

const SW_SHOW: i32 = 5;
const SW_MINIMIZE: i32 = 6;

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCPAINT: u32 = 0x0085;
const WM_NCACTIVATE: u32 = 0x0086;
/// Sin documentar: Windows los usa para dibujar el marco con el tema clásico.
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;
const WM_SETCURSOR: u32 = 0x0020;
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
const WM_DPICHANGED: u32 = 0x02E0;
const SIZE_RESTORED: usize = 0;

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

const VK_RETURN: usize = 0x0D;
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
const IDC_HAND: usize = 32649;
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
#[derive(Debug, Default, Clone, Copy)]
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

#[repr(C)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    show_cmd: u32,
    pt_min_position: Point,
    pt_max_position: Point,
    rc_normal_position: Rect,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> isize;
    fn GlobalLock(h_mem: isize) -> *mut u8;
    fn GlobalUnlock(h_mem: isize) -> i32;
    fn GlobalFree(h_mem: isize) -> isize;
}

/// `KNOWNFOLDERID` (un GUID) de una carpeta del usuario.
#[repr(C)]
struct KnownFolderId(u32, u16, u16, [u8; 8]);

// FOLDERID_Pictures = {33E28130-4E1E-4676-835A-98395C3BC3BB}
const FOLDERID_PICTURES: KnownFolderId = KnownFolderId(
    0x33E28130,
    0x4E1E,
    0x4676,
    [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB],
);
const KF_FLAG_DONT_VERIFY: u32 = 0x0000_4000;

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(
        rfid: *const KnownFolderId,
        dw_flags: u32,
        h_token: isize,
        ppsz_path: *mut *mut u16,
    ) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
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
    fn SetCursor(cursor: isize) -> isize;
    fn ClientToScreen(hwnd: isize, lp_point: *mut Point) -> i32;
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
    fn MonitorFromRect(lprc: *const Rect, dw_flags: u32) -> isize;
    fn IsIconic(hwnd: isize) -> i32;
    fn IsZoomed(hwnd: isize) -> i32;
    fn GetWindowPlacement(hwnd: isize, lpwndpl: *mut WindowPlacement) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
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

/// `OPENFILENAMEW`: los campos sin uso conservan su lugar.
#[repr(C)]
struct OpenFileNameW {
    size: u32,
    owner: isize,
    instance: isize,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom_filter: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_file_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    file_extension: u16,
    default_extension: *const u16,
    custom_data: isize,
    hook: *const c_void,
    template: *const u16,
    reserved1: *mut c_void,
    reserved2: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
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
    fn GetDeviceCaps(hdc: isize, index: i32) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Función de `user32.dll` que puede no existir en versiones antiguas de Windows 10.
unsafe fn user32_fn(name: &[u8]) -> *const c_void {
    debug_assert!(name.ends_with(&[0]));
    GetProcAddress(GetModuleHandleW(to_wide("user32.dll").as_ptr()), name.as_ptr())
}

/// Declara la app consciente de DPI por monitor. Debe llamarse antes de crear ventanas.
///
/// Sin esto, con la pantalla al 125 % o más Windows dibuja la ventana pequeña y la estira como una
/// foto: el video se ve borroso.
pub fn enable_dpi_awareness() {
    const PER_MONITOR_AWARE_V2: isize = -4;
    unsafe {
        let p = user32_fn(b"SetProcessDpiAwarenessContext\0");
        if !p.is_null() {
            let set: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(p);
            if set(PER_MONITOR_AWARE_V2) != 0 {
                return;
            }
        }
        SetProcessDPIAware();
    }
}

fn system_dpi() -> u32 {
    const LOGPIXELSX: i32 = 88;
    unsafe {
        let dc = GetDC(0);
        let dpi = GetDeviceCaps(dc, LOGPIXELSX);
        ReleaseDC(0, dc);
        if dpi > 0 { dpi as u32 } else { 96 }
    }
}

fn window_dpi(hwnd: isize) -> u32 {
    unsafe {
        let p = user32_fn(b"GetDpiForWindow\0");
        if !p.is_null() {
            let get: unsafe extern "system" fn(isize) -> u32 = std::mem::transmute(p);
            let dpi = get(hwnd);
            if dpi > 0 {
                return dpi;
            }
        }
    }
    system_dpi()
}

/// Escala una medida entre dos DPI, redondeando. Con DPI iguales devuelve `v` intacto.
fn scale_dpi(v: i32, to: u32, from: u32) -> i32 {
    let (v, to, from) = (v as i64, to as i64, from.max(1) as i64);
    let half = if v < 0 { -from / 2 } else { from / 2 };
    ((v * to + half) / from) as i32
}

unsafe fn monitor_info(monitor: isize) -> Option<MonitorInfo> {
    let mut mi = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        rc_monitor: Rect::default(),
        rc_work: Rect::default(),
        dw_flags: 0,
    };
    (GetMonitorInfoW(monitor, &mut mi) != 0).then_some(mi)
}

/// Rectángulo de la ventana en estado normal, aunque ahora esté minimizada o maximizada.
unsafe fn normal_window_rect(hwnd: isize) -> Option<Rect> {
    if IsIconic(hwnd) == 0 && IsZoomed(hwnd) == 0 {
        let mut r = Rect::default();
        return (GetWindowRect(hwnd, &mut r) != 0).then_some(r);
    }
    let mut wp = std::mem::zeroed::<WindowPlacement>();
    wp.length = std::mem::size_of::<WindowPlacement>() as u32;
    if GetWindowPlacement(hwnd, &mut wp) == 0 {
        return None;
    }
    // `rcNormalPosition` es relativo al área de trabajo (importa si la barra de tareas está
    // arriba o a la izquierda).
    let mut r = wp.rc_normal_position;
    if let Some(mi) = monitor_info(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)) {
        let (dx, dy) = (mi.rc_work.left - mi.rc_monitor.left, mi.rc_work.top - mi.rc_monitor.top);
        r = Rect { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy };
    }
    Some(r)
}

/// Si la ventana no asoma lo suficiente en ninguna pantalla (monitor desconectado, posición dañada),
/// la centra en la más cercana.
fn keep_on_screen(r: Rect, work: Rect) -> Rect {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let shown_w = r.right.min(work.right) - r.left.max(work.left);
    let shown_h = r.bottom.min(work.bottom) - r.top.max(work.top);
    if shown_w >= 80.min(w) && shown_h >= 80.min(h) {
        return r;
    }
    let left = work.left + ((work.right - work.left - w) / 2).max(0);
    let top = work.top + ((work.bottom - work.top - h) / 2).max(0);
    Rect { left, top, right: left + w, bottom: top + h }
}

#[derive(Default)]
struct FullscreenState {
    active: bool,
    saved_style: i32,
    saved_rect: Rect,
    /// Rectángulo en estado normal (distinto de `saved_rect` si estaba maximizada).
    normal_rect: Rect,
}

/// Lo que el Modo Fantasma cambió por su cuenta al activarse, para deshacerlo al salir.
/// Si mientras tanto el usuario ajusta ese mismo valor, deja de estar aquí: manda su elección.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct GhostUndo {
    unpin: bool,
    opacity: Option<u8>,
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

fn compute_overlay_buttons(cw: i32, dpi: u32) -> OverlayButtons {
    let z = |v: i32| scale_dpi(v, dpi, 96);
    let bar_h = z(30);
    let bar_w = (cw - z(24)).clamp(z(132), z(224));
    let x0 = (cw - bar_w) / 2;
    let y0 = z(10);
    let (g2, g3) = (z(2), z(3));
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
            left: x0 + g3,
            top: y0 + g3,
            right: x0 + bw - g2,
            bottom: y0 + bar_h - g3,
        },
        btn_cap: Rect {
            left: x0 + bw + g2,
            top: y0 + g3,
            right: x0 + bw * 2 - g2,
            bottom: y0 + bar_h - g3,
        },
        btn_mute: Rect {
            left: x0 + bw * 2 + g2,
            top: y0 + g3,
            right: x0 + bw * 3 - g2,
            bottom: y0 + bar_h - g3,
        },
        btn_close: Rect {
            left: x0 + bw * 3 + g2,
            top: y0 + g3,
            right: x0 + bar_w - g3,
            bottom: y0 + bar_h - g3,
        },
    }
}

/// Valor pedido para una opción de encendido/apagado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
    Toggle,
}

impl Switch {
    /// `true` si, partiendo de `current`, hay que cambiar la opción.
    fn changes(self, current: bool) -> bool {
        match self {
            Switch::On => !current,
            Switch::Off => current,
            Switch::Toggle => true,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ApiCommand {
    Pin(Switch),
    Ghost(Switch),
    Fullscreen(Switch),
    Opacity(u8),
    RotateDelta(i32),
    SetRotation(u8),
    Mirror(Switch),
    Sharpen(Switch),
    SetBrightness(i32),
    SetContrast(i32),
    Screenshot,
    Close,
}

/// Comandos de la API que esperan al hilo de la ventana.
#[derive(Default)]
struct ApiQueue {
    pending: Vec<ApiCommand>,
    /// Total de comandos encolados y atendidos, para que la API sepa cuándo terminó el suyo.
    queued: u64,
    done: u64,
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
    /// Problema pendiente más grave (ver `Issue::code`).
    pub problem: Option<&'static str>,
}

/// Problema que se muestra en la pantalla de espera hasta que se resuelva.
/// Los textos que lleva dentro son solo el detalle técnico; la explicación sale de `i18n`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    NoFairplay,
    NoFfmpeg,
    /// Windows bloquea las conexiones que llegan a esta app.
    Firewall,
    /// `fairplay.dll` falló durante una sesión: se olvida en cuanto vuelve a haber video.
    FairplaySession(String),
    /// `fairplay.dll` existe pero no se pudo cargar.
    FairplayLoad(String),
    Decoder(String),
    Discovery(String),
    Port(u16, String),
}

/// Lo que se puede resolver con un botón desde la pantalla de espera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdleAction {
    ChooseFairplay,
    AllowFirewall,
}

impl IdleAction {
    fn label(self, s: &'static Strings) -> &'static str {
        match self {
            IdleAction::ChooseFairplay => s.act_fairplay,
            IdleAction::AllowFirewall => s.act_firewall,
        }
    }
}

impl Issue {
    /// Del que más impide usar la app al que menos: se muestra el primero. Los de un mismo nivel se
    /// reemplazan entre sí.
    fn level(&self) -> u8 {
        match self {
            Issue::Port(..) => 0,
            Issue::Decoder(_) => 1,
            Issue::NoFairplay | Issue::FairplayLoad(_) => 2,
            Issue::Discovery(_) => 3,
            Issue::Firewall => 4,
            Issue::FairplaySession(_) => 5,
            Issue::NoFfmpeg => 6,
        }
    }

    /// Nombre estable para la API, sin idioma.
    fn code(&self) -> &'static str {
        match self {
            Issue::Port(..) => "port",
            Issue::Decoder(_) => "decoder",
            Issue::NoFairplay => "no_fairplay",
            Issue::FairplayLoad(_) => "bad_fairplay",
            Issue::Discovery(_) => "discovery",
            Issue::Firewall => "firewall",
            Issue::FairplaySession(_) => "fairplay_session",
            Issue::NoFfmpeg => "no_ffmpeg",
        }
    }

    fn action(&self) -> Option<IdleAction> {
        match self {
            Issue::NoFairplay | Issue::FairplayLoad(_) => Some(IdleAction::ChooseFairplay),
            Issue::Firewall => Some(IdleAction::AllowFirewall),
            _ => None,
        }
    }

    fn text(&self, s: &Strings) -> String {
        match self {
            Issue::NoFairplay => s.no_fairplay.to_string(),
            Issue::NoFfmpeg => s.no_ffmpeg.to_string(),
            Issue::Firewall => s.firewall_blocked.to_string(),
            Issue::FairplaySession(e) | Issue::FairplayLoad(e) => fill(s.err_fairplay, &[e]),
            Issue::Decoder(e) => fill(s.err_decoder, &[e]),
            Issue::Discovery(e) => fill(s.err_discovery, &[e]),
            Issue::Port(port, e) => fill(s.err_port, &[&port.to_string(), e]),
        }
    }
}

/// Avance de una conexión, para el texto de estado y el título de la ventana.
pub enum Progress {
    Connected(String),
    Verified,
    Receiving,
}

pub struct SharedUiState {
    service_name: Arc<Mutex<String>>,
    local_ip: Mutex<Option<Ipv4Addr>>,
    /// Problemas pendientes, del más grave al menos.
    issues: Mutex<Vec<Issue>>,
    /// Hay un iPhone conectado: el texto de estado cuenta su avance.
    in_session: AtomicBool,
    /// Ya se está resolviendo un problema (diálogo o aviso de Windows abierto).
    action_running: AtomicBool,
    dpi: AtomicU32,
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
    ghost_undo: Mutex<GhostUndo>,
    /// La proporción del video cambió mientras la ventana no se podía ajustar.
    fit_pending: AtomicBool,
    api_queue: Mutex<ApiQueue>,
    api_done: Condvar,
    initial_cfg: AppConfig,
}

impl SharedUiState {
    pub fn new(
        service_name: Arc<Mutex<String>>,
        local_ip: Option<Ipv4Addr>,
        running: Arc<AtomicBool>,
        audio_delay_ms: Arc<AtomicU32>,
        local_volume_pct: Arc<AtomicU32>,
        muted: Arc<AtomicBool>,
        cfg: AppConfig,
    ) -> Arc<Self> {
        let default_aspect: f32 = (cfg.width as f32 / cfg.height.max(1) as f32).clamp(0.3, 2.5);
        let init_status = tr(cfg.lang).waiting_status.to_string();
        Arc::new(Self {
            service_name,
            local_ip: Mutex::new(local_ip),
            issues: Mutex::new(Vec::new()),
            in_session: AtomicBool::new(false),
            action_running: AtomicBool::new(false),
            dpi: AtomicU32::new(96),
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
            ghost_undo: Mutex::new(GhostUndo::default()),
            fit_pending: AtomicBool::new(false),
            api_queue: Mutex::new(ApiQueue::default()),
            api_done: Condvar::new(),
            initial_cfg: cfg,
        })
    }

    fn dpi(&self) -> u32 {
        self.dpi.load(Ordering::Relaxed)
    }

    pub fn service_name(&self) -> String {
        self.service_name.lock().map(|n| n.clone()).unwrap_or_default()
    }

    pub fn local_ip(&self) -> Option<Ipv4Addr> {
        self.local_ip.lock().ok().and_then(|ip| *ip)
    }

    pub fn set_local_ip(&self, ip: Option<Ipv4Addr>) {
        if let Ok(mut slot) = self.local_ip.lock() {
            *slot = ip;
        }
        self.refresh();
    }

    /// Redibuja la ventana (por ejemplo, si cambió el nombre o la IP que muestra).
    pub fn refresh(&self) {
        self.notify_redraw();
    }

    fn display_banner(&self) -> String {
        match self.local_ip() {
            Some(ip) => format!("{}  ({})", self.service_name(), ip),
            None => format!("{}  ({})", self.service_name(), tr(self.lang()).no_network),
        }
    }

    /// Registra un problema para que siga a la vista aunque el iPhone se desconecte. Se muestra el más
    /// grave de los pendientes.
    pub fn report_issue(&self, issue: Issue) {
        let is_from_session = matches!(issue, Issue::FairplaySession(_));
        if let Ok(mut all) = self.issues.lock() {
            all.retain(|i| i.level() != issue.level());
            all.push(issue);
            all.sort_by_key(Issue::level);
        }
        if is_from_session || !self.in_session.load(Ordering::Relaxed) {
            self.show_idle_status();
        }
    }

    /// Ese problema, u otro de su mismo nivel, quedó resuelto.
    pub fn resolve_issue(&self, issue: &Issue) {
        let resolved = self.issues.lock().is_ok_and(|mut all| {
            let before = all.len();
            all.retain(|i| i.level() != issue.level());
            all.len() < before
        });
        if resolved && !self.in_session.load(Ordering::Relaxed) {
            self.show_idle();
        }
    }

    fn top_issue(&self) -> Option<Issue> {
        self.issues.lock().ok().and_then(|all| all.first().cloned())
    }

    /// Botón que ofrece ahora la pantalla de espera, si hay algo que resolver.
    fn idle_action(&self) -> Option<IdleAction> {
        let waiting = !self.in_session.load(Ordering::Relaxed)
            && self.latest_frame.lock().is_ok_and(|f| f.is_none());
        self.top_issue().filter(|_| waiting)?.action()
    }

    /// Hay video: cualquier error previo de la sesión ya no aplica.
    pub fn clear_session_issue(&self) {
        self.resolve_issue(&Issue::FairplaySession(String::new()));
    }

    /// Estado en reposo: el problema pendiente o "esperando iPhone".
    fn show_idle_status(&self) {
        let s = tr(self.lang());
        self.set_status(self.top_issue().map_or(s.waiting_status.to_string(), |i| i.text(s)));
    }

    /// Vuelve al reposo: texto de estado y título.
    pub fn show_idle(&self) {
        self.in_session.store(false, Ordering::Relaxed);
        self.show_idle_status();
        let pending = self.top_issue().is_some();
        self.set_title_suffix(if pending { "" } else { tr(self.lang()).title_ready });
    }

    pub fn show_progress(&self, progress: Progress) {
        self.in_session.store(true, Ordering::Relaxed);
        let s = tr(self.lang());
        match progress {
            Progress::Connected(peer) => {
                self.set_status(fill(s.st_connected, &[&peer]));
                self.set_title_suffix(s.title_auth);
            }
            Progress::Verified => self.set_status(s.st_verified),
            Progress::Receiving => {
                // Si FairPlay falló no llegará ninguna imagen: dejar el motivo a la vista
                if !matches!(self.top_issue(), Some(Issue::FairplaySession(_))) {
                    self.set_status(s.st_receiving);
                }
            }
        }
    }

    /// `fairplay.dll` respondió con error al iPhone.
    pub fn show_fairplay_failure(&self, detail: String) {
        self.report_issue(Issue::FairplaySession(detail));
        self.set_title_suffix(tr(self.lang()).title_fairplay);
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
            q.pending.push(cmd);
            q.queued += 1;
        }
        let hwnd = self.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_API_CMD, 0, 0);
            }
        }
    }

    /// Espera a que la ventana aplique los comandos ya enviados, para responder con el estado real.
    ///
    /// Se usa `PostMessageW` + esta espera, y no `SendMessageW`, porque un mensaje enviado puede
    /// colarse en medio de otra operación de la ventana (por ejemplo, al entrar a pantalla completa).
    pub fn wait_api_commands(&self, timeout: Duration) {
        if self.hwnd.load(Ordering::Relaxed) == 0 {
            return;
        }
        if let Ok(q) = self.api_queue.lock() {
            let goal = q.queued;
            let _ = self.api_done.wait_timeout_while(q, timeout, |q| q.done < goal);
        }
    }

    /// Entrega los comandos pendientes y el total hasta el que llegan.
    fn take_api_commands(&self) -> (Vec<ApiCommand>, u64) {
        match self.api_queue.lock() {
            Ok(mut q) => (std::mem::take(&mut q.pending), q.queued),
            Err(_) => (Vec::new(), 0),
        }
    }

    fn api_commands_done(&self, up_to: u64) {
        if let Ok(mut q) = self.api_queue.lock() {
            q.done = q.done.max(up_to);
        }
        self.api_done.notify_all();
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
            problem: self.top_issue().map(|i| i.code()),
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

    /// Título de la ventana: `Umbral iPhone — <suffix>`, o solo el nombre si va vacío.
    pub fn set_title_suffix(&self, suffix: &str) {
        if let Ok(mut t) = self.window_title.lock() {
            *t = match suffix {
                "" => "Umbral iPhone".to_string(),
                _ => format!("Umbral iPhone — {}", suffix),
            };
        }
        let hwnd = self.hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_UPDATE_TITLE, 0, 0);
            }
        }
    }

    pub fn show_toast(&self, text: impl Into<String>) {
        self.show_toast_for(text, Duration::from_millis(1600));
    }

    fn show_toast_for(&self, text: impl Into<String>, time: Duration) {
        if let Ok(mut t) = self.toast.lock() {
            *t = Some(ToastState {
                text: text.into(),
                expires_at: Instant::now() + time,
            });
        }
        self.notify_redraw();
    }

    /// Aviso sobre el video cuando la sesión quedó sin sonido.
    pub fn warn_no_audio(&self, missing_ffmpeg: bool) {
        let s = tr(self.lang());
        let text = if missing_ffmpeg { s.toast_no_ffmpeg } else { s.toast_no_audio };
        self.show_toast_for(text, Duration::from_secs(6));
    }

    fn effective_aspect_for(&self, w: u32, h: u32) -> f32 {
        let rot = self.rotation.load(Ordering::Relaxed) % 4;
        if rot == 1 || rot == 3 {
            h as f32 / w.max(1) as f32
        } else {
            w as f32 / h.max(1) as f32
        }
    }

    /// Publica un cuadro nuevo. Devuelve la memoria del anterior si ya nadie lo está usando.
    pub fn push_frame(&self, frame: DecodedFrame) -> Option<Vec<u8>> {
        let mut recycled = None;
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

            let previous = match self.latest_frame.lock() {
                Ok(mut slot) => slot.replace(Arc::new(frame)),
                Err(_) => None,
            };
            recycled = previous.and_then(|f| Arc::try_unwrap(f).ok()).map(|f| f.bgra);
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
        recycled
    }

    pub fn clear_frame(&self) {
        self.set_fps(0);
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
            self.show_idle();
        }
        self.show_toast(lang.display_name());
        self.save_config(hwnd);
    }

    pub fn save_config(&self, hwnd: isize) {
        let normal = if hwnd != 0 { unsafe { normal_window_rect(hwnd) } } else { None };
        let (x, y, w, h) = {
            let is_fs = self.fullscreen.lock().map(|f| f.active).unwrap_or(false);
            if is_fs {
                let r = self.fullscreen.lock().map(|f| f.normal_rect).unwrap_or_default();
                (
                    r.left,
                    r.top,
                    (r.right - r.left).max(140),
                    (r.bottom - r.top).max(240),
                )
            } else if let Some(r) = normal {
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

        // Lo que forzó el Modo Fantasma es temporal: se guarda la preferencia del usuario
        let undo = self.ghost_undo();
        let cfg = AppConfig {
            x,
            y,
            width: w,
            height: h,
            audio_delay_ms: self.audio_delay_ms.load(Ordering::Relaxed),
            always_on_top: self.always_on_top.load(Ordering::Relaxed) && !undo.unpin,
            opacity: undo.opacity.unwrap_or(self.opacity.load(Ordering::Relaxed)),
            volume_pct: self.local_volume_pct.load(Ordering::Relaxed),
            muted: self.muted.load(Ordering::Relaxed),
            sharpen: self.sharpen.load(Ordering::Relaxed),
            brightness: self.brightness.load(Ordering::Relaxed),
            contrast: self.contrast.load(Ordering::Relaxed),
            rotation: self.rotation.load(Ordering::Relaxed),
            mirror_h: self.mirror_h.load(Ordering::Relaxed),
            lang: self.lang(),
            dpi: Some(self.dpi()),
        };
        cfg.save();
    }

    fn ghost_undo(&self) -> GhostUndo {
        self.ghost_undo.lock().map(|u| *u).unwrap_or_default()
    }

    fn update_ghost_undo(&self, change: impl FnOnce(&mut GhostUndo)) {
        if let Ok(mut u) = self.ghost_undo.lock() {
            change(&mut u);
        }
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
        let mut undo = GhostUndo::default();
        if !state.always_on_top.swap(true, Ordering::Relaxed) {
            undo.unpin = true;
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
        let opacity = state.opacity.load(Ordering::Relaxed);
        if opacity >= 245 {
            undo.opacity = Some(opacity);
            state.opacity.store(178, Ordering::Relaxed);
            SetLayeredWindowAttributes(hwnd, 0, 178, LWA_ALPHA);
        }
        state.update_ghost_undo(|u| *u = undo);
        state.overlay_visible.store(false, Ordering::Relaxed);
        state.show_toast(s.toast_ghost_on);
    } else {
        // Dejar la ventana como estaba antes de activarlo
        let undo = state.ghost_undo();
        state.update_ghost_undo(|u| *u = GhostUndo::default());
        if undo.unpin {
            state.always_on_top.store(false, Ordering::Relaxed);
            SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
        if let Some(opacity) = undo.opacity {
            state.opacity.store(opacity, Ordering::Relaxed);
            SetLayeredWindowAttributes(hwnd, 0, opacity, LWA_ALPHA);
        }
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

/// Carpeta *Imágenes* real del usuario. Windows puede haberla movido (OneDrive, otro disco), así que
/// no se puede suponer `%USERPROFILE%\Pictures`.
fn pictures_dir() -> Option<PathBuf> {
    unsafe {
        let mut raw: *mut u16 = null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_PICTURES, KF_FLAG_DONT_VERIFY, 0, &mut raw);
        let path = (hr >= 0 && !raw.is_null()).then(|| {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, len)))
        });
        CoTaskMemFree(raw as *mut c_void);
        path.or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Pictures")))
    }
}

/// Guarda un DIB como `captura_<fecha>.bmp` en `dir`, sin pisar otra captura del mismo segundo.
fn save_bmp(dir: &Path, dib: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut copy = 1u32;
    let (path, mut file) = loop {
        let name = match copy {
            1 => format!("captura_{}.bmp", ts),
            n => format!("captura_{}_{}.bmp", ts, n),
        };
        let path = dir.join(name);
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => break (path, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && copy < 1000 => copy += 1,
            Err(e) => return Err(e),
        }
    };

    let pixel_offset = 14 + std::mem::size_of::<BitmapInfoHeader>() as u32;
    let mut header = Vec::with_capacity(14);
    header.extend_from_slice(b"BM");
    header.extend_from_slice(&(14 + dib.len() as u32).to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(&pixel_offset.to_le_bytes());
    let written = file.write_all(&header).and_then(|_| file.write_all(dib));
    if let Err(e) = written {
        // Disco lleno, unidad desconectada...: no dejar una imagen a medias
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// Copia un DIB al portapapeles.
unsafe fn copy_to_clipboard(hwnd: isize, dib: &[u8]) -> bool {
    if OpenClipboard(hwnd) == 0 {
        return false;
    }
    EmptyClipboard();
    let mut copied = false;
    let h_mem = GlobalAlloc(GMEM_MOVEABLE, dib.len());
    if h_mem != 0 {
        let ptr = GlobalLock(h_mem);
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr, dib.len());
            GlobalUnlock(h_mem);
            copied = SetClipboardData(CF_DIB, h_mem) != 0;
        }
        if !copied {
            // Solo pasa a ser de Windows si el portapapeles lo aceptó
            GlobalFree(h_mem);
        }
    }
    CloseClipboard();
    copied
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

    let copied = copy_to_clipboard(hwnd, &dib);
    let saved = match pictures_dir() {
        Some(dir) => save_bmp(&dir.join("Umbral iPhone"), &dib),
        None => Err(io::Error::from(io::ErrorKind::NotFound)),
    };
    if let Err(e) = &saved {
        eprintln!("[Captura] No se pudo guardar: {}", e);
    }

    state.show_toast(match (copied, saved.is_ok()) {
        (true, true) => s.toast_cap_copied,
        (false, true) => s.toast_cap_saved,
        (true, false) => s.toast_cap_not_saved,
        (false, false) => s.toast_cap_failed,
    });
}

unsafe fn set_opacity(hwnd: isize, state: &SharedUiState, alpha: u8) {
    state.update_ghost_undo(|u| u.opacity = None);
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
        // Un umbral.ini de versiones anteriores guardó píxeles virtuales de 96 DPI
        let k = if cfg.dpi.is_none() { system_dpi() } else { 96 };
        let (x, y) = (scale_dpi(cfg.x, k, 96), scale_dpi(cfg.y, k, 96));
        let (w, h) = (scale_dpi(cfg.width, k, 96), scale_dpi(cfg.height, k, 96));
        // Se crea oculta para ajustar tamaño y posición antes de mostrarla
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP_FRAMELESS,
            x,
            y,
            w,
            h,
            0,
            0,
            h_instance,
            null_mut(),
        );

        if hwnd == 0 {
            DeleteObject(bg_brush);
            return Err("CreateWindowExW falló".into());
        }

        let dpi = window_dpi(hwnd);
        state.dpi.store(dpi, Ordering::Relaxed);
        let saved_dpi = cfg.dpi.unwrap_or(k);
        let mut r = Rect {
            left: x,
            top: y,
            right: x + scale_dpi(w, dpi, saved_dpi),
            bottom: y + scale_dpi(h, dpi, saved_dpi),
        };
        if let Some(mi) = monitor_info(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)) {
            r = keep_on_screen(r, mi.rc_work);
        }
        SetWindowPos(
            hwnd,
            0,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOOWNERZORDER,
        );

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
        // Atender lo que la API haya recibido antes de que existiera la ventana
        PostMessageW(hwnd, WM_APP_API_CMD, 0, 0);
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
    if is_fs || IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
        // Ahora no se puede cambiar su tamaño: se hará cuando vuelva a su estado normal
        state.fit_pending.store(true, Ordering::Relaxed);
        return;
    }
    let mut r = Rect::default();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return;
    }
    let aspect = state.current_aspect();
    let min_side = scale_dpi(140, state.dpi(), 96);
    let cur_h = (r.bottom - r.top).max(scale_dpi(240, state.dpi(), 96));
    let mut new_w = ((cur_h as f64 * aspect).round() as i32).max(min_side);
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
            new_h = ((new_w as f64 / aspect).round() as i32).max(min_side);
        }
        if new_h > max_h {
            new_h = max_h;
            new_w = ((new_h as f64 * aspect).round() as i32).max(min_side);
        }
    }

    SetWindowPos(hwnd, 0, r.left, r.top, new_w, new_h, SWP_NOZORDER | SWP_NOOWNERZORDER);
}

unsafe fn toggle_always_on_top(hwnd: isize, state: &SharedUiState) {
    state.update_ghost_undo(|u| u.unpin = false);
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
        fs.normal_rect = normal_window_rect(hwnd).unwrap_or(fs.saved_rect);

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
        WM_NCCALCSIZE => {
            // Sin bordes: toda la ventana es área cliente. Al maximizar, Windows la hace un poco más
            // grande que la pantalla (cuenta con un borde que aquí no existe): se recorta al área
            // visible. El primer campo de NCCALCSIZE_PARAMS es el mismo RECT del caso simple.
            if l_param != 0 && IsZoomed(hwnd) != 0 {
                let r = &mut *(l_param as *mut Rect);
                if let Some(mi) = monitor_info(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST)) {
                    *r = mi.rc_work;
                }
            }
            0
        }
        // Windows cree que hay un marco que dibujar (el estilo permite cambiar el tamaño) y al activar
        // la ventana pintaba su borde gris clásico encima de la app
        WM_NCACTIVATE => DefWindowProcW(hwnd, msg, w_param, -1),
        WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => 0,
        WM_SETCURSOR => {
            let over = get_state().and_then(|state| {
                let mut p = Point::default();
                GetCursorPos(&mut p);
                action_at(hwnd, &state, p)
            });
            if over.is_some() {
                SetCursor(LoadCursorW(0, IDC_HAND as *const u16));
                return 1;
            }
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
        WM_SIZE => {
            // Al acoplar o maximizar cambia la proporción: hay que redibujar todo, no solo lo nuevo
            InvalidateRect(hwnd, null(), 0);
            if w_param == SIZE_RESTORED {
                if let Some(state) = get_state() {
                    if state.fit_pending.swap(false, Ordering::Relaxed) {
                        PostMessageW(hwnd, WM_APP_FIT_ASPECT, 0, 0);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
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
                            && local.y < scale_dpi(54, state.dpi(), 96).min(ch);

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

            let mut dpi = 96;
            if let Some(state) = get_state() {
                dpi = state.dpi();
                if state.overlay_visible.load(Ordering::Relaxed) {
                    let mut client = Rect::default();
                    if GetClientRect(hwnd, &mut client) != 0 {
                        let mut local = Point { x, y };
                        ScreenToClient(hwnd, &mut local);
                        let btns = compute_overlay_buttons(client.right - client.left, state.dpi());
                        if btns.bar.contains(local.x, local.y) {
                            return HTCLIENT;
                        }
                    }
                }

                let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
                if is_fs || action_at(hwnd, &state, Point { x, y }).is_some() {
                    return HTCLIENT;
                }
            }

            let mut r = Rect::default();
            GetWindowRect(hwnd, &mut r);

            let grip = scale_dpi(8, dpi, 96);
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
                let mut p = Point { x: (l_param as i32) << 16 >> 16, y: (l_param as i32) >> 16 };
                ClientToScreen(hwnd, &mut p);
                if let Some(action) = action_at(hwnd, &state, p) {
                    run_idle_action(hwnd, &state, action);
                    return 0;
                }
                if state.overlay_visible.load(Ordering::Relaxed) {
                    let x = (l_param as i32) << 16 >> 16;
                    let y = (l_param as i32) >> 16;
                    let mut client = Rect::default();
                    if GetClientRect(hwnd, &mut client) != 0 {
                        let btns = compute_overlay_buttons(client.right - client.left, state.dpi());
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
                let min_side = scale_dpi(140, get_state().map_or(96, |s| s.dpi()), 96);
                mmi.pt_min_track_size.x = min_side;
                mmi.pt_min_track_size.y = min_side;
            }
            0
        }
        WM_SIZING => {
            if l_param != 0 {
                if let Some(state) = get_state() {
                    let r = &mut *(l_param as *mut Rect);
                    let aspect = state.current_aspect();
                    let min_side = scale_dpi(140, state.dpi(), 96);
                    let w = (r.right - r.left).max(min_side) as f64;
                    let h = (r.bottom - r.top).max(min_side) as f64;

                    match w_param {
                        WMSZ_LEFT | WMSZ_RIGHT => {
                            let new_h = (w / aspect).round() as i32;
                            r.bottom = r.top + new_h.max(min_side);
                        }
                        WMSZ_TOP | WMSZ_BOTTOM => {
                            let new_w = (h * aspect).round() as i32;
                            r.right = r.left + new_w.max(min_side);
                        }
                        WMSZ_TOPLEFT | WMSZ_TOPRIGHT => {
                            let new_h = (w / aspect).round() as i32;
                            r.top = r.bottom - new_h.max(min_side);
                        }
                        WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
                            let new_h = (w / aspect).round() as i32;
                            r.bottom = r.top + new_h.max(min_side);
                        }
                        _ => {}
                    }
                    return 1;
                }
            }
            0
        }
        WM_DPICHANGED => {
            // La ventana pasó a una pantalla con otra escala: conservar su tamaño aparente
            if let Some(state) = get_state() {
                state.dpi.store((w_param & 0xFFFF) as u32, Ordering::Relaxed);
                // `try_lock`: este aviso también llega desde dentro de `toggle_fullscreen`, que ya
                // fija el rectángulo correcto por su cuenta.
                let windowed = state.fullscreen.try_lock().is_ok_and(|f| !f.active);
                if windowed && l_param != 0 {
                    let r = &*(l_param as *const Rect);
                    SetWindowPos(
                        hwnd,
                        0,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOOWNERZORDER,
                    );
                }
                InvalidateRect(hwnd, null(), 0);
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
                let (cmds, up_to) = state.take_api_commands();
                for cmd in cmds {
                    match cmd {
                        ApiCommand::Pin(sw) => {
                            if sw.changes(state.always_on_top.load(Ordering::Relaxed)) {
                                toggle_always_on_top(hwnd, &state);
                            } else {
                                // Ya estaba así, quizá por el Modo Fantasma: ahora es a pedido
                                state.update_ghost_undo(|u| u.unpin = false);
                            }
                        }
                        ApiCommand::Ghost(sw) => {
                            if sw.changes(state.ghost_mode.load(Ordering::Relaxed)) {
                                toggle_ghost_mode(hwnd, &state);
                            }
                        }
                        ApiCommand::Fullscreen(sw) => {
                            let is_fs = state.fullscreen.lock().map(|f| f.active).unwrap_or(false);
                            if sw.changes(is_fs) {
                                toggle_fullscreen(hwnd, &state);
                            }
                        }
                        ApiCommand::Opacity(a) => set_opacity(hwnd, &state, a),
                        ApiCommand::RotateDelta(d) => state.rotate_step(hwnd, d),
                        ApiCommand::SetRotation(r) => {
                            state.rotation.store(r % 4, Ordering::Relaxed);
                            state.rotate_step(hwnd, 0);
                        }
                        ApiCommand::Mirror(sw) => {
                            if sw.changes(state.mirror_h.load(Ordering::Relaxed)) {
                                state.toggle_mirror(hwnd);
                            }
                        }
                        ApiCommand::Sharpen(sw) => {
                            if sw.changes(state.sharpen.load(Ordering::Relaxed)) {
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
                            // Contestar antes: cerrar puede tardar y ya no hay estado que esperar
                            state.api_commands_done(up_to);
                            DestroyWindow(hwnd);
                        }
                    }
                }
                state.api_commands_done(up_to);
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
                } else if w_param == VK_RETURN {
                    if let Some(action) = state.idle_action() {
                        run_idle_action(hwnd, &state, action);
                    }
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
                // Ya no se atenderá nada más: que la API no se quede esperando
                state.hwnd.store(0, Ordering::Relaxed);
                state.api_commands_done(u64::MAX);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

/// Posición de muestreo en un eje: índice del primer píxel (`<= len - 2`) y peso 0..=256 del segundo.
/// Los pesos van repetidos por canal, `[256-w; 4] + [w; 4]`, listos para cargar en un registro SSE2.
#[derive(Clone, Copy)]
struct Sample {
    pos: usize,
    weights: [u16; 8],
}

impl Sample {
    fn new(pos: usize, w: u16) -> Self {
        let i = 256 - w;
        Sample { pos, weights: [i, i, i, i, w, w, w, w] }
    }
}

/// Reparte `dst` muestras uniformes a lo largo de `src` píxeles, de extremo a extremo.
fn sample_axis(src: usize, dst: usize, reversed: bool) -> Vec<Sample> {
    let step = (((src - 1) as u64) << 16) / (dst.max(2) - 1) as u64;
    (0..dst)
        .map(|d| {
            let fp = (if reversed { dst - 1 - d } else { d }) as u64 * step;
            let pos = (fp >> 16) as usize;
            if pos >= src - 1 {
                Sample::new(src - 2, 256)
            } else {
                Sample::new(pos, ((fp >> 8) & 0xFF) as u16)
            }
        })
        .collect()
}

/// Bloque de 2x2 píxeles BGRA del origen: los dos de arriba y los dos de abajo.
type Quad<'a> = (&'a [u8; 8], &'a [u8; 8]);

/// Interpola un píxel. Referencia exacta de `bilinear_pair`, y ruta para procesadores no x64.
#[inline(always)]
fn bilinear_one((top, bottom): Quad, wx: &Sample, wy: &Sample) -> [u8; 4] {
    let (ix, x) = (wx.weights[0] as u32, wx.weights[4] as u32);
    let (iy, y) = (wy.weights[0] as u32, wy.weights[4] as u32);
    let mut out = [255u8; 4];
    for c in 0..3 {
        let t = top[c] as u32 * ix + top[c + 4] as u32 * x;
        let b = bottom[c] as u32 * ix + bottom[c + 4] as u32 * x;
        out[c] = ((t * iy + b * y + 32768) >> 16) as u8;
    }
    out
}

/// Interpola dos píxeles a la vez con SSE2 (presente en todo Windows x64). Mismo resultado, bit a bit.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn bilinear_pair(q: [Quad; 2], wx: [&Sample; 2], wy: [&Sample; 2]) -> [u8; 8] {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 es parte de x86_64; todas las cargas son de arreglos del tamaño exacto y sin
    // requisito de alineación.
    unsafe {
        let zero = _mm_setzero_si128();
        let weights = |s: &Sample| _mm_loadu_si128(s.weights.as_ptr() as *const __m128i);
        let (x0, x1) = (weights(wx[0]), weights(wx[1]));
        // Horizontal: p0*(256-w) + p1*w. Cabe en 16 bits sin signo (255*256).
        let horizontal = |a: &[u8; 8], b: &[u8; 8]| {
            let load = |p: &[u8; 8]| _mm_unpacklo_epi8(_mm_loadl_epi64(p.as_ptr() as *const __m128i), zero);
            let (a, b) = (_mm_mullo_epi16(load(a), x0), _mm_mullo_epi16(load(b), x1));
            _mm_add_epi16(_mm_unpacklo_epi64(a, b), _mm_unpackhi_epi64(a, b))
        };
        let top = horizontal(q[0].0, q[1].0);
        let bottom = horizontal(q[0].1, q[1].1);
        // Vertical, en 32 bits exactos
        let (y0, y1) = (weights(wy[0]), weights(wy[1]));
        let (wt, wb) = (_mm_unpacklo_epi64(y0, y1), _mm_unpackhi_epi64(y0, y1));
        let (tl, th) = (_mm_mullo_epi16(top, wt), _mm_mulhi_epu16(top, wt));
        let (bl, bh) = (_mm_mullo_epi16(bottom, wb), _mm_mulhi_epu16(bottom, wb));
        let half = _mm_set1_epi32(32768);
        let blend = |a: __m128i, b: __m128i| {
            _mm_srli_epi32(_mm_add_epi32(_mm_add_epi32(a, b), half), 16)
        };
        let lo = blend(_mm_unpacklo_epi16(tl, th), _mm_unpacklo_epi16(bl, bh));
        let hi = blend(_mm_unpackhi_epi16(tl, th), _mm_unpackhi_epi16(bl, bh));
        let px = _mm_packus_epi16(_mm_packs_epi32(lo, hi), zero);
        let px = _mm_or_si128(px, _mm_set1_epi32(0xFF00_0000u32 as i32));
        (_mm_cvtsi128_si64(px) as u64).to_le_bytes()
    }
}

/// Rellena una fila del destino. `quad(i)` entrega el bloque del origen para la columna `i`, y
/// `wx(i)` / `wy(i)` sus pesos.
#[inline(always)]
fn fill_row<'a>(
    dst_row: &mut [u8],
    quad: impl Fn(usize) -> Quad<'a>,
    wx: impl Fn(usize) -> &'a Sample,
    wy: impl Fn(usize) -> &'a Sample,
) {
    let mut done = 0usize;
    #[cfg(target_arch = "x86_64")]
    for pair in dst_row.chunks_exact_mut(8) {
        let i = done;
        pair.copy_from_slice(&bilinear_pair([quad(i), quad(i + 1)], [wx(i), wx(i + 1)], [wy(i), wy(i + 1)]));
        done += 2;
    }
    for (i, px) in dst_row.chunks_exact_mut(4).enumerate().skip(done) {
        px.copy_from_slice(&bilinear_one(quad(i), wx(i), wy(i)));
    }
}

/// Escalador bilineal HD con soporte integrado de rotación (0/90/180/270°) y espejo horizontal.
/// Requiere `src_w >= 2` y `src_h >= 2`. Las imágenes grandes se reparten entre varios núcleos.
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

    let sideways = rot % 2 == 1;
    // Qué eje del origen recorre cada columna y cada fila del destino, y en qué sentido
    let (along_x, along_y) = match rot {
        0 => (sample_axis(src_w, dst_w, mirror_h), sample_axis(src_h, dst_h, false)),
        1 => (sample_axis(src_h, dst_w, !mirror_h), sample_axis(src_w, dst_h, false)), // +90° horario
        2 => (sample_axis(src_w, dst_w, !mirror_h), sample_axis(src_h, dst_h, true)),  // 180°
        _ => (sample_axis(src_h, dst_w, mirror_h), sample_axis(src_w, dst_h, true)),   // 270°
    };
    let stride = src_w * 4;
    assert!(src.len() >= stride * src_h);
    // Bloque 2x2 cuya esquina superior izquierda es (x, y)
    let quad_at = |x: usize, y: usize| -> Quad {
        let at = |o: usize| src[o..].first_chunk::<8>().expect("muestra dentro de la imagen");
        let o = y * stride + x * 4;
        (at(o), at(o + stride))
    };

    let fill = |first_row: usize, rows: &mut [u8]| {
        for (dy, dst_row) in rows.chunks_exact_mut(dst_w * 4).enumerate() {
            let v = &along_y[first_row + dy];
            if sideways {
                // Rotado, cada fila del destino es una columna del origen
                fill_row(dst_row, |i| quad_at(v.pos, along_x[i].pos), |_| v, |i| &along_x[i]);
            } else {
                fill_row(dst_row, |i| quad_at(along_x[i].pos, v.pos), |i| &along_x[i], |_| v);
            }
        }
    };

    // Por debajo de ~0,9 Mpx repartir el trabajo cuesta más de lo que ahorra
    let workers = if dst_w * dst_h < 900_000 { 1 } else { paint_workers() };
    let band = dst_h.div_ceil(workers);
    std::thread::scope(|scope| {
        let mut bands = dst.chunks_mut(band * dst_w * 4).enumerate();
        let own = bands.next();
        for (i, rows) in bands {
            let fill = &fill;
            scope.spawn(move || fill(i * band, rows));
        }
        if let Some((_, rows)) = own {
            fill(0, rows);
        }
    });
}

/// Núcleos que puede usar el dibujo (se deja margen para el decodificador y otras apps).
fn paint_workers() -> usize {
    static COUNT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *COUNT.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        (cores / 2).clamp(1, 4)
    })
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
    dst.clear();
    dst.extend_from_slice(src);
    if w < 3 || h < 3 {
        return;
    }
    let stride = w * 4;
    let inner = stride - 8; // sin la primera ni la última columna

    for y in 1..h - 1 {
        let row = y * stride;
        let center = &src[row + 4..][..inner];
        let left = &src[row..][..inner];
        let right = &src[row + 8..][..inner];
        let up = &src[row - stride + 4..][..inner];
        let down = &src[row + stride + 4..][..inner];
        let out = &mut dst[row + 4..][..inner];
        // Unsharp mask ligero: centro + 3/32 * (4*centro - vecinos). Todo cabe en 16 bits, lo que
        // permite al compilador procesar muchos canales a la vez. El alfa (255 constante) no cambia.
        for i in 0..inner {
            let c = center[i] as i16;
            let sum = left[i] as i16 + right[i] as i16 + up[i] as i16 + down[i] as i16;
            out[i] = (c + (((c * 4 - sum) * 3) >> 5)).clamp(0, 255) as u8;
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

/// Dónde dibujar un video de `vw`x`vh` dentro de un área de `cw`x`ch` sin deformarlo:
/// `(x, y, ancho, alto)`. Si el área ya tiene su proporción, salvo el redondeo a píxeles, la llena.
fn fit_video(cw: i32, ch: i32, vw: i32, vh: i32) -> (i32, i32, i32, i32) {
    const ROUNDING: i32 = 2;
    let scale = (cw as f64 / vw as f64).min(ch as f64 / vh as f64);
    let w = ((vw as f64 * scale).round() as i32).max(2).min(cw);
    let h = ((vh as f64 * scale).round() as i32).max(2).min(ch);
    if cw - w <= ROUNDING && ch - h <= ROUNDING {
        return (0, 0, cw, ch);
    }
    ((cw - w) / 2, (ch - h) / 2, w, h)
}

unsafe fn paint_scene(hdc: isize, cw: i32, ch: i32, state: &SharedUiState) {
    let mut drew_video = false;
    let frame_opt = state.latest_frame.lock().ok().and_then(|g| g.clone());

    if let Some(frame) = frame_opt {
        let fw = frame.width as i32;
        let fh = frame.height as i32;
        if fw > 1 && fh > 1 && frame.bgra.len() >= (fw as usize * fh as usize * 4) {
            let rot = state.rotation.load(Ordering::Relaxed);
            let mirror = state.mirror_h.load(Ordering::Relaxed);
            let (eff_fw, eff_fh) = if rot % 2 == 1 { (fh, fw) } else { (fw, fh) };

            // Pantalla completa, maximizada o acoplada con Win+flechas: franjas negras, no estirar
            let (dst_x, dst_y, dst_w, dst_h) = fit_video(cw, ch, eff_fw, eff_fh);
            if (dst_w, dst_h) != (cw, ch) {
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
        paint_toast(hdc, cw, ch, state.dpi(), &txt);
    }
}

unsafe fn paint_floating_bar(hdc: isize, cw: i32, state: &SharedUiState) {
    let z = |v: i32| scale_dpi(v, state.dpi(), 96);
    let btns = compute_overlay_buttons(cw, state.dpi());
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
        z(14),
        z(14),
    );

    let font_face = to_wide("Segoe UI");
    let btn_font = CreateFontW(
        -z(12), 0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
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
        RoundRect(hdc, r.left, r.top, r.right, r.bottom, z(10), z(10));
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

unsafe fn paint_toast(hdc: isize, cw: i32, ch: i32, dpi: u32, text: &str) {
    let z = |v: i32| scale_dpi(v, dpi, 96);
    SetBkMode(hdc, TRANSPARENT);
    let tw = (cw - z(24)).clamp(z(110), z(260));
    let th = z(28);
    let x0 = (cw - tw) / 2;
    let y0 = (ch - th - z(26)).max(z(48));

    let br = CreateSolidBrush(rgb(18, 24, 34));
    let pen = CreatePen(PS_SOLID, 1, rgb(56, 217, 185));
    let old_br = SelectObject(hdc, br);
    let old_pen = SelectObject(hdc, pen);
    RoundRect(hdc, x0, y0, x0 + tw, y0 + th, z(14), z(14));

    let font_face = to_wide("Segoe UI");
    let f = CreateFontW(
        -z(12), 0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let old_font = SelectObject(hdc, f);
    SetTextColor(hdc, rgb(240, 250, 248));
    let mut r = Rect {
        left: x0 + z(6),
        top: y0,
        right: x0 + tw - z(6),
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

/// Medidas de la pantalla de espera que comparten el dibujo y los clics.
struct WaitingLayout {
    compact: bool,
    pad: i32,
    phone: Rect,
    /// Recuadro con el nombre del receptor, que también hace de botón.
    card: Rect,
}

fn waiting_layout(cw: i32, ch: i32, dpi: u32) -> WaitingLayout {
    let z = |v: i32| scale_dpi(v, dpi, 96);
    let compact = cw < z(250) || ch < z(430);
    let pad = if compact { z(14) } else { z(24) };
    let top = (ch / 2 - if compact { z(115) } else { z(190) }).max(z(48));
    let (phone_w, phone_h) = if compact { (z(42), z(72)) } else { (z(62), z(108)) };
    let left = cw / 2 - phone_w / 2;
    let phone = Rect { left, top, right: left + phone_w, bottom: top + phone_h };
    let card_top = phone.bottom + if compact { z(54) } else { z(84) };
    let card_h = if compact { z(34) } else { z(44) };
    let card = Rect { left: pad, top: card_top, right: cw - pad, bottom: card_top + card_h };
    WaitingLayout { compact, pad, phone, card }
}

/// El botón de la pantalla de espera, si `screen` (coordenadas de pantalla) cae sobre él.
unsafe fn action_at(hwnd: isize, state: &SharedUiState, screen: Point) -> Option<IdleAction> {
    let action = state.idle_action()?;
    let (mut client, mut p) = (Rect::default(), screen);
    GetClientRect(hwnd, &mut client);
    ScreenToClient(hwnd, &mut p);
    waiting_layout(client.right, client.bottom, state.dpi())
        .card
        .contains(p.x, p.y)
        .then_some(action)
}

unsafe fn run_idle_action(hwnd: isize, state: &Arc<SharedUiState>, action: IdleAction) {
    if state.action_running.swap(true, Ordering::Relaxed) {
        return;
    }
    match action {
        IdleAction::ChooseFairplay => {
            if let Some(Err(e)) = choose_dll(hwnd).map(|path| crate::fairplay::install(&path)) {
                eprintln!("[FairPlay] No se pudo usar el archivo elegido: {}", e);
                state.show_toast_for(tr(state.lang()).toast_fairplay_bad, Duration::from_secs(5));
            }
            state.action_running.store(false, Ordering::Relaxed);
        }
        // Windows pide permiso de administrador: que la ventana no se congele mientras tanto
        IdleAction::AllowFirewall => {
            let ui = state.clone();
            std::thread::spawn(move || {
                if !crate::firewall::ask_to_allow_us() {
                    ui.show_toast(tr(ui.lang()).toast_firewall_denied);
                }
                ui.action_running.store(false, Ordering::Relaxed);
            });
        }
    }
}

/// Diálogo de Windows para elegir la DLL. `None` si se canceló.
unsafe fn choose_dll(owner: isize) -> Option<PathBuf> {
    const OFN_HIDEREADONLY: u32 = 0x4;
    const OFN_NOCHANGEDIR: u32 = 0x8;
    const OFN_PATHMUSTEXIST: u32 = 0x800;
    const OFN_FILEMUSTEXIST: u32 = 0x1000;
    // Pares "texto\0patrón\0", con un cero más al final
    let filter = to_wide("fairplay.dll\0*.dll\0");
    let mut file = [0u16; 1024];
    let mut ofn: OpenFileNameW = std::mem::zeroed();
    ofn.size = std::mem::size_of::<OpenFileNameW>() as u32;
    ofn.owner = owner;
    ofn.filter = filter.as_ptr();
    ofn.file = file.as_mut_ptr();
    ofn.max_file = file.len() as u32;
    ofn.flags = OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST;
    if GetOpenFileNameW(&mut ofn) == 0 {
        return None;
    }
    let len = file.iter().position(|c| *c == 0)?;
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

unsafe fn paint_waiting_screen(hdc: isize, cw: i32, ch: i32, state: &SharedUiState) {
    let s = tr(state.lang());
    let z = |v: i32| scale_dpi(v, state.dpi(), 96);
    let action = state.idle_action();
    let WaitingLayout { compact, pad, phone, card } = waiting_layout(cw, ch, state.dpi());
    let wait_bg = CreateSolidBrush(rgb(10, 12, 18));
    FillRect(hdc, &Rect { left: 0, top: 0, right: cw, bottom: ch }, wait_bg);
    DeleteObject(wait_bg);
    SetBkMode(hdc, TRANSPARENT);

    let font_face = to_wide("Segoe UI");

    let title_font = CreateFontW(
        if compact { -z(18) } else { -z(24) },
        0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let badge_font = CreateFontW(
        if compact { -z(11) } else { -z(13) },
        0, 0, 0, FW_MEDIUM, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let url_font = CreateFontW(
        if compact { -z(14) } else { -z(18) },
        0, 0, 0, FW_SEMIBOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let body_font = CreateFontW(
        if compact { -z(11) } else { -z(13) },
        0, 0, 0, FW_NORMAL, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );

    let center_x = cw / 2;
    let phone_br = CreateSolidBrush(rgb(18, 25, 38));
    let phone_pen = CreatePen(PS_SOLID, z(2), rgb(56, 217, 185));
    let old_br = SelectObject(hdc, phone_br);
    let old_pen = SelectObject(hdc, phone_pen);
    RoundRect(hdc, phone.left, phone.top, phone.right, phone.bottom, z(16), z(16));

    let isl_w = (phone.right - phone.left) / 3;
    let isl_h = if compact { z(4) } else { z(6) };
    let isl_br = CreateSolidBrush(rgb(10, 12, 18));
    let isl_pen = CreatePen(PS_SOLID, 1, rgb(32, 42, 60));
    SelectObject(hdc, isl_br);
    SelectObject(hdc, isl_pen);
    let isl_y = phone.top + z(8);
    RoundRect(hdc, center_x - isl_w / 2, isl_y, center_x + isl_w / 2, isl_y + isl_h, z(4), z(4));

    // Con algo que resolver, el recuadro es un botón
    let (card_fill, card_edge, card_ink) = if action.is_some() {
        (rgb(56, 217, 185), rgb(56, 217, 185), rgb(8, 24, 22))
    } else {
        (rgb(18, 24, 34), rgb(42, 64, 78), rgb(74, 232, 185))
    };
    let card_br = CreateSolidBrush(card_fill);
    let card_pen = CreatePen(PS_SOLID, 1, card_edge);
    SelectObject(hdc, card_br);
    SelectObject(hdc, card_pen);
    RoundRect(hdc, card.left, card.top, card.right, card.bottom, z(12), z(12));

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
        top: phone.bottom + z(12),
        right: cw - pad,
        bottom: phone.bottom + z(44),
    };
    let title_txt = to_wide("Umbral iPhone");
    DrawTextW(hdc, title_txt.as_ptr(), -1, &mut r_title, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);

    SelectObject(hdc, badge_font);
    SetTextColor(hdc, rgb(125, 195, 255));
    let status = state.status_text.lock().map(|st| st.clone()).unwrap_or_default();
    let status_w = to_wide(&status);
    let mut r_status = Rect {
        left: pad,
        top: phone.bottom + if compact { z(34) } else { z(46) },
        right: cw - pad,
        bottom: card.top - z(4),
    };
    DrawTextW(hdc, status_w.as_ptr(), -1, &mut r_status, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);

    SelectObject(hdc, url_font);
    SetTextColor(hdc, card_ink);
    let banner_w = to_wide(&action.map_or_else(|| state.display_banner(), |a| a.label(s).to_string()));
    let mut r_url = Rect {
        left: card.left + z(8),
        top: card.top,
        right: card.right - z(8),
        bottom: card.bottom,
    };
    DrawTextW(hdc, banner_w.as_ptr(), -1, &mut r_url, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

    if !compact {
        SelectObject(hdc, body_font);
        SetTextColor(hdc, rgb(160, 170, 188));
        let guide = to_wide(s.guide_body);
        let mut r_guide = Rect {
            left: pad,
            top: card.bottom + z(18),
            right: cw - pad,
            bottom: ch - z(28),
        };
        DrawTextW(hdc, guide.as_ptr(), -1, &mut r_guide, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);

        SetTextColor(hdc, rgb(92, 102, 122));
        let version = to_wide(concat!("v", env!("CARGO_PKG_VERSION")));
        let mut r_version = Rect { left: pad, top: ch - z(24), right: cw - pad, bottom: ch - z(6) };
        DrawTextW(hdc, version.as_ptr(), -1, &mut r_version, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    SelectObject(hdc, old_font);
    DeleteObject(title_font);
    DeleteObject(badge_font);
    DeleteObject(url_font);
    DeleteObject(body_font);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(len: usize) -> Vec<u8> {
        let mut seed = 987654321u32;
        let mut v: Vec<u8> = (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        v.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        v
    }

    /// Fórmula original del escalador (sin rotación), píxel a píxel.
    fn reference_scale(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let (xs, ys) = (sample_axis(sw, dw, false), sample_axis(sh, dh, false));
        for y in &ys {
            for x in &xs {
                let (wx, wy) = (x.weights[4] as u32, y.weights[4] as u32);
                let at = |dx: usize, dy: usize, c: usize| src[((y.pos + dy) * sw + x.pos + dx) * 4 + c] as u32;
                for c in 0..3 {
                    let v = at(0, 0, c) * (256 - wx) * (256 - wy)
                        + at(1, 0, c) * wx * (256 - wy)
                        + at(0, 1, c) * (256 - wx) * wy
                        + at(1, 1, c) * wx * wy;
                    out.push(((v + 32768) >> 16) as u8);
                }
                out.push(255);
            }
        }
        out
    }

    #[test]
    fn fast_scaler_matches_reference_exactly() {
        let (sw, sh) = (97, 211);
        let src = noise(sw * sh * 4);
        let mut out = Vec::new();
        for (dw, dh) in [(35, 76), (140, 304), (97, 100), (2, 2), (50, 211), (700, 1500)] {
            scale_bgra_transformed(&src, sw, sh, &mut out, dw, dh, 0, false);
            assert!(out == reference_scale(&src, sw, sh, dw, dh), "{}x{}", dw, dh);
        }
    }

    #[test]
    fn rotations_and_mirror_place_every_pixel() {
        let (w, h) = (7usize, 5usize);
        let src = noise(w * h * 4);
        let px = |x: usize, y: usize| src[(y * w + x) * 4..][..4].to_vec();
        for rot in 0..4u8 {
            for mirror in [false, true] {
                let (dw, dh) = if rot % 2 == 1 { (h, w) } else { (w, h) };
                let mut out = Vec::new();
                scale_bgra_transformed(&src, w, h, &mut out, dw, dh, rot, mirror);
                for dy in 0..dh {
                    for dx in 0..dw {
                        let mx = if mirror { dw - 1 - dx } else { dx };
                        let want = match rot {
                            0 => px(mx, dy),
                            1 => px(dy, h - 1 - mx),
                            2 => px(w - 1 - mx, h - 1 - dy),
                            _ => px(w - 1 - dy, mx),
                        };
                        assert_eq!(out[(dy * dw + dx) * 4..][..4], want[..], "rot {} espejo {} ({},{})", rot, mirror, dx, dy);
                    }
                }
            }
        }
    }

    #[test]
    fn sharpen_matches_original_formula() {
        let (w, h) = (61usize, 23usize);
        let src = noise(w * h * 4);
        let mut out = Vec::new();
        apply_hd_sharpen(&src, &mut out, w, h);
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let i = (y * w + x) * 4 + c;
                    let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1 || c == 3;
                    let want = if edge {
                        src[i]
                    } else {
                        let k = src[i] as i32;
                        let n = src[i - 4] as i32 + src[i + 4] as i32 + src[i - w * 4] as i32 + src[i + w * 4] as i32;
                        (k + (((k * 4 - n) * 3) >> 5)).clamp(0, 255) as u8
                    };
                    assert_eq!(out[i], want);
                }
            }
        }
    }

    #[test]
    fn video_is_never_stretched() {
        // Ventana con la proporción del video, salvo el redondeo: sin franjas
        for h in [240, 333, 780, 1051, 2160] {
            let w = (h as f64 * 998.0 / 2160.0).round() as i32;
            assert_eq!(fit_video(w, h, 998, 2160), (0, 0, w, h));
        }
        // Media pantalla (Win+flecha), maximizada y horizontal: centrado y con su proporción
        for (cw, ch, vw, vh) in [(960, 1040, 998, 2160), (1920, 1040, 998, 2160), (960, 1040, 2160, 998), (1920, 1080, 2160, 998)] {
            let (x, y, w, h) = fit_video(cw, ch, vw, vh);
            assert!(w == cw || h == ch, "debe tocar dos bordes");
            assert!(x >= 0 && y >= 0 && x + w <= cw && y + h <= ch);
            assert!(((cw - w) / 2 - x).abs() <= 1 && ((ch - h) / 2 - y).abs() <= 1, "centrado");
            let error = (w as f64 / h as f64) / (vw as f64 / vh as f64) - 1.0;
            assert!(error.abs() < 0.003, "{}x{}: deformado {:.4}", w, h, error);
        }
        // Tamaños mínimos (ventana recién creada o minimizada): no debe fallar
        assert_eq!(fit_video(1, 1, 998, 2160), (0, 0, 1, 1));
    }

    #[test]
    fn switches_only_change_what_is_needed() {
        assert!(Switch::On.changes(false) && !Switch::On.changes(true));
        assert!(Switch::Off.changes(true) && !Switch::Off.changes(false));
        assert!(Switch::Toggle.changes(true) && Switch::Toggle.changes(false));
    }

    #[test]
    fn screenshots_do_not_overwrite_each_other_and_report_failures() {
        let dir = std::env::temp_dir().join(format!("umbral_captura_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let dib = vec![7u8; std::mem::size_of::<BitmapInfoHeader>() + 64];
        let paths: Vec<PathBuf> = (0..3).map(|_| save_bmp(&dir, &dib).unwrap()).collect();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3, "{:?}", paths);
        let bytes = fs::read(&paths[2]).unwrap();
        assert_eq!(&bytes[..2], b"BM");
        assert_eq!(u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize, bytes.len());
        assert_eq!(u32::from_le_bytes(bytes[10..14].try_into().unwrap()), 54);
        assert_eq!(bytes[14..], dib[..]);
        // Un archivo donde debería ir la carpeta: el fallo se informa
        assert!(save_bmp(&paths[0], &dib).is_err());
        fs::remove_dir_all(&dir).unwrap();
        assert!(pictures_dir().is_some_and(|d| d.is_absolute()));
    }

    #[test]
    fn dpi_scaling_is_identity_at_100_percent() {
        for v in [-24, -1, 0, 1, 7, 30, 224, 3840] {
            assert_eq!(scale_dpi(v, 96, 96), v);
        }
        assert_eq!(scale_dpi(30, 144, 96), 45);
        assert_eq!(scale_dpi(-12, 144, 96), -18);
        assert_eq!(scale_dpi(1080, 96, 192), 540);
    }

    #[test]
    fn window_is_brought_back_only_when_out_of_sight() {
        let work = Rect { left: 0, top: 0, right: 1920, bottom: 1040 };
        let rect = |l, t, w, h| Rect { left: l, top: t, right: l + w, bottom: t + h };
        let pos = |r: Rect| (r.left, r.top, r.right - r.left, r.bottom - r.top);
        assert_eq!(pos(keep_on_screen(rect(120, 60, 360, 780), work)), (120, 60, 360, 780));
        assert_eq!(pos(keep_on_screen(rect(-200, 60, 360, 780), work)), (-200, 60, 360, 780));
        assert_eq!(pos(keep_on_screen(rect(-2000, -1000, 360, 780), work)), (780, 130, 360, 780));
        assert_eq!(pos(keep_on_screen(rect(1900, 60, 360, 780), work)), (780, 130, 360, 780));
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn GetPixel(hdc: isize, x: i32, y: i32) -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetLayeredWindowAttributes(hwnd: isize, key: *mut u32, alpha: *mut u8, flags: *mut u32) -> i32;
        fn SendMessageW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
    }

    const RED: u32 = 0x0000FF; // COLORREF: 0x00BBGGRR
    const GREEN: u32 = 0x00FF00;
    const BLUE: u32 = 0xFF0000;
    const WHITE: u32 = 0xFFFFFF;
    const BLACK: u32 = 0x000000;

    /// Cuadro liso con una esquina de cada color.
    fn quadrants(w: usize, h: usize) -> DecodedFrame {
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                bgra.extend_from_slice(match (x < w / 2, y < h / 2) {
                    (true, true) => &[0, 0, 255, 255],
                    (false, true) => &[0, 255, 0, 255],
                    (true, false) => &[255, 0, 0, 255],
                    (false, false) => &[255, 255, 255, 255],
                });
            }
        }
        DecodedFrame { width: w as u32, height: h as u32, bgra }
    }

    /// La ventana real, vista desde fuera.
    struct RealWindow(isize);

    impl RealWindow {
        fn outer(&self) -> Rect {
            let mut r = Rect::default();
            unsafe { GetWindowRect(self.0, &mut r) };
            r
        }

        /// Área cliente en coordenadas de pantalla: `(x, y, ancho, alto)`.
        fn client(&self) -> (i32, i32, i32, i32) {
            let (mut r, mut p) = (Rect::default(), Point::default());
            unsafe {
                GetClientRect(self.0, &mut r);
                ClientToScreen(self.0, &mut p);
            }
            (p.x, p.y, r.right, r.bottom)
        }

        fn monitor(&self) -> MonitorInfo {
            unsafe { monitor_info(MonitorFromWindow(self.0, MONITOR_DEFAULTTONEAREST)).unwrap() }
        }

        fn alpha(&self) -> u8 {
            let mut a = 0;
            unsafe { GetLayeredWindowAttributes(self.0, null_mut(), &mut a, null_mut()) };
            a
        }

        fn is_topmost(&self) -> bool {
            const WS_EX_TOPMOST: i32 = 0x8;
            unsafe { GetWindowLongW(self.0, GWL_EXSTYLE) & WS_EX_TOPMOST != 0 }
        }

        /// Colores de los primeros 12 px desde cada borde, a media altura y a medio ancho.
        fn edges(&self) -> Vec<u32> {
            let (_, _, w, h) = self.client();
            unsafe {
                let dc = GetDC(self.0);
                let mut all = Vec::new();
                for i in 0..12 {
                    for (x, y) in [(i, h * 2 / 3), (w - 1 - i, h * 2 / 3), (w / 2, i), (w / 2, h - 1 - i)] {
                        all.push(GetPixel(dc, x, y));
                    }
                }
                ReleaseDC(self.0, dc);
                all
            }
        }

        /// Lo que Windows cree que hay bajo un punto del área cliente.
        fn hit(&self, x: i32, y: i32) -> isize {
            let (left, top, ..) = self.client();
            let packed = ((top + y) << 16 | (left + x) & 0xFFFF) as isize;
            unsafe { SendMessageW(self.0, WM_NCHITTEST, 0, packed) }
        }

        /// Colores a 3 px de cada esquina del rectángulo (dentro del área cliente).
        fn corners(&self, (x, y, w, h): (i32, i32, i32, i32)) -> [u32; 4] {
            unsafe {
                let dc = GetDC(self.0);
                let c = [(3, 3), (w - 4, 3), (3, h - 4), (w - 4, h - 4)].map(|(dx, dy)| GetPixel(dc, x + dx, y + dy));
                ReleaseDC(self.0, dc);
                c
            }
        }
    }

    /// Reintenta hasta 5 s: la ventana se dibuja y se ajusta por su cuenta.
    fn eventually<T: std::fmt::Debug>(what: &str, mut state: impl FnMut() -> T, ok: impl Fn(&T) -> bool) {
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            let now = state();
            if ok(&now) {
                return;
            }
            assert!(Instant::now() < limit, "{}: {:?}", what, now);
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    #[test]
    #[ignore = "abre una ventana: corre en el CI con --include-ignored"]
    fn the_real_window_behaves() {
        const WM_SYSCOMMAND: u32 = 0x0112;
        const SC_MAXIMIZE: usize = 0xF030;
        const SC_RESTORE: usize = 0xF120;
        const SC_MINIMIZE: usize = 0xF020;
        let all = [RED, GREEN, BLUE, WHITE];

        enable_dpi_awareness();
        let cfg = AppConfig { x: 60, y: 40, width: 200, height: 400, opacity: 255, always_on_top: false, ..AppConfig::default() };
        let running = Arc::new(AtomicBool::new(true));
        let name = Arc::new(Mutex::new("Prueba".to_string()));
        let ui = SharedUiState::new(name, None, running.clone(), Arc::default(), Arc::default(), Arc::default(), cfg);
        let window_ui = ui.clone();
        let window = std::thread::spawn(move || run_window_loop(window_ui));
        eventually("no se abrió la ventana", || ui.hwnd.load(Ordering::Relaxed), |h| *h != 0);
        let hwnd = ui.hwnd.load(Ordering::Relaxed);
        let win = RealWindow(hwnd);
        let system = |command: usize| unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, command, 0) };
        let api = |cmd: ApiCommand| {
            ui.send_api_command(cmd);
            ui.wait_api_commands(Duration::from_secs(5));
        };
        let shape = |win: &RealWindow| {
            let (_, _, w, h) = win.client();
            w as f64 / h as f64
        };

        // Al frente: los colores se leen de la pantalla, y en el CI hay una terminal abierta que puede taparla
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };

        // El marco gris clásico de Windows no debe pintarse encima de la app en ningún momento
        const BACKGROUND: u32 = 0x120C0A;
        eventually("pantalla de espera", || win.edges(), |e| e.iter().all(|c| *c == BACKGROUND));
        for (what, msg, w_param) in [
            ("al desactivarse", WM_NCACTIVATE, 0),
            ("al activarse", WM_NCACTIVATE, 1),
            ("al redibujar el marco", WM_NCPAINT, 1),
        ] {
            unsafe { SendMessageW(hwnd, msg, w_param, 0) };
            let edges = win.edges();
            assert!(edges.iter().all(|c| *c == BACKGROUND), "marco {}: {:06X?}", what, edges);
        }

        // Un problema con solución convierte el recuadro en botón; resuelto, vuelve a mover la ventana
        let (_, _, w, h) = win.client();
        let card = waiting_layout(w, h, ui.dpi()).card;
        let (x, y) = ((card.left + card.right) / 2, card.bottom - 3);
        let pixel = || unsafe {
            let dc = GetDC(hwnd);
            let c = GetPixel(dc, x, y);
            ReleaseDC(hwnd, dc);
            c
        };
        assert_eq!(win.hit(x, y), HTCAPTION);
        ui.report_issue(Issue::Firewall);
        eventually("botón", pixel, |c| *c == rgb(56, 217, 185));
        assert_eq!((win.hit(x, y), win.hit(x, card.bottom + 20)), (HTCLIENT, HTCAPTION));
        ui.resolve_issue(&Issue::Firewall);
        eventually("recuadro normal", pixel, |c| *c == rgb(18, 24, 34));
        assert_eq!(win.hit(x, y), HTCAPTION);

        // Vertical: la ventana toma la proporción del video y lo muestra de borde a borde
        ui.push_frame(quadrants(100, 200));
        eventually("proporción vertical", || shape(&win), |a| (a - 0.5).abs() < 0.01);
        let full = |win: &RealWindow| (0, 0, win.client().2, win.client().3);
        eventually("video a ventana completa", || win.corners(full(&win)), |c| *c == all);

        // Acoplada a media pantalla: franjas negras, sin deformar
        let work = win.monitor().rc_work;
        let half = ((work.right - work.left) / 2, work.bottom - work.top);
        unsafe { SetWindowPos(hwnd, 0, work.left, work.top, half.0, half.1, SWP_NOZORDER) };
        let snapped = fit_video(half.0, half.1, 100, 200);
        assert!(snapped.0 > 8, "la prueba necesita franjas: {:?}", snapped);
        eventually("video acoplado", || win.corners(snapped), |c| *c == all);
        assert_eq!(win.corners(full(&win)), [BLACK; 4]);

        // Maximizada: ocupa exactamente el área de trabajo, también si el iPhone gira
        system(SC_MAXIMIZE);
        let whole = (work.left, work.top, work.right - work.left, work.bottom - work.top);
        eventually("maximizada", || win.client(), |c| *c == whole);
        println!("maximizada: ventana {:?}, cliente {:?}", win.outer(), win.client());
        eventually("video maximizado", || win.corners(fit_video(whole.2, whole.3, 100, 200)), |c| *c == all);
        ui.push_frame(quadrants(200, 100));
        eventually("video girado", || win.corners(fit_video(whole.2, whole.3, 200, 100)), |c| *c == all);
        assert_eq!(win.client(), whole);
        system(SC_RESTORE);
        eventually("proporción horizontal al restaurar", || shape(&win), |a| (a - 2.0).abs() < 0.03);
        eventually("video restaurado", || win.corners(full(&win)), |c| *c == all);

        // Los comandos de la API ya se ven en el estado al terminar la espera
        api(ApiCommand::SetRotation(1));
        api(ApiCommand::SetRotation(1));
        assert_eq!(ui.snapshot().rotation, 1);
        eventually("rotado 90°", || win.corners(full(&win)), |c| *c == [BLUE, RED, WHITE, GREEN]);
        api(ApiCommand::SetRotation(0));

        let before = win.outer();
        api(ApiCommand::Fullscreen(Switch::On));
        api(ApiCommand::Fullscreen(Switch::On));
        let screen = win.monitor().rc_monitor;
        assert_eq!(win.client(), (screen.left, screen.top, screen.right - screen.left, screen.bottom - screen.top));
        api(ApiCommand::Fullscreen(Switch::Off));
        assert_eq!((win.outer().left, win.outer().top), (before.left, before.top));

        // Modo Fantasma: al salir, todo vuelve a como estaba
        api(ApiCommand::Ghost(Switch::On));
        assert_eq!((win.alpha(), win.is_topmost()), (178, true));
        api(ApiCommand::Ghost(Switch::Off));
        assert_eq!((win.alpha(), win.is_topmost()), (255, false));

        // Cerrar minimizada y en Modo Fantasma: se guardan la posición y los ajustes de verdad
        let normal = win.outer();
        api(ApiCommand::Ghost(Switch::On));
        system(SC_MINIMIZE);
        eventually("minimizada", || unsafe { IsIconic(hwnd) }, |i| *i != 0);
        api(ApiCommand::Close);
        assert_eq!(window.join().unwrap(), Ok(()));
        assert!(!running.load(Ordering::Relaxed));
        let saved = AppConfig::load();
        let _ = fs::remove_file(crate::config::config_path());
        assert_eq!((saved.x, saved.y), (normal.left, normal.top));
        assert_eq!((saved.width, saved.height), (normal.right - normal.left, (normal.bottom - normal.top).max(240)));
        assert_eq!((saved.opacity, saved.always_on_top), (255, false));
    }

    #[test]
    fn unresolved_problems_stay_visible() {
        let flag = || Arc::new(AtomicBool::new(true));
        let num = || Arc::new(AtomicU32::new(0));
        let cfg = AppConfig { lang: Lang::Es, ..AppConfig::default() };
        let ui = SharedUiState::new(Arc::new(Mutex::new("Umbral".into())), None, flag(), num(), num(), flag(), cfg);
        let status = || ui.status_text.lock().unwrap().clone();
        let es = tr(Lang::Es);
        ui.report_issue(Issue::NoFairplay);
        ui.report_issue(Issue::FairplaySession("-1".into()));
        ui.report_issue(Issue::NoFfmpeg);
        ui.show_progress(Progress::Receiving);
        ui.show_idle(); // al desconectarse
        assert_eq!((status(), ui.snapshot().problem), (es.no_fairplay.to_string(), Some("no_fairplay")));

        ui.resolve_issue(&Issue::NoFfmpeg);
        assert_eq!(ui.idle_action(), Some(IdleAction::ChooseFairplay));
        ui.resolve_issue(&Issue::NoFairplay);
        ui.clear_session_issue();
        assert_eq!((status(), ui.idle_action(), ui.snapshot().problem), (es.waiting_status.to_string(), None, None));
        ui.show_progress(Progress::Receiving);
        assert_eq!(status(), es.st_receiving);
        ui.show_fairplay_failure("fp_setup() = -3".into());
        ui.show_progress(Progress::Receiving);
        assert_eq!(status(), "fairplay.dll falló: fp_setup() = -3");
        ui.show_idle();
        assert_eq!(status(), "fairplay.dll falló: fp_setup() = -3");
        ui.clear_session_issue();
        ui.show_idle();
        assert_eq!(status(), es.waiting_status);

        ui.report_issue(Issue::Port(7000, "error 10048".into()));
        ui.report_issue(Issue::NoFairplay);
        ui.clear_session_issue();
        ui.show_idle();
        assert!(status().contains("7000") && status().contains("(error 10048)"), "{}", status());
        // Al cambiar de idioma se traduce también lo que ya estaba a la vista
        ui.lang.store(Lang::En.to_u8(), Ordering::Relaxed);
        ui.show_idle();
        assert!(status().starts_with("Couldn't open"), "{}", status());
        assert_eq!(*ui.window_title.lock().unwrap(), "Umbral iPhone");
        ui.lang.store(Lang::Es.to_u8(), Ordering::Relaxed);
        assert!(ui.display_banner().contains(es.no_network));
    }
}
