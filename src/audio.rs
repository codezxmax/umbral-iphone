//! Receptor y reproductor de audio AirPlay RAOP (UDP RTP 7011) en Rust puro (0 crates):
//! - Descifrado AES-128-CBC por paquete
//! - Decodificación PCM directo, ALAC y AAC-LC/AAC-ELD vía Windows Media Foundation MFT
//! - Reproducción de baja latencia vía Win32 `winmm.dll` (`waveOutOpen` / `waveOutWrite`)

use crate::crypto::Aes128Cbc;
use crate::net::{self, Activity};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

// ============================================================================
// 1. Reproductor PCM nativo de Windows (`winmm.dll`)
// ============================================================================

const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
const WAVE_FORMAT_PCM: u16 = 1;
const CALLBACK_NULL: u32 = 0;
const WHDR_DONE: u32 = 0x0000_0001;

#[repr(C)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WaveHdr,
    reserved: usize,
}

#[link(name = "winmm")]
extern "system" {
    fn waveOutOpen(
        phwo: *mut isize,
        u_device_id: u32,
        pwfx: *const WaveFormatEx,
        dw_callback: usize,
        dw_instance: usize,
        fdw_open: u32,
    ) -> u32;
    fn waveOutPrepareHeader(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutWrite(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutUnprepareHeader(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutReset(hwo: isize) -> u32;
    fn waveOutClose(hwo: isize) -> u32;
}

struct QueuedWaveChunk {
    hdr: Box<WaveHdr>,
    _data: Box<[u8]>,
}

pub struct WinMmPlayer {
    hwo: isize,
    in_flight: VecDeque<QueuedWaveChunk>,
    queued_bytes: usize,
}

/// Techo de cola en WinMM: 11 bloques de 3840 bytes (~240 ms a 44.1 kHz estéreo 16-bit).
/// Se mide en bytes para que valga igual con bloques cortos (ALAC/PCM: ~8 ms por paquete).
const MAX_QUEUED_BYTES: usize = 11 * PCM_BLOCK_BYTES;

impl WinMmPlayer {
    pub fn new(sample_rate: u32, channels: u16, bits_per_sample: u16) -> Result<Self, String> {
        let block_align = channels * (bits_per_sample / 8);
        let fmt = WaveFormatEx {
            w_format_tag: WAVE_FORMAT_PCM,
            n_channels: channels,
            n_samples_per_sec: sample_rate,
            n_avg_bytes_per_sec: sample_rate * block_align as u32,
            n_block_align: block_align,
            w_bits_per_sample: bits_per_sample,
            cb_size: 0,
        };
        let mut hwo: isize = 0;
        let rc = unsafe { waveOutOpen(&mut hwo, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) };
        if rc != 0 || hwo == 0 {
            return Err(format!("waveOutOpen falló con código {}", rc));
        }
        Ok(Self {
            hwo,
            in_flight: VecDeque::with_capacity(32),
            queued_bytes: 0,
        })
    }

    /// Bloques entregados a Windows que aún no terminan de sonar.
    pub fn blocks_in_flight(&mut self) -> usize {
        self.reclaim_done();
        self.in_flight.len()
    }

    /// Corta en seco lo que quede en cola (al recibir `FLUSH`).
    pub fn reset(&mut self) {
        unsafe {
            waveOutReset(self.hwo);
        }
        self.reclaim_done();
    }

    pub fn write_pcm(&mut self, mut pcm_le_s16: Vec<u8>, gain: f32) {
        self.reclaim_done();

        if pcm_le_s16.is_empty() {
            return;
        }

        // Aplicar ganancia de volumen enviada por el iPhone (SET_PARAMETER volume)
        if (gain - 1.0).abs() > 0.005 {
            for sample in pcm_le_s16.chunks_exact_mut(2) {
                let s = i16::from_le_bytes([sample[0], sample[1]]) as f32;
                let scaled = (s * gain).clamp(-32768.0, 32767.0) as i16;
                let b = scaled.to_le_bytes();
                sample[0] = b[0];
                sample[1] = b[1];
            }
        }

        // Red de seguridad ante ráfagas: el atraso normal lo corrige antes `AudioPacer`
        if self.queued_bytes >= MAX_QUEUED_BYTES {
            return;
        }

        let mut data = pcm_le_s16.into_boxed_slice();
        let mut hdr = Box::new(WaveHdr {
            lp_data: data.as_mut_ptr(),
            dw_buffer_length: data.len() as u32,
            dw_bytes_recorded: 0,
            dw_user: 0,
            dw_flags: 0,
            dw_loops: 0,
            lp_next: null_mut(),
            reserved: 0,
        });

        unsafe {
            let hdr_size = std::mem::size_of::<WaveHdr>() as u32;
            if waveOutPrepareHeader(self.hwo, hdr.as_mut(), hdr_size) == 0 {
                if waveOutWrite(self.hwo, hdr.as_mut(), hdr_size) == 0 {
                    self.queued_bytes += data.len();
                    self.in_flight.push_back(QueuedWaveChunk { hdr, _data: data });
                } else {
                    waveOutUnprepareHeader(self.hwo, hdr.as_mut(), hdr_size);
                }
            }
        }
    }

    fn reclaim_done(&mut self) {
        let hdr_size = std::mem::size_of::<WaveHdr>() as u32;
        while let Some(front) = self.in_flight.front() {
            if (front.hdr.dw_flags & WHDR_DONE) != 0 {
                if let Some(mut done) = self.in_flight.pop_front() {
                    self.queued_bytes = self.queued_bytes.saturating_sub(done._data.len());
                    unsafe {
                        waveOutUnprepareHeader(self.hwo, done.hdr.as_mut(), hdr_size);
                    }
                }
            } else {
                break;
            }
        }
    }
}

impl Drop for WinMmPlayer {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.hwo);
            let hdr_size = std::mem::size_of::<WaveHdr>() as u32;
            while let Some(mut chunk) = self.in_flight.pop_front() {
                waveOutUnprepareHeader(self.hwo, chunk.hdr.as_mut(), hdr_size);
            }
            waveOutClose(self.hwo);
        }
    }
}

// ============================================================================
// 2. Decodificador de audio Windows Media Foundation (AAC / ALAC) vía COM FFI
// ============================================================================

type HResult = i32;
const S_OK: HResult = 0;
const COINIT_MULTITHREADED: u32 = 0x0;
const CLSCTX_INPROC_SERVER: u32 = 0x1;
const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_NOSOCKET: u32 = 0x1;

const MF_E_TRANSFORM_NEED_MORE_INPUT: HResult = 0xC00D_6D72_u32 as i32;
const MF_E_TRANSFORM_STREAM_CHANGE: HResult = 0xC00D_6D61_u32 as i32;
const MF_E_NOTACCEPTING: HResult = 0xC00D_36B5_u32 as i32;

const MFT_MESSAGE_NOTIFY_BEGIN_STREAMING: u32 = 0x1000_0000;
const MFT_MESSAGE_NOTIFY_START_OF_STREAM: u32 = 0x1000_0003;
const MFT_OUTPUT_STREAM_PROVIDES_SAMPLES: u32 = 0x0000_0100;
const MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES: u32 = 0x0000_0200;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// CLSID_CMSAACDecMFT = {32D186A7-218F-4C75-8876-DD77273A8999}
const CLSID_CMS_AAC_DEC_MFT: Guid = Guid {
    data1: 0x32D186A7,
    data2: 0x218F,
    data3: 0x4C75,
    data4: [0x88, 0x76, 0xDD, 0x77, 0x27, 0x3A, 0x89, 0x99],
};

// CLSID_CMSALACDecMFT = {C0CD7D12-31FC-4BBC-B363-7322EE3E1879}
const CLSID_CMS_ALAC_DEC_MFT: Guid = Guid {
    data1: 0xC0CD7D12,
    data2: 0x31FC,
    data3: 0x4BBC,
    data4: [0xB3, 0x63, 0x73, 0x22, 0xEE, 0x3E, 0x18, 0x79],
};

const IID_IMF_TRANSFORM: Guid = Guid {
    data1: 0xBF94C121,
    data2: 0x5B05,
    data3: 0x4E6F,
    data4: [0x80, 0x00, 0xBA, 0x59, 0x89, 0x61, 0x41, 0x4D],
};

// MFMediaType_Audio = {73647561-0000-0010-8000-00AA00389B71}
const MF_MEDIA_TYPE_AUDIO: Guid = Guid {
    data1: 0x73647561,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

// MFAudioFormat_PCM = {00000001-0000-0010-8000-00AA00389B71}
const MF_AUDIO_FORMAT_PCM: Guid = Guid {
    data1: 0x00000001,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

// MFAudioFormat_AAC = {00001610-0000-0010-8000-00AA00389B71}
const MF_AUDIO_FORMAT_AAC: Guid = Guid {
    data1: 0x00001610,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

// MFAudioFormat_ALAC = {00006C61-0000-0010-8000-00AA00389B71}
const MF_AUDIO_FORMAT_ALAC: Guid = Guid {
    data1: 0x00006C61,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

const MF_MT_MAJOR_TYPE: Guid = Guid {
    data1: 0x48EBA18E,
    data2: 0xF8C9,
    data3: 0x4687,
    data4: [0xBF, 0x11, 0x0A, 0x74, 0xC9, 0xF9, 0x6A, 0x8F],
};

const MF_MT_SUBTYPE: Guid = Guid {
    data1: 0xF7E34C9A,
    data2: 0x42E8,
    data3: 0x4714,
    data4: [0xB7, 0x4B, 0xCB, 0x29, 0xD7, 0x2C, 0x35, 0xE5],
};

// MF_MT_AUDIO_NUM_CHANNELS = {37E48BF5-645E-4C5B-89DE-ADA9E29B696A}
const MF_MT_AUDIO_NUM_CHANNELS: Guid = Guid {
    data1: 0x37E48BF5,
    data2: 0x645E,
    data3: 0x4C5B,
    data4: [0x89, 0xDE, 0xAD, 0xA9, 0xE2, 0x9B, 0x69, 0x6A],
};

// MF_MT_AUDIO_SAMPLES_PER_SECOND = {5FAEEAE7-0290-4C31-9E8A-C534F68D9DBA}
const MF_MT_AUDIO_SAMPLES_PER_SECOND: Guid = Guid {
    data1: 0x5FAEEAE7,
    data2: 0x0290,
    data3: 0x4C31,
    data4: [0x9E, 0x8A, 0xC5, 0x34, 0xF6, 0x8D, 0x9D, 0xBA],
};

// MF_MT_AUDIO_BITS_PER_SAMPLE = {F2DEB57F-40FA-4764-AA33-ED4F2D1FF669}
const MF_MT_AUDIO_BITS_PER_SAMPLE: Guid = Guid {
    data1: 0xF2DEB57F,
    data2: 0x40FA,
    data3: 0x4764,
    data4: [0xAA, 0x33, 0xED, 0x4F, 0x2D, 0x1F, 0xF6, 0x69],
};

// MF_MT_AAC_PAYLOAD_TYPE = {BFBABE79-7434-4D1C-94F0-72A3B9E17188}
const MF_MT_AAC_PAYLOAD_TYPE: Guid = Guid {
    data1: 0xBFBABE79,
    data2: 0x7434,
    data3: 0x4D1C,
    data4: [0x94, 0xF0, 0x72, 0xA3, 0xB9, 0xE1, 0x71, 0x88],
};

// MF_MT_USER_DATA = {B6BC765F-4C3B-40A4-BD51-2535B66FE09D}
const MF_MT_USER_DATA: Guid = Guid {
    data1: 0xB6BC765F,
    data2: 0x4C3B,
    data3: 0x40A4,
    data4: [0xBD, 0x51, 0x25, 0x35, 0xB6, 0x6F, 0xE0, 0x9D],
};

#[repr(C)]
struct MftOutputStreamInfo {
    dw_flags: u32,
    cb_size: u32,
    cb_alignment: u32,
}

#[repr(C)]
struct MftOutputDataBuffer {
    dw_stream_id: u32,
    p_sample: *mut c_void,
    dw_status: u32,
    p_events: *mut c_void,
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> HResult;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> HResult;
}

#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(version: u32, dw_flags: u32) -> HResult;
    fn MFShutdown() -> HResult;
    fn MFCreateMediaType(pp_mf_type: *mut *mut c_void) -> HResult;
    fn MFCreateSample(pp_imf_sample: *mut *mut c_void) -> HResult;
    fn MFCreateMemoryBuffer(cb_max_length: u32, pp_buffer: *mut *mut c_void) -> HResult;
}

#[inline]
unsafe fn vtable_entry(obj: *mut c_void, index: usize) -> *const c_void {
    let vtable = *(obj as *const *const *const c_void);
    *vtable.add(index)
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let f: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(vtable_entry(obj, 2));
        f(obj);
    }
}

unsafe fn attrs_get_uint32(obj: *mut c_void, key: &Guid, out: &mut u32) -> HResult {
    let f: extern "system" fn(*mut c_void, *const Guid, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(obj, 7));
    f(obj, key, out)
}

unsafe fn attrs_get_guid(obj: *mut c_void, key: &Guid, out: &mut Guid) -> HResult {
    let f: extern "system" fn(*mut c_void, *const Guid, *mut Guid) -> HResult =
        std::mem::transmute(vtable_entry(obj, 10));
    f(obj, key, out)
}

unsafe fn attrs_set_uint32(obj: *mut c_void, key: &Guid, val: u32) -> HResult {
    let f: extern "system" fn(*mut c_void, *const Guid, u32) -> HResult =
        std::mem::transmute(vtable_entry(obj, 21));
    f(obj, key, val)
}

unsafe fn attrs_set_guid(obj: *mut c_void, key: &Guid, val: &Guid) -> HResult {
    let f: extern "system" fn(*mut c_void, *const Guid, *const Guid) -> HResult =
        std::mem::transmute(vtable_entry(obj, 24));
    f(obj, key, val)
}

unsafe fn attrs_set_blob(obj: *mut c_void, key: &Guid, buf: *const u8, len: u32) -> HResult {
    let f: extern "system" fn(*mut c_void, *const Guid, *const u8, u32) -> HResult =
        std::mem::transmute(vtable_entry(obj, 26));
    f(obj, key, buf, len)
}

unsafe fn mft_get_output_stream_info(
    mft: *mut c_void,
    stream_id: u32,
    info: &mut MftOutputStreamInfo,
) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, *mut MftOutputStreamInfo) -> HResult =
        std::mem::transmute(vtable_entry(mft, 7));
    f(mft, stream_id, info)
}

unsafe fn mft_get_output_available_type(
    mft: *mut c_void,
    stream_id: u32,
    idx: u32,
    out_type: *mut *mut c_void,
) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(mft, 14));
    f(mft, stream_id, idx, out_type)
}

unsafe fn mft_set_input_type(
    mft: *mut c_void,
    stream_id: u32,
    mt: *mut c_void,
    flags: u32,
) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 15));
    f(mft, stream_id, mt, flags)
}

unsafe fn mft_set_output_type(
    mft: *mut c_void,
    stream_id: u32,
    mt: *mut c_void,
    flags: u32,
) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 16));
    f(mft, stream_id, mt, flags)
}

unsafe fn mft_process_message(mft: *mut c_void, msg: u32, param: usize) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, usize) -> HResult =
        std::mem::transmute(vtable_entry(mft, 23));
    f(mft, msg, param)
}

unsafe fn mft_process_input(
    mft: *mut c_void,
    stream_id: u32,
    sample: *mut c_void,
    flags: u32,
) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 24));
    f(mft, stream_id, sample, flags)
}

unsafe fn mft_process_output(
    mft: *mut c_void,
    flags: u32,
    count: u32,
    bufs: *mut MftOutputDataBuffer,
    status: *mut u32,
) -> HResult {
    let f: extern "system" fn(*mut c_void, u32, u32, *mut MftOutputDataBuffer, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 25));
    f(mft, flags, count, bufs, status)
}

unsafe fn sample_convert_to_contiguous_buffer(
    sample: *mut c_void,
    out_buf: *mut *mut c_void,
) -> HResult {
    let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(sample, 41));
    f(sample, out_buf)
}

/// Índices en la vtable de `IMFSample`.
const SAMPLE_SET_TIME: usize = 36;
const SAMPLE_SET_DURATION: usize = 38;

unsafe fn sample_set_i64(sample: *mut c_void, method: usize, value: i64) -> HResult {
    let f: extern "system" fn(*mut c_void, i64) -> HResult =
        std::mem::transmute(vtable_entry(sample, method));
    f(sample, value)
}

unsafe fn sample_add_buffer(sample: *mut c_void, buf: *mut c_void) -> HResult {
    let f: extern "system" fn(*mut c_void, *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(sample, 42));
    f(sample, buf)
}

unsafe fn buffer_lock(
    buf: *mut c_void,
    ptr: *mut *mut u8,
    max_len: *mut u32,
    cur_len: *mut u32,
) -> HResult {
    let f: extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(buf, 3));
    f(buf, ptr, max_len, cur_len)
}

unsafe fn buffer_unlock(buf: *mut c_void) -> HResult {
    let f: extern "system" fn(*mut c_void) -> HResult = std::mem::transmute(vtable_entry(buf, 4));
    f(buf)
}

unsafe fn buffer_set_current_length(buf: *mut c_void, len: u32) -> HResult {
    let f: extern "system" fn(*mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(buf, 6));
    f(buf, len)
}

struct MfAudioDecoder {
    mft: *mut c_void,
    /// Muestras por paquete, para fechar cada uno.
    frame_samples: u32,
    packets: i64,
    com_inited: bool,
    mf_started: bool,
}

impl MfAudioDecoder {
    fn new_aac(is_eld: bool) -> Result<Self, String> {
        // HEAACWAVEINFO (12 bytes de cabecera en ceros) + AudioSpecificConfig
        let mut user_data = vec![0u8; 12];
        if is_eld {
            // AAC-ELD 44.1 kHz, 2 canales, 480 spf
            user_data.extend_from_slice(&[0xF8, 0xE8, 0x50, 0x00]);
        } else {
            // AAC-LC 44.1 kHz, 2 canales
            user_data.extend_from_slice(&[0x12, 0x10]);
        }
        Self::create(
            &CLSID_CMS_AAC_DEC_MFT,
            &MF_AUDIO_FORMAT_AAC,
            Some(&user_data),
            true,
            if is_eld { 480 } else { 1024 },
        )
    }

    fn new_alac(spf: u32) -> Result<Self, String> {
        // ALAC magic cookie (24 bytes): frameLength, compatVersion, bitDepth, pb, mb, kb, numChannels, maxRun, maxFrameBytes, avgBitRate, sampleRate
        let mut cookie = Vec::with_capacity(24);
        cookie.extend_from_slice(&spf.to_be_bytes());
        cookie.push(0); // compatibleVersion
        cookie.push(16); // bitDepth
        cookie.push(40); // pb
        cookie.push(10); // mb
        cookie.push(14); // kb
        cookie.push(2); // numChannels
        cookie.extend_from_slice(&255u16.to_be_bytes()); // maxRun
        cookie.extend_from_slice(&0u32.to_be_bytes()); // maxFrameBytes
        cookie.extend_from_slice(&0u32.to_be_bytes()); // avgBitRate
        cookie.extend_from_slice(&44100u32.to_be_bytes()); // sampleRate
        Self::create(
            &CLSID_CMS_ALAC_DEC_MFT,
            &MF_AUDIO_FORMAT_ALAC,
            Some(&cookie),
            false,
            spf,
        )
    }

    fn create(
        clsid: &Guid,
        subtype: &Guid,
        user_data: Option<&[u8]>,
        is_aac: bool,
        frame_samples: u32,
    ) -> Result<Self, String> {
        unsafe {
            let hr_co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
            let com_inited = hr_co == S_OK || hr_co == 1;
            let hr_mf = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
            if hr_mf < 0 {
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("MFStartup(audio) falló: 0x{:08X}", hr_mf as u32));
            }

            let mut mft: *mut c_void = null_mut();
            let hr = CoCreateInstance(
                clsid,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IMF_TRANSFORM,
                &mut mft,
            );
            if hr < 0 || mft.is_null() {
                MFShutdown();
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("CoCreateInstance(audio MFT) falló: 0x{:08X}", hr as u32));
            }

            let mut in_type: *mut c_void = null_mut();
            if MFCreateMediaType(&mut in_type) < 0 {
                com_release(mft);
                MFShutdown();
                if com_inited {
                    CoUninitialize();
                }
                return Err("MFCreateMediaType(audio) falló".into());
            }

            let _ = attrs_set_guid(in_type, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_AUDIO);
            let _ = attrs_set_guid(in_type, &MF_MT_SUBTYPE, subtype);
            let _ = attrs_set_uint32(in_type, &MF_MT_AUDIO_NUM_CHANNELS, 2);
            let _ = attrs_set_uint32(in_type, &MF_MT_AUDIO_SAMPLES_PER_SECOND, 44100);
            let _ = attrs_set_uint32(in_type, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
            if is_aac {
                let _ = attrs_set_uint32(in_type, &MF_MT_AAC_PAYLOAD_TYPE, 0);
            }
            if let Some(ud) = user_data {
                let _ = attrs_set_blob(in_type, &MF_MT_USER_DATA, ud.as_ptr(), ud.len() as u32);
            }

            let hr_in = mft_set_input_type(mft, 0, in_type, 0);
            com_release(in_type);
            if hr_in < 0 {
                com_release(mft);
                MFShutdown();
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("SetInputType(audio) falló: 0x{:08X}", hr_in as u32));
            }

            let mut dec = Self {
                mft,
                frame_samples,
                packets: 0,
                com_inited,
                mf_started: true,
            };
            dec.select_pcm_output()?;
            let _ = mft_process_message(dec.mft, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = mft_process_message(dec.mft, MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            Ok(dec)
        }
    }

    unsafe fn select_pcm_output(&mut self) -> Result<(), String> {
        let mut idx = 0u32;
        loop {
            let mut out_type: *mut c_void = null_mut();
            if mft_get_output_available_type(self.mft, 0, idx, &mut out_type) < 0
                || out_type.is_null()
            {
                return Err("El decodificador de audio no expuso salida PCM 16-bit".into());
            }
            let mut sub = Guid {
                data1: 0,
                data2: 0,
                data3: 0,
                data4: [0; 8],
            };
            let mut bits = 0u32;
            let is_pcm = attrs_get_guid(out_type, &MF_MT_SUBTYPE, &mut sub) >= 0
                && sub == MF_AUDIO_FORMAT_PCM;
            let _ = attrs_get_uint32(out_type, &MF_MT_AUDIO_BITS_PER_SAMPLE, &mut bits);
            if is_pcm && (bits == 16 || bits == 0) {
                let _ = attrs_set_uint32(out_type, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                let hr = mft_set_output_type(self.mft, 0, out_type, 0);
                com_release(out_type);
                if hr >= 0 {
                    return Ok(());
                }
            } else {
                com_release(out_type);
            }
            idx += 1;
        }
    }

    fn decode(&mut self, data: &[u8]) -> Vec<u8> {
        if data.is_empty() {
            return Vec::new();
        }
        let mut out_pcm = Vec::new();
        unsafe {
            let mut sample: *mut c_void = null_mut();
            let mut buf: *mut c_void = null_mut();
            if MFCreateSample(&mut sample) < 0 || MFCreateMemoryBuffer(data.len() as u32, &mut buf) < 0 {
                com_release(buf);
                com_release(sample);
                return out_pcm;
            }
            let mut dst: *mut u8 = null_mut();
            let mut max_l = 0u32;
            let mut cur_l = 0u32;
            if buffer_lock(buf, &mut dst, &mut max_l, &mut cur_l) >= 0 && !dst.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
                let _ = buffer_unlock(buf);
                let _ = buffer_set_current_length(buf, data.len() as u32);
                let _ = sample_add_buffer(sample, buf);
            }
            com_release(buf);

            // El decodificador ALAC rechaza las muestras sin fecha (MF_E_NO_SAMPLE_TIMESTAMP).
            // Se calcula desde el conteo, en unidades de 100 ns, para no acumular redondeos.
            let at = |n: i64| n * self.frame_samples as i64 * 10_000_000 / 44_100;
            let start = at(self.packets);
            let _ = sample_set_i64(sample, SAMPLE_SET_TIME, start);
            let _ = sample_set_i64(sample, SAMPLE_SET_DURATION, at(self.packets + 1) - start);
            self.packets += 1;

            let mut hr = mft_process_input(self.mft, 0, sample, 0);
            if hr == MF_E_NOTACCEPTING {
                self.drain(&mut out_pcm);
                hr = mft_process_input(self.mft, 0, sample, 0);
            }
            com_release(sample);
            if hr >= 0 {
                self.drain(&mut out_pcm);
            }
        }
        out_pcm
    }

    unsafe fn drain(&mut self, out_pcm: &mut Vec<u8>) {
        for _ in 0..8 {
            let mut info = MftOutputStreamInfo {
                dw_flags: 0,
                cb_size: 0,
                cb_alignment: 0,
            };
            if mft_get_output_stream_info(self.mft, 0, &mut info) < 0 {
                break;
            }
            let provides = (info.dw_flags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))
                != 0;
            let mut out_sample: *mut c_void = null_mut();
            if !provides {
                let mut buf: *mut c_void = null_mut();
                if MFCreateSample(&mut out_sample) < 0
                    || MFCreateMemoryBuffer(info.cb_size.max(16384), &mut buf) < 0
                {
                    com_release(buf);
                    com_release(out_sample);
                    break;
                }
                let _ = sample_add_buffer(out_sample, buf);
                com_release(buf);
            }

            let mut out_data = MftOutputDataBuffer {
                dw_stream_id: 0,
                p_sample: out_sample,
                dw_status: 0,
                p_events: null_mut(),
            };
            let mut status = 0u32;
            let hr = mft_process_output(self.mft, 0, 1, &mut out_data, &mut status);
            if !out_data.p_events.is_null() {
                com_release(out_data.p_events);
            }
            if out_data.p_sample != out_sample {
                // El decodificador entregó su propia muestra: la nuestra quedó sin usar
                com_release(out_sample);
            }

            if hr == MF_E_TRANSFORM_STREAM_CHANGE {
                com_release(out_data.p_sample);
                let _ = self.select_pcm_output();
                continue;
            }
            if hr == MF_E_TRANSFORM_NEED_MORE_INPUT || hr < 0 {
                com_release(out_data.p_sample);
                break;
            }

            if !out_data.p_sample.is_null() {
                let mut cbuf: *mut c_void = null_mut();
                if sample_convert_to_contiguous_buffer(out_data.p_sample, &mut cbuf) >= 0
                    && !cbuf.is_null()
                {
                    let mut ptr: *mut u8 = null_mut();
                    let mut max_l = 0u32;
                    let mut cur_l = 0u32;
                    if buffer_lock(cbuf, &mut ptr, &mut max_l, &mut cur_l) >= 0 && !ptr.is_null() {
                        let slice = std::slice::from_raw_parts(ptr, cur_l as usize);
                        out_pcm.extend_from_slice(slice);
                        let _ = buffer_unlock(cbuf);
                    }
                    com_release(cbuf);
                }
                com_release(out_data.p_sample);
            }
        }
    }
}

impl Drop for MfAudioDecoder {
    fn drop(&mut self) {
        unsafe {
            com_release(self.mft);
            if self.mf_started {
                let _ = MFShutdown();
            }
            if self.com_inited {
                CoUninitialize();
            }
        }
    }
}

// ============================================================================
// 3. Decodificador AAC-ELD (ct=8) vía FLV + FFmpeg (0 crates externos)
// ============================================================================

/// Genera la cabecera FLV inicial (13 bytes) + el AudioSpecificConfig de AirPlay AAC-ELD (`F8 E8 50 00`).
pub fn build_flv_aac_eld_header() -> Vec<u8> {
    vec![
        // FLV header (audio-only: flags = 0x04) + PreviousTagSize0 = 0
        0x46, 0x4C, 0x56, 0x01, 0x04, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
        // Audio tag: type=8, dataSize=6 (AF 00 + F8 E8 50 00), ts=0, streamId=0
        0x08, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        // SoundFormat=10 (AAC), 44kHz, 16-bit, stereo (0xAF), AACPacketType=0 (SequenceHeader)
        0xAF, 0x00, 0xF8, 0xE8, 0x50, 0x00,
        // PreviousTagSize1 = 11 + 6 = 17 (0x11)
        0x00, 0x00, 0x00, 0x11,
    ]
}

/// Empaqueta un frame crudo AAC-ELD en un tag FLV de audio (`AACPacketType = 1`).
pub fn wrap_aac_eld_flv_tag(payload: &[u8], timestamp_ms: u32) -> Vec<u8> {
    let data_size = payload.len() + 2;
    let prev_tag_size = (11 + data_size) as u32;
    let mut out = Vec::with_capacity(11 + data_size + 4);
    out.push(0x08); // Audio tag
    out.push(((data_size >> 16) & 0xFF) as u8);
    out.push(((data_size >> 8) & 0xFF) as u8);
    out.push((data_size & 0xFF) as u8);
    out.push(((timestamp_ms >> 16) & 0xFF) as u8);
    out.push(((timestamp_ms >> 8) & 0xFF) as u8);
    out.push((timestamp_ms & 0xFF) as u8);
    out.push(((timestamp_ms >> 24) & 0xFF) as u8);
    out.extend_from_slice(&[0x00, 0x00, 0x00]); // StreamID = 0
    out.push(0xAF); // AAC 44.1kHz 16-bit stereo
    out.push(0x01); // Raw AAC frame
    out.extend_from_slice(payload);
    out.extend_from_slice(&prev_tag_size.to_be_bytes());
    out
}

/// Bloque de PCM que se entrega a WinMM: 2 frames AAC-ELD = 960 muestras estéreo 16-bit (~21.8 ms).
const PCM_BLOCK_BYTES: usize = 1920 * 2;

/// Mantiene constante el retardo del audio respecto del video.
///
/// El retardo total es `cola propia + cola de WinMM`. Tras un corte de Wi-Fi (o el arranque de
/// ffmpeg) llega una ráfaga que engorda la cola de WinMM y, como entra y sale un bloque por turno,
/// ese atraso extra ya no se iba nunca. Aquí se detecta el sobrante *sostenido* y se absorbe con un
/// fundido, y los cambios de sincronización del usuario modifican de verdad el retardo total.
struct AudioPacer {
    queue: VecDeque<Vec<u8>>,
    started: bool,
    skip: usize,
    window_min: usize,
    window_len: usize,
    /// Colchón que se respeta en WinMM; crece si se comprueba que hace falta más.
    slack: usize,
    last_trim: Option<Trim>,
}

/// Último recorte hecho por `AudioPacer`, para comprobar si fue acertado.
struct Trim {
    /// Nivel que tenía WinMM antes de recortar.
    level_before: usize,
    windows_since: u32,
    /// El nivel llegó a bajar hasta el colchón: el recorte se completó.
    settled: bool,
    /// El recorte anterior tampoco había logrado bajar el nivel.
    retry: bool,
}

impl AudioPacer {
    /// Colchón inicial en WinMM: el bloque que suena + el siguiente.
    const SLACK_BLOCKS: usize = 2;
    /// Hasta dónde puede crecer el colchón (~110 ms).
    const MAX_SLACK_BLOCKS: usize = 5;
    /// Si el sobrante reaparece en este lapso (~10 s) tras recortarlo, no era sobrante.
    const REGROWTH_WINDOWS: u32 = 10;
    /// Turnos observados antes de decidir (~1 s). Si en ese lapso la red consumió el colchón
    /// aunque sea una vez, el sobrante era necesario y no se toca.
    const WINDOW: usize = 46;

    fn new() -> Self {
        Self {
            queue: VecDeque::with_capacity(32),
            started: false,
            skip: 0,
            window_min: usize::MAX,
            window_len: 0,
            slack: Self::SLACK_BLOCKS,
            last_trim: None,
        }
    }

    /// Al cerrar cada ventana decide cuántos bloques sobran.
    fn end_window(&mut self) {
        let level = self.window_min;
        self.window_min = usize::MAX;
        self.window_len = 0;

        let mut retry = false;
        if let Some(trim) = &mut self.last_trim {
            trim.windows_since += 1;
            if level <= self.slack {
                trim.settled = true;
            } else if level >= trim.level_before {
                if trim.settled || trim.retry {
                    // Se recortó y volvió al mismo nivel: el dispositivo (ej. Bluetooth) o la red lo
                    // necesitan. Aceptarlo evita provocar un corte una y otra vez.
                    self.slack = trim.level_before.min(Self::MAX_SLACK_BLOCKS).max(self.slack);
                } else {
                    // Quizá la ventana anterior midió a mitad de una ráfaga: un intento más.
                    retry = true;
                }
            }
            if trim.windows_since >= Self::REGROWTH_WINDOWS {
                self.last_trim = None;
            }
        }
        self.skip = level.saturating_sub(self.slack);
        if self.skip > 0 {
            self.last_trim = Some(Trim { level_before: level, windows_since: 0, settled: false, retry });
        }
    }

    fn flush(&mut self) {
        *self = Self::new();
    }

    /// Recibe un bloque y devuelve lo que toca reproducir ahora (o nada).
    /// `target` = bloques de retardo pedidos; `in_flight` = bloques aún en WinMM.
    fn push(&mut self, block: Vec<u8>, target: usize, in_flight: usize) -> Option<Vec<u8>> {
        self.queue.push_back(block);

        if self.started {
            self.window_min = self.window_min.min(in_flight);
            self.window_len += 1;
            if self.window_len >= Self::WINDOW {
                self.end_window();
            }
        }

        if self.skip > 0 {
            // Dejar que WinMM consuma su sobrante; el turno siguiente funde los bloques acumulados.
            self.skip -= 1;
            return None;
        }

        if self.queue.len() <= target {
            // Llenando el retardo inicial, o el usuario pidió más: rellenar con silencio
            // para que el aumento sea real y no salga del colchón de WinMM.
            return self.started.then(|| vec![0u8; PCM_BLOCK_BYTES]);
        }

        self.started = true;
        let surplus = self.queue.len() - target;
        let first = self.queue.pop_front()?;
        if surplus == 1 {
            return Some(first);
        }
        // Sobran bloques: saltar al más reciente que corresponde, con fundido para que no se note.
        let last = self.queue.drain(..surplus - 1).next_back()?;
        Some(crossfade_s16(first, &last))
    }
}

/// Funde linealmente dos bloques PCM 16-bit estéreo del mismo tamaño.
fn crossfade_s16(mut from: Vec<u8>, to: &[u8]) -> Vec<u8> {
    let frames = (from.len().min(to.len()) / 4).max(1) as i32;
    for (i, (a, b)) in from.chunks_exact_mut(4).zip(to.chunks_exact(4)).enumerate() {
        let w = i as i32;
        for ch in [0usize, 2] {
            let x = i16::from_le_bytes([a[ch], a[ch + 1]]) as i32;
            let y = i16::from_le_bytes([b[ch], b[ch + 1]]) as i32;
            let mixed = ((x * (frames - w) + y * w) / frames) as i16;
            a[ch..ch + 2].copy_from_slice(&mixed.to_le_bytes());
        }
    }
    from
}

/// Buffer de reordenamiento RTP: entrega los paquetes en orden y descarta duplicados.
#[derive(Default)]
struct RtpReorder {
    expected: Option<u16>,
    waiting: BTreeMap<u16, Vec<u8>>,
    /// Último paquete entregado, para cubrir pérdidas cortas.
    last: Vec<u8>,
    /// Secuencia más alta recibida, para notar cada hueco una sola vez.
    highest: Option<u16>,
}

impl RtpReorder {
    /// Paquetes que se esperan antes de dar por perdido el que falta (latencia mínima).
    const MAX_WAITING: usize = 2;
    /// Pérdidas seguidas que se cubren repitiendo el paquete anterior (~11 ms cada uno). Así el
    /// audio conserva su duración: sin esto, cada pérdida vaciaba un poco el colchón de
    /// reproducción hasta provocar un silencio. En cortes más largos repetir sonaría peor.
    const MAX_CONCEALED: usize = 4;

    /// Salto de secuencia a partir del cual ya no es una pérdida, sino otro punto del audio.
    const MAX_GAP: i16 = 16;

    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Si `seq` revela paquetes que faltan, devuelve `(primero, cuántos)` para pedirlos de nuevo.
    fn new_gap(&mut self, seq: u16) -> Option<(u16, u16)> {
        let step = match self.highest {
            Some(high) => seq.wrapping_sub(high) as i16,
            None => 1,
        };
        if step <= 0 {
            return None; // atrasado, repetido o reenviado
        }
        self.highest = Some(seq);
        let missing = step - 1;
        (1..=Self::MAX_GAP)
            .contains(&missing)
            .then(|| (seq.wrapping_sub(missing as u16), missing as u16))
    }

    /// Inserta un paquete y devuelve los que ya se pueden decodificar, en orden.
    fn push(&mut self, seq: u16, payload: Vec<u8>) -> Vec<Vec<u8>> {
        let Some(exp) = self.expected else {
            self.expected = Some(seq.wrapping_add(1));
            self.last.clone_from(&payload);
            return vec![payload];
        };
        let ahead = seq.wrapping_sub(exp) as i16;
        if ahead < 0 {
            return Vec::new(); // viejo o duplicado
        }
        if ahead > Self::MAX_GAP {
            // Salto grande de secuencia (ej. pausa/reanudar): resincronizar
            self.waiting.clear();
            self.expected = Some(seq.wrapping_add(1));
            self.last.clone_from(&payload);
            return vec![payload];
        }

        let mut ready = Vec::new();
        self.waiting.insert(seq, payload);
        let mut next = exp;
        if self.waiting.len() > Self::MAX_WAITING {
            // El que falta ya no llegó: saltar hasta el primero disponible
            let mut missing = 0usize;
            while !self.waiting.contains_key(&next) {
                next = next.wrapping_add(1);
                missing += 1;
            }
            if missing <= Self::MAX_CONCEALED {
                ready.extend(std::iter::repeat_with(|| self.last.clone()).take(missing));
            }
        }
        // Entregar todo lo contiguo, para volver de inmediato al modo sin espera
        while let Some(p) = self.waiting.remove(&next) {
            ready.push(p);
            next = next.wrapping_add(1);
        }
        if let Some(p) = ready.last() {
            self.last.clone_from(p);
        }
        self.expected = Some(next);
        ready
    }
}

/// Secuencia y posición del audio en un paquete RTP normal (`0x60`) o reenviado (`0x56`, que lleva
/// el paquete original tras 4 bytes). `None` para el resto, como los avisos de sincronía (`0x54`).
fn rtp_audio(pkt: &[u8]) -> Option<(u16, usize)> {
    match pkt.get(1)? & 0x7F {
        0x60 if pkt.len() > 12 => Some((u16::from_be_bytes([pkt[2], pkt[3]]), 12)),
        0x56 if pkt.len() > 16 => Some((u16::from_be_bytes([pkt[6], pkt[7]]), 16)),
        _ => None,
    }
}

/// Petición RAOP (`0x55`) para que el iPhone reenvíe `count` paquetes a partir de `first`.
fn resend_request(request_seq: u16, first: u16, count: u16) -> [u8; 8] {
    let (r, f, c) = (request_seq.to_be_bytes(), first.to_be_bytes(), count.to_be_bytes());
    [0x80, 0x80 | 0x55, r[0], r[1], f[0], f[1], c[0], c[1]]
}

/// Indica si `ffmpeg.exe` está junto al programa o en el `PATH` (donde lo busca `Command`).
pub fn ffmpeg_available() -> bool {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("ffmpeg.exe")));
    beside.is_some_and(|p| p.is_file())
        || std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("ffmpeg.exe").is_file()))
}

/// Motivo por el que una sesión quedó sin sonido, para avisarlo en la ventana.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioIssue {
    NoFfmpeg,
    Other(String),
}

struct FfmpegEldPipe {
    child: Child,
    stdin: Option<ChildStdin>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    frame_count: u64,
}

fn effective_gain(
    airplay_vol_bits: &AtomicU32,
    local_volume_pct: &AtomicU32,
    muted: &AtomicBool,
) -> f32 {
    if muted.load(Ordering::Relaxed) {
        return 0.0;
    }
    let ap_gain = f32::from_bits(airplay_vol_bits.load(Ordering::Relaxed));
    let local_pct = (local_volume_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0;
    (ap_gain * local_pct).clamp(0.0, 1.0)
}

/// Abre ffmpeg listo para recibir AAC-ELD en FLV y devolver PCM de 16 bits estéreo a 44,1 kHz. Usa el
/// que se instala junto a la app o, si no está, el del `PATH`.
fn spawn_ffmpeg() -> io::Result<Child> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-fflags",
            "nobuffer",
            "-flags",
            "low_delay",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-f",
            "flv",
            "-i",
            "pipe:0",
            "-f",
            "s16le",
            "-ac",
            "2",
            "-ar",
            "44100",
            "-flush_packets",
            "1",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

impl FfmpegEldPipe {
    fn start(
        volume_bits: Arc<AtomicU32>,
        local_volume_pct: Arc<AtomicU32>,
        muted: Arc<AtomicBool>,
        audio_delay_ms: Arc<AtomicU32>,
        flush_gen: Arc<AtomicU32>,
        session_active: Arc<AtomicBool>,
        app_running: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let mut child =
            spawn_ffmpeg().map_err(|e| format!("No se pudo iniciar ffmpeg para AAC-ELD: {}", e))?;

        let mut stdin = child.stdin.take();
        if let Some(ref mut s) = stdin {
            let hdr = build_flv_aac_eld_header();
            let _ = s.write_all(&hdr);
            let _ = s.flush();
        }

        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ffmpeg no expuso stdout".to_string())?;

        let reader_thread = std::thread::spawn(move || {
            let mut player = match WinMmPlayer::new(44100, 2, 16) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("[Audio] Error abriendo WinMM: {}", e);
                    return;
                }
            };
            // Acumular en bloques exactos de 2 frames AAC-ELD (2 * 1920 = 3840 bytes = ~21.7 ms).
            // `AudioPacer` mantiene el retardo A/V pedido (`audio_delay_ms`) sin que derive.
            let mut read_buf = [0u8; PCM_BLOCK_BYTES];
            let mut accum: Vec<u8> = Vec::with_capacity(PCM_BLOCK_BYTES * 2);
            let mut pacer = AudioPacer::new();
            let mut seen_flush = flush_gen.load(Ordering::Relaxed);
            let mut logged_pcm = false;

            while session_active.load(Ordering::Relaxed) && app_running.load(Ordering::Relaxed) {
                let n = match stdout.read(&mut read_buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };

                let flush_now = flush_gen.load(Ordering::Relaxed);
                if flush_now != seen_flush {
                    seen_flush = flush_now;
                    pacer.flush();
                    player.reset();
                }

                accum.extend_from_slice(&read_buf[..n]);
                while accum.len() >= PCM_BLOCK_BYTES {
                    let block: Vec<u8> = accum.drain(..PCM_BLOCK_BYTES).collect();
                    let target_ms = audio_delay_ms.load(Ordering::Relaxed);
                    let target_blocks = ((target_ms + 11) / 22).min(25) as usize;
                    let in_flight = player.blocks_in_flight();
                    if let Some(out) = pacer.push(block, target_blocks, in_flight) {
                        if !logged_pcm {
                            println!(
                                "[Audio] Reproducción PCM activa ({} bytes/bloque, sync={} ms)",
                                out.len(),
                                target_ms
                            );
                            logged_pcm = true;
                        }
                        let gain = effective_gain(&volume_bits, &local_volume_pct, &muted);
                        player.write_pcm(out, gain);
                    }
                }
            }
        });

        Ok(Self {
            child,
            stdin,
            reader_thread: Some(reader_thread),
            frame_count: 0,
        })
    }

    fn feed_frame(&mut self, aac_eld_payload: &[u8]) {
        if let Some(ref mut stdin) = self.stdin {
            // Timestamp exacto para 480 muestras @ 44100 Hz sin deriva
            let ts_ms = ((self.frame_count * 480 * 1000) / 44100) as u32;
            self.frame_count += 1;
            let tag = wrap_aac_eld_flv_tag(aac_eld_payload, ts_ms);
            let _ = stdin.write_all(&tag);
            let _ = stdin.flush();
        }
    }
}

impl Drop for FfmpegEldPipe {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(t) = self.reader_thread.take() {
            let _ = t.join();
        }
    }
}

// ============================================================================
// 4. Receptor UDP RTP de audio AirPlay RAOP (puerto 7011)
// ============================================================================

enum AudioDecoderKind {
    PcmBe16,
    Mf(MfAudioDecoder),
    FfmpegEld(FfmpegEldPipe),
}

/// Convierte volumen AirPlay en dB (`0.0` máximo, `-30.0` bajo, `-144.0` silencio) a ganancia lineal `[0.0, 1.0]`.
pub fn airplay_db_to_gain(db: f32) -> f32 {
    if db <= -140.0 {
        0.0
    } else if db >= 0.0 {
        1.0
    } else {
        10.0f32.powf(db / 20.0).clamp(0.0, 1.0)
    }
}

/// Sockets UDP (no bloqueantes) de un stream de audio.
pub struct AudioSockets {
    pub data: Arc<UdpSocket>,
    /// Canal de control: por aquí llegan los paquetes reenviados y los avisos de sincronía.
    pub control: Arc<UdpSocket>,
    /// Canal de control del iPhone, adonde se piden los reenvíos (si lo informó).
    pub phone_control: Option<SocketAddr>,
}

/// Controles compartidos con la interfaz y con el hilo de control AirPlay.
#[derive(Clone)]
pub struct AudioControls {
    pub airplay_volume_bits: Arc<AtomicU32>,
    pub local_volume_pct: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
    pub delay_ms: Arc<AtomicU32>,
    /// Se incrementa con cada `FLUSH` del iPhone.
    pub flush_gen: Arc<AtomicU32>,
    pub session_active: Arc<AtomicBool>,
    pub app_running: Arc<AtomicBool>,
}

/// Receptor UDP RTP de audio. Bloquea hasta que termina la sesión; devuelve el motivo si no hay sonido.
pub fn run_audio_receiver(
    socks: AudioSockets,
    ct: u8,
    spf: u32,
    cipher: Option<Aes128Cbc>,
    ctl: AudioControls,
    activity: &Activity,
) -> Result<(), AudioIssue> {
    let open_player = || {
        WinMmPlayer::new(44100, 2, 16).map_err(|e| {
            eprintln!("[Audio] No se pudo abrir salida de audio Windows: {}", e);
            AudioIssue::Other(e)
        })
    };
    let decoder_failed = |name: &str, e: String| {
        eprintln!("[Audio] Error iniciando decodificador {}: {}", name, e);
        AudioIssue::Other(format!("{}: {}", name, e))
    };

    let mut player_opt = if ct != 8 { Some(open_player()?) } else { None };

    let mut decoder = match ct {
        1 => {
            println!("[Audio] Formato negociado: PCM 16-bit 44.1kHz estéreo (ct=1)");
            AudioDecoderKind::PcmBe16
        }
        2 => {
            let d = MfAudioDecoder::new_alac(spf.max(352)).map_err(|e| decoder_failed("ALAC", e))?;
            println!("[Audio] Formato negociado: ALAC 44.1kHz (ct=2, spf={})", spf);
            AudioDecoderKind::Mf(d)
        }
        4 => {
            let d = MfAudioDecoder::new_aac(false).map_err(|e| decoder_failed("AAC-LC", e))?;
            println!("[Audio] Formato negociado: AAC-LC 44.1kHz (ct=4)");
            AudioDecoderKind::Mf(d)
        }
        8 => {
            let pipe = FfmpegEldPipe::start(
                ctl.airplay_volume_bits.clone(),
                ctl.local_volume_pct.clone(),
                ctl.muted.clone(),
                ctl.delay_ms.clone(),
                ctl.flush_gen.clone(),
                ctl.session_active.clone(),
                ctl.app_running.clone(),
            )
            .map_err(|e| {
                eprintln!("[Audio] {}", e);
                if ffmpeg_available() {
                    AudioIssue::Other(e)
                } else {
                    AudioIssue::NoFfmpeg
                }
            })?;
            println!("[Audio] Formato negociado: AAC-ELD 44.1kHz estéreo (ct=8) — decodificando con FFmpeg FLV + WinMM");
            AudioDecoderKind::FfmpegEld(pipe)
        }
        other => {
            eprintln!("[Audio] Códec ct={} no reconocido; intentando AAC-LC...", other);
            let d = MfAudioDecoder::new_aac(false).map_err(|e| decoder_failed("AAC-LC", e))?;
            AudioDecoderKind::Mf(d)
        }
    };

    let mut buf = [0u8; 8192];
    let mut logged_rtp = false;
    let mut reorder = RtpReorder::default();
    let mut seen_flush = ctl.flush_gen.load(Ordering::Relaxed);

    let mut resend_requests = 0u16;
    let inputs = [&*socks.data, &*socks.control];

    while ctl.session_active.load(Ordering::Relaxed) && ctl.app_running.load(Ordering::Relaxed) {
        let Ok(ready) = net::wait_any(inputs.map(|s| s.as_raw_socket()), Duration::from_millis(100))
        else {
            break;
        };
        for (sock, _) in inputs.iter().zip(ready).filter(|(_, ready)| *ready) {
            let n = match sock.recv(&mut buf) {
                Ok(n) => n,
                // Un paquete problemático (ej. ICMP o demasiado grande) no debe dejar mudo al resto
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
            };
            activity.touch();

            let flush_now = ctl.flush_gen.load(Ordering::Relaxed);
            if flush_now != seen_flush {
                seen_flush = flush_now;
                reorder.reset();
                if let Some(ref mut player) = player_opt {
                    player.reset();
                }
            }

            let Some((seq, payload_start)) = rtp_audio(&buf[..n]) else {
                continue;
            };

            // Pedir enseguida lo que falta: si el iPhone lo reenvía antes de que se agote la espera
            // de `RtpReorder`, la pérdida no se nota y no se suma ningún retraso.
            if let (Some((first, count)), Some(phone)) = (reorder.new_gap(seq), socks.phone_control) {
                let _ = socks.control.send_to(&resend_request(resend_requests, first, count), phone);
                resend_requests = resend_requests.wrapping_add(1);
            }

            let mut payload = buf[payload_start..n].to_vec();
            if let Some(ref cbc) = cipher {
                cbc.decrypt_raop_packet(&mut payload);
            }

            if !logged_rtp && !payload.is_empty() {
                println!(
                    "[Audio] Primer paquete RTP recibido ({} bytes, dec[0]=0x{:02X})",
                    payload.len(),
                    payload[0]
                );
                logged_rtp = true;
            }

            for frame_payload in reorder.push(seq, payload) {
                let pcm = match decoder {
                    AudioDecoderKind::PcmBe16 => {
                        let mut pcm = frame_payload;
                        for chunk in pcm.chunks_exact_mut(2) {
                            chunk.swap(0, 1);
                        }
                        pcm
                    }
                    AudioDecoderKind::Mf(ref mut mf) => mf.decode(&frame_payload),
                    AudioDecoderKind::FfmpegEld(ref mut pipe) => {
                        pipe.feed_frame(&frame_payload);
                        continue;
                    }
                };
                if let (false, Some(player)) = (pcm.is_empty(), player_opt.as_mut()) {
                    let gain =
                        effective_gain(&ctl.airplay_volume_bits, &ctl.local_volume_pct, &ctl.muted);
                    player.write_pcm(pcm, gain);
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_initialize_windows_aac_decoder() {
        let _aac = MfAudioDecoder::new_aac(false).expect("AAC-LC MFT debe inicializarse en Windows");
    }

    #[test]
    fn windows_aac_decoder_plays_a_real_tone() {
        // Tono de 1 kHz en AAC-LC (ADTS: cabecera de 7 bytes con el largo de cada paquete)
        let clip = include_bytes!("testdata/tone_1khz.aac");
        let mut dec = MfAudioDecoder::new_aac(false).expect("AAC-LC MFT debe inicializarse en Windows");
        let (mut pos, mut packets, mut pcm) = (0usize, 0usize, Vec::new());
        while pos + 7 <= clip.len() {
            let h = &clip[pos..];
            let len = ((h[3] as usize & 3) << 11) | ((h[4] as usize) << 3) | (h[5] as usize >> 5);
            pcm.extend(dec.decode(&h[7..len]));
            pos += len;
            packets += 1;
        }
        let samples: Vec<i16> = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let frames = samples.len() / 2;
        assert!(frames >= (packets - 2) * 1024, "{} paquetes, solo {} muestras", packets, frames);
        // Volumen del tramo central: 7296 según un decodificador de referencia
        let middle = &samples[samples.len() / 3..samples.len() * 2 / 3];
        let rms = (middle.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / middle.len() as f64).sqrt();
        assert!((6500.0..8100.0).contains(&rms), "volumen inesperado: {:.0}", rms);
    }

    /// El ffmpeg.exe que se instala con la app debe entender el sonido tal como lo manda el iPhone.
    #[test]
    #[ignore = "necesita ffmpeg.exe: corre en el CI con --include-ignored"]
    fn ffmpeg_decodes_what_the_iphone_sends() {
        // AAC-ELD: 1 kHz a la izquierda y 500 Hz, a la mitad de volumen, a la derecha.
        // Cada paquete va precedido de su largo (u16).
        let clip = include_bytes!("testdata/tones.eld");
        let mut child = spawn_ffmpeg().expect("ffmpeg.exe junto al programa o en el PATH");
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(&build_flv_aac_eld_header()).unwrap();
        let (mut pos, mut packets) = (0usize, 0u32);
        while pos < clip.len() {
            let len = u16::from_le_bytes([clip[pos], clip[pos + 1]]) as usize;
            let tag = wrap_aac_eld_flv_tag(&clip[pos + 2..][..len], packets * 480 * 1000 / 44100);
            stdin.write_all(&tag).unwrap();
            pos += 2 + len;
            packets += 1;
        }
        drop(stdin);
        let pcm = child.wait_with_output().unwrap().stdout;
        let samples: Vec<[i16; 2]> = pcm
            .chunks_exact(4)
            .map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])])
            .collect();
        assert!(samples.len() >= (packets as usize - 2) * 480, "{} paquetes, {} muestras", packets, samples.len());

        let middle = &samples[samples.len() / 4..samples.len() * 3 / 4];
        for (channel, hz, level) in [(0, 1000.0, 14142.0), (1, 500.0, 7071.0)] {
            let rms = (middle.iter().map(|s| (s[channel] as f64).powi(2)).sum::<f64>() / middle.len() as f64).sqrt();
            let crossings = middle.windows(2).filter(|w| (w[0][channel] < 0) != (w[1][channel] < 0)).count();
            let measured = crossings as f64 / 2.0 / (middle.len() as f64 / 44100.0);
            assert!((rms / level - 1.0).abs() < 0.05, "canal {}: volumen {:.0}", channel, rms);
            assert!((measured / hz - 1.0).abs() < 0.03, "canal {}: {:.0} Hz", channel, measured);
        }
    }

    /// Frame ALAC estéreo de 16 bits sin comprimir (formato "escape"): no depende de un codificador
    /// y su resultado debe ser idéntico a la entrada.
    fn alac_verbatim_frame(pcm: &[i16]) -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        let mut put = |value: u32, n: u32| bits.extend((0..n).rev().map(|b| value >> b & 1 == 1));
        put(1, 3); // elemento: par de canales
        put(0, 4); // instancia
        put(0, 12); // sin uso
        put(1, 1); // trae el número de muestras
        put(0, 2); // sin bytes desplazados
        put(1, 1); // sin comprimir
        put(pcm.len() as u32 / 2, 32);
        pcm.iter().for_each(|&s| put(s as u16 as u32, 16));
        put(7, 3); // fin
        bits.chunks(8)
            .map(|c| c.iter().enumerate().fold(0u8, |a, (i, &b)| a | (b as u8) << (7 - i)))
            .collect()
    }

    #[test]
    fn windows_alac_decoder_is_lossless() {
        let mut dec = MfAudioDecoder::new_alac(352).expect("ALAC MFT debe inicializarse en Windows");
        let mut got = Vec::new();
        let mut want = Vec::new();
        for f in 0..20i32 {
            let pcm: Vec<i16> = (0..704).map(|i| ((i * 37 + f * 1009) % 30000 - 15000) as i16).collect();
            got.extend(dec.decode(&alac_verbatim_frame(&pcm)));
            want.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
        }
        assert_eq!(got.len(), want.len(), "debe salir todo el audio, sin retener paquetes");
        assert!(got == want, "el PCM decodificado no coincide");
    }

    #[test]
    fn flv_aac_eld_framing_is_valid() {
        let hdr = build_flv_aac_eld_header();
        assert_eq!(&hdr[..3], b"FLV");
        assert_eq!(hdr.len(), 34);
        let tag = wrap_aac_eld_flv_tag(&[0x00, 0x68, 0x34, 0x00], 11);
        assert_eq!(tag[0], 0x08);
        assert_eq!(tag.len(), 21);
    }

    fn ids(v: Vec<Vec<u8>>) -> Vec<u8> {
        v.into_iter().map(|p| p[0]).collect()
    }

    #[test]
    fn rtp_reorder_recovers_after_a_lost_packet() {
        let mut r = RtpReorder::default();
        let base = 65533u16; // cruza el límite de 16 bits
        let mut out = Vec::new();
        for i in 0..20u8 {
            if i == 5 {
                continue; // perdido
            }
            let got = ids(r.push(base.wrapping_add(i as u16), vec![i]));
            if i > 8 {
                assert_eq!(got, vec![i], "tras la pérdida debe volver a entregar sin espera");
            }
            out.extend(got);
        }
        // El perdido (5) se cubre repitiendo el 4: 20 paquetes enviados, 20 reproducidos
        let want: Vec<u8> = (0..20).map(|i| if i == 5 { 4 } else { i }).collect();
        assert_eq!(out, want);
    }

    #[test]
    fn rtp_reorder_does_not_loop_audio_on_long_losses() {
        let mut r = RtpReorder::default();
        r.push(0, vec![0]);
        let mut out = Vec::new();
        for s in 8..12u8 {
            out.extend(ids(r.push(s as u16, vec![s])));
        }
        assert_eq!(out, vec![8, 9, 10, 11]);
    }

    #[test]
    fn lost_packets_are_requested_once_and_fit_back_in() {
        let mut r = RtpReorder::default();
        let (mut asked, mut out) = (Vec::new(), Vec::new());
        // Cruza el límite de 16 bits. Se pierden 65535, 0 y 3; los reenvíos llegan un paquete después
        for s in [65533u16, 65534, 1, 65535, 0, 2, 4, 3, 5, 6] {
            asked.extend(r.new_gap(s));
            out.extend(ids(r.push(s, vec![s as u8])));
        }
        assert_eq!(asked, vec![(65535, 2), (3, 1)]);
        assert_eq!(out, vec![253, 254, 255, 0, 1, 2, 3, 4, 5, 6], "sin repetir ni omitir ninguno");
        // Un salto grande es otro punto del audio, no una pérdida
        assert_eq!(r.new_gap(500), None);
        assert_eq!(r.new_gap(502), Some((501, 1)));
    }

    #[test]
    fn control_channel_packets_follow_raop_format() {
        assert_eq!(resend_request(0x0102, 0xFFFE, 3), [0x80, 0xD5, 1, 2, 0xFF, 0xFE, 0, 3]);
        let mut rtp = vec![0x80, 0x60, 0x12, 0x34, 0, 0, 0, 0, 0, 0, 0, 0, 0xAA, 0xBB];
        assert_eq!(rtp_audio(&rtp), Some((0x1234, 12)));
        // Reenviado: 4 bytes de cabecera + el paquete original
        let resent = [&[0x80, 0xD6, 0, 1][..], &rtp].concat();
        assert_eq!(rtp_audio(&resent), Some((0x1234, 16)));
        assert_eq!(resent[16..], rtp[12..]);
        // Aviso de sincronía, reenvío vacío y paquetes cortados: se ignoran
        rtp[1] = 0xD4;
        assert_eq!(rtp_audio(&rtp), None);
        assert_eq!(rtp_audio(&resent[..16]), None);
        for n in 0..=12 {
            assert_eq!(rtp_audio(&resent[4..][..n]), None);
        }
    }

    #[test]
    fn rtp_reorder_sorts_and_drops_duplicates() {
        let mut r = RtpReorder::default();
        let mut out = Vec::new();
        for s in [10u16, 12, 11, 11, 10, 13, 15, 14, 100, 101, 100] {
            out.extend(ids(r.push(s, vec![s as u8])));
        }
        assert_eq!(out, vec![10, 11, 12, 13, 14, 15, 100, 101]);
    }

    /// Simula WinMM (consume un bloque por turno) y devuelve el retardo total en bloques.
    struct Sim {
        pacer: AudioPacer,
        winmm: usize,
    }

    impl Sim {
        fn arrive(&mut self, target: usize) {
            if self.pacer.push(vec![0; PCM_BLOCK_BYTES], target, self.winmm).is_some() {
                self.winmm += 1;
            }
        }
        fn run(&mut self, turns: usize, target: usize) -> usize {
            for _ in 0..turns {
                self.arrive(target);
                self.winmm = self.winmm.saturating_sub(1);
            }
            self.pacer.queue.len() + self.winmm
        }
    }

    #[test]
    fn pacer_removes_the_delay_left_by_a_network_stall() {
        let mut s = Sim { pacer: AudioPacer::new(), winmm: 0 };
        s.run(200, 4);
        s.winmm = 1; // colchón normal
        assert_eq!(s.run(200, 4), 5);
        // Corte: WinMM se vacía y luego llegan 9 bloques de golpe
        s.winmm = 0;
        for _ in 0..9 {
            s.arrive(4);
        }
        let right_after = s.pacer.queue.len() + s.winmm;
        assert!(right_after >= 13, "{}", right_after);
        let settled = s.run(100, 4);
        assert!(settled <= 4 + AudioPacer::SLACK_BLOCKS, "quedó en {}", settled);
    }

    #[test]
    fn pacer_keeps_a_cushion_the_network_really_uses() {
        let mut s = Sim { pacer: AudioPacer::new(), winmm: 0 };
        s.run(10, 4);
        s.winmm = 5;
        for _ in 0..40 {
            s.run(20, 4);
            // Cada medio segundo la red se atrasa 5 bloques y se recupera
            s.winmm = 0;
            for _ in 0..5 {
                s.arrive(4);
            }
        }
        assert!(s.winmm >= 4, "no debe recortar el colchón en uso: {}", s.winmm);
    }

    /// Dispositivo que necesita `need` bloques en cola: con menos, se corta un turno.
    fn cuts_with_device(need: usize, seconds: usize) -> (usize, usize) {
        let mut s = Sim { pacer: AudioPacer::new(), winmm: 0 };
        let (mut early, mut late) = (0, 0);
        for turn in 0..seconds * AudioPacer::WINDOW {
            s.arrive(4);
            if s.winmm >= need {
                s.winmm -= 1;
            } else if turn < 15 * AudioPacer::WINDOW {
                early += 1;
            } else {
                late += 1;
            }
        }
        (early, late)
    }

    #[test]
    fn pacer_learns_the_cushion_a_slow_device_needs() {
        for need in 1..=5 {
            let (_, late) = cuts_with_device(need, 120);
            assert_eq!(late, 0, "un dispositivo que necesita {} bloques sigue con cortes", need);
        }
    }

    #[test]
    fn pacer_still_recovers_from_occasional_stalls() {
        let mut s = Sim { pacer: AudioPacer::new(), winmm: 0 };
        s.run(200, 4);
        for stall in 0..5 {
            s.winmm = 0;
            for _ in 0..10 {
                s.arrive(4);
            }
            let settled = s.run(20 * AudioPacer::WINDOW, 4);
            assert!(settled <= 4 + AudioPacer::SLACK_BLOCKS, "corte {}: quedó en {}", stall, settled);
        }
    }

    #[test]
    fn pacer_sync_changes_are_real_in_both_directions() {
        let mut s = Sim { pacer: AudioPacer::new(), winmm: 0 };
        s.run(50, 4);
        s.winmm = 2;
        let base = s.run(50, 4);
        assert_eq!(s.run(50, 7), base + 3, "+3 bloques");
        assert_eq!(s.run(50, 2), base - 2, "-2 bloques respecto del inicio");
        assert_eq!(s.run(50, 0), base - 4, "retardo cero");
        assert_eq!(s.run(50, 4), base, "vuelve al inicio");
    }

    #[test]
    fn crossfade_starts_in_one_block_and_ends_in_the_other() {
        let a: Vec<u8> = [1000i16; 8].iter().flat_map(|v| v.to_le_bytes()).collect();
        let b: Vec<u8> = [-3000i16; 8].iter().flat_map(|v| v.to_le_bytes()).collect();
        let m = crossfade_s16(a, &b);
        let v: Vec<i16> = m.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(v, vec![1000, 1000, 0, 0, -1000, -1000, -2000, -2000]);
    }
}
