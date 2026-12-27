//! Decodificador H.264 (AVC) usando Windows Media Foundation (`CMSH264DecoderMFT`)
//! mediante FFI directo a COM (`ole32.dll` y `mfplat.dll`), sin crates externos.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    /// Píxeles BGRA32 (top-down: fila 0 arriba) listos para Win32 `StretchDIBits`.
    pub bgra: Vec<u8>,
}

type HResult = i32;

const S_OK: HResult = 0;
const COINIT_MULTITHREADED: u32 = 0x0;
const CLSCTX_INPROC_SERVER: u32 = 0x1;
const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_NOSOCKET: u32 = 0x1;

const MF_E_TRANSFORM_NEED_MORE_INPUT: HResult = 0xC00D_6D72_u32 as i32;
const MF_E_TRANSFORM_STREAM_CHANGE: HResult = 0xC00D_6D61_u32 as i32;
const MF_E_NOTACCEPTING: HResult = 0xC00D_36B5_u32 as i32;

const MFT_MESSAGE_COMMAND_FLUSH: u32 = 0x0000_0000;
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

const CLSID_CMS_H264_DECODER_MFT: Guid = Guid {
    data1: 0x62CE7E72,
    data2: 0x4C71,
    data3: 0x4D20,
    data4: [0xB1, 0x5D, 0x45, 0x28, 0x31, 0xA8, 0x7D, 0x9D],
};

const IID_IMF_TRANSFORM: Guid = Guid {
    data1: 0xBF94C121,
    data2: 0x5B05,
    data3: 0x4E6F,
    data4: [0x80, 0x00, 0xBA, 0x59, 0x89, 0x61, 0x41, 0x4D],
};

const MF_MEDIA_TYPE_VIDEO: Guid = Guid {
    data1: 0x73646976,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

const MF_VIDEO_FORMAT_H264: Guid = Guid {
    data1: 0x34363248,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

const MF_VIDEO_FORMAT_NV12: Guid = Guid {
    data1: 0x3231564E,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

const MF_VIDEO_FORMAT_IYUV: Guid = Guid {
    data1: 0x56555949,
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

const MF_MT_FRAME_SIZE: Guid = Guid {
    data1: 0x1652C33D,
    data2: 0xD6B2,
    data3: 0x4012,
    data4: [0xB8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xA3, 0x7D],
};

const MF_MT_DEFAULT_STRIDE: Guid = Guid {
    data1: 0x644B4E48,
    data2: 0x1E02,
    data3: 0x4516,
    data4: [0xB0, 0xEB, 0xC0, 0x1C, 0xA9, 0xD4, 0x9A, 0xC6],
};

const MF_MT_MINIMUM_DISPLAY_APERTURE: Guid = Guid {
    data1: 0xD7388766,
    data2: 0x18FE,
    data3: 0x48C6,
    data4: [0xA1, 0x77, 0xEE, 0x89, 0x48, 0x67, 0xC8, 0xC4],
};

const CODECAPI_AV_LOW_LATENCY_MODE: Guid = Guid {
    data1: 0x9C27891A,
    data2: 0xED7A,
    data3: 0x40E1,
    data4: [0x88, 0xE8, 0xB2, 0x27, 0x27, 0xA0, 0x24, 0xEE],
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

#[repr(C)]
struct MfOffset {
    fract: u16,
    value: i16,
}

#[repr(C)]
struct MfVideoArea {
    offset_x: MfOffset,
    offset_y: MfOffset,
    area_cx: i32,
    area_cy: i32,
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

/// Helper seguro para obtener un puntero de función de una vtable COM por índice.
#[inline]
unsafe fn vtable_entry(obj: *mut c_void, index: usize) -> *const c_void {
    let vtable = *(obj as *const *const *const c_void);
    *vtable.add(index)
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let func: extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(vtable_entry(obj, 2));
        func(obj);
    }
}

// --- Métodos de IMFAttributes (compartidos por IMFMediaType y IMFSample) ---

unsafe fn attrs_get_uint32(obj: *mut c_void, key: &Guid, out: &mut u32) -> HResult {
    let func: extern "system" fn(*mut c_void, *const Guid, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(obj, 7));
    func(obj, key, out)
}

unsafe fn attrs_get_uint64(obj: *mut c_void, key: &Guid, out: &mut u64) -> HResult {
    let func: extern "system" fn(*mut c_void, *const Guid, *mut u64) -> HResult =
        std::mem::transmute(vtable_entry(obj, 8));
    func(obj, key, out)
}

unsafe fn attrs_get_guid(obj: *mut c_void, key: &Guid, out: &mut Guid) -> HResult {
    let func: extern "system" fn(*mut c_void, *const Guid, *mut Guid) -> HResult =
        std::mem::transmute(vtable_entry(obj, 10));
    func(obj, key, out)
}

unsafe fn attrs_get_blob(
    obj: *mut c_void,
    key: &Guid,
    buf: *mut u8,
    buf_size: u32,
    blob_size: *mut u32,
) -> HResult {
    let func: extern "system" fn(*mut c_void, *const Guid, *mut u8, u32, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(obj, 15));
    func(obj, key, buf, buf_size, blob_size)
}

unsafe fn attrs_set_uint32(obj: *mut c_void, key: &Guid, val: u32) -> HResult {
    let func: extern "system" fn(*mut c_void, *const Guid, u32) -> HResult =
        std::mem::transmute(vtable_entry(obj, 21));
    func(obj, key, val)
}

unsafe fn attrs_set_guid(obj: *mut c_void, key: &Guid, val: &Guid) -> HResult {
    let func: extern "system" fn(*mut c_void, *const Guid, *const Guid) -> HResult =
        std::mem::transmute(vtable_entry(obj, 24));
    func(obj, key, val)
}

// --- Métodos de IMFTransform ---

unsafe fn mft_get_output_stream_info(
    mft: *mut c_void,
    stream_id: u32,
    info: &mut MftOutputStreamInfo,
) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, *mut MftOutputStreamInfo) -> HResult =
        std::mem::transmute(vtable_entry(mft, 7));
    func(mft, stream_id, info)
}

unsafe fn mft_get_attributes(mft: *mut c_void, out: *mut *mut c_void) -> HResult {
    let func: extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(mft, 8));
    func(mft, out)
}

unsafe fn mft_get_output_available_type(
    mft: *mut c_void,
    stream_id: u32,
    type_index: u32,
    out_type: *mut *mut c_void,
) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(mft, 14));
    func(mft, stream_id, type_index, out_type)
}

unsafe fn mft_set_input_type(
    mft: *mut c_void,
    stream_id: u32,
    media_type: *mut c_void,
    flags: u32,
) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 15));
    func(mft, stream_id, media_type, flags)
}

unsafe fn mft_set_output_type(
    mft: *mut c_void,
    stream_id: u32,
    media_type: *mut c_void,
    flags: u32,
) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 16));
    func(mft, stream_id, media_type, flags)
}

unsafe fn mft_process_message(mft: *mut c_void, message: u32, param: usize) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, usize) -> HResult =
        std::mem::transmute(vtable_entry(mft, 23));
    func(mft, message, param)
}

unsafe fn mft_process_input(
    mft: *mut c_void,
    stream_id: u32,
    sample: *mut c_void,
    flags: u32,
) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 24));
    func(mft, stream_id, sample, flags)
}

unsafe fn mft_process_output(
    mft: *mut c_void,
    flags: u32,
    count: u32,
    buffers: *mut MftOutputDataBuffer,
    status: *mut u32,
) -> HResult {
    let func: extern "system" fn(*mut c_void, u32, u32, *mut MftOutputDataBuffer, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(mft, 25));
    func(mft, flags, count, buffers, status)
}

// --- Métodos de IMFSample ---

unsafe fn sample_set_time(sample: *mut c_void, time_100ns: i64) -> HResult {
    let func: extern "system" fn(*mut c_void, i64) -> HResult =
        std::mem::transmute(vtable_entry(sample, 36));
    func(sample, time_100ns)
}

unsafe fn sample_convert_to_contiguous_buffer(
    sample: *mut c_void,
    out_buf: *mut *mut c_void,
) -> HResult {
    let func: extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(sample, 41));
    func(sample, out_buf)
}

unsafe fn sample_add_buffer(sample: *mut c_void, buf: *mut c_void) -> HResult {
    let func: extern "system" fn(*mut c_void, *mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(sample, 42));
    func(sample, buf)
}

// --- Métodos de IMFMediaBuffer ---

unsafe fn buffer_lock(
    buf: *mut c_void,
    ptr: *mut *mut u8,
    max_len: *mut u32,
    cur_len: *mut u32,
) -> HResult {
    let func: extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HResult =
        std::mem::transmute(vtable_entry(buf, 3));
    func(buf, ptr, max_len, cur_len)
}

unsafe fn buffer_unlock(buf: *mut c_void) -> HResult {
    let func: extern "system" fn(*mut c_void) -> HResult =
        std::mem::transmute(vtable_entry(buf, 4));
    func(buf)
}

unsafe fn buffer_set_current_length(buf: *mut c_void, len: u32) -> HResult {
    let func: extern "system" fn(*mut c_void, u32) -> HResult =
        std::mem::transmute(vtable_entry(buf, 6));
    func(buf, len)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PixelFormat {
    Nv12,
    Iyuv,
}

pub struct H264Decoder {
    mft: *mut c_void,
    coded_width: u32,
    coded_height: u32,
    display_width: u32,
    display_height: u32,
    stride: usize,
    pixel_format: PixelFormat,
    com_inited: bool,
    mf_started: bool,
    /// Memoria de cuadros ya mostrados, lista para reutilizar (cada cuadro ocupa ~8 MB).
    spare: Vec<Vec<u8>>,
}

// COM se inicializa en modo COINIT_MULTITHREADED (MTA), por lo que el MFT puede usarse bajo Mutex entre hilos.
unsafe impl Send for H264Decoder {}

impl H264Decoder {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let hr_co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
            let com_inited = hr_co == S_OK || hr_co == 1; // S_OK o S_FALSE

            let hr_mf = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
            if hr_mf < 0 {
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("MFStartup 0x{:08X}", hr_mf as u32));
            }

            let mut mft: *mut c_void = null_mut();
            let hr = CoCreateInstance(
                &CLSID_CMS_H264_DECODER_MFT,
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
                return Err(format!(
                    "CMSH264DecoderMFT 0x{:08X}",
                    hr as u32
                ));
            }

            // Activar modo de baja latencia (salida inmediata frame a frame)
            let mut mft_attrs: *mut c_void = null_mut();
            if mft_get_attributes(mft, &mut mft_attrs) >= 0 && !mft_attrs.is_null() {
                let _ = attrs_set_uint32(mft_attrs, &CODECAPI_AV_LOW_LATENCY_MODE, 1);
                com_release(mft_attrs);
            }

            // Configurar tipo de entrada H.264
            let mut in_type: *mut c_void = null_mut();
            let hr = MFCreateMediaType(&mut in_type);
            if hr < 0 {
                com_release(mft);
                MFShutdown();
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("MFCreateMediaType 0x{:08X}", hr as u32));
            }
            let _ = attrs_set_guid(in_type, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
            let _ = attrs_set_guid(in_type, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_H264);

            let hr = mft_set_input_type(mft, 0, in_type, 0);
            com_release(in_type);
            if hr < 0 {
                com_release(mft);
                MFShutdown();
                if com_inited {
                    CoUninitialize();
                }
                return Err(format!("SetInputType(H264) 0x{:08X}", hr as u32));
            }

            let mut dec = Self {
                mft,
                coded_width: 0,
                coded_height: 0,
                display_width: 0,
                display_height: 0,
                stride: 0,
                pixel_format: PixelFormat::Nv12,
                com_inited,
                mf_started: true,
                spare: Vec::new(),
            };

            dec.configure_output_type()?;

            let _ = mft_process_message(dec.mft, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = mft_process_message(dec.mft, MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            Ok(dec)
        }
    }

    pub fn flush(&mut self) {
        unsafe {
            let _ = mft_process_message(self.mft, MFT_MESSAGE_COMMAND_FLUSH, 0);
        }
    }

    fn configure_output_type(&mut self) -> Result<(), String> {
        unsafe {
            let mut idx = 0u32;
            loop {
                let mut out_type: *mut c_void = null_mut();
                let hr = mft_get_output_available_type(self.mft, 0, idx, &mut out_type);
                if hr < 0 || out_type.is_null() {
                    return Err("CMSH264DecoderMFT: NV12 / IYUV".into());
                }

                let mut subtype = Guid {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                };
                let got_sub = attrs_get_guid(out_type, &MF_MT_SUBTYPE, &mut subtype) >= 0;

                if got_sub
                    && (subtype == MF_VIDEO_FORMAT_NV12 || subtype == MF_VIDEO_FORMAT_IYUV)
                {
                    let hr_set = mft_set_output_type(self.mft, 0, out_type, 0);
                    if hr_set >= 0 {
                        self.pixel_format = if subtype == MF_VIDEO_FORMAT_NV12 {
                            PixelFormat::Nv12
                        } else {
                            PixelFormat::Iyuv
                        };

                        let mut frame_size = 0u64;
                        if attrs_get_uint64(out_type, &MF_MT_FRAME_SIZE, &mut frame_size) >= 0 {
                            self.coded_width = (frame_size >> 32) as u32;
                            self.coded_height = (frame_size & 0xFFFF_FFFF) as u32;
                        }

                        let mut stride_u32 = 0u32;
                        if attrs_get_uint32(out_type, &MF_MT_DEFAULT_STRIDE, &mut stride_u32) >= 0 {
                            let s = stride_u32 as i32;
                            self.stride = s.unsigned_abs() as usize;
                        } else {
                            self.stride = self.coded_width as usize;
                        }

                        // Leer apertura de visualización real (evita franjas de padding de 16px)
                        self.display_width = self.coded_width;
                        self.display_height = self.coded_height;
                        let mut area = MfVideoArea {
                            offset_x: MfOffset { fract: 0, value: 0 },
                            offset_y: MfOffset { fract: 0, value: 0 },
                            area_cx: 0,
                            area_cy: 0,
                        };
                        let mut blob_size = 0u32;
                        if attrs_get_blob(
                            out_type,
                            &MF_MT_MINIMUM_DISPLAY_APERTURE,
                            (&mut area as *mut MfVideoArea) as *mut u8,
                            std::mem::size_of::<MfVideoArea>() as u32,
                            &mut blob_size,
                        ) >= 0
                            && area.area_cx > 0
                            && area.area_cy > 0
                        {
                            self.display_width = (area.area_cx as u32).min(self.coded_width);
                            self.display_height = (area.area_cy as u32).min(self.coded_height);
                        }

                        com_release(out_type);
                        return Ok(());
                    }
                }

                com_release(out_type);
                idx += 1;
            }
        }
    }

    /// Devuelve la memoria de un cuadro que ya no se usa.
    pub fn recycle(&mut self, buf: Vec<u8>) {
        if self.spare.len() < 2 {
            self.spare.push(buf);
        }
    }

    /// Alimenta un paquete H.264 Annex-B y devuelve los frames BGRA decodificados.
    ///
    /// Todo paquete se decodifica (los siguientes dependen de él), pero si `is_stale` indica que ya
    /// hay uno más nuevo esperando, se omite la conversión a BGRA para recuperar el atraso.
    pub fn decode(
        &mut self,
        annex_b: &[u8],
        timestamp_ms: u32,
        is_stale: &dyn Fn() -> bool,
    ) -> Result<Vec<DecodedFrame>, String> {
        if annex_b.is_empty() {
            return Ok(Vec::new());
        }

        let mut frames = Vec::new();

        unsafe {
            let sample = create_input_sample(annex_b, timestamp_ms)?;
            let mut hr = mft_process_input(self.mft, 0, sample, 0);

            if hr == MF_E_NOTACCEPTING {
                if let Err(e) = self.drain_output(&mut frames, is_stale) {
                    com_release(sample);
                    return Err(e);
                }
                hr = mft_process_input(self.mft, 0, sample, 0);
            }
            com_release(sample);

            if hr < 0 && hr != MF_E_NOTACCEPTING {
                return Err(format!("ProcessInput falló: 0x{:08X}", hr as u32));
            }

            self.drain_output(&mut frames, is_stale)?;
        }

        Ok(frames)
    }

    unsafe fn drain_output(
        &mut self,
        frames: &mut Vec<DecodedFrame>,
        is_stale: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        // Tras un cambio de formato (conexión nueva o giro del iPhone) el decodificador puede
        // contestar por un instante que le faltan datos aunque ya tenga la imagen. Sin reintentar,
        // esa primera imagen no se vería hasta que el iPhone mandara otra: con la pantalla quieta,
        // quedaba la anterior.
        const FORMAT_CHANGE_GRACE: Duration = Duration::from_millis(40);
        let mut pending_since: Option<Instant> = None;

        let mut rounds = 0;
        while rounds < 8 {
            let mut stream_info = MftOutputStreamInfo {
                dw_flags: 0,
                cb_size: 0,
                cb_alignment: 0,
            };
            let hr_info = mft_get_output_stream_info(self.mft, 0, &mut stream_info);
            if hr_info < 0 {
                return Err(format!(
                    "GetOutputStreamInfo falló: 0x{:08X}",
                    hr_info as u32
                ));
            }

            let mft_provides = (stream_info.dw_flags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))
                != 0;

            let mut out_sample: *mut c_void = null_mut();
            if !mft_provides {
                let alloc_size = stream_info.cb_size.max(1024 * 1024);
                out_sample = create_empty_sample(alloc_size)?;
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
                if !out_data.p_sample.is_null() {
                    com_release(out_data.p_sample);
                }
                self.configure_output_type()?;
                pending_since = Some(Instant::now());
                rounds += 1;
                continue;
            }

            if hr == MF_E_TRANSFORM_NEED_MORE_INPUT {
                if !out_data.p_sample.is_null() {
                    com_release(out_data.p_sample);
                }
                if pending_since.is_some_and(|t| t.elapsed() < FORMAT_CHANGE_GRACE) {
                    std::thread::sleep(Duration::from_micros(200));
                    continue;
                }
                break;
            }

            if hr < 0 {
                if !out_data.p_sample.is_null() {
                    com_release(out_data.p_sample);
                }
                return Err(format!("ProcessOutput falló: 0x{:08X}", hr as u32));
            }

            pending_since = None;
            rounds += 1;
            if !out_data.p_sample.is_null() {
                if !is_stale() {
                    if let Some(frame) = self.extract_bgra_frame(out_data.p_sample) {
                        frames.push(frame);
                    }
                }
                com_release(out_data.p_sample);
            }
        }

        Ok(())
    }

    unsafe fn extract_bgra_frame(&mut self, sample: *mut c_void) -> Option<DecodedFrame> {
        if self.display_width == 0 || self.display_height == 0 || self.coded_height == 0 {
            return None;
        }

        let mut buf: *mut c_void = null_mut();
        if sample_convert_to_contiguous_buffer(sample, &mut buf) < 0 || buf.is_null() {
            return None;
        }

        let mut data_ptr: *mut u8 = null_mut();
        let mut max_len = 0u32;
        let mut cur_len = 0u32;
        if buffer_lock(buf, &mut data_ptr, &mut max_len, &mut cur_len) < 0 || data_ptr.is_null() {
            com_release(buf);
            return None;
        }

        let slice = std::slice::from_raw_parts(data_ptr, cur_len as usize);
        let w = self.display_width as usize;
        let h = self.display_height as usize;
        let stride = self.stride.max(w);
        let coded_h = self.coded_height as usize;

        let bgra = match self.pixel_format {
            PixelFormat::Nv12 => {
                let mut out = self.spare.pop().unwrap_or_default();
                out.resize(w * h * 4, 0);
                nv12_to_bgra(slice, w, h, stride, coded_h, &mut out).then_some(out)
            }
            PixelFormat::Iyuv => iyuv_to_bgra(slice, w, h, stride, coded_h),
        };

        let _ = buffer_unlock(buf);
        com_release(buf);

        bgra.map(|pixels| DecodedFrame {
            width: self.display_width,
            height: self.display_height,
            bgra: pixels,
        })
    }
}

impl Drop for H264Decoder {
    fn drop(&mut self) {
        unsafe {
            if !self.mft.is_null() {
                com_release(self.mft);
                self.mft = null_mut();
            }
            if self.mf_started {
                let _ = MFShutdown();
                self.mf_started = false;
            }
            if self.com_inited {
                CoUninitialize();
                self.com_inited = false;
            }
        }
    }
}

unsafe fn create_input_sample(data: &[u8], timestamp_ms: u32) -> Result<*mut c_void, String> {
    let mut sample: *mut c_void = null_mut();
    let hr = MFCreateSample(&mut sample);
    if hr < 0 || sample.is_null() {
        return Err(format!("MFCreateSample falló: 0x{:08X}", hr as u32));
    }

    let mut buf: *mut c_void = null_mut();
    let hr = MFCreateMemoryBuffer(data.len() as u32, &mut buf);
    if hr < 0 || buf.is_null() {
        com_release(sample);
        return Err(format!("MFCreateMemoryBuffer falló: 0x{:08X}", hr as u32));
    }

    let mut dst: *mut u8 = null_mut();
    let mut max_len = 0u32;
    let mut cur_len = 0u32;
    let hr = buffer_lock(buf, &mut dst, &mut max_len, &mut cur_len);
    if hr < 0 || dst.is_null() {
        com_release(buf);
        com_release(sample);
        return Err(format!("IMFMediaBuffer::Lock falló: 0x{:08X}", hr as u32));
    }

    std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
    let _ = buffer_unlock(buf);
    let _ = buffer_set_current_length(buf, data.len() as u32);
    let _ = sample_add_buffer(sample, buf);
    let _ = sample_set_time(sample, (timestamp_ms as i64) * 10_000);
    com_release(buf);

    Ok(sample)
}

unsafe fn create_empty_sample(size: u32) -> Result<*mut c_void, String> {
    let mut sample: *mut c_void = null_mut();
    let hr = MFCreateSample(&mut sample);
    if hr < 0 || sample.is_null() {
        return Err(format!("MFCreateSample(out) falló: 0x{:08X}", hr as u32));
    }

    let mut buf: *mut c_void = null_mut();
    let hr = MFCreateMemoryBuffer(size, &mut buf);
    if hr < 0 || buf.is_null() {
        com_release(sample);
        return Err(format!(
            "MFCreateMemoryBuffer(out) falló: 0x{:08X}",
            hr as u32
        ));
    }

    let _ = sample_add_buffer(sample, buf);
    com_release(buf);
    Ok(sample)
}

#[inline(always)]
fn clamp_u8(v: i32) -> u8 {
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u8
    }
}

/// Conversión en enteros de NV12 (BT.709 / video HD) a BGRA32. `out` debe medir `width * height * 4`.
/// Devuelve `false` si `src` no contiene el cuadro completo.
fn nv12_to_bgra(
    src: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    coded_height: usize,
    out: &mut [u8],
) -> bool {
    let uv_offset = stride * coded_height;
    let needed = uv_offset + stride * height.div_ceil(2);
    if src.len() < needed || out.len() != width * height * 4 || width == 0 {
        return false;
    }

    for (y, dst_row) in out.chunks_exact_mut(width * 4).enumerate() {
        let y_row = &src[y * stride..y * stride + width];
        let uv_row_start = uv_offset + (y >> 1) * stride;
        let uv_row = &src[uv_row_start..uv_row_start + stride];
        #[cfg(target_arch = "x86_64")]
        let done = nv12_row_sse2(y_row, uv_row, dst_row);
        #[cfg(not(target_arch = "x86_64"))]
        let done = 0;
        nv12_row_scalar(y_row, uv_row, dst_row, done);
    }
    true
}

/// Versión de referencia, píxel a píxel, desde la columna `from` (siempre par).
fn nv12_row_scalar(y_row: &[u8], uv_row: &[u8], dst_row: &mut [u8], from: usize) {
    for x in from..y_row.len() {
        let uv_idx = (x & !1).min(uv_row.len().saturating_sub(2));
        let u = uv_row[uv_idx] as i32 - 128;
        let v = uv_row[uv_idx + 1] as i32 - 128;
        let c = (y_row[x] as i32 - 16).max(0) * 298;
        let o = x * 4;
        dst_row[o] = clamp_u8((c + 541 * u + 128) >> 8);
        dst_row[o + 1] = clamp_u8((c - 55 * u - 136 * v + 128) >> 8);
        dst_row[o + 2] = clamp_u8((c + 459 * v + 128) >> 8);
        dst_row[o + 3] = 255;
    }
}

/// Mismo cálculo, 8 píxeles por vuelta, con SSE2 (presente en todo Windows x64).
/// Devuelve cuántas columnas convirtió. El resultado es idéntico bit a bit a `nv12_row_scalar`.
#[cfg(target_arch = "x86_64")]
fn nv12_row_sse2(y_row: &[u8], uv_row: &[u8], dst_row: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    let blocks = (y_row.len() / 8).min(uv_row.len() / 8).min(dst_row.len() / 32);
    // SAFETY: SSE2 es parte de x86_64, y `blocks` garantiza 8 bytes de Y, 8 de UV y 32 de destino
    // por vuelta. Todas las cargas y escrituras son sin alineación.
    unsafe {
        let zero = _mm_setzero_si128();
        let k16 = _mm_set1_epi16(16);
        let k128 = _mm_set1_epi16(128);
        let round = _mm_set1_epi32(128);
        let alpha = _mm_set1_epi16(255);
        // Coeficientes por pares (Y, croma) para _mm_madd_epi16: a*ca + b*cb en 32 bits exactos
        let k_yu_b = _mm_set1_epi32((541 << 16) | 298);
        let k_yv_r = _mm_set1_epi32((459 << 16) | 298);
        let k_yu_g = _mm_set1_epi32(((-55i32) << 16) | 298);
        let k_v_g = _mm_set1_epi32((-136i32) & 0xFFFF);

        for b in 0..blocks {
            let y8 = _mm_loadl_epi64(y_row.as_ptr().add(b * 8) as *const __m128i);
            let uv8 = _mm_loadl_epi64(uv_row.as_ptr().add(b * 8) as *const __m128i);
            // max(Y - 16, 0): la resta saturada sin signo ya hace el recorte
            let y = _mm_subs_epu16(_mm_unpacklo_epi8(y8, zero), k16);
            let uv = _mm_sub_epi16(_mm_unpacklo_epi8(uv8, zero), k128);
            // u0 u0 u1 u1 u2 u2 u3 u3 / v0 v0 v1 v1 ...
            let u = _mm_shufflehi_epi16(_mm_shufflelo_epi16(uv, 0b10_10_00_00), 0b10_10_00_00);
            let v = _mm_shufflehi_epi16(_mm_shufflelo_epi16(uv, 0b11_11_01_01), 0b11_11_01_01);

            let scale = |a: __m128i| _mm_srai_epi32(_mm_add_epi32(a, round), 8);
            let (yu_lo, yu_hi) = (_mm_unpacklo_epi16(y, u), _mm_unpackhi_epi16(y, u));
            let (yv_lo, yv_hi) = (_mm_unpacklo_epi16(y, v), _mm_unpackhi_epi16(y, v));
            let (v_lo, v_hi) = (_mm_unpacklo_epi16(v, zero), _mm_unpackhi_epi16(v, zero));

            let blue = _mm_packs_epi32(
                scale(_mm_madd_epi16(yu_lo, k_yu_b)),
                scale(_mm_madd_epi16(yu_hi, k_yu_b)),
            );
            let red = _mm_packs_epi32(
                scale(_mm_madd_epi16(yv_lo, k_yv_r)),
                scale(_mm_madd_epi16(yv_hi, k_yv_r)),
            );
            let green = _mm_packs_epi32(
                scale(_mm_add_epi32(_mm_madd_epi16(yu_lo, k_yu_g), _mm_madd_epi16(v_lo, k_v_g))),
                scale(_mm_add_epi32(_mm_madd_epi16(yu_hi, k_yu_g), _mm_madd_epi16(v_hi, k_v_g))),
            );

            // Recorte a 0..255 y entrelazado B G R A
            let bg = _mm_unpacklo_epi8(_mm_packus_epi16(blue, zero), _mm_packus_epi16(green, zero));
            let ra = _mm_unpacklo_epi8(_mm_packus_epi16(red, zero), _mm_packus_epi16(alpha, zero));
            let dst = dst_row.as_mut_ptr().add(b * 32) as *mut __m128i;
            _mm_storeu_si128(dst, _mm_unpacklo_epi16(bg, ra));
            _mm_storeu_si128(dst.add(1), _mm_unpackhi_epi16(bg, ra));
        }
    }
    blocks * 8
}

/// Conversión de respaldo IYUV (YUV420 planar) a BGRA32.
fn iyuv_to_bgra(
    src: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    coded_height: usize,
) -> Option<Vec<u8>> {
    let y_size = stride * coded_height;
    let uv_stride = stride / 2;
    let u_size = uv_stride * (coded_height / 2);
    if src.len() < y_size + u_size * 2 {
        return None;
    }

    let u_plane = &src[y_size..y_size + u_size];
    let v_plane = &src[y_size + u_size..y_size + u_size * 2];

    let mut out = vec![0u8; width * height * 4];
    for y in 0..height {
        let y_row = &src[y * stride..y * stride + width];
        let uv_y = (y >> 1) * uv_stride;
        let dst_row = &mut out[y * width * 4..(y + 1) * width * 4];

        for x in 0..width {
            let y_val = y_row[x] as i32;
            let uv_idx = uv_y + (x >> 1);
            let u = u_plane[uv_idx] as i32 - 128;
            let v = v_plane[uv_idx + 0] as i32 - 128;

            let c = (y_val - 16).max(0) * 298;
            let r = clamp_u8((c + 459 * v + 128) >> 8);
            let g = clamp_u8((c - 55 * u - 136 * v + 128) >> 8);
            let b = clamp_u8((c + 541 * u + 128) >> 8);

            let o = x * 4;
            dst_row[o] = b;
            dst_row[o + 1] = g;
            dst_row[o + 2] = r;
            dst_row[o + 3] = 255;
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_initialize_windows_h264_decoder_mft() {
        let mut decoder = H264Decoder::new().expect("H264Decoder::new debe inicializarse en Windows");
        decoder.flush();
    }

    /// Separa un archivo Annex-B en paquetes como los que arma el receptor: un cuadro cada uno,
    /// precedido de sus cabeceras (SPS/PPS) si las trae.
    fn access_units(stream: &[u8]) -> Vec<Vec<u8>> {
        let starts: Vec<usize> = (0..stream.len() - 3).filter(|&i| stream[i..i + 3] == [0, 0, 1]).collect();
        let (mut units, mut unit) = (Vec::new(), Vec::new());
        for (k, &start) in starts.iter().enumerate() {
            let end = starts.get(k + 1).copied().unwrap_or(stream.len());
            let nal = &stream[start + 3..end];
            let len = nal.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
            unit.extend_from_slice(&[0, 0, 0, 1]);
            unit.extend_from_slice(&nal[..len]);
            if matches!(nal[0] & 0x1F, 1 | 5) {
                units.push(std::mem::take(&mut unit));
            }
        }
        units
    }

    // Clip de 130x98 (obliga a recortar el relleno de 16 píxeles del códec) con cuatro cuadrantes
    // de color que cambian en cada cuadro. Solo el primero es completo; el resto depende de él.
    const CLIP: &[u8] = include_bytes!("testdata/quadrants.h264");
    const RED: [u8; 3] = [0, 0, 255]; // orden BGR
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [255, 0, 0];
    const WHITE: [u8; 3] = [255, 255, 255];
    const BLACK: [u8; 3] = [0, 0, 0];
    const CLIP_COLORS: [[[u8; 3]; 4]; 4] = [
        [RED, GREEN, BLUE, WHITE],
        [WHITE, RED, GREEN, BLUE],
        [BLUE, WHITE, RED, GREEN],
        [GREEN, BLUE, WHITE, BLACK],
    ];

    /// Comprueba el color en el centro de cada cuarto del cuadro.
    fn assert_quadrants(frame: &DecodedFrame, (w, h): (usize, usize), want: &[[u8; 3]; 4]) {
        assert_eq!((frame.width as usize, frame.height as usize), (w, h));
        assert_eq!(frame.bgra.len(), w * h * 4);
        let (x1, x2, y1, y2) = (w / 4, w * 3 / 4, h / 4, h * 3 / 4);
        for ((x, y), color) in [(x1, y1), (x2, y1), (x1, y2), (x2, y2)].into_iter().zip(want) {
            let px = &frame.bgra[(y * w + x) * 4..][..3];
            let off = px.iter().zip(color).any(|(a, b)| a.abs_diff(*b) > 8);
            assert!(!off, "píxel ({},{}): {:?} en vez de {:?}", x, y, px, color);
        }
    }

    #[test]
    fn windows_h264_decoder_shows_the_right_pixels() {
        let mut dec = H264Decoder::new().expect("H264Decoder::new debe inicializarse en Windows");
        let units = access_units(CLIP);
        assert_eq!(units.len(), 4);
        for (i, unit) in units.iter().enumerate() {
            let frames = dec.decode(unit, i as u32 * 16, &|| false).unwrap();
            // Un cuadro por paquete: si el decodificador retuviera alguno, sería retraso añadido
            assert_eq!(frames.len(), 1, "cuadro {}", i);
            assert_quadrants(&frames[0], (130, 98), &CLIP_COLORS[i]);
            dec.recycle(frames.into_iter().next().unwrap().bgra);
        }
    }

    #[test]
    fn skipping_stale_frames_does_not_break_the_next_ones() {
        let mut dec = H264Decoder::new().expect("H264Decoder::new debe inicializarse en Windows");
        let units = access_units(CLIP);
        assert_eq!(dec.decode(&units[0], 0, &|| false).unwrap().len(), 1);
        // Atrasados: se decodifican, porque el siguiente depende de ellos, pero no se muestran
        assert!(dec.decode(&units[1], 16, &|| true).unwrap().is_empty());
        assert!(dec.decode(&units[2], 32, &|| true).unwrap().is_empty());
        let frames = dec.decode(&units[3], 48, &|| false).unwrap();
        assert_eq!(frames.len(), 1);
        assert_quadrants(&frames[0], (130, 98), &CLIP_COLORS[3]);
    }

    #[test]
    fn turning_the_iphone_changes_the_format_mid_session() {
        let mut dec = H264Decoder::new().expect("H264Decoder::new debe inicializarse en Windows");
        let upright = &access_units(CLIP)[0];
        let turned = &access_units(include_bytes!("testdata/quadrants_turned.h264"))[0];
        for _ in 0..3 {
            let frames = dec.decode(upright, 0, &|| false).unwrap();
            assert_eq!(frames.len(), 1);
            assert_quadrants(&frames[0], (130, 98), &CLIP_COLORS[0]);
            dec.flush();
            let frames = dec.decode(turned, 16, &|| false).unwrap();
            assert_eq!(frames.len(), 1);
            assert_quadrants(&frames[0], (98, 130), &[BLUE, RED, WHITE, GREEN]);
            dec.flush();
        }
    }

    /// Decodificador falso con la misma interfaz COM que el de Windows (`IMFTransform`), que
    /// contesta a cada `ProcessOutput` lo que diga su guion. Entrega cuadros grises de 64x64.
    #[repr(C)]
    struct FakeMft {
        vtable: *const [*const c_void; 26],
        script: std::cell::RefCell<std::collections::VecDeque<HResult>>,
        /// Respuesta cuando se acaba el guion.
        otherwise: HResult,
    }

    mod fake {
        use super::*;

        pub extern "system" fn release(_this: *mut c_void) -> u32 {
            0
        }
        pub extern "system" fn output_stream_info(_this: *mut c_void, _id: u32, info: *mut MftOutputStreamInfo) -> HResult {
            unsafe { *info = MftOutputStreamInfo { dw_flags: 0, cb_size: 64 * 96, cb_alignment: 0 } };
            S_OK
        }
        pub extern "system" fn output_available_type(_this: *mut c_void, _id: u32, index: u32, out: *mut *mut c_void) -> HResult {
            const MF_E_NO_MORE_TYPES: HResult = 0xC00D_36B9_u32 as i32;
            if index > 0 {
                return MF_E_NO_MORE_TYPES;
            }
            unsafe {
                MFCreateMediaType(out);
                attrs_set_guid(*out, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
                attrs_set_guid(*out, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_NV12);
                let set_u64: extern "system" fn(*mut c_void, *const Guid, u64) -> HResult =
                    std::mem::transmute(vtable_entry(*out, 22));
                set_u64(*out, &MF_MT_FRAME_SIZE, (64 << 32) | 64)
            }
        }
        pub extern "system" fn set_output_type(_this: *mut c_void, _id: u32, _t: *mut c_void, _flags: u32) -> HResult {
            S_OK
        }
        pub extern "system" fn process_input(_this: *mut c_void, _id: u32, _sample: *mut c_void, _flags: u32) -> HResult {
            S_OK
        }
        pub extern "system" fn process_output(
            this: *mut c_void,
            _flags: u32,
            _count: u32,
            buffers: *mut MftOutputDataBuffer,
            _status: *mut u32,
        ) -> HResult {
            let mft = unsafe { &*(this as *const FakeMft) };
            let answer = mft.script.borrow_mut().pop_front().unwrap_or(mft.otherwise);
            if answer == S_OK {
                unsafe {
                    let (mut buf, mut ptr, mut max, mut len) = (null_mut(), null_mut(), 0, 0);
                    sample_convert_to_contiguous_buffer((*buffers).p_sample, &mut buf);
                    buffer_lock(buf, &mut ptr, &mut max, &mut len);
                    std::ptr::write_bytes(ptr, 128, 64 * 96);
                    buffer_unlock(buf);
                    buffer_set_current_length(buf, 64 * 96);
                    com_release(buf);
                }
            }
            answer
        }
    }

    /// Decodifica un paquete con un decodificador que sigue `script` y devuelve cuántas imágenes dio.
    fn decode_with(script: &[HResult], otherwise: HResult) -> usize {
        let mut vtable = [std::ptr::null::<c_void>(); 26];
        vtable[2] = fake::release as *const c_void;
        vtable[7] = fake::output_stream_info as *const c_void;
        vtable[14] = fake::output_available_type as *const c_void;
        vtable[16] = fake::set_output_type as *const c_void;
        vtable[24] = fake::process_input as *const c_void;
        vtable[25] = fake::process_output as *const c_void;
        let mut mft = FakeMft {
            vtable: &vtable,
            script: std::cell::RefCell::new(script.iter().copied().collect()),
            otherwise,
        };
        unsafe {
            CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
            assert!(MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) >= 0);
        }
        let mut dec = H264Decoder {
            mft: (&mut mft as *mut FakeMft) as *mut c_void,
            coded_width: 0,
            coded_height: 0,
            display_width: 0,
            display_height: 0,
            stride: 0,
            pixel_format: PixelFormat::Nv12,
            com_inited: true,
            mf_started: true,
            spare: Vec::new(),
        };
        dec.configure_output_type().unwrap(); // como hace `new`
        let frames = dec.decode(&[0, 0, 0, 1, 0x65], 0, &|| false).unwrap();
        assert!(frames.iter().all(|f| (f.width, f.height) == (64, 64) && f.bgra[0] == 130));
        frames.len()
    }

    #[test]
    fn first_image_after_a_format_change_is_not_held_back() {
        const CHANGE: HResult = MF_E_TRANSFORM_STREAM_CHANGE;
        const NEED: HResult = MF_E_TRANSFORM_NEED_MORE_INPUT;
        // Lo normal: cambio de formato e imagen
        assert_eq!(decode_with(&[CHANGE, S_OK], NEED), 1);
        // Medido en Windows con la CPU ocupada: "faltan datos" y, un instante después, la imagen
        assert_eq!(decode_with(&[CHANGE, NEED, S_OK], NEED), 1);
        assert_eq!(decode_with(&[CHANGE, NEED, NEED, NEED, NEED, NEED, NEED, NEED, NEED, NEED, S_OK], NEED), 1);
        // Sin cambio de formato la respuesta es definitiva: esperar solo sumaría retraso
        assert_eq!(decode_with(&[NEED, S_OK], NEED), 0);
        assert_eq!(decode_with(&[S_OK, NEED, S_OK], NEED), 1);
        assert_eq!(decode_with(&[CHANGE, S_OK, NEED, S_OK], NEED), 1);
        // Si nunca llega, se rinde pronto
        let start = Instant::now();
        assert_eq!(decode_with(&[CHANGE], NEED), 0);
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    }

    #[test]
    fn fast_nv12_conversion_matches_reference_exactly() {
        // Todas las combinaciones de Y con una rejilla fina de U/V, incluidos los extremos
        let width = 256usize;
        let y_row: Vec<u8> = (0..=255).collect();
        for u in (0..=255u16).step_by(5) {
            for v in (0..=255u16).step_by(5) {
                let uv_row: Vec<u8> = (0..width / 2).flat_map(|_| [u as u8, v as u8]).collect();
                let (mut fast, mut slow) = (vec![0u8; width * 4], vec![0u8; width * 4]);
                assert!(nv12_to_bgra(&[&y_row[..], &uv_row[..]].concat(), width, 1, width, 1, &mut fast));
                nv12_row_scalar(&y_row, &uv_row, &mut slow, 0);
                assert_eq!(fast, slow, "u={} v={}", u, v);
            }
        }
    }

    #[test]
    fn nv12_handles_odd_sizes_and_padding() {
        let mut seed = 12345u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        for (w, h, stride, coded_h) in [(1, 1, 16, 16), (7, 5, 16, 16), (33, 9, 48, 16), (998, 6, 1008, 8)] {
            let src: Vec<u8> = (0..stride * coded_h * 3 / 2).map(|_| rnd()).collect();
            let mut out = vec![0u8; w * h * 4];
            assert!(nv12_to_bgra(&src, w, h, stride, coded_h, &mut out));
            for y in 0..h {
                let mut row = vec![0u8; w * 4];
                let uv = stride * coded_h + (y / 2) * stride;
                nv12_row_scalar(&src[y * stride..][..w], &src[uv..][..stride], &mut row, 0);
                assert_eq!(&out[y * w * 4..][..w * 4], &row[..], "{}x{} fila {}", w, h, y);
            }
            assert!(!nv12_to_bgra(&src[..stride], w, h, stride, coded_h, &mut out));
        }
    }
}
