//! Cửa sổ phủ chụp màn hình: chụp + làm mờ 1 lần, DIBSection bền vững + dirty-rect BitBlt,
//! kính lúp Ctrl + làm chậm chuột 0.25×, bộ gõ Telex IME động qua imm32.dll.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use chupnhanh::editor::{Action, Area, Cursor, Editor, Key, Monitor, Point, TextKey};
use chupnhanh::paint;
use chupnhanh::render::{self, RenderCache};
use chupnhanh::settings::*;
use chupnhanh::settings::{VK_DELETE, VK_ESCAPE};
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    ask_path, auto_copy_done, bitmap_info, clipboard_text, collect_monitor, copy_to_clipboard, current_hotkey,
    ensure_text_font, point_from, pressed, redraw, register_window_class, save_png_bytes, save_settings,
    save_to_folder, schedule_auto_copy, settings, system_dark_mode, wide, with_app, LAST_SELECTION, SETTINGS,
};
use super::{message_box, pin, recorder, scroll_win, toast_win};

const OVERLAY_CLASS: &str = "ChupNhanhOverlay";
const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
const WM_IME_COMPOSITION: u32 = 0x010F;
const GCS_COMPSTR: u32 = 0x0008;
const GCS_RESULTSTR: u32 = 0x0800;
const CFS_POINT: u32 = 0x0002;
const MK_CONTROL_FLAG: usize = 0x0008;

#[repr(C)]
struct CompositionForm {
    dw_style: u32,
    pt_current_pos: POINT,
    rc_area: RECT,
}

type Himc = *mut c_void;
type FnImmGetContext = unsafe extern "system" fn(HWND) -> Himc;
type FnImmReleaseContext = unsafe extern "system" fn(HWND, Himc) -> i32;
type FnImmGetCompositionStringW = unsafe extern "system" fn(Himc, u32, *mut c_void, u32) -> i32;
type FnImmSetCompositionWindow = unsafe extern "system" fn(Himc, *const CompositionForm) -> i32;

struct Imm32Api {
    get_context: FnImmGetContext,
    release_context: FnImmReleaseContext,
    get_comp_str: FnImmGetCompositionStringW,
    set_comp_win: FnImmSetCompositionWindow,
}

static IMM32: OnceLock<Option<Imm32Api>> = OnceLock::new();

fn imm32() -> Option<&'static Imm32Api> {
    IMM32
        .get_or_init(|| unsafe {
            let module = LoadLibraryW(wide("imm32.dll").as_ptr());
            if module.is_null() {
                return None;
            }
            let p_get = GetProcAddress(module, b"ImmGetContext\0".as_ptr())?;
            let p_rel = GetProcAddress(module, b"ImmReleaseContext\0".as_ptr())?;
            let p_str = GetProcAddress(module, b"ImmGetCompositionStringW\0".as_ptr())?;
            let p_win = GetProcAddress(module, b"ImmSetCompositionWindow\0".as_ptr())?;
            Some(Imm32Api {
                get_context: std::mem::transmute::<unsafe extern "system" fn() -> isize, FnImmGetContext>(p_get),
                release_context: std::mem::transmute::<unsafe extern "system" fn() -> isize, FnImmReleaseContext>(p_rel),
                get_comp_str: std::mem::transmute::<unsafe extern "system" fn() -> isize, FnImmGetCompositionStringW>(p_str),
                set_comp_win: std::mem::transmute::<unsafe extern "system" fn() -> isize, FnImmSetCompositionWindow>(p_win),
            })
        })
        .as_ref()
}

unsafe fn read_imm_string(api: &Imm32Api, himc: Himc, index: u32) -> Option<String> {
    let bytes = unsafe { (api.get_comp_str)(himc, index, null_mut(), 0) };
    if bytes <= 0 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let got = unsafe { (api.get_comp_str)(himc, index, buf.as_mut_ptr().cast(), (buf.len() * 2) as u32) };
    if got <= 0 {
        return None;
    }
    let units = (got as usize) / 2;
    Some(String::from_utf16_lossy(&buf[..units.min(buf.len())]))
}

struct DibSurface {
    dc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    unsafe fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let info = bitmap_info(width, -height);
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            ReleaseDC(null_mut(), screen);
            if dc.is_null() || bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                if !dc.is_null() {
                    DeleteDC(dc);
                }
                return None;
            }
            let old_bmp = SelectObject(dc, bmp);
            Some(DibSurface {
                dc,
                bmp,
                old_bmp,
                bits: bits.cast::<u8>(),
                width,
                height,
            })
        }
    }

    unsafe fn upload_rect(&mut self, frame: &Pixmap, x0: i32, y0: i32, x1: i32, y1: i32) {
        let x0 = x0.clamp(0, self.width);
        let y0 = y0.clamp(0, self.height);
        let x1 = x1.clamp(x0, self.width);
        let y1 = y1.clamp(y0, self.height);
        let row_bytes = self.width as usize * 4;
        let copy_bytes = (x1 - x0) as usize * 4;
        let src = frame.data();
        for y in y0..y1 {
            let off = y as usize * row_bytes + x0 as usize * 4;
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(off), self.bits.add(off), copy_bytes);
            }
        }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_bmp);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

struct Session {
    overlay: HWND,
    virt_left: i32,
    virt_top: i32,
    editor: Editor,
    background: Pixmap,
    dim: Pixmap,
    frame: Pixmap,
    dib: DibSurface,
    cache: RenderCache,
    pending_surrogate: Option<u16>,
    slow_anchor: Option<Point>,
    slow_acc: (f32, f32),
    warping: bool,
}

thread_local! {
    static SESSION: std::cell::RefCell<Option<Session>> = const { std::cell::RefCell::new(None) };
}

pub(crate) unsafe fn register_class(instance: HINSTANCE) {
    unsafe { register_window_class(instance, OVERLAY_CLASS, CS_DBLCLKS, overlay_procedure, null_mut(), null_mut()) };
}

fn with_session<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

pub(crate) fn is_active() -> bool {
    SESSION.with(|s| s.borrow().is_some())
}

pub(crate) fn on_clipboard_failed() {
    if let Some(overlay) = with_session(|s| {
        s.editor.clipboard_synced = false;
        s.overlay
    }) {
        redraw(overlay);
    }
}

/// Chụp màn hình và tạo đồng thời ảnh gốc + ảnh làm mờ trong 1 lượt đọc DIBSection.
unsafe fn grab_screen_and_dim(
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    dim_percent: u32,
) -> Option<(Pixmap, Pixmap)> {
    unsafe {
        let mut bg = Pixmap::new(width as u32, height as u32)?;
        let mut dim = Pixmap::new(width as u32, height as u32)?;
        let screen = GetDC(null_mut());
        let memory = CreateCompatibleDC(screen);
        let info = bitmap_info(width, -height);
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut ok = false;
        if !bitmap.is_null() && !bits.is_null() {
            let previous = SelectObject(memory, bitmap);
            ok = BitBlt(memory, 0, 0, width, height, screen, left, top, SRCCOPY | CAPTUREBLT) != 0;
            if ok {
                GdiFlush();
                let len = (width as usize) * (height as usize) * 4;
                let src = std::slice::from_raw_parts(bits as *const u8, len);
                paint::dim_bgra_into(src, bg.data_mut(), dim.data_mut(), dim_percent);
            }
            SelectObject(memory, previous);
        }
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(null_mut(), screen);
        ok.then_some((bg, dim))
    }
}

struct WindowCollect {
    left: i32,
    top: i32,
    width: f32,
    height: f32,
    shell: HWND,
    desktop: HWND,
    list: Vec<Area>,
}

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
    unsafe {
        let ctx = &mut *(lparam as *mut WindowCollect);
        if hwnd == ctx.shell || hwnd == ctx.desktop || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }
        let mut cloaked: u32 = 0;
        let hr_cloak = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        if hr_cloak == 0 && cloaked != 0 {
            return 1;
        }
        let mut rect: RECT = zeroed();
        let hr_bounds = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut rect as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        );
        if hr_bounds != 0 && GetWindowRect(hwnd, &mut rect) == 0 {
            return 1;
        }
        let raw = Area {
            left: (rect.left - ctx.left) as f32,
            top: (rect.top - ctx.top) as f32,
            right: (rect.right - ctx.left) as f32,
            bottom: (rect.bottom - ctx.top) as f32,
        };
        let bounds = Area { left: 0.0, top: 0.0, right: ctx.width, bottom: ctx.height };
        let clamped = raw.clamped_to(bounds);
        if clamped.width() >= 40.0 && clamped.height() >= 40.0 {
            ctx.list.push(clamped);
        }
        1
    }
}

fn collect_visible_windows(left: i32, top: i32, width: f32, height: f32) -> Vec<Area> {
    let mut ctx = unsafe {
        WindowCollect {
            left,
            top,
            width,
            height,
            shell: GetShellWindow(),
            desktop: GetDesktopWindow(),
            list: Vec::new(),
        }
    };
    unsafe {
        EnumWindows(Some(collect_window), &mut ctx as *mut _ as LPARAM);
    }
    ctx.list
}

pub(crate) fn start_capture() {
    if let Some((overlay, pristine)) = with_session(|s| (s.overlay, s.editor.is_pristine())) {
        if pristine {
            // Đang mở màn hình chụp mà chưa khoanh/vẽ: đóng lại và chụp khung mới.
            end_session_inner(false);
            std::thread::sleep(std::time::Duration::from_millis(20));
        } else {
            unsafe { SetForegroundWindow(overlay) };
            return;
        }
    }
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let s = settings();
        let Some((background, dim)) = grab_screen_and_dim(left, top, width, height, s.dim) else {
            message_box(null_mut(), "Không chụp được màn hình.");
            end_session();
            return;
        };
        let (Some(frame), Some(dib)) = (Pixmap::new(width as u32, height as u32), DibSurface::new(width, height)) else {
            message_box(null_mut(), "Không đủ bộ nhớ để mở màn hình chụp.");
            return;
        };

        // Thu thập danh sách cửa sổ TRƯỚC khi tạo overlay để chính overlay không chắn Z-order.
        let windows = collect_visible_windows(left, top, width as f32, height as f32);

        let mut monitors: Vec<Monitor> = Vec::new();
        EnumDisplayMonitors(null_mut(), null(), Some(collect_monitor), &mut monitors as *mut _ as LPARAM);
        for m in &mut monitors {
            m.area.left -= left as f32;
            m.area.right -= left as f32;
            m.area.top -= top as f32;
            m.area.bottom -= top as f32;
        }

        let overlay = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            wide(OVERLAY_CLASS).as_ptr(),
            wide("Chụp Nhanh").as_ptr(),
            WS_POPUP,
            left,
            top,
            width,
            height,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if overlay.is_null() {
            message_box(null_mut(), "Không tạo được cửa sổ phủ.");
            end_session();
            return;
        }
        ensure_text_font(s.font);
        let remember = s.remember_selection;
        let saved_sel = s.last_selection.map(|[left, top, right, bottom]| Area { left, top, right, bottom });
        let mut editor = Editor::with_settings(width as f32, height as f32, monitors, s);
        editor.windows = windows;
        editor.system_dark = system_dark_mode();
        if remember
            && let Some(prev) = LAST_SELECTION.get().or(saved_sel)
        {
            editor.set_initial_selection(prev);
        }
        let session = Session {
            overlay,
            virt_left: left,
            virt_top: top,
            editor,
            background,
            dim,
            frame,
            dib,
            cache: RenderCache::default(),
            pending_surrogate: None,
            slow_anchor: None,
            slow_acc: (0.0, 0.0),
            warping: false,
        };
        SESSION.with(|slot| *slot.borrow_mut() = Some(session));
        ShowWindow(overlay, SW_SHOW);
        SetForegroundWindow(overlay);
        SetFocus(overlay);
    }
}

pub(crate) fn end_session() {
    end_session_inner(true);
}

fn end_session_inner(allow_quit: bool) {
    let session = SESSION.with(|s| s.borrow_mut().take());
    if let Some(session) = session {
        if let Some(sel) = session.editor.selection
            && sel.width() >= 10.0
            && sel.height() >= 10.0
        {
            LAST_SELECTION.set(Some(sel));
            if settings().remember_selection {
                SETTINGS.with(|st| st.borrow_mut().last_selection = Some([sel.left, sel.top, sel.right, sel.bottom]));
                let _ = save_settings();
            }
        }
        unsafe { DestroyWindow(session.overlay) };
    }
    if allow_quit && with_app(|a| a.one_shot) == Some(true) {
        unsafe { PostQuitMessage(0) };
    }
}

unsafe fn paint_overlay(window: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(window, &mut ps);
        with_session(|s| {
            let dirty = with_app(|app| {
                render::frame_dirty(&mut s.frame, &mut s.cache, &s.editor, &s.background, &s.dim, &app.fonts.borrow())
            })
            .flatten();
            if let Some(r) = dirty {
                s.dib.upload_rect(&s.frame, r.left(), r.top(), r.right(), r.bottom());
            }
            let (bx0, by0, bx1, by1) = match dirty {
                Some(r) => (
                    r.left().min(ps.rcPaint.left),
                    r.top().min(ps.rcPaint.top),
                    r.right().max(ps.rcPaint.right),
                    r.bottom().max(ps.rcPaint.bottom),
                ),
                None => (ps.rcPaint.left, ps.rcPaint.top, ps.rcPaint.right, ps.rcPaint.bottom),
            };
            let bx0 = bx0.clamp(0, s.dib.width);
            let by0 = by0.clamp(0, s.dib.height);
            let bw = (bx1.clamp(bx0, s.dib.width)) - bx0;
            let bh = (by1.clamp(by0, s.dib.height)) - by0;
            if bw > 0 && bh > 0 {
                BitBlt(dc, bx0, by0, bw, bh, s.dib.dc, bx0, by0, SRCCOPY);
            }
        });
        EndPaint(window, &ps);
    }
}

fn update_cursor(window: HWND) -> bool {
    unsafe {
        let mut at: POINT = zeroed();
        GetCursorPos(&mut at);
        ScreenToClient(window, &mut at);
        let Some(cursor) = with_session(|s| s.editor.cursor(Point { x: at.x as f32, y: at.y as f32 })) else {
            return false;
        };
        let id = match cursor {
            Cursor::Arrow => IDC_ARROW,
            Cursor::Cross => IDC_CROSS,
            Cursor::Move => IDC_SIZEALL,
            Cursor::Text => IDC_IBEAM,
            Cursor::Hand => IDC_HAND,
            Cursor::ResizeHorizontal => IDC_SIZEWE,
            Cursor::ResizeVertical => IDC_SIZENS,
            Cursor::ResizeDownRight => IDC_SIZENWSE,
            Cursor::ResizeDownLeft => IDC_SIZENESW,
        };
        SetCursor(LoadCursorW(null_mut(), id));
        true
    }
}

fn position_ime_window(window: HWND) {
    let Some(api) = imm32() else { return };
    let pos = with_session(|s| {
        let a = s.editor.typing.as_ref()?;
        let bounds = a.approx_bounds();
        Some((bounds.left.round() as i32, bounds.bottom.round() as i32))
    })
    .flatten();
    let Some((x, y)) = pos else { return };
    unsafe {
        let himc = (api.get_context)(window);
        if !himc.is_null() {
            let form = CompositionForm {
                dw_style: CFS_POINT,
                pt_current_pos: POINT { x, y },
                rc_area: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            };
            (api.set_comp_win)(himc, &form);
            (api.release_context)(window, himc);
        }
    }
}

fn handle_mouse_move(lparam: LPARAM, wparam: WPARAM) -> Action {
    let raw_pt = point_from(lparam);
    let shift = pressed(VK_SHIFT);
    let ctrl = (wparam & MK_CONTROL_FLAG) != 0 || pressed(VK_CONTROL);

    let warp_to = with_session(|s| {
        if s.warping {
            s.warping = false;
            s.slow_anchor = Some(raw_pt);
            return None;
        }
        if ctrl && s.editor.is_selecting_or_resizing() {
            let anchor = match s.slow_anchor {
                Some(a) => a,
                None => {
                    s.slow_anchor = Some(raw_pt);
                    s.slow_acc = (0.0, 0.0);
                    return None;
                }
            };
            let dx = raw_pt.x - anchor.x;
            let dy = raw_pt.y - anchor.y;
            if dx.abs() < 200.0 && dy.abs() < 200.0 && (dx != 0.0 || dy != 0.0) {
                s.slow_acc.0 += dx * 0.25;
                s.slow_acc.1 += dy * 0.25;
                let ix = s.slow_acc.0.trunc();
                let iy = s.slow_acc.1.trunc();
                s.slow_acc.0 -= ix;
                s.slow_acc.1 -= iy;
                let target = Point { x: anchor.x + ix, y: anchor.y + iy };
                s.slow_anchor = Some(target);
                if target.x.round() as i32 != raw_pt.x.round() as i32
                    || target.y.round() as i32 != raw_pt.y.round() as i32
                {
                    s.warping = true;
                    return Some((s.virt_left + target.x.round() as i32, s.virt_top + target.y.round() as i32));
                }
                return None;
            }
            return None;
        }
        s.slow_anchor = None;
        s.slow_acc = (0.0, 0.0);
        None
    })
    .flatten();

    if let Some((sx, sy)) = warp_to {
        unsafe { SetCursorPos(sx, sy) };
        let pt = with_session(|s| s.slow_anchor).flatten().unwrap_or(raw_pt);
        return with_session(|s| {
            with_app(|app| s.editor.mouse_move_with(pt, shift, ctrl, Some(&app.fonts.borrow())))
        })
        .flatten()
        .unwrap_or(Action::None);
    }

    with_session(|s| {
        with_app(|app| s.editor.mouse_move_with(raw_pt, shift, ctrl, Some(&app.fonts.borrow())))
    })
    .flatten()
    .unwrap_or(Action::None)
}

fn key_down(window: HWND, hotkey: Hotkey) -> bool {
    if hotkey.key == VK_CONTROL {
        let act = with_session(|s| s.editor.set_ctrl(true)).unwrap_or(Action::None);
        perform(window, act);
        return false;
    }
    let typing = with_session(|s| s.editor.typing.is_some()) == Some(true);
    if typing && (hotkey.modifiers & ALT == 0) {
        let text_key = match hotkey.key {
            VK_LEFT => Some(TextKey::Left),
            VK_RIGHT => Some(TextKey::Right),
            VK_HOME => Some(TextKey::Home),
            VK_END => Some(TextKey::End),
            VK_DELETE => Some(TextKey::Delete),
            _ => None,
        };
        if let Some(tk) = text_key {
            let shift = (hotkey.modifiers & SHIFT) != 0;
            let ctrl = (hotkey.modifiers & CONTROL) != 0;
            if let Some(action) = with_session(|s| s.editor.text_key(tk, shift, ctrl)) {
                perform(window, action);
            }
            return true;
        }
    }
    let fixed = match (hotkey.modifiers, hotkey.key) {
        (_, VK_ESCAPE) => Some(Key::Escape),
        (m, VK_ENTER) if m & CONTROL != 0 => Some(Key::CopyNow),
        (m, VK_ENTER) if typing && m & SHIFT != 0 => return true,
        (_, VK_ENTER) => Some(Key::Enter),
        (CONTROL, k) if k == 'A' as u16 => Some(Key::SelectAll),
        (CONTROL, k) if k == 'V' as u16 => Some(Key::Paste),
        (0, VK_DELETE) => Some(Key::Delete),
        (0, VK_BACK) if !typing => {
            let has_sel = with_session(|s| s.editor.selected_annotation.is_some()) == Some(true);
            if has_sel { Some(Key::Delete) } else { None }
        }
        (CONTROL, VK_LEFT) | (CONTROL, VK_RIGHT) | (CONTROL, VK_UP) | (CONTROL, VK_DOWN) if !typing => {
            let (dx, dy) = match hotkey.key {
                VK_LEFT => (-1, 0),
                VK_RIGHT => (1, 0),
                VK_UP => (0, -1),
                _ => (0, 1),
            };
            perform(window, Action::MoveCursor(dx, dy));
            return true;
        }
        (SHIFT, VK_LEFT) | (SHIFT, VK_RIGHT) | (SHIFT, VK_UP) | (SHIFT, VK_DOWN) => {
            let (dx, dy) = match hotkey.key {
                VK_LEFT => (-10.0, 0.0),
                VK_RIGHT => (10.0, 0.0),
                VK_UP => (0.0, -10.0),
                _ => (0.0, 10.0),
            };
            if let Some(action) = with_session(|s| s.editor.nudge(dx, dy)) {
                perform(window, action);
            }
            return true;
        }
        (0, VK_LEFT) => Some(Key::Left),
        (0, VK_RIGHT) => Some(Key::Right),
        (0, VK_UP) => Some(Key::Up),
        (0, VK_DOWN) => Some(Key::Down),
        _ => None,
    };
    let action = if let Some(key) = fixed {
        with_session(|s| s.editor.key(key))
    } else {
        // Đang gõ chữ thì chỉ nhận phím tắt có Ctrl hoặc Alt. Ctrl+Alt là AltGr, để gõ ký tự.
        let chord = hotkey.modifiers & (CONTROL | ALT);
        if typing && (chord == 0 || chord == (CONTROL | ALT)) {
            return false;
        }
        with_session(|s| {
            let command = s.editor.settings.command_for(hotkey).or_else(|| {
                (hotkey == Hotkey::new(CONTROL | SHIFT, 'Z' as u16)).then_some(Command::Redo)
            })?;
            Some(s.editor.command(command))
        })
        .flatten()
    };
    let Some(action) = action else { return false };
    perform(window, action);
    true
}

fn character(window: HWND, unit: u16) {
    let action = with_session(|s| {
        if (0xD800..0xDC00).contains(&unit) {
            s.pending_surrogate = Some(unit);
            return Action::None;
        }
        let units: Vec<u16> = s.pending_surrogate.take().into_iter().chain(Some(unit)).collect();
        let mut action = Action::None;
        for c in char::decode_utf16(units).flatten() {
            action = s.editor.character(c);
        }
        action
    });
    if let Some(action) = action {
        perform(window, action);
    }
}

unsafe extern "system" fn overlay_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let action = match message {
            WM_PAINT => {
                paint_overlay(window);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_SETCURSOR => {
                if update_cursor(window) {
                    return 1;
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_LBUTTONDOWN => {
                SetCapture(window);
                let pt = point_from(lparam);
                let ctrl = (wparam & MK_CONTROL_FLAG) != 0 || pressed(VK_CONTROL);
                with_session(|s| {
                    s.slow_anchor = Some(pt);
                    s.slow_acc = (0.0, 0.0);
                    with_app(|app| s.editor.mouse_down_with(pt, ctrl, Some(&app.fonts.borrow())))
                })
                .flatten()
            }
            WM_LBUTTONDBLCLK => {
                let pt = point_from(lparam);
                with_session(|s| {
                    with_app(|app| s.editor.double_click_with(pt, Some(&app.fonts.borrow())))
                })
                .flatten()
            }
            WM_MOUSEMOVE => Some(handle_mouse_move(lparam, wparam)),
            WM_LBUTTONUP => {
                let action = with_session(|s| {
                    s.slow_anchor = None;
                    s.slow_acc = (0.0, 0.0);
                    s.editor.mouse_up()
                });
                ReleaseCapture();
                action
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as u16 as i16) as i32;
                with_session(|s| s.editor.wheel(delta))
            }
            WM_RBUTTONUP => with_session(|s| s.editor.right_click()),
            WM_CAPTURECHANGED => with_session(|s| {
                s.slow_anchor = None;
                s.slow_acc = (0.0, 0.0);
                if s.editor.is_dragging() { s.editor.mouse_up() } else { Action::None }
            }),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if key_down(window, current_hotkey(wparam, lparam)) {
                    return 0;
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_KEYUP | WM_SYSKEYUP => {
                if wparam as u16 == VK_CONTROL {
                    let act = with_session(|s| {
                        s.slow_anchor = None;
                        s.slow_acc = (0.0, 0.0);
                        s.editor.set_ctrl(false)
                    });
                    if let Some(a) = act {
                        perform(window, a);
                    }
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_KILLFOCUS => {
                with_session(|s| {
                    s.slow_anchor = None;
                    s.slow_acc = (0.0, 0.0);
                    s.editor.set_ctrl(false)
                })
            }
            WM_IME_STARTCOMPOSITION => {
                if with_session(|s| s.editor.typing.is_some()) == Some(true) {
                    position_ime_window(window);
                    return 0;
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_IME_COMPOSITION => {
                if with_session(|s| s.editor.typing.is_some()) == Some(true)
                    && let Some(api) = imm32()
                {
                    let himc = (api.get_context)(window);
                    if !himc.is_null() {
                        let flags = lparam as u32;
                        let mut act = Action::None;
                        if (flags & GCS_RESULTSTR) != 0
                            && let Some(res) = read_imm_string(api, himc, GCS_RESULTSTR)
                        {
                            act = with_session(|s| s.editor.commit_ime(&res)).unwrap_or(Action::None);
                        }
                        if (flags & GCS_COMPSTR) != 0 {
                            let comp = read_imm_string(api, himc, GCS_COMPSTR).filter(|t| !t.is_empty());
                            let a2 = with_session(|s| s.editor.set_ime_composition(comp)).unwrap_or(Action::None);
                            if a2 != Action::None {
                                act = a2;
                            }
                        }
                        (api.release_context)(window, himc);
                        perform(window, act);
                        return 0;
                    }
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_IME_ENDCOMPOSITION => {
                if with_session(|s| s.editor.typing.is_some()) == Some(true) {
                    let act = with_session(|s| s.editor.set_ime_composition(None)).unwrap_or(Action::None);
                    perform(window, act);
                    return 0;
                }
                return DefWindowProcW(window, message, wparam, lparam);
            }
            WM_CHAR => {
                character(window, wparam as u16);
                return 0;
            }
            WM_CLOSE => Some(Action::Close),
            _ => return DefWindowProcW(window, message, wparam, lparam),
        };
        if let Some(action) = action {
            perform(window, action);
        }
        0
    }
}

fn export() -> Option<Pixmap> {
    with_session(|s| with_app(|app| render::export(&s.editor, &s.background, &app.fonts.borrow())))??
}

fn selection_rect_phys() -> Option<(Area, i32, i32, f32)> {
    with_session(|s| {
        let sel = s.editor.selection?;
        if sel.width() < 8.0 || sel.height() < 8.0 {
            return None;
        }
        let scale = s.editor.monitor_at(Point { x: (sel.left + sel.right) * 0.5, y: (sel.top + sel.bottom) * 0.5 }).scale;
        Some((sel, s.virt_left, s.virt_top, scale))
    })
    .flatten()
}

fn perform(window: HWND, action: Action) {
    match action {
        Action::None => {}
        Action::Redraw => redraw(window),
        Action::RedrawAndSyncClipboard => {
            redraw(window);
            if let Some(image) = export() {
                let owner = with_app(|a| a.main).unwrap_or(window);
                schedule_auto_copy(owner, image);
            }
        }
        Action::MoveCursor(dx, dy) => unsafe {
            let mut pt: POINT = zeroed();
            if GetCursorPos(&mut pt) != 0 {
                SetCursorPos(pt.x + dx, pt.y + dy);
            }
        },
        Action::Close => {
            let synced = with_session(|s| s.editor.clipboard_synced && s.editor.selection.is_some()) == Some(true);
            let copied_image = if synced { export() } else { None };
            if let Some(image) = copied_image {
                let owner = with_app(|a| a.main).unwrap_or(window);
                let ready = auto_copy_done() || unsafe { copy_to_clipboard(owner, &image) };
                end_session();
                if ready {
                    toast_win::show_image_copied(&image, None);
                }
            } else {
                end_session();
            }
        }
        Action::Copy => {
            let Some(image) = export() else { return };
            let owner = with_app(|a| a.main).unwrap_or(window);
            if unsafe { copy_to_clipboard(owner, &image) } {
                let s = settings();
                end_session();
                let mut saved_path = None;
                if s.save_on_copy && !s.save_folder.is_empty() {
                    match save_to_folder(&s.save_folder, &image) {
                        Ok(path) => saved_path = Some(path),
                        Err(e) => {
                            message_box(null_mut(), &format!("Đã sao chép, nhưng không lưu được bản file: {e}"));
                        }
                    }
                }
                toast_win::show_image_copied(&image, saved_path);
            } else {
                message_box(window, "Không sao chép được: clipboard đang bị app khác giữ. Thử lại.");
                redraw(window);
            }
        }
        Action::Save => {
            let Some(image) = export() else { return };
            redraw(window);
            let s = settings();
            let folder = s.save_folder;
            if !folder.is_empty() && !s.ask_save_location {
                match save_to_folder(&folder, &image) {
                    Ok(path) => {
                        end_session();
                        toast_win::show_image_saved(&image, path);
                    }
                    Err(e) => message_box(window, &format!("Không lưu được vào {folder}: {e}")),
                }
                return;
            }
            let init_dir = (!folder.is_empty()).then_some(folder.as_str());
            match unsafe { ask_path(window, init_dir) } {
                Some(path) => match save_png_bytes(&path, &image) {
                    Ok(()) => {
                        end_session();
                        toast_win::show_image_saved(&image, path);
                    }
                    Err(e) => message_box(window, &format!("Không lưu được file: {e}")),
                },
                None => redraw(window),
            }
        }
        Action::Pin => {
            let Some(image) = export() else { return };
            let Some((sel, vleft, vtop, _)) = selection_rect_phys() else { return };
            let sx = vleft + sel.left.round() as i32;
            let sy = vtop + sel.top.round() as i32;
            end_session_inner(false);
            pin::create(image, sx, sy);
        }
        Action::ScrollCapture => {
            let Some((sel, vleft, vtop, scale)) = selection_rect_phys() else { return };
            let rect = RECT {
                left: vleft + sel.left.round() as i32,
                top: vtop + sel.top.round() as i32,
                right: vleft + sel.right.round() as i32,
                bottom: vtop + sel.bottom.round() as i32,
            };
            end_session_inner(false);
            scroll_win::start(rect, scale);
        }
        Action::RecordVideo => {
            let Some((sel, vleft, vtop, scale)) = selection_rect_phys() else { return };
            let annotations = with_session(|s| {
                s.editor
                    .annotations
                    .iter()
                    .cloned()
                    .map(|mut a| {
                        a.translate(-sel.left, -sel.top);
                        a
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
            let rect = RECT {
                left: vleft + sel.left.round() as i32,
                top: vtop + sel.top.round() as i32,
                right: vleft + sel.right.round() as i32,
                bottom: vtop + sel.bottom.round() as i32,
            };
            end_session_inner(false);
            recorder::start(rect, scale, annotations);
        }
        Action::Paste => {
            if let Some(text) = unsafe { clipboard_text(window) } {
                with_session(|s| s.editor.paste_text(&text));
                redraw(window);
            }
        }
    }
}
