//! Backend mã hoá MP4 (Media Foundation H.264/AAC) và thu âm WASAPI loopback/mic.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::{transmute, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use chupnhanh::library;
use chupnhanh::paint::Fonts;
use chupnhanh::video::{self, AudioMixer};
use tiny_skia::Pixmap;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::recorder::{RecShared, RecordedVideo};
use super::{bitmap_info, wide};

// ---------- Hằng số & GUID Media Foundation / WASAPI (đã đối chiếu MinGW headers) ----------

const MF_VERSION: u32 = (0x0002 << 16) | 0x0070;
const MF_VIDEO_INTERLACE_PROGRESSIVE: u32 = 2;

const MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS: GUID =
    GUID::from_u128(0xa634a91c_822b_41b9_a494_4de4643612b0);
const MF_SINK_WRITER_DISABLE_THROTTLING: GUID =
    GUID::from_u128(0x08b845d8_2b74_4afe_9d53_be16d2d5ae4f);
const MF_MEDIA_TYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
const MF_MEDIA_TYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MF_VIDEO_FORMAT_H264: GUID = GUID::from_u128(0x34363248_0000_0010_8000_00aa00389b71);
const MF_VIDEO_FORMAT_NV12: GUID = GUID::from_u128(0x3231564e_0000_0010_8000_00aa00389b71);
const MF_AUDIO_FORMAT_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const MF_AUDIO_FORMAT_AAC: GUID = GUID::from_u128(0x00001610_0000_0010_8000_00aa00389b71);
const MF_MT_MAJOR_TYPE: GUID = GUID::from_u128(0x48eba18e_f8c9_4687_bf11_0a74c9f96a8f);
const MF_MT_SUBTYPE: GUID = GUID::from_u128(0xf7e34c9a_42e8_4714_b74b_cb29d72c35e5);
const MF_MT_FRAME_SIZE: GUID = GUID::from_u128(0x1652c33d_d6b2_4012_b834_72030849a37d);
const MF_MT_FRAME_RATE: GUID = GUID::from_u128(0xc459a2e8_3d2c_4e44_b132_fee5156c7bb0);
const MF_MT_PIXEL_ASPECT_RATIO: GUID = GUID::from_u128(0xc6376a1e_8d0a_4027_be45_6d9a0ad39bb6);
const MF_MT_INTERLACE_MODE: GUID = GUID::from_u128(0xe2724bb8_e676_4806_b4b2_a8d6efb44ccd);
const MF_MT_AVG_BITRATE: GUID = GUID::from_u128(0x20332624_fb0d_4d9e_bd0d_cbf6786c102e);
const MF_MT_AUDIO_NUM_CHANNELS: GUID = GUID::from_u128(0x37e48bf5_645e_4c5b_89de_ada9e29b696a);
const MF_MT_AUDIO_SAMPLES_PER_SECOND: GUID = GUID::from_u128(0x5faeeae7_0290_4c31_9e8a_c534f68d9dba);
const MF_MT_AUDIO_AVG_BYTES_PER_SECOND: GUID = GUID::from_u128(0x1aab75c8_cfef_451c_ab95_ac034b8e1731);
const MF_MT_AUDIO_BLOCK_ALIGNMENT: GUID = GUID::from_u128(0x322de230_9eeb_43bd_ab7a_ff412251541d);
const MF_MT_AUDIO_BITS_PER_SAMPLE: GUID = GUID::from_u128(0xf2deb57f_40fa_4764_aa33_ed4f2d1ff669);
const MF_MT_AAC_PAYLOAD_TYPE: GUID = GUID::from_u128(0xbfbabe79_7434_4d1c_94f0_72a3b9e17188);

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
const IID_IAUDIO_CLIENT: GUID = GUID::from_u128(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID::from_u128(0xc8adbd64_e71e_48a0_a4de_185c395cd317);

const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;
const E_RENDER: u32 = 0;
const E_CAPTURE: u32 = 1;
const E_CONSOLE: u32 = 0;

// ---------- Hàm COM & nạp động mfplat/mfreadwrite ----------

type ComObj = *mut *mut *const c_void;

#[inline]
unsafe fn vtbl(obj: ComObj) -> *const *const c_void {
    unsafe { *obj }
}

unsafe fn com_release(obj: ComObj) {
    if !obj.is_null() {
        let f: unsafe extern "system" fn(ComObj) -> u32 = unsafe { transmute(*vtbl(obj).add(2)) };
        unsafe { f(obj) };
    }
}

unsafe fn mf_attr_set_u32(obj: ComObj, key: &GUID, val: u32) -> i32 {
    let f: unsafe extern "system" fn(ComObj, *const GUID, u32) -> i32 = unsafe { transmute(*vtbl(obj).add(21)) };
    unsafe { f(obj, key, val) }
}

unsafe fn mf_attr_set_u64(obj: ComObj, key: &GUID, val: u64) -> i32 {
    let f: unsafe extern "system" fn(ComObj, *const GUID, u64) -> i32 = unsafe { transmute(*vtbl(obj).add(22)) };
    unsafe { f(obj, key, val) }
}

unsafe fn mf_attr_set_guid(obj: ComObj, key: &GUID, val: &GUID) -> i32 {
    let f: unsafe extern "system" fn(ComObj, *const GUID, *const GUID) -> i32 = unsafe { transmute(*vtbl(obj).add(24)) };
    unsafe { f(obj, key, val) }
}

unsafe fn mf_writer_add_stream(writer: ComObj, mt: ComObj, idx: *mut u32) -> i32 {
    let f: unsafe extern "system" fn(ComObj, ComObj, *mut u32) -> i32 = unsafe { transmute(*vtbl(writer).add(3)) };
    unsafe { f(writer, mt, idx) }
}

unsafe fn mf_writer_set_input(writer: ComObj, idx: u32, mt: ComObj, params: *mut c_void) -> i32 {
    let f: unsafe extern "system" fn(ComObj, u32, ComObj, *mut c_void) -> i32 =
        unsafe { transmute(*vtbl(writer).add(4)) };
    unsafe { f(writer, idx, mt, params) }
}

unsafe fn mf_writer_begin(writer: ComObj) -> i32 {
    let f: unsafe extern "system" fn(ComObj) -> i32 = unsafe { transmute(*vtbl(writer).add(5)) };
    unsafe { f(writer) }
}

unsafe fn mf_writer_write_sample(writer: ComObj, idx: u32, sample: ComObj) -> i32 {
    let f: unsafe extern "system" fn(ComObj, u32, ComObj) -> i32 = unsafe { transmute(*vtbl(writer).add(6)) };
    unsafe { f(writer, idx, sample) }
}

unsafe fn mf_writer_finalize(writer: ComObj) -> i32 {
    let f: unsafe extern "system" fn(ComObj) -> i32 = unsafe { transmute(*vtbl(writer).add(11)) };
    unsafe { f(writer) }
}

unsafe fn mf_sample_set_time(sample: ComObj, t: i64) -> i32 {
    let f: unsafe extern "system" fn(ComObj, i64) -> i32 = unsafe { transmute(*vtbl(sample).add(36)) };
    unsafe { f(sample, t) }
}

unsafe fn mf_sample_set_duration(sample: ComObj, d: i64) -> i32 {
    let f: unsafe extern "system" fn(ComObj, i64) -> i32 = unsafe { transmute(*vtbl(sample).add(38)) };
    unsafe { f(sample, d) }
}

unsafe fn mf_sample_add_buffer(sample: ComObj, buf: ComObj) -> i32 {
    let f: unsafe extern "system" fn(ComObj, ComObj) -> i32 = unsafe { transmute(*vtbl(sample).add(42)) };
    unsafe { f(sample, buf) }
}

unsafe fn mf_buf_lock(buf: ComObj, ptr: *mut *mut u8, max_len: *mut u32, cur_len: *mut u32) -> i32 {
    let f: unsafe extern "system" fn(ComObj, *mut *mut u8, *mut u32, *mut u32) -> i32 =
        unsafe { transmute(*vtbl(buf).add(3)) };
    unsafe { f(buf, ptr, max_len, cur_len) }
}

unsafe fn mf_buf_unlock(buf: ComObj) -> i32 {
    let f: unsafe extern "system" fn(ComObj) -> i32 = unsafe { transmute(*vtbl(buf).add(4)) };
    unsafe { f(buf) }
}

unsafe fn mf_buf_set_len(buf: ComObj, len: u32) -> i32 {
    let f: unsafe extern "system" fn(ComObj, u32) -> i32 = unsafe { transmute(*vtbl(buf).add(6)) };
    unsafe { f(buf, len) }
}

type FnMFStartup = unsafe extern "system" fn(u32, u32) -> i32;
type FnMFShutdown = unsafe extern "system" fn() -> i32;
type FnMFCreateMediaType = unsafe extern "system" fn(*mut ComObj) -> i32;
type FnMFCreateSample = unsafe extern "system" fn(*mut ComObj) -> i32;
type FnMFCreateMemoryBuffer = unsafe extern "system" fn(u32, *mut ComObj) -> i32;
type FnMFCreateAttributes = unsafe extern "system" fn(*mut ComObj, u32) -> i32;
type FnMFCreateSinkWriterFromURL = unsafe extern "system" fn(*const u16, *mut c_void, ComObj, *mut ComObj) -> i32;

pub(super) struct MfApi {
    startup: FnMFStartup,
    shutdown: FnMFShutdown,
    create_media_type: FnMFCreateMediaType,
    create_sample: FnMFCreateSample,
    create_memory_buffer: FnMFCreateMemoryBuffer,
    create_attributes: FnMFCreateAttributes,
    create_sink_writer: FnMFCreateSinkWriterFromURL,
}

static MF_API: OnceLock<Option<MfApi>> = OnceLock::new();

pub(super) fn mf_api() -> Option<&'static MfApi> {
    MF_API
        .get_or_init(|| unsafe {
            let mfplat = LoadLibraryW(wide("mfplat.dll").as_ptr());
            let mfrw = LoadLibraryW(wide("mfreadwrite.dll").as_ptr());
            if mfplat.is_null() || mfrw.is_null() {
                return None;
            }
            let get = |m: HMODULE, name: &[u8]| GetProcAddress(m, name.as_ptr());
            Some(MfApi {
                startup: transmute::<unsafe extern "system" fn() -> isize, FnMFStartup>(get(mfplat, b"MFStartup\0")?),
                shutdown: transmute::<unsafe extern "system" fn() -> isize, FnMFShutdown>(get(mfplat, b"MFShutdown\0")?),
                create_media_type: transmute::<unsafe extern "system" fn() -> isize, FnMFCreateMediaType>(get(
                    mfplat,
                    b"MFCreateMediaType\0",
                )?),
                create_sample: transmute::<unsafe extern "system" fn() -> isize, FnMFCreateSample>(get(
                    mfplat,
                    b"MFCreateSample\0",
                )?),
                create_memory_buffer: transmute::<unsafe extern "system" fn() -> isize, FnMFCreateMemoryBuffer>(get(
                    mfplat,
                    b"MFCreateMemoryBuffer\0",
                )?),
                create_attributes: transmute::<unsafe extern "system" fn() -> isize, FnMFCreateAttributes>(get(
                    mfplat,
                    b"MFCreateAttributes\0",
                )?),
                create_sink_writer: transmute::<unsafe extern "system" fn() -> isize, FnMFCreateSinkWriterFromURL>(get(
                    mfrw,
                    b"MFCreateSinkWriterFromURL\0",
                )?),
            })
        })
        .as_ref()
}

struct ComGuard(ComObj);
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { com_release(self.0) };
    }
}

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
struct WaveFormatExtensible {
    format: WaveFormatEx,
    w_valid_bits_per_sample: u16,
    dw_channel_mask: u32,
    sub_format: GUID,
}

fn push_ring(ring: &Mutex<VecDeque<f32>>, samples: &[f32]) {
    if let Ok(mut q) = ring.lock() {
        const MAX_SAMPLES: usize = 48_000 * 2 * 2; // tối đa 2 giây đệm
        q.extend(samples.iter().copied());
        if q.len() > MAX_SAMPLES {
            let drop_n = q.len() - MAX_SAMPLES;
            q.drain(..drop_n);
        }
    }
}

fn drain_ring(ring: &Mutex<VecDeque<f32>>, need: usize, out: &mut Vec<f32>) {
    out.clear();
    out.reserve(need);
    if let Ok(mut q) = ring.lock() {
        let take = need.min(q.len());
        out.extend(q.drain(..take));
    }
    if out.len() < need {
        out.resize(need, 0.0);
    }
}

// ---------- Luồng mã hoá video Media Foundation ----------

fn qpc_now() -> i64 {
    let mut c = 0i64;
    unsafe { QueryPerformanceCounter(&mut c) };
    c
}

fn qpc_freq() -> i64 {
    let mut f = 1i64;
    unsafe { QueryPerformanceFrequency(&mut f) };
    f.max(1)
}

pub(super) fn run_encoder(
    shared: Arc<RecShared>,
    out_path: PathBuf,
    fonts: Fonts,
) -> Result<RecordedVideo, String> {
    let api = mf_api().ok_or_else(|| "Thiếu Media Foundation (mfplat.dll/mfreadwrite.dll).".to_string())?;
    let w = (shared.rect.right - shared.rect.left) as usize;
    let h = (shared.rect.bottom - shared.rect.top) as usize;
    let fps = shared.fps;
    let frame_dur_100ns = (10_000_000i64 / fps as i64).max(1);

    unsafe {
        let _ = CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
    }
    let mf_hr = unsafe { (api.startup)(MF_VERSION, 0) };
    if mf_hr < 0 {
        unsafe { CoUninitialize() };
        return Err(format!("MFStartup thất bại (0x{mf_hr:08X})."));
    }

    let result = unsafe { run_encoder_inner(api, &shared, &out_path, &fonts, w, h, fps, frame_dur_100ns) };

    unsafe {
        (api.shutdown)();
        CoUninitialize();
    }
    if result.is_err() {
        let _ = std::fs::remove_file(&out_path);
    }
    result.map(|thumb| RecordedVideo {
        path: out_path,
        thumb,
        width: w as u32,
        height: h as u32,
        duration_ms: shared.elapsed_ms.load(Ordering::Relaxed),
    })
}

#[allow(clippy::too_many_arguments)]
unsafe fn run_encoder_inner(
    api: &MfApi,
    shared: &Arc<RecShared>,
    out_path: &Path,
    fonts: &Fonts,
    w: usize,
    h: usize,
    fps: u32,
    frame_dur_100ns: i64,
) -> Result<Option<Pixmap>, String> {
    let mut attrs: ComObj = null_mut();
    if unsafe { (api.create_attributes)(&mut attrs, 2) } < 0 || attrs.is_null() {
        return Err("Không tạo được MF attributes.".into());
    }
    let _attrs_g = ComGuard(attrs);
    unsafe {
        mf_attr_set_u32(attrs, &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        mf_attr_set_u32(attrs, &MF_SINK_WRITER_DISABLE_THROTTLING, 1);
    }

    let mut writer: ComObj = null_mut();
    let path_w = wide(&out_path.to_string_lossy());
    let hr = unsafe { (api.create_sink_writer)(path_w.as_ptr(), null_mut(), attrs, &mut writer) };
    if hr < 0 || writer.is_null() {
        return Err(format!("Không tạo được file MP4 (0x{hr:08X})."));
    }
    let _writer_g = ComGuard(writer);

    // 1. Video stream: output H.264, input NV12
    let mut v_out: ComObj = null_mut();
    if unsafe { (api.create_media_type)(&mut v_out) } < 0 {
        return Err("Không tạo được video out media type.".into());
    }
    let _vout_g = ComGuard(v_out);
    let bitrate = ((w * h * fps as usize) as f64 * 0.14).clamp(2_000_000.0, 16_000_000.0) as u32;
    let frame_size = ((w as u64) << 32) | (h as u64);
    let frame_rate = ((fps as u64) << 32) | 1;
    let par = (1u64 << 32) | 1;
    unsafe {
        mf_attr_set_guid(v_out, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
        mf_attr_set_guid(v_out, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_H264);
        mf_attr_set_u32(v_out, &MF_MT_AVG_BITRATE, bitrate);
        mf_attr_set_u32(v_out, &MF_MT_INTERLACE_MODE, MF_VIDEO_INTERLACE_PROGRESSIVE);
        mf_attr_set_u64(v_out, &MF_MT_FRAME_SIZE, frame_size);
        mf_attr_set_u64(v_out, &MF_MT_FRAME_RATE, frame_rate);
        mf_attr_set_u64(v_out, &MF_MT_PIXEL_ASPECT_RATIO, par);
    }
    let mut v_idx = 0u32;
    let hr = unsafe { mf_writer_add_stream(writer, v_out, &mut v_idx) };
    if hr < 0 {
        return Err(format!("Không thêm được luồng H.264 (0x{hr:08X})."));
    }

    let mut v_in: ComObj = null_mut();
    if unsafe { (api.create_media_type)(&mut v_in) } < 0 {
        return Err("Không tạo được video in media type.".into());
    }
    let _vin_g = ComGuard(v_in);
    unsafe {
        mf_attr_set_guid(v_in, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
        mf_attr_set_guid(v_in, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_NV12);
        mf_attr_set_u32(v_in, &MF_MT_INTERLACE_MODE, MF_VIDEO_INTERLACE_PROGRESSIVE);
        mf_attr_set_u64(v_in, &MF_MT_FRAME_SIZE, frame_size);
        mf_attr_set_u64(v_in, &MF_MT_FRAME_RATE, frame_rate);
        mf_attr_set_u64(v_in, &MF_MT_PIXEL_ASPECT_RATIO, par);
    }
    let hr = unsafe { mf_writer_set_input(writer, v_idx, v_in, null_mut()) };
    if hr < 0 {
        return Err(format!("Không đặt được định dạng NV12 đầu vào (0x{hr:08X})."));
    }

    // 2. Audio stream: output AAC 48kHz stereo, input PCM 16-bit 48kHz stereo (luôn mở sẵn để giữ đồng bộ)
    let mut a_out: ComObj = null_mut();
    let mut a_idx = 0u32;
    let mut has_audio = false;
    if unsafe { (api.create_media_type)(&mut a_out) } >= 0 && !a_out.is_null() {
        let _aout_g = ComGuard(a_out);
        unsafe {
            mf_attr_set_guid(a_out, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_AUDIO);
            mf_attr_set_guid(a_out, &MF_MT_SUBTYPE, &MF_AUDIO_FORMAT_AAC);
            mf_attr_set_u32(a_out, &MF_MT_AUDIO_NUM_CHANNELS, 2);
            mf_attr_set_u32(a_out, &MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000);
            mf_attr_set_u32(a_out, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000);
            mf_attr_set_u32(a_out, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
            mf_attr_set_u32(a_out, &MF_MT_AAC_PAYLOAD_TYPE, 0);
        }
        if unsafe { mf_writer_add_stream(writer, a_out, &mut a_idx) } >= 0 {
            let mut a_in: ComObj = null_mut();
            if unsafe { (api.create_media_type)(&mut a_in) } >= 0 && !a_in.is_null() {
                let _ain_g = ComGuard(a_in);
                unsafe {
                    mf_attr_set_guid(a_in, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_AUDIO);
                    mf_attr_set_guid(a_in, &MF_MT_SUBTYPE, &MF_AUDIO_FORMAT_PCM);
                    mf_attr_set_u32(a_in, &MF_MT_AUDIO_NUM_CHANNELS, 2);
                    mf_attr_set_u32(a_in, &MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000);
                    mf_attr_set_u32(a_in, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                    mf_attr_set_u32(a_in, &MF_MT_AUDIO_BLOCK_ALIGNMENT, 4);
                    mf_attr_set_u32(a_in, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 48_000 * 4);
                }
                if unsafe { mf_writer_set_input(writer, a_idx, a_in, null_mut()) } >= 0 {
                    has_audio = true;
                }
            }
        }
    }

    let hr = unsafe { mf_writer_begin(writer) };
    if hr < 0 {
        return Err(format!("BeginWriting thất bại (0x{hr:08X})."));
    }

    // 3. DIBSection tái sử dụng cho capture 30/60fps
    let screen_dc = unsafe { GetDC(null_mut()) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    let info = bitmap_info(w as i32, -(h as i32));
    let mut dib_bits: *mut c_void = null_mut();
    let dib_bmp = unsafe { CreateDIBSection(screen_dc, &info, DIB_RGB_COLORS, &mut dib_bits, null_mut(), 0) };
    if dib_bmp.is_null() || dib_bits.is_null() {
        if !dib_bmp.is_null() {
            unsafe { DeleteObject(dib_bmp) };
        }
        unsafe {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
        }
        return Err("Không tạo được DIBSection cho bộ quay.".into());
    }
    let old_bmp = unsafe { SelectObject(mem_dc, dib_bmp) };

    let mut frame = Pixmap::new(w as u32, h as u32).ok_or("Không đủ RAM cho khung hình video.")?;
    let mut first_thumb: Option<Pixmap> = None;
    let mut nv12 = vec![0u8; w * h * 3 / 2];
    let mut mixer = AudioMixer::new(true, true, true);
    let mut sys_tmp = Vec::new();
    let mut mic_tmp = Vec::new();
    let mut pcm_out = Vec::new();

    let freq = qpc_freq();
    let start_qpc = qpc_now();
    let mut paused_qpc = 0i64;
    let mut pause_mark: Option<i64> = None;
    let mut last_tick = start_qpc;
    let mut written_video_frames = 0u64;
    let mut written_audio_frames = 0u64;

    while !shared.stop_flag.load(Ordering::Acquire) {
        let loop_start = qpc_now();
        if shared.paused.load(Ordering::Acquire) {
            if pause_mark.is_none() {
                pause_mark = Some(loop_start);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            last_tick = qpc_now();
            continue;
        }
        if let Some(pm) = pause_mark.take() {
            paused_qpc += loop_start - pm;
            last_tick = loop_start;
        }

        let dt_ms = ((loop_start - last_tick).max(0) as f32 * 1000.0 / freq as f32).clamp(1.0, 100.0);
        last_tick = loop_start;

        let active_qpc = (loop_start - start_qpc - paused_qpc).max(0);
        let sample_time_100ns = (active_qpc as i128 * 10_000_000 / freq as i128) as i64;
        shared.elapsed_ms.store((sample_time_100ns / 10_000) as u64, Ordering::Relaxed);

        let effects = shared.effects.lock().map(|g| *g).unwrap_or_default();
        let blt_ok = unsafe {
            BitBlt(
                mem_dc,
                0,
                0,
                w as i32,
                h as i32,
                screen_dc,
                shared.rect.left,
                shared.rect.top,
                SRCCOPY | CAPTUREBLT,
            ) != 0
        };
        if blt_ok {
            if !effects.big_cursor {
                unsafe {
                    let mut ci: CURSORINFO = zeroed();
                    ci.cbSize = core::mem::size_of::<CURSORINFO>() as u32;
                    if GetCursorInfo(&mut ci) != 0 && (ci.flags & CURSOR_SHOWING) != 0 && !ci.hCursor.is_null() {
                        let mut ii: ICONINFO = zeroed();
                        let (hx, hy) = if GetIconInfo(ci.hCursor, &mut ii) != 0 {
                            if !ii.hbmMask.is_null() {
                                DeleteObject(ii.hbmMask);
                            }
                            if !ii.hbmColor.is_null() {
                                DeleteObject(ii.hbmColor);
                            }
                            (ii.xHotspot as i32, ii.yHotspot as i32)
                        } else {
                            (0, 0)
                        };
                        DrawIconEx(
                            mem_dc,
                            ci.ptScreenPos.x - shared.rect.left - hx,
                            ci.ptScreenPos.y - shared.rect.top - hy,
                            ci.hCursor,
                            0,
                            0,
                            0,
                            null_mut(),
                            DI_NORMAL,
                        );
                    }
                }
            }
            unsafe {
                GdiFlush();
                let dst = frame.data_mut();
                std::ptr::copy_nonoverlapping(dib_bits.cast::<u8>(), dst.as_mut_ptr(), dst.len());
                for px in dst.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }

            let mouse_snap = shared
                .mouse
                .lock()
                .map(|mut m| {
                    m.tick(dt_ms);
                    m.clone()
                })
                .unwrap_or_default();
            let ov = shared.overlay.lock().map(|g| g.clone()).unwrap_or_default();
            let caret = ov.typing.as_ref().and_then(|t| {
                t.text_content().map(|s| {
                    let n = s.chars().count();
                    (n, n)
                })
            });
            video::composite_frame(
                &mut frame,
                &ov.annotations,
                ov.draft.as_ref(),
                ov.typing.as_ref(),
                caret,
                &effects,
                &mouse_snap,
                fonts,
                shared.scale,
            );
            if first_thumb.is_none() {
                first_thumb = library::shrink(&frame);
            }
            video::bgra_to_nv12(frame.data(), w, h, &mut nv12);
            if unsafe { write_mf_bytes(api, writer, v_idx, &nv12, sample_time_100ns, frame_dur_100ns) } >= 0 {
                written_video_frames += 1;
            }
        }

        if has_audio {
            let target_frames = (sample_time_100ns.max(0) as u64 * 48_000) / 10_000_000 + 48_000 / fps as u64;
            let need_frames = target_frames.saturating_sub(written_audio_frames) as usize;
            if need_frames > 0 {
                mixer.system_enabled = shared.sys_audio_on.load(Ordering::Relaxed);
                mixer.mic_enabled = shared.mic_on.load(Ordering::Relaxed);
                mixer.click_sound_enabled = shared.click_sound_on.load(Ordering::Relaxed);
                let clicks = shared.pending_clicks.swap(0, Ordering::Relaxed);
                for _ in 0..clicks.min(4) {
                    mixer.trigger_click();
                }
                let need_samples = need_frames * 2;
                drain_ring(&shared.sys_ring, need_samples, &mut sys_tmp);
                drain_ring(&shared.mic_ring, need_samples, &mut mic_tmp);
                pcm_out.clear();
                mixer.mix_into(&sys_tmp, &mic_tmp, &mut pcm_out);
                shared.sys_vu_bits.store(mixer.system_vu.to_bits(), Ordering::Relaxed);
                shared.mic_vu_bits.store(mixer.mic_vu.to_bits(), Ordering::Relaxed);
                let audio_time = (written_audio_frames as i128 * 10_000_000 / 48_000) as i64;
                let audio_dur = (need_frames as i128 * 10_000_000 / 48_000) as i64;
                let pcm_bytes =
                    unsafe { std::slice::from_raw_parts(pcm_out.as_ptr().cast::<u8>(), pcm_out.len() * 2) };
                let _ = unsafe { write_mf_bytes(api, writer, a_idx, pcm_bytes, audio_time, audio_dur.max(1)) };
                written_audio_frames += need_frames as u64;
            }
        }

        let spent_100ns = ((qpc_now() - loop_start).max(0) as i128 * 10_000_000 / freq as i128) as i64;
        if spent_100ns < frame_dur_100ns {
            let sleep_ms = ((frame_dur_100ns - spent_100ns) / 10_000) as u64;
            if sleep_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
            }
        }
    }

    unsafe {
        SelectObject(mem_dc, old_bmp);
        DeleteObject(dib_bmp);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
    }

    if written_video_frames == 0 {
        return Err("Chưa ghi được khung hình nào.".into());
    }
    let fin_hr = unsafe { mf_writer_finalize(writer) };
    if fin_hr < 0 {
        return Err(format!("Finalize video thất bại (0x{fin_hr:08X})."));
    }
    Ok(first_thumb)
}

unsafe fn write_mf_bytes(
    api: &MfApi,
    writer: ComObj,
    stream_idx: u32,
    bytes: &[u8],
    time_100ns: i64,
    dur_100ns: i64,
) -> i32 {
    let mut buf: ComObj = null_mut();
    let hr = unsafe { (api.create_memory_buffer)(bytes.len() as u32, &mut buf) };
    if hr < 0 || buf.is_null() {
        return hr;
    }
    let _bg = ComGuard(buf);
    let mut ptr: *mut u8 = null_mut();
    let hr = unsafe { mf_buf_lock(buf, &mut ptr, null_mut(), null_mut()) };
    if hr < 0 {
        return hr;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        mf_buf_unlock(buf);
        mf_buf_set_len(buf, bytes.len() as u32);
    }
    let mut sample: ComObj = null_mut();
    let hr = unsafe { (api.create_sample)(&mut sample) };
    if hr < 0 || sample.is_null() {
        return hr;
    }
    let _sg = ComGuard(sample);
    unsafe {
        mf_sample_add_buffer(sample, buf);
        mf_sample_set_time(sample, time_100ns);
        mf_sample_set_duration(sample, dur_100ns);
        mf_writer_write_sample(writer, stream_idx, sample)
    }
}

// ---------- Luồng thu âm WASAPI loopback / mic ----------

pub(super) fn spawn_wasapi_capture(shared: Arc<RecShared>, loopback: bool) -> JoinHandle<()> {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
        let ok = run_wasapi_loop(&shared, loopback);
        if !ok {
            if loopback {
                shared.sys_audio_ok.store(false, Ordering::Relaxed);
            } else {
                shared.mic_ok.store(false, Ordering::Relaxed);
            }
        }
        CoUninitialize();
    })
}

unsafe fn run_wasapi_loop(shared: &Arc<RecShared>, loopback: bool) -> bool {
    let mut enumerator_raw: *mut c_void = null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut enumerator_raw,
        )
    };
    if hr < 0 || enumerator_raw.is_null() {
        return false;
    }
    let enumerator: ComObj = enumerator_raw.cast();
    let _eg = ComGuard(enumerator);

    let mut device: ComObj = null_mut();
    let flow = if loopback { E_RENDER } else { E_CAPTURE };
    let get_ep: unsafe extern "system" fn(ComObj, u32, u32, *mut ComObj) -> i32 =
        unsafe { transmute(*vtbl(enumerator).add(4)) };
    if unsafe { get_ep(enumerator, flow, E_CONSOLE, &mut device) } < 0 || device.is_null() {
        return false;
    }
    let _dg = ComGuard(device);

    let mut client: ComObj = null_mut();
    let activate: unsafe extern "system" fn(ComObj, *const GUID, u32, *mut c_void, *mut ComObj) -> i32 =
        unsafe { transmute(*vtbl(device).add(3)) };
    if unsafe { activate(device, &IID_IAUDIO_CLIENT, CLSCTX_ALL, null_mut(), &mut client) } < 0 || client.is_null() {
        return false;
    }
    let _cg = ComGuard(client);

    let mut fmt_ptr: *mut WaveFormatEx = null_mut();
    let get_fmt: unsafe extern "system" fn(ComObj, *mut *mut WaveFormatEx) -> i32 =
        unsafe { transmute(*vtbl(client).add(8)) };
    if unsafe { get_fmt(client, &mut fmt_ptr) } < 0 || fmt_ptr.is_null() {
        return false;
    }
    let fmt = unsafe { &*fmt_ptr };
    let channels = fmt.n_channels as usize;
    let src_rate = fmt.n_samples_per_sec;
    let bits = fmt.w_bits_per_sample;
    if channels == 0 || src_rate == 0 {
        unsafe { CoTaskMemFree(fmt_ptr.cast()) };
        return false;
    }
    let is_float = if fmt.w_format_tag == WAVE_FORMAT_IEEE_FLOAT {
        true
    } else if fmt.w_format_tag == WAVE_FORMAT_PCM {
        false
    } else if fmt.w_format_tag == WAVE_FORMAT_EXTENSIBLE && fmt.cb_size >= 22 {
        let ext = unsafe { &*(fmt_ptr as *const WaveFormatExtensible) };
        ext.sub_format.data1 == WAVE_FORMAT_IEEE_FLOAT as u32
    } else {
        unsafe { CoTaskMemFree(fmt_ptr.cast()) };
        return false;
    };

    let flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
    let init_fn: unsafe extern "system" fn(ComObj, u32, u32, i64, i64, *const WaveFormatEx, *const GUID) -> i32 =
        unsafe { transmute(*vtbl(client).add(3)) };
    let hr = unsafe { init_fn(client, AUDCLNT_SHAREMODE_SHARED, flags, 400_000, 0, fmt_ptr, null()) };
    unsafe { CoTaskMemFree(fmt_ptr.cast()) };
    if hr < 0 {
        return false;
    }

    let mut cap: ComObj = null_mut();
    let get_svc: unsafe extern "system" fn(ComObj, *const GUID, *mut ComObj) -> i32 =
        unsafe { transmute(*vtbl(client).add(14)) };
    if unsafe { get_svc(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap) } < 0 || cap.is_null() {
        return false;
    }
    let _capg = ComGuard(cap);

    let start_fn: unsafe extern "system" fn(ComObj) -> i32 = unsafe { transmute(*vtbl(client).add(10)) };
    if unsafe { start_fn(client) } < 0 {
        return false;
    }
    if loopback {
        shared.sys_audio_ok.store(true, Ordering::Relaxed);
    } else {
        shared.mic_ok.store(true, Ordering::Relaxed);
    }

    let next_pkt: unsafe extern "system" fn(ComObj, *mut u32) -> i32 = unsafe { transmute(*vtbl(cap).add(5)) };
    let get_buf: unsafe extern "system" fn(ComObj, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> i32 =
        unsafe { transmute(*vtbl(cap).add(3)) };
    let rel_buf: unsafe extern "system" fn(ComObj, u32) -> i32 = unsafe { transmute(*vtbl(cap).add(4)) };

    let mut stereo_in = Vec::<f32>::new();
    let mut stereo_48k = Vec::<f32>::new();
    while !shared.stop_flag.load(Ordering::Acquire) {
        let mut pkt_frames = 0u32;
        while unsafe { next_pkt(cap, &mut pkt_frames) } >= 0 && pkt_frames > 0 {
            let mut data: *mut u8 = null_mut();
            let mut num_frames = 0u32;
            let mut bflags = 0u32;
            if unsafe { get_buf(cap, &mut data, &mut num_frames, &mut bflags, null_mut(), null_mut()) } < 0 {
                break;
            }
            if num_frames > 0 && !shared.paused.load(Ordering::Relaxed) {
                stereo_in.clear();
                stereo_in.reserve(num_frames as usize * 2);
                if (bflags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data.is_null() {
                    stereo_in.resize(num_frames as usize * 2, 0.0);
                } else {
                    for f in 0..num_frames as usize {
                        let read_sample = |ch: usize| -> f32 {
                            let idx = f * channels + ch.min(channels - 1);
                            if is_float && bits == 32 {
                                let ptr = unsafe { data.cast::<f32>().add(idx) };
                                unsafe { *ptr }
                            } else if !is_float && bits == 16 {
                                let ptr = unsafe { data.cast::<i16>().add(idx) };
                                unsafe { *ptr as f32 / 32768.0 }
                            } else {
                                0.0
                            }
                        };
                        let l = read_sample(0);
                        let r = if channels > 1 { read_sample(1) } else { l };
                        stereo_in.push(l);
                        stereo_in.push(r);
                    }
                }
                resample_stereo(&stereo_in, src_rate, 48_000, &mut stereo_48k);
                let ring = if loopback { &shared.sys_ring } else { &shared.mic_ring };
                push_ring(ring, &stereo_48k);
            }
            unsafe { rel_buf(cap, num_frames) };
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let stop_fn: unsafe extern "system" fn(ComObj) -> i32 = unsafe { transmute(*vtbl(client).add(11)) };
    unsafe { stop_fn(client) };
    true
}

fn resample_stereo(input: &[f32], src_rate: u32, dst_rate: u32, out: &mut Vec<f32>) {
    out.clear();
    if src_rate == 0 || input.len() < 2 {
        return;
    }
    if src_rate == dst_rate {
        out.extend_from_slice(input);
        return;
    }
    let in_frames = input.len() / 2;
    let out_frames = ((in_frames as u64 * dst_rate as u64) / src_rate as u64).max(1) as usize;
    out.reserve(out_frames * 2);
    for i in 0..out_frames {
        let pos = i as f64 * src_rate as f64 / dst_rate as f64;
        let idx = (pos.floor() as usize).min(in_frames - 1);
        let next = (idx + 1).min(in_frames - 1);
        let t = (pos - idx as f64) as f32;
        let l = input[idx * 2] * (1.0 - t) + input[next * 2] * t;
        let r = input[idx * 2 + 1] * (1.0 - t) + input[next * 2 + 1] * t;
        out.push(l);
        out.push(r);
    }
}
