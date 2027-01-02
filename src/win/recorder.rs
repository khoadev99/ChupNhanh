//! Quay video MP4 (H.264/NV12 + AAC 48kHz stereo) qua Media Foundation động (`mfplat.dll`/`mfreadwrite.dll`),
//! thu âm WASAPI loopback + mic động, vẽ/làm mờ trực tiếp lên lớp phủ `WDA_EXCLUDEFROMCAPTURE`,
//! thanh điều khiển nổi và hiệu ứng chuột + con trỏ to có tự khôi phục RAII (`SPI_SETCURSORS`).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::zeroed;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use chupnhanh::editor::{Annotation, Area, Look, Point, Shape};
use chupnhanh::paint::{color_rgb, fill, polyline, stroke};
use chupnhanh::render;
use chupnhanh::settings::{CursorEffects, Tool, VK_ESCAPE};
use chupnhanh::video::{self, BIG_CURSOR_COLORS, MouseOverlayState, RecordHit, RecordState, RecordToolbarState};
use tiny_skia::{Color, Pixmap};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::media::{mf_api, run_encoder, spawn_wasapi_capture};
use super::{
    DibSurface, WDA_EXCLUDEFROMCAPTURE, bitmap_info, blit, load_fonts_copy, message_box, place_floating_bar,
    point_from, pressed, redraw, register_pause_hotkey, register_window_class, save_settings, settings,
    system_dark_mode, toast_win, unique_video_path, wide, with_app, SETTINGS,
};

const BORDER_CLASS: &str = "ChupNhanhRecBorder";
const OVERLAY_CLASS: &str = "ChupNhanhRecOverlay";
const BAR_CLASS: &str = "ChupNhanhRecBar";
const BORDER_THICK: i32 = 3;
const TIMER_UI: usize = 1;
const WS_EX_NOACTIVATE_FLAG: u32 = 0x0800_0000;
const OCR_NORMAL_ID: u32 = 32512;
const OCR_IBEAM_ID: u32 = 32513;
const OCR_CROSS_ID: u32 = 32515;
const OCR_HAND_ID: u32 = 32649;
const SPI_SETCURSORS_ID: u32 = 0x0057;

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
pub(super) struct OverlaySnapshot {
    pub(super) annotations: Vec<Annotation>,
    pub(super) draft: Option<Annotation>,
    pub(super) typing: Option<Annotation>,
}

pub(super) struct RecShared {
    pub(super) rect: RECT,
    pub(super) fps: u32,
    pub(super) scale: f32,
    pub(super) stop_flag: AtomicBool,
    pub(super) paused: AtomicBool,
    pub(super) elapsed_ms: AtomicU64,
    pub(super) sys_audio_on: AtomicBool,
    pub(super) mic_on: AtomicBool,
    pub(super) sys_audio_ok: AtomicBool,
    pub(super) mic_ok: AtomicBool,
    pub(super) sys_vu_bits: AtomicU32,
    pub(super) mic_vu_bits: AtomicU32,
    pub(super) click_sound_on: AtomicBool,
    pub(super) pending_clicks: AtomicU32,
    pub(super) effects: Mutex<CursorEffects>,
    pub(super) mouse: Mutex<MouseOverlayState>,
    pub(super) overlay: Mutex<OverlaySnapshot>,
    pub(super) sys_ring: Mutex<VecDeque<f32>>,
    pub(super) mic_ring: Mutex<VecDeque<f32>>,
}

pub(super) struct RecordedVideo {
    pub(super) path: PathBuf,
    pub(super) thumb: Option<Pixmap>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) duration_ms: u64,
}

struct RecSession {
    shared: Arc<RecShared>,
    borders: [HWND; 4],
    overlay_win: HWND,
    overlay_pix: Pixmap,
    overlay_dib: DibSurface,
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
                            m.push_click(pos, 0);
                            if shared.click_sound_on.load(Ordering::Relaxed) {
                                shared.pending_clicks.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        WM_LBUTTONUP => m.left_down = false,
                        WM_RBUTTONDOWN => {
                            m.right_down = true;
                            m.push_click(pos, 1);
                            if shared.click_sound_on.load(Ordering::Relaxed) {
                                shared.pending_clicks.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        WM_RBUTTONUP => m.right_down = false,
                        WM_MBUTTONDOWN => {
                            m.middle_down = true;
                            m.push_click(pos, 2);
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
    let Some(fonts) = load_fonts_copy(s.font) else { return };
    let Some(overlay_pix) = Pixmap::new(w as u32, h as u32) else { return };
    let Some(overlay_dib) = (unsafe { DibSurface::new(w, h) }) else { return };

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

    let (bar_x, bar_y) = place_floating_bar(rect, bar_w, bar_h, BORDER_THICK);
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
        overlay_pix,
        overlay_dib,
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
        let w = (s.shared.rect.right - s.shared.rect.left) as f32;
        let h = (s.shared.rect.bottom - s.shared.rect.top) as f32;
        if s.toolbar.active_tool.is_some() {
            // Alpha 1/255 gần như vô hình nhưng giúp UpdateLayeredWindow bắt chuột trên toàn vùng vẽ.
            s.overlay_pix.fill(Color::from_rgba8(0, 0, 0, 1));
        } else {
            s.overlay_pix.fill(Color::TRANSPARENT);
        }
        if let Some(ov) = s.shared.overlay.lock().ok().map(|g| g.clone()) {
            let bounds = Area { left: 0.0, top: 0.0, right: w, bottom: h };
            with_app(|app| {
                let fonts = app.fonts.borrow();
                for a in ov.annotations.iter().chain(ov.draft.as_ref()) {
                    draw_overlay_annotation(&mut s.overlay_pix, &fonts, a, None, bounds);
                }
                if let Some(t) = ov.typing.as_ref() {
                    let caret = t.text_content().map(|txt| {
                        let n = txt.chars().count();
                        (n, n)
                    });
                    draw_overlay_annotation(&mut s.overlay_pix, &fonts, t, caret, bounds);
                }
            });
        }
        unsafe {
            s.overlay_dib
                .update_layered(s.overlay_win, s.shared.rect.left, s.shared.rect.top, &s.overlay_pix);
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

fn make_draft_shape(tool: Tool, style: usize, start: Point, end: Point, pts: &[Point], next_number: u32) -> Shape {
    match tool {
        Tool::Pen => Shape::Pen(pts.to_vec()),
        Tool::Marker => Shape::Marker(pts.to_vec()),
        Tool::Line => Shape::Line(start, end),
        Tool::Arrow if style == 3 => Shape::Dimension(start, end, String::new()),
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
                    let shape = make_draft_shape(tool, s.toolbar.style, start, pt, &s.draw_points, s.next_number);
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
                    let shape = make_draft_shape(tool, s.toolbar.style, start, pt, &s.draw_points, s.next_number);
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
            WM_CAPTURECHANGED => {
                let had_draft = REC.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    s.draw_start = None;
                    s.draw_points.clear();
                    s.shared.overlay.lock().is_ok_and(|mut ov| ov.draft.take().is_some())
                });
                if had_draft {
                    update_overlay_window();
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
                        let mut committed = false;
                        REC.with(|slot| {
                            if let Some(s) = slot.borrow_mut().as_mut() {
                                committed = s.shared.overlay.lock().is_ok_and(|ov| ov.typing.is_some());
                                commit_overlay_typing(s);
                                if s.toolbar.active_tool != Some(t) {
                                    s.toolbar.style = 0;
                                }
                                s.toolbar.active_tool = Some(t);
                                resize_bar_to_layout(s);
                                bar = s.bar_win;
                            }
                        });
                        set_overlay_interactive(true);
                        if committed {
                            update_overlay_window();
                        }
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
            WM_CAPTURECHANGED => {
                REC.with(|slot| {
                    if let Some(s) = slot.borrow_mut().as_mut() {
                        s.bar_dragging = false;
                    }
                });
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
            let mut committed = false;
            let mut bar = null_mut();
            REC.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(s) = guard.as_mut() else { return };
                let had_typing = s.shared.overlay.lock().is_ok_and(|ov| ov.typing.is_some());
                commit_overlay_typing(s);
                committed = had_typing;
                if s.toolbar.active_tool == Some(t) {
                    s.toolbar.active_tool = None;
                } else {
                    s.toolbar.active_tool = Some(t);
                    s.toolbar.style = 0;
                    interactive = true;
                }
                resize_bar_to_layout(s);
                bar = s.bar_win;
            });
            set_overlay_interactive(interactive);
            if committed {
                update_overlay_window();
            }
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
                    ov.typing = None;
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
                    let count = video::live_tool_styles(t).len().max(1);
                    s.toolbar.style = (s.toolbar.style + 1) % count;
                    resize_bar_to_layout(s);
                }
                bar = s.bar_win;
            });
            if !bar.is_null() {
                redraw(bar);
            }
        }
    }
}
