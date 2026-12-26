//! Receptor y reproductor de audio AirPlay RAOP (UDP RTP 7011) en Rust puro (0 crates):
//! - Descifrado AES-128-CBC por paquete
//! - Decodificación PCM directo, ALAC y AAC-LC/AAC-ELD vía Windows Media Foundation MFT
//! - Reproducción de baja latencia vía Win32 `winmm.dll` (`waveOutOpen` / `waveOutWrite`)

use crate::crypto::Aes128Cbc;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::net::UdpSocket;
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
}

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
        })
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

        // Techo de cola (~215 ms máximo) para evitar cortes ante micro-saltos Wi-Fi sin acumular atraso
        if self.in_flight.len() > 10 {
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

// CLSID_CMSALACDecoderMFT = {926D1956-637C-435B-B1AC-0B3C504493C1}
const CLSID_CMS_ALAC_DEC_MFT: Guid = Guid {
    data1: 0x926D1956,
    data2: 0x637C,
    data3: 0x435B,
    data4: [0xB1, 0xAC, 0x0B, 0x3C, 0x50, 0x44, 0x93, 0xC1],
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
        )
    }

    fn create(
        clsid: &Guid,
        subtype: &Guid,
        user_data: Option<&[u8]>,
        is_aac: bool,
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

impl FfmpegEldPipe {
    fn start(
        volume_bits: Arc<AtomicU32>,
        local_volume_pct: Arc<AtomicU32>,
        muted: Arc<AtomicBool>,
        audio_delay_ms: Arc<AtomicU32>,
        session_active: Arc<AtomicBool>,
        app_running: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new("ffmpeg")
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
            .map_err(|e| format!("No se pudo iniciar ffmpeg para AAC-ELD: {}", e))?;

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
            // Acumular en bloques exactos de 2 frames AAC-ELD (2 * 1920 = 3840 bytes = ~21.7 ms)
            // con cola de sincronización A/V ajustable en vivo (`audio_delay_ms`).
            const CHUNK_BYTES: usize = 1920 * 2;
            let mut read_buf = [0u8; 3840];
            let mut accum: Vec<u8> = Vec::with_capacity(CHUNK_BYTES * 2);
            let mut delay_queue: VecDeque<Vec<u8>> = VecDeque::with_capacity(32);
            let mut logged_pcm = false;

            while session_active.load(Ordering::Relaxed) && app_running.load(Ordering::Relaxed) {
                match stdout.read(&mut read_buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        accum.extend_from_slice(&read_buf[..n]);
                        while accum.len() >= CHUNK_BYTES {
                            let chunk: Vec<u8> = accum.drain(..CHUNK_BYTES).collect();
                            delay_queue.push_back(chunk);

                            let target_ms = audio_delay_ms.load(Ordering::Relaxed);
                            let target_chunks = ((target_ms + 11) / 22).min(25) as usize;

                            // Si la cola supera el retardo objetivo, reproducir para mantener sincronía exacta
                            while delay_queue.len() > target_chunks {
                                if let Some(out_chunk) = delay_queue.pop_front() {
                                    if !logged_pcm {
                                        println!(
                                            "[Audio] Reproducción PCM activa ({} bytes/bloque, sync={} ms)",
                                            out_chunk.len(),
                                            target_ms
                                        );
                                        logged_pcm = true;
                                    }
                                    let gain = effective_gain(&volume_bits, &local_volume_pct, &muted);
                                    player.write_pcm(out_chunk, gain);
                                }
                            }
                        }
                    }
                    Err(_) => break,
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

/// Inicia el hilo receptor UDP RTP de audio en `data_port` (por defecto 7011).
pub fn run_audio_receiver(
    data_port: u16,
    ct: u8,
    spf: u32,
    cipher: Option<Aes128Cbc>,
    volume_bits: Arc<AtomicU32>,
    local_volume_pct: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    audio_delay_ms: Arc<AtomicU32>,
    session_active: Arc<AtomicBool>,
    app_running: Arc<AtomicBool>,
) -> io::Result<()> {
    let sock = UdpSocket::bind(format!("0.0.0.0:{}", data_port))?;
    sock.set_read_timeout(Some(Duration::from_millis(200)))?;

    let mut player_opt = if ct != 8 {
        match WinMmPlayer::new(44100, 2, 16) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("[Audio] No se pudo abrir salida de audio Windows: {}", e);
                return Ok(());
            }
        }
    } else {
        None
    };

    let mut decoder = match ct {
        1 => {
            println!("[Audio] Formato negociado: PCM 16-bit 44.1kHz estéreo (ct=1)");
            AudioDecoderKind::PcmBe16
        }
        2 => match MfAudioDecoder::new_alac(spf.max(352)) {
            Ok(d) => {
                println!("[Audio] Formato negociado: ALAC 44.1kHz (ct=2, spf={})", spf);
                AudioDecoderKind::Mf(d)
            }
            Err(e) => {
                eprintln!("[Audio] Error iniciando decodificador ALAC: {}", e);
                return Ok(());
            }
        },
        4 => match MfAudioDecoder::new_aac(false) {
            Ok(d) => {
                println!("[Audio] Formato negociado: AAC-LC 44.1kHz (ct=4)");
                AudioDecoderKind::Mf(d)
            }
            Err(e) => {
                eprintln!("[Audio] Error iniciando decodificador AAC-LC: {}", e);
                return Ok(());
            }
        },
        8 => match FfmpegEldPipe::start(
            volume_bits.clone(),
            local_volume_pct.clone(),
            muted.clone(),
            audio_delay_ms.clone(),
            session_active.clone(),
            app_running.clone(),
        ) {
            Ok(pipe) => {
                println!("[Audio] Formato negociado: AAC-ELD 44.1kHz estéreo (ct=8) — decodificando con FFmpeg FLV + WinMM");
                AudioDecoderKind::FfmpegEld(pipe)
            }
            Err(e) => {
                eprintln!("[Audio] {}", e);
                return Ok(());
            }
        },
        other => {
            eprintln!("[Audio] Códec ct={} no reconocido; intentando AAC-LC...", other);
            match MfAudioDecoder::new_aac(false) {
                Ok(d) => AudioDecoderKind::Mf(d),
                Err(_) => return Ok(()),
            }
        }
    };

    let mut buf = [0u8; 8192];
    let mut logged_rtp = false;
    let mut expected_seq: Option<u16> = None;
    let mut reorder_buf: std::collections::BTreeMap<u16, Vec<u8>> = std::collections::BTreeMap::new();

    while session_active.load(Ordering::Relaxed) && app_running.load(Ordering::Relaxed) {
        let n = match sock.recv(&mut buf) {
            Ok(n) if n > 12 => n,
            Ok(_) => continue,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        };

        let pt = buf[1] & 0x7F;
        let (seq, payload_start) = if pt == 0x60 {
            (u16::from_be_bytes([buf[2], buf[3]]), 12)
        } else if pt == 0x56 && n > 16 {
            (u16::from_be_bytes([buf[6], buf[7]]), 16)
        } else {
            continue;
        };

        let mut payload = buf[payload_start..n].to_vec();
        if let Some(ref cbc) = cipher {
            cbc.decrypt_raop_packet(&mut payload);
        }

        if !logged_rtp && !payload.is_empty() {
            println!(
                "[Audio] Primer paquete RTP recibido en UDP {} ({} bytes, pt=0x{:02X}, dec[0]=0x{:02X})",
                data_port,
                payload.len(),
                pt,
                payload[0]
            );
            logged_rtp = true;
        }

        // Pequeño buffer de reordenamiento RTP (evita saltos/duplicados por Wi-Fi)
        let mut ready_frames: Vec<Vec<u8>> = Vec::new();
        match expected_seq {
            None => {
                expected_seq = Some(seq.wrapping_add(1));
                ready_frames.push(payload);
            }
            Some(exp) => {
                let diff = seq.wrapping_sub(exp) as i16;
                if diff < 0 {
                    // Paquete viejo o duplicado: ignorar
                } else if diff == 0 {
                    ready_frames.push(payload);
                    let mut next = exp.wrapping_add(1);
                    while let Some(p) = reorder_buf.remove(&next) {
                        ready_frames.push(p);
                        next = next.wrapping_add(1);
                    }
                    expected_seq = Some(next);
                } else if diff <= 16 {
                    reorder_buf.insert(seq, payload);
                    // Si hay más de 2 paquetes esperando, avanzar para mantener latencia mínima
                    if reorder_buf.len() > 2 {
                        let mut next = exp;
                        while reorder_buf.len() > 1 {
                            if let Some(p) = reorder_buf.remove(&next) {
                                ready_frames.push(p);
                            }
                            next = next.wrapping_add(1);
                        }
                        expected_seq = Some(next);
                    }
                } else {
                    // Salto grande de secuencia (ej. pausa/reanudar): resincronizar
                    reorder_buf.clear();
                    expected_seq = Some(seq.wrapping_add(1));
                    ready_frames.push(payload);
                }
            }
        }

        for frame_payload in ready_frames {
            match decoder {
                AudioDecoderKind::PcmBe16 => {
                    let mut pcm = frame_payload;
                    for chunk in pcm.chunks_exact_mut(2) {
                        chunk.swap(0, 1);
                    }
                    let gain = effective_gain(&volume_bits, &local_volume_pct, &muted);
                    if let Some(ref mut player) = player_opt {
                        player.write_pcm(pcm, gain);
                    }
                }
                AudioDecoderKind::Mf(ref mut mf) => {
                    let pcm = mf.decode(&frame_payload);
                    if !pcm.is_empty() {
                        let gain = effective_gain(&volume_bits, &local_volume_pct, &muted);
                        if let Some(ref mut player) = player_opt {
                            player.write_pcm(pcm, gain);
                        }
                    }
                }
                AudioDecoderKind::FfmpegEld(ref mut pipe) => {
                    pipe.feed_frame(&frame_payload);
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
        if std::env::var("CI").is_ok() {
            return;
        }
        let _aac = MfAudioDecoder::new_aac(false).expect("AAC-LC MFT debe inicializarse en Windows");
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
}
