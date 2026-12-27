//! `fairplay.dll` de mentira para el CI: cumple la ABI de `fairplay_abi.h`, pero no contiene FairPlay.
//! Con ella la app arranca del todo y se puede probar sin un iPhone.
//!
//! `rustc --crate-type cdylib -o fairplay.dll installer/ci/fairplay_stub.rs`

use std::ffi::c_void;

#[no_mangle]
pub extern "C" fn fp_create() -> *mut c_void {
    std::ptr::NonNull::dangling().as_ptr()
}

#[no_mangle]
pub extern "C" fn fp_destroy(_ctx: *mut c_void) {}

/// Responde ceros con el largo que corresponde a cada etapa.
///
/// # Safety
/// `out` debe tener espacio para `out_cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn fp_setup(_ctx: *mut c_void, _req: *const u8, req_len: usize, out: *mut u8, out_cap: usize) -> i32 {
    let len = match req_len {
        16 => 142,
        164 => 32,
        _ => return -1,
    };
    if out_cap < len {
        return -2;
    }
    out.write_bytes(0, len);
    len as i32
}

/// La clave son los primeros 16 bytes de `ekey`.
///
/// # Safety
/// `ekey` debe tener `ekey_len` bytes y `key_out`, 16.
#[no_mangle]
pub unsafe extern "C" fn fp_decrypt_ekey(_ctx: *mut c_void, ekey: *const u8, ekey_len: usize, key_out: *mut u8) -> i32 {
    if ekey_len < 16 {
        return -1;
    }
    key_out.copy_from_nonoverlapping(ekey, 16);
    0
}
