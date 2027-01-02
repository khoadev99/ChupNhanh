//! Quay video MP4 (H.264/NV12 + AAC 48kHz stereo) qua Media Foundation động (`mfplat.dll`/`mfreadwrite.dll`),
//! thu âm WASAPI loopback + mic động, vẽ/làm mờ trực tiếp lên lớp phủ `WDA_EXCLUDEFROMCAPTURE`,
//! thanh điều khiển nổi và hiệu ứng chuột + con trỏ to có tự khôi phục RAII (`SPI_SETCURSORS`).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::{transmute, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use chupnhanh::editor::{Annotation, Area, Look, Point, Shape};
use chupnhanh::library;
use chupnhanh::paint::{color_rgb, fill, polyline, stroke};
use chupnhanh::render;
use chupnhanh::settings::{CursorEffects, Tool, VK_ESCAPE};
use chupnhanh::video::{
    self, AudioMixer, BIG_CURSOR_COLORS, MouseOverlayState, RecordHit, RecordState, RecordToolbarState,
};
use tiny_skia::{Color, Pixmap};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    bitmap_info, blit, load_fonts_copy, message_box, point_from, pressed, redraw, register_pause_hotkey,
    register_window_class, save_settings, settings, system_dark_mode, toast_win, unique_video_path, wide,
    with_app, SETTINGS,
};

const BORDER_CLASS: &str = "ChupNhanhRecBorder";
const OVERLAY_CLASS: &str = "ChupNhanhRecOverlay";
const BAR_CLASS: &str = "ChupNhanhRecBar";
const BORDER_THICK: i32 = 3;
const TIMER_UI: usize = 1;
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
const ULW_ALPHA_FLAG: u32 = 0x0000_0002;
const WS_EX_NOACTIVATE_FLAG: u32 = 0x0800_0000;
const OCR_NORMAL_ID: u32 = 32512;
const OCR_IBEAM_ID: u32 = 32513;
const OCR_CROSS_ID: u32 = 32515;
const OCR_HAND_ID: u32 = 32649;
const SPI_SETCURSORS_ID: u32 = 0x0057;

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

struct MfApi {
    startup: FnMFStartup,
    shutdown: FnMFShutdown,
    create_media_type: FnMFCreateMediaType,
    create_sample: FnMFCreateSample,
    create_memory_buffer: FnMFCreateMemoryBuffer,
    create_attributes: FnMFCreateAttributes,
    create_sink_writer: FnMFCreateSinkWriterFromURL,
}

static MF_API: OnceLock<Option<MfApi>> = OnceLock::new();

fn mf_api() -> Option<&'static MfApi> {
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

// ---------- Guard khôi phục con trỏ chuột hệ thống ----------

struct SystemCursorGuard {
    active: bool,
    applied_key: Option<(u8, bool)>,
}

impl SystemCursorGuard {
    fn new() -> Self {
        Self { active: false, applied_key: None }
    }

    fn apply(&mut self, enable: bool, color_idx: u8, hand: bool) {
        if !enable {
            self.restore();
            return;
        }
        let key = (color_idx, hand);
        if self.active && self.applied_key == Some(key) {
            return;
        }
        let rgb = BIG_CURSOR_COLORS[color_idx.min(5) as usize];
        if let Some(cursor) = unsafe { build_big_cursor(rgb, hand) } {
            let ids = [OCR_NORMAL_ID, OCR_IBEAM_ID, OCR_HAND_ID, OCR_CROSS_ID];
            for id in ids {
                let copy = unsafe { CopyIcon(cursor) };
                if !copy.is_null() {
                    unsafe { SetSystemCursor(copy, id) };
                }
            }
            unsafe { DestroyIcon(cursor) };
            self.active = true;
            self.applied_key = Some(key);
        }
    }

    fn restore(&mut self) {
        if self.active {
            unsafe { SystemParametersInfoW(SPI_SETCURSORS_ID, 0, null_mut(), 0) };
            self.active = false;
            self.applied_key = None;
        }
    }
}

impl Drop for SystemCursorGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

unsafe fn build_big_cursor(fill_rgb: (u8, u8, u8), hand: bool) -> Option<HICON> {
    let size = 48i32;
    let mut pix = Pixmap::new(size as u32, size as u32)?;
    let outline_rgb = render::contrast(fill_rgb);
    let outline = color_rgb(outline_rgb, 255);
    let fill_c = color_rgb(fill_rgb, 255);
    let pts: Vec<Point> = if hand {
        [
            (6.0, 2.0), (11.0, 2.0), (11.0, 15.0),
            (17.0, 13.0), (23.0, 15.0), (28.0, 18.0),
            (28.0, 32.0), (21.0, 39.0), (10.0, 39.0),
            (3.0, 30.0), (0.0, 22.0), (5.0, 18.0),
        ]
        .iter()
        .map(|(x, y)| Point { x: x + 2.0, y: y + 2.0 })
        .collect()
    } else {
        [(2.0, 2.0), (2.0, 36.0), (11.0, 28.0), (17.5, 41.0), (22.5, 38.5), (16.0, 25.5), (27.5, 25.0)]
            .iter()
            .map(|(x, y)| Point { x: *x, y: *y })
            .collect()
    };
    fill(&mut pix, polyline(&pts, true), fill_c);
    stroke(&mut pix, polyline(&pts, true), 2.4, outline);

    let info = bitmap_info(size, -size);
    unsafe {
        let screen = GetDC(null_mut());
        let mut bits: *mut c_void = null_mut();
        let color_bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ReleaseDC(null_mut(), screen);
        if color_bmp.is_null() || bits.is_null() {
            if !color_bmp.is_null() {
                DeleteObject(color_bmp);
            }
            return None;
        }
        std::ptr::copy_nonoverlapping(pix.data().as_ptr(), bits.cast::<u8>(), pix.data().len());
        let stride = (size as usize).div_ceil(16) * 2;
        let mut mask_bytes = vec![0xFFu8; stride * size as usize];
        let src = pix.data();
        for y in 0..size as usize {
            for x in 0..size as usize {
                let alpha = src[(y * size as usize + x) * 4 + 3];
                if alpha > 127 {
                    mask_bytes[y * stride + x / 8] &= !(0x80u8 >> (x % 8));
                }
            }
        }
        let mask_bmp = CreateBitmap(size, size, 1, 1, mask_bytes.as_ptr().cast());
        let mut icon_info: ICONINFO = zeroed();
        icon_info.fIcon = 0; // cursor
        icon_info.xHotspot = if hand { 10 } else { 2 };
        icon_info.yHotspot = 2;
        icon_info.hbmMask = mask_bmp;
        icon_info.hbmColor = color_bmp;
        let hcur = CreateIconIndirect(&icon_info);
        DeleteObject(mask_bmp);
        DeleteObject(color_bmp);
        (!hcur.is_null()).then_some(hcur)
    }
}

// ---------- Trạng thái dùng chung giữa UI, Encoder, WASAPI & Mouse Hook ----------

#[derive(Clone, Default)]
struct OverlaySnapshot {
    annotations: Vec<Annotation>,
    draft: Option<Annotation>,
    typing: Option<Annotation>,
}

struct RecShared {
    rect: RECT,
    fps: u32,
    scale: f32,
    stop_flag: AtomicBool,
    paused: AtomicBool,
    elapsed_ms: AtomicU64,
    sys_audio_on: AtomicBool,
    mic_on: AtomicBool,
    sys_audio_ok: AtomicBool,
    mic_ok: AtomicBool,
    sys_vu_bits: AtomicU32,
    mic_vu_bits: AtomicU32,
    click_sound_on: AtomicBool,
    pending_clicks: AtomicU32,
    effects: Mutex<CursorEffects>,
    mouse: Mutex<MouseOverlayState>,
    overlay: Mutex<OverlaySnapshot>,
    sys_ring: Mutex<VecDeque<f32>>,
    mic_ring: Mutex<VecDeque<f32>>,
}

struct RecordedVideo {
    path: PathBuf,
    thumb: Option<Pixmap>,
    width: u32,
    height: u32,
    duration_ms: u64,
}

struct RecSession {
    shared: Arc<RecShared>,
    borders: [HWND; 4],
    overlay_win: HWND,
    bar_win: HWND,
    bar_frame: Pixmap,
    bar_w: i32,
    bar_h: i32,
    bar_dragging: bool,
    bar_drag_cursor: POINT,
    bar_drag_origin: POINT,
    mouse_hook: HHOOK,
    cursor_guard: SystemCursorGuard,
    encoder_thread: Option<JoinHandle<Result<RecordedVideo, String>>>,
    audio_threads: Vec<JoinHandle<()>>,
    toolbar: RecordToolbarState,
    // Trạng thái vẽ trực tiếp lên video
    draw_start: Option<Point>,
    draw_points: Vec<Point>,
    next_number: u32,
    overlay_dirty: bool,
}

static HOOK_SHARED: OnceLock<Mutex<Option<Arc<RecShared>>>> = OnceLock::new();

fn hook_shared() -> &'static Mutex<Option<Arc<RecShared>>> {
    HOOK_SHARED.get_or_init(|| Mutex::new(None))
}

thread_local! {
    static REC: RefCell<Option<RecSession>> = const { RefCell::new(None) };
}

pub(crate) unsafe fn register_class(instance: HINSTANCE) {
    let arrow = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    let cross = unsafe { LoadCursorW(null_mut(), IDC_CROSS) };
    unsafe {
        register_window_class(instance, BORDER_CLASS, 0, border_procedure, null_mut(), null_mut());
        register_window_class(instance, OVERLAY_CLASS, 0, overlay_procedure, cross, null_mut());
        register_window_class(instance, BAR_CLASS, 0, bar_procedure, arrow, null_mut());
    }
}

pub(crate) fn is_active() -> bool {
    REC.with(|r| r.borrow().is_some())
}

fn push_ring(ring: &Mutex<VecDeque<f32>>, samples: &[f32]) {
    if let Ok(mut q) = ring.lock() {
        for &s in samples {
            q.push_back(s);
        }
        let max_len = 48_000 * 2 * 2;
        while q.len() > max_len {
            q.pop_front();
        }
    }
}

fn drain_ring(ring: &Mutex<VecDeque<f32>>, need: usize, out: &mut Vec<f32>) {
    out.clear();
    out.reserve(need);
    if let Ok(mut q) = ring.lock() {
        let take = q.len().min(need);
        for _ in 0..take {
            if let Some(v) = q.pop_front() {
                out.push(v);
            }
        }
    }
    if out.len() < need {
        out.resize(need, 0.0);
    }
}

// ---------- WH_MOUSE_LL hook ----------

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && lparam != 0 {
            let shared_opt = hook_shared().try_lock().ok().and_then(|g| g.clone());
            if let Some(shared) = shared_opt {
                let info = &*(lparam as *const MSLLHOOKSTRUCT);
                let lx = (info.pt.x - shared.rect.left) as f32;
                let ly = (info.pt.y - shared.rect.top) as f32;
                let pos = Point { x: lx, y: ly };
                let msg = wparam as u32;
                if let Ok(mut m) = shared.mouse.try_lock() {
                    m.pos = Some(pos);
                    m.ctrl_held = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                    match msg {
                        WM_LBUTTONDOWN => {
                            m.left_down = true;
                            m.push_click(pos, 0, false);
                            if shared.click_sound_on.load(Ordering::Relaxed) {
                                shared.pending_clicks.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        WM_LBUTTONUP => m.left_down = false,
                        WM_RBUTTONDOWN => {
                            m.right_down = true;
                            m.push_click(pos, 1, false);
                            if shared.click_sound_on.load(Ordering::Relaxed) {
                                shared.pending_clicks.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        WM_RBUTTONUP => m.right_down = false,
                        WM_MBUTTONDOWN => {
                            m.middle_down = true;
                            m.push_click(pos, 2, false);
                            if shared.click_sound_on.load(Ordering::Relaxed) {
                                shared.pending_clicks.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        WM_MBUTTONUP => m.middle_down = false,
                        _ => {}
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

// ---------- Start / Pause / Stop ----------

pub(crate) fn start(raw_rect: RECT, scale: f32, initial_annotations: Vec<Annotation>) {
    if is_active() {
        return;
    }
    if mf_api().is_none() {
        message_box(
            null_mut(),
            "Windows thiếu gói Media Foundation (ví dụ bản Windows N) nên không quay được video MP4.",
        );
        return;
    }
    let w = (raw_rect.right - raw_rect.left) & !1;
    let h = (raw_rect.bottom - raw_rect.top) & !1;
    if w < 64 || h < 64 {
        message_box(null_mut(), "Vùng quay video quá nhỏ (tối thiểu 64×64 px).");
        return;
    }
    let rect = RECT { left: raw_rect.left, top: raw_rect.top, right: raw_rect.left + w, bottom: raw_rect.top + h };
    let out_path = match unique_video_path() {
        Ok(p) => p,
        Err(e) => {
            message_box(null_mut(), &format!("Không tạo được thư mục lưu video: {e}"));
            return;
        }
    };

    let s = settings();
    let scale = scale.max(0.75);
    let next_num = initial_annotations
        .iter()
        .filter_map(|a| match a.shape {
            Shape::Number(_, n) => Some(n),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        + 1;
    let shared = Arc::new(RecShared {
        rect,
        fps: if s.record_fps == 30 { 30 } else { 60 },
        scale,
        stop_flag: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        elapsed_ms: AtomicU64::new(0),
        sys_audio_on: AtomicBool::new(s.record_system_audio),
        mic_on: AtomicBool::new(s.record_mic),
        sys_audio_ok: AtomicBool::new(false),
        mic_ok: AtomicBool::new(false),
        sys_vu_bits: AtomicU32::new(0.0f32.to_bits()),
        mic_vu_bits: AtomicU32::new(0.0f32.to_bits()),
        click_sound_on: AtomicBool::new(s.cursor_effects.click_sound),
        pending_clicks: AtomicU32::new(0),
        effects: Mutex::new(s.cursor_effects),
        mouse: Mutex::new(MouseOverlayState::default()),
        overlay: Mutex::new(OverlaySnapshot { annotations: initial_annotations, draft: None, typing: None }),
        sys_ring: Mutex::new(VecDeque::new()),
        mic_ring: Mutex::new(VecDeque::new()),
    });

    let toolbar = RecordToolbarState {
        state: RecordState::Recording,
        elapsed_ms: 0,
        active_tool: None,
        effects_open: false,
        effects: s.cursor_effects,
        sys_audio_on: s.record_system_audio,
        sys_audio_ok: false,
        sys_vu: 0.0,
        mic_on: s.record_mic,
        mic_ok: false,
        mic_vu: 0.0,
        can_undo: next_num > 1 || shared.overlay.lock().is_ok_and(|o| !o.annotations.is_empty()),
        color: s.tools[Tool::Pen.index()].color,
        width_level: 1,
        style: 0,
        palette: s.palette.clone(),
        accent: s.accent,
        dark: s.theme.is_dark(system_dark_mode()),
        hover: None,
    };
    let layout = toolbar.layout(scale);
    let (bar_w, bar_h) = (layout.width.ceil() as i32, layout.height.ceil() as i32);
    let Some(bar_frame) = Pixmap::new(bar_w.max(1) as u32, bar_h.max(1) as u32) else { return };

    let instance = unsafe { GetModuleHandleW(null()) };
    let border_ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE_FLAG;
    let border_rects = [
        RECT { left: rect.left - BORDER_THICK, top: rect.top - BORDER_THICK, right: rect.right + BORDER_THICK, bottom: rect.top },
        RECT { left: rect.left - BORDER_THICK, top: rect.bottom, right: rect.right + BORDER_THICK, bottom: rect.bottom + BORDER_THICK },
        RECT { left: rect.left - BORDER_THICK, top: rect.top, right: rect.left, bottom: rect.bottom },
        RECT { left: rect.right, top: rect.top, right: rect.right + BORDER_THICK, bottom: rect.bottom },
    ];
    let mut borders = [null_mut(); 4];
    for (i, br) in border_rects.iter().enumerate() {
        let hwnd = unsafe {
            CreateWindowExW(
                border_ex,
                wide(BORDER_CLASS).as_ptr(),
                wide("").as_ptr(),
                WS_POPUP,
                br.left,
                br.top,
                br.right - br.left,
                br.bottom - br.top,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        unsafe {
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        borders[i] = hwnd;
    }

    let overlay_win = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE_FLAG,
            wide(OVERLAY_CLASS).as_ptr(),
            wide("Chú thích quay video").as_ptr(),
            WS_POPUP,
            rect.left,
            rect.top,
            w,
            h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    unsafe {
        SetWindowDisplayAffinity(overlay_win, WDA_EXCLUDEFROMCAPTURE);
        ShowWindow(overlay_win, SW_SHOWNOACTIVATE);
    }

    let bar_x = rect.left + ((w - bar_w) / 2).max(0);
    let virt_bottom = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    let bar_y = if rect.bottom + BORDER_THICK + 8 + bar_h <= virt_bottom {
        rect.bottom + BORDER_THICK + 8
    } else {
        (rect.top - BORDER_THICK - 8 - bar_h).max(0)
    };
    let bar_win = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE_FLAG,
            wide(BAR_CLASS).as_ptr(),
            wide("Quay video — Chụp Nhanh").as_ptr(),
            WS_POPUP,
            bar_x,
            bar_y,
            bar_w,
            bar_h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    unsafe {
        SetWindowDisplayAffinity(bar_win, WDA_EXCLUDEFROMCAPTURE);
        ShowWindow(bar_win, SW_SHOWNOACTIVATE);
        SetTimer(bar_win, TIMER_UI, 60, None);
    }

    if let Ok(mut slot) = hook_shared().lock() {
        *slot = Some(Arc::clone(&shared));
    }
    let mouse_hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), instance, 0) };

    let mut cursor_guard = SystemCursorGuard::new();
    cursor_guard.apply(
        s.cursor_effects.big_cursor,
        s.cursor_effects.big_cursor_color,
        s.cursor_effects.big_cursor_hand,
    );

    let Some(fonts) = load_fonts_copy(s.font) else {
        unsafe {
            if !mouse_hook.is_null() {
                UnhookWindowsHookEx(mouse_hook);
            }
            for b in borders {
                DestroyWindow(b);
            }
            DestroyWindow(overlay_win);
            DestroyWindow(bar_win);
        }
        return;
    };

    let sys_thread = spawn_wasapi_capture(Arc::clone(&shared), true);
    let mic_thread = spawn_wasapi_capture(Arc::clone(&shared), false);
    let enc_shared = Arc::clone(&shared);
    let enc_path = out_path.clone();
    let encoder_thread = std::thread::spawn(move || run_encoder(enc_shared, enc_path, fonts));

    register_pause_hotkey(true);
    let session = RecSession {
        shared,
        borders,
        overlay_win,
        bar_win,
        bar_frame,
        bar_w,
        bar_h,
        bar_dragging: false,
        bar_drag_cursor: POINT { x: 0, y: 0 },
        bar_drag_origin: POINT { x: 0, y: 0 },
        mouse_hook,
        cursor_guard,
        encoder_thread: Some(encoder_thread),
        audio_threads: vec![sys_thread, mic_thread],
        toolbar,
        draw_start: None,
        draw_points: Vec::new(),
        next_number: next_num,
        overlay_dirty: true,
    };
    REC.with(|r| *r.borrow_mut() = Some(session));
    update_overlay_window();
    redraw(bar_win);
}

pub(crate) fn toggle_pause() {
    REC.with(|r| {
        let mut guard = r.borrow_mut();
        let Some(s) = guard.as_mut() else { return };
        let next = !s.shared.paused.load(Ordering::Relaxed);
        s.shared.paused.store(next, Ordering::Relaxed);
        s.toolbar.state = if next { RecordState::Paused } else { RecordState::Recording };
        for b in s.borders {
            redraw(b);
        }
        redraw(s.bar_win);
    });
}

pub(crate) fn stop() {
    let Some(mut session) = REC.with(|r| r.borrow_mut().take()) else { return };
    register_pause_hotkey(false);
    session.shared.stop_flag.store(true, Ordering::Release);
    session.cursor_guard.restore();

    if let Ok(mut slot) = hook_shared().lock() {
        *slot = None;
    }
    unsafe {
        if !session.mouse_hook.is_null() {
            UnhookWindowsHookEx(session.mouse_hook);
            session.mouse_hook = null_mut();
        }
        KillTimer(session.bar_win, TIMER_UI);
        for b in session.borders {
            if !b.is_null() {
                DestroyWindow(b);
            }
        }
        if !session.overlay_win.is_null() {
            DestroyWindow(session.overlay_win);
        }
        if !session.bar_win.is_null() {
            DestroyWindow(session.bar_win);
        }
    }

    for t in session.audio_threads.drain(..) {
        let _ = t.join();
    }
    let result = session
        .encoder_thread
        .take()
        .and_then(|t| t.join().ok())
        .unwrap_or_else(|| Err("Luồng mã hoá video gặp lỗi bất ngờ.".into()));

    match result {
        Ok(video) => toast_win::show_video_saved(
            video.path,
            video.thumb,
            video.width,
            video.height,
            video.duration_ms,
        ),
        Err(e) => message_box(null_mut(), &format!("Không xuất được video MP4: {e}")),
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

fn run_encoder(
    shared: Arc<RecShared>,
    out_path: PathBuf,
    fonts: chupnhanh::paint::Fonts,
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
    out_path: &PathBuf,
    fonts: &chupnhanh::paint::Fonts,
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
            let caret = ov.typing.as_ref().and_then(|t| t.text_content().map(|s| {
                let n = s.chars().count();
                (n, n)
            }));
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
            let _ = unsafe { write_mf_bytes(api, writer, v_idx, &nv12, sample_time_100ns, frame_dur_100ns) };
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

fn spawn_wasapi_capture(shared: Arc<RecShared>, loopback: bool) -> JoinHandle<()> {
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
                            let idx = f * channels + ch.min(channels.saturating_sub(1));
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

// ---------- Cập nhật lớp phủ chú thích WDA_EXCLUDEFROMCAPTURE ----------

fn draw_overlay_annotation(pix: &mut Pixmap, fonts: &chupnhanh::paint::Fonts, a: &Annotation, caret: Option<(usize, usize)>, bounds: Area) {
    if let Shape::Pixelate(p0, p1) = a.shape
        && a.look.style == 0
    {
        // Trên lớp phủ trong suốt chưa có nền màn hình, hiển thị khung mờ để người dùng căn vùng che.
        let r = Area::from_points(p0, p1);
        chupnhanh::paint::fill_area(pix, r, Color::from_rgba8(30, 34, 44, 150));
        stroke(pix, render::rounded(r, 2.0), a.scale.max(1.0), Color::from_rgba8(255, 255, 255, 210));
        return;
    }
    render::annotation_full(pix, fonts, a, caret, None, bounds);
}

fn update_overlay_window() {
    REC.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(s) = guard.as_mut() else { return };
        let w = (s.shared.rect.right - s.shared.rect.left) as u32;
        let h = (s.shared.rect.bottom - s.shared.rect.top) as u32;
        let Some(mut pix) = Pixmap::new(w, h) else { return };
        if s.toolbar.active_tool.is_some() {
            // Alpha 1/255 gần như vô hình nhưng giúp UpdateLayeredWindow bắt chuột trên toàn vùng vẽ.
            pix.fill(Color::from_rgba8(0, 0, 0, 1));
        }
        if let Some(ov) = s.shared.overlay.lock().ok().map(|g| g.clone()) {
            let bounds = Area { left: 0.0, top: 0.0, right: w as f32, bottom: h as f32 };
            with_app(|app| {
                let fonts = app.fonts.borrow();
                for a in ov.annotations.iter().chain(ov.draft.as_ref()) {
                    draw_overlay_annotation(&mut pix, &fonts, a, None, bounds);
                }
                if let Some(t) = ov.typing.as_ref() {
                    let caret = t.text_content().map(|txt| {
                        let n = txt.chars().count();
                        (n, n)
                    });
                    draw_overlay_annotation(&mut pix, &fonts, t, caret, bounds);
                }
            });
        }
        unsafe {
            let screen = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen);
            let info = bitmap_info(w as i32, -(h as i32));
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bmp.is_null() && !bits.is_null() {
                let old = SelectObject(mem, bmp);
                std::ptr::copy_nonoverlapping(pix.data().as_ptr(), bits.cast::<u8>(), pix.data().len());
                let dst = POINT { x: s.shared.rect.left, y: s.shared.rect.top };
                let sz = SIZE { cx: w as i32, cy: h as i32 };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(s.overlay_win, screen, &dst, &sz, mem, &src, 0, &blend, ULW_ALPHA_FLAG);
                SelectObject(mem, old);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(null_mut(), screen);
        }
        s.overlay_dirty = false;
    });
}

fn set_overlay_interactive(interactive: bool) {
    let focus_hwnd = REC.with(|slot| {
        let guard = slot.borrow();
        let s = guard.as_ref()?;
        unsafe {
            let mut ex = GetWindowLongW(s.overlay_win, GWL_EXSTYLE) as u32;
            if interactive {
                ex &= !(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE_FLAG);
            } else {
                ex |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE_FLAG;
            }
            SetWindowLongW(s.overlay_win, GWL_EXSTYLE, ex as i32);
        }
        interactive.then_some(s.overlay_win)
    });
    update_overlay_window();
    if let Some(hwnd) = focus_hwnd {
        unsafe {
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
        }
    }
}

fn resize_bar_to_layout(s: &mut RecSession) {
    let layout = s.toolbar.layout(s.shared.scale);
    let nw = layout.width.ceil().max(1.0) as i32;
    let nh = layout.height.ceil().max(1.0) as i32;
    if nw != s.bar_w || nh != s.bar_h {
        if let Some(frame) = Pixmap::new(nw as u32, nh as u32) {
            s.bar_frame = frame;
            s.bar_w = nw;
            s.bar_h = nh;
            unsafe {
                SetWindowPos(s.bar_win, null_mut(), 0, 0, nw, nh, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }
}

fn make_draft_shape(tool: Tool, start: Point, end: Point, pts: &[Point], next_number: u32) -> Shape {
    match tool {
        Tool::Pen => Shape::Pen(pts.to_vec()),
        Tool::Marker => Shape::Marker(pts.to_vec()),
        Tool::Line => Shape::Line(start, end),
        Tool::Arrow => Shape::Arrow(start, end),
        Tool::Rectangle => Shape::Rectangle(start, end),
        Tool::Ellipse => Shape::Ellipse(start, end),
        Tool::Pixelate => Shape::Pixelate(start, end),
        Tool::Number => Shape::Number(end, next_number),
        Tool::Text => Shape::Text(end, "Ghi chú".into()),
        Tool::Move => Shape::Line(start, end),
    }
}

fn current_look(s: &RecSession, tool: Tool) -> Look {
    let level = s.toolbar.width_level.min(2);
    let line = match tool {
        Tool::Marker => [10.0, 16.0, 24.0][level],
        _ => [2.0, 4.0, 7.0][level],
    };
    Look {
        color: s.toolbar.color,
        level,
        line,
        text_size: [16.0, 22.0, 30.0][level],
        style: s.toolbar.style,
    }
}

fn save_effects_setting(effects: CursorEffects) {
    SETTINGS.with(|st| st.borrow_mut().cursor_effects = effects);
    let _ = save_settings();
}

// ---------- Window procedures ----------

unsafe extern "system" fn border_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let paused = REC.with(|r| r.borrow().as_ref().is_some_and(|s| s.shared.paused.load(Ordering::Relaxed)));
                let rgb = if paused { (245, 158, 11) } else { (239, 68, 68) };
                let brush = CreateSolidBrush(rgb.0 as u32 | (rgb.1 as u32) << 8 | (rgb.2 as u32) << 16);
                FillRect(dc, &ps.rcPaint, brush);
                DeleteObject(brush);
                EndPaint(hwnd, &ps);
                0
            }
            WM_ERASEBKGND => 1,
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

fn commit_overlay_typing(s: &mut RecSession) {
    if let Ok(mut ov) = s.shared.overlay.lock()
        && let Some(t) = ov.typing.take()
        && t.text_content().is_some_and(|txt| !txt.is_empty())
    {
        ov.annotations.push(t);
        s.toolbar.can_undo = true;
    }
}

unsafe extern "system" fn overlay_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_LBUTTONDOWN => {
                let pt = point_from(lparam);
                let need_update = REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    let Some(tool) = s.toolbar.active_tool else { return false };
                    if tool == Tool::Text {
                        commit_overlay_typing(s);
                        let ann = Annotation::new(Shape::Text(pt, String::new()), current_look(s, tool), s.shared.scale);
                        if let Ok(mut ov) = s.shared.overlay.lock() {
                            ov.typing = Some(ann);
                        }
                        s.overlay_dirty = true;
                        return true;
                    }
                    commit_overlay_typing(s);
                    if tool == Tool::Number {
                        let ann = Annotation::new(Shape::Number(pt, s.next_number), current_look(s, tool), s.shared.scale);
                        s.next_number += 1;
                        if let Ok(mut ov) = s.shared.overlay.lock() {
                            ov.annotations.push(ann);
                        }
                        s.toolbar.can_undo = true;
                        s.overlay_dirty = true;
                        return true;
                    }
                    s.draw_start = Some(pt);
                    s.draw_points.clear();
                    s.draw_points.push(pt);
                    SetCapture(hwnd);
                    false
                });
                if need_update {
                    update_overlay_window();
                    REC.with(|r| {
                        if let Some(s) = r.borrow().as_ref() {
                            redraw(s.bar_win);
                        }
                    });
                }
                0
            }
            WM_MOUSEMOVE => {
                let pt = point_from(lparam);
                let dirty = REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    let (Some(start), Some(tool)) = (s.draw_start, s.toolbar.active_tool) else {
                        return false;
                    };
                    if matches!(tool, Tool::Pen | Tool::Marker) {
                        s.draw_points.push(pt);
                    }
                    let shape = make_draft_shape(tool, start, pt, &s.draw_points, s.next_number);
                    let draft = Annotation::new(shape, current_look(s, tool), s.shared.scale);
                    if let Ok(mut ov) = s.shared.overlay.lock() {
                        ov.draft = Some(draft);
                    }
                    true
                });
                if dirty {
                    update_overlay_window();
                }
                0
            }
            WM_LBUTTONUP => {
                let pt = point_from(lparam);
                ReleaseCapture();
                let bar = REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return null_mut() };
                    let (Some(start), Some(tool)) = (s.draw_start.take(), s.toolbar.active_tool) else {
                        return null_mut();
                    };
                    if matches!(tool, Tool::Pen | Tool::Marker) {
                        s.draw_points.push(pt);
                    }
                    let shape = make_draft_shape(tool, start, pt, &s.draw_points, s.next_number);
                    let ann = Annotation::new(shape, current_look(s, tool), s.shared.scale);
                    if let Ok(mut ov) = s.shared.overlay.lock() {
                        ov.draft = None;
                        ov.annotations.push(ann);
                    }
                    s.toolbar.can_undo = true;
                    s.overlay_dirty = true;
                    s.draw_points.clear();
                    s.bar_win
                });
                if !bar.is_null() {
                    update_overlay_window();
                    redraw(bar);
                }
                0
            }
            WM_CHAR => {
                let unit = wparam as u16;
                let mut changed = false;
                let mut bar = null_mut();
                REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return };
                    let has_typing = s.shared.overlay.lock().is_ok_and(|ov| ov.typing.is_some());
                    if !has_typing {
                        return;
                    }
                    match unit {
                        0x0D => {
                            commit_overlay_typing(s);
                            changed = true;
                            bar = s.bar_win;
                        }
                        0x08 => {
                            if let Ok(mut ov) = s.shared.overlay.lock()
                                && let Some(t) = ov.typing.as_mut()
                                && let Some(txt) = t.text_content_mut()
                            {
                                txt.pop();
                                changed = true;
                            }
                        }
                        0x1B => {}
                        u if u >= 0x20 => {
                            if let Some(ch) = char::from_u32(u as u32)
                                && let Ok(mut ov) = s.shared.overlay.lock()
                                && let Some(t) = ov.typing.as_mut()
                                && let Some(txt) = t.text_content_mut()
                            {
                                txt.push(ch);
                                changed = true;
                            }
                        }
                        _ => {}
                    }
                });
                if changed {
                    update_overlay_window();
                }
                if !bar.is_null() {
                    redraw(bar);
                }
                0
            }
            WM_KEYDOWN => {
                let vk = wparam as u16;
                let ctrl = pressed(VK_CONTROL);
                if vk == VK_ESCAPE {
                    let canceled_typing = REC.with(|slot| {
                        let mut guard = slot.borrow_mut();
                        let Some(s) = guard.as_mut() else { return false };
                        if let Ok(mut ov) = s.shared.overlay.lock()
                            && ov.typing.take().is_some()
                        {
                            return true;
                        }
                        false
                    });
                    if canceled_typing {
                        update_overlay_window();
                        return 0;
                    }
                    let mut bar = null_mut();
                    REC.with(|slot| {
                        if let Some(s) = slot.borrow_mut().as_mut() {
                            s.toolbar.active_tool = None;
                            resize_bar_to_layout(s);
                            bar = s.bar_win;
                        }
                    });
                    set_overlay_interactive(false);
                    if !bar.is_null() {
                        redraw(bar);
                    }
                } else if ctrl && vk == '0' as u16 {
                    let mut bar = null_mut();
                    REC.with(|slot| {
                        if let Some(s) = slot.borrow_mut().as_mut() {
                            commit_overlay_typing(s);
                            s.toolbar.active_tool = None;
                            resize_bar_to_layout(s);
                            bar = s.bar_win;
                        }
                    });
                    set_overlay_interactive(false);
                    if !bar.is_null() {
                        redraw(bar);
                    }
                } else if ctrl && vk == 'Z' as u16 {
                    let mut bar = null_mut();
                    REC.with(|slot| {
                        if let Some(s) = slot.borrow_mut().as_mut() {
                            if let Ok(mut ov) = s.shared.overlay.lock() {
                                if ov.typing.take().is_none() {
                                    ov.annotations.pop();
                                }
                                s.toolbar.can_undo = !ov.annotations.is_empty();
                            }
                            bar = s.bar_win;
                        }
                    });
                    update_overlay_window();
                    if !bar.is_null() {
                        redraw(bar);
                    }
                } else if ctrl && (b'1'..=b'9').contains(&(vk as u8)) {
                    let idx = (vk as u8 - b'1') as usize;
                    let tools = [
                        Tool::Pen,
                        Tool::Marker,
                        Tool::Line,
                        Tool::Arrow,
                        Tool::Rectangle,
                        Tool::Ellipse,
                        Tool::Pixelate,
                        Tool::Text,
                        Tool::Number,
                    ];
                    if let Some(&t) = tools.get(idx) {
                        let mut bar = null_mut();
                        REC.with(|slot| {
                            if let Some(s) = slot.borrow_mut().as_mut() {
                                commit_overlay_typing(s);
                                s.toolbar.active_tool = Some(t);
                                resize_bar_to_layout(s);
                                bar = s.bar_win;
                            }
                        });
                        set_overlay_interactive(true);
                        if !bar.is_null() {
                            redraw(bar);
                        }
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

unsafe extern "system" fn bar_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_TIMER if wparam == TIMER_UI => {
                REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return };
                    s.toolbar.elapsed_ms = s.shared.elapsed_ms.load(Ordering::Relaxed);
                    s.toolbar.sys_audio_ok = s.shared.sys_audio_ok.load(Ordering::Relaxed);
                    s.toolbar.mic_ok = s.shared.mic_ok.load(Ordering::Relaxed);
                    s.toolbar.sys_vu = f32::from_bits(s.shared.sys_vu_bits.load(Ordering::Relaxed));
                    s.toolbar.mic_vu = f32::from_bits(s.shared.mic_vu_bits.load(Ordering::Relaxed));
                });
                redraw(hwnd);
                0
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return };
                    with_app(|app| {
                        s.toolbar.render(&mut s.bar_frame, &app.fonts.borrow(), s.shared.scale);
                    });
                    blit(dc, &s.bar_frame);
                });
                EndPaint(hwnd, &ps);
                0
            }
            WM_ERASEBKGND => 1,
            WM_MOUSEMOVE => {
                let pt = point_from(lparam);
                let (changed, move_to) = REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return (false, None) };
                    if s.bar_dragging {
                        let mut cur: POINT = zeroed();
                        GetCursorPos(&mut cur);
                        return (
                            false,
                            Some((
                                s.bar_drag_origin.x + cur.x - s.bar_drag_cursor.x,
                                s.bar_drag_origin.y + cur.y - s.bar_drag_cursor.y,
                            )),
                        );
                    }
                    let next = s.toolbar.hit_at(s.shared.scale, pt);
                    (std::mem::replace(&mut s.toolbar.hover, next) != next, None)
                });
                if let Some((nx, ny)) = move_to {
                    SetWindowPos(hwnd, null_mut(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if changed {
                    redraw(hwnd);
                }
                0
            }
            WM_LBUTTONDOWN => {
                let pt = point_from(lparam);
                let hit = REC.with(|slot| {
                    let guard = slot.borrow();
                    let s = guard.as_ref()?;
                    s.toolbar.hit_at(s.shared.scale, pt)
                });
                if hit.is_none() {
                    let mut cur: POINT = zeroed();
                    GetCursorPos(&mut cur);
                    let mut wr: RECT = zeroed();
                    GetWindowRect(hwnd, &mut wr);
                    REC.with(|slot| {
                        if let Some(s) = slot.borrow_mut().as_mut() {
                            s.bar_dragging = true;
                            s.bar_drag_cursor = cur;
                            s.bar_drag_origin = POINT { x: wr.left, y: wr.top };
                        }
                    });
                    SetCapture(hwnd);
                }
                0
            }
            WM_LBUTTONUP => {
                let was_dragging = REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    std::mem::replace(&mut s.bar_dragging, false)
                });
                if was_dragging {
                    ReleaseCapture();
                    return 0;
                }
                let pt = point_from(lparam);
                let hit = REC.with(|slot| {
                    let guard = slot.borrow();
                    let s = guard.as_ref()?;
                    s.toolbar.hit_at(s.shared.scale, pt)
                });
                if let Some(hit) = hit {
                    handle_bar_hit(hit);
                }
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

fn handle_bar_hit(hit: RecordHit) {
    match hit {
        RecordHit::PauseResume => toggle_pause(),
        RecordHit::Stop => stop(),
        RecordHit::CursorToggle => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                s.toolbar.effects_open = !s.toolbar.effects_open;
                resize_bar_to_layout(s);
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::Tool(t) => {
            let mut interactive = false;
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                if s.toolbar.active_tool == Some(t) {
                    s.toolbar.active_tool = None;
                } else {
                    s.toolbar.active_tool = Some(t);
                    interactive = true;
                }
                resize_bar_to_layout(s);
                bar = s.bar_win;
            });
            set_overlay_interactive(interactive);
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::Undo => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                if let Ok(mut ov) = s.shared.overlay.lock() {
                    ov.annotations.pop();
                    s.toolbar.can_undo = !ov.annotations.is_empty();
                }
                bar = s.bar_win;
            });
            update_overlay_window();
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::ClearAll => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                if let Ok(mut ov) = s.shared.overlay.lock() {
                    ov.annotations.clear();
                    ov.draft = None;
                }
                s.toolbar.can_undo = false;
                s.next_number = 1;
                bar = s.bar_win;
            });
            update_overlay_window();
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::SystemAudio => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                let next = !s.toolbar.sys_audio_on;
                s.toolbar.sys_audio_on = next;
                s.shared.sys_audio_on.store(next, Ordering::Relaxed);
                SETTINGS.with(|st| st.borrow_mut().record_system_audio = next);
                let _ = save_settings();
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::Mic => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                let next = !s.toolbar.mic_on;
                s.toolbar.mic_on = next;
                s.shared.mic_on.store(next, Ordering::Relaxed);
                SETTINGS.with(|st| st.borrow_mut().record_mic = next);
                let _ = save_settings();
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::EffectHighlight
        | RecordHit::EffectBigCursor
        | RecordHit::EffectClickRing
        | RecordHit::EffectMouseHud
        | RecordHit::EffectClickSound
        | RecordHit::EffectMagnifier
        | RecordHit::BigCursorColor(_)
        | RecordHit::BigCursorHand => {
            let mut bar = null_mut();
            let mut saved_fx = None;
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                let fx = &mut s.toolbar.effects;
                match hit {
                    RecordHit::EffectHighlight => fx.highlight = !fx.highlight,
                    RecordHit::EffectBigCursor => fx.big_cursor = !fx.big_cursor,
                    RecordHit::EffectClickRing => fx.click_ring = !fx.click_ring,
                    RecordHit::EffectMouseHud => fx.mouse_hud = !fx.mouse_hud,
                    RecordHit::EffectClickSound => fx.click_sound = !fx.click_sound,
                    RecordHit::EffectMagnifier => fx.magnifier = !fx.magnifier,
                    RecordHit::BigCursorColor(c) => fx.big_cursor_color = c.min(5),
                    RecordHit::BigCursorHand => fx.big_cursor_hand = !fx.big_cursor_hand,
                    _ => {}
                }
                let copy = *fx;
                if let Ok(mut sh) = s.shared.effects.lock() {
                    *sh = copy;
                }
                s.shared.click_sound_on.store(copy.click_sound, Ordering::Relaxed);
                s.cursor_guard.apply(copy.big_cursor, copy.big_cursor_color, copy.big_cursor_hand);
                resize_bar_to_layout(s);
                saved_fx = Some(copy);
                bar = s.bar_win;
            });
            if let Some(fx) = saved_fx {
                save_effects_setting(fx);
            }
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::Color(i) => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                if let Some(&c) = s.toolbar.palette.get(i) {
                    s.toolbar.color = c;
                }
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::Width(lvl) => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                s.toolbar.width_level = lvl.min(2);
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
        RecordHit::Style => {
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                if let Some(t) = s.toolbar.active_tool {
                    let count = t.styles().len().max(1);
                    s.toolbar.style = (s.toolbar.style + 1) % count;
                }
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
    }
}
