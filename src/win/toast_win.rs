//! Cửa sổ thông báo (toast) kiểu Windows Snip & Sketch: layered alpha, bo góc bóng mềm,
//! không cướp focus (`WS_EX_NOACTIVATE`), không lọt vào ảnh chụp/video (`WDA_EXCLUDEFROMCAPTURE`).

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use chupnhanh::library;
use chupnhanh::toast::{OUTER_HEIGHT, OUTER_WIDTH, ToastHit, ToastKind, ToastModel};
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    ask_path, bitmap_info, pin, point_from, refresh_library_if_open, register_window_class,
    reveal_in_explorer, save_png_bytes, settings, shell_open, system_dark_mode, wide, with_app,
};

const TOAST_CLASS: &str = "ChupNhanhToast";
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
const ULW_ALPHA_FLAG: u32 = 0x0000_0002;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const MA_NOACTIVATE_VAL: isize = 3;
const TIMER_DISMISS: usize = 1;
const DISMISS_INITIAL_MS: u32 = 5500;
const DISMISS_AFTER_HOVER_MS: u32 = 3500;

struct ToastSession {
    hwnd: HWND,
    model: ToastModel,
    full_image: Option<Pixmap>,
    scale: f32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    tracking_leave: bool,
}

thread_local! {
    static TOAST: RefCell<Option<ToastSession>> = const { RefCell::new(None) };
}

pub(crate) unsafe fn register_class(instance: HINSTANCE) {
    let hand = unsafe { LoadCursorW(null_mut(), IDC_HAND) };
    unsafe { register_window_class(instance, TOAST_CLASS, 0, toast_procedure, hand, null_mut()) };
}

pub(crate) fn close() {
    let old = TOAST.with(|t| t.borrow_mut().take());
    if let Some(s) = old
        && !s.hwnd.is_null()
    {
        unsafe {
            KillTimer(s.hwnd, TIMER_DISMISS);
            DestroyWindow(s.hwnd);
        }
    }
}

pub(crate) fn show_image_copied(image: &Pixmap, saved_path: Option<PathBuf>) {
    let size = saved_path.as_ref().and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()));
    if saved_path.is_some() {
        refresh_library_if_open();
    }
    let kind = ToastKind::ImageCopied {
        width: image.width(),
        height: image.height(),
        saved_path,
        size,
    };
    show(kind, library::shrink(image), Some(image.clone()));
}

pub(crate) fn show_image_saved(image: &Pixmap, path: PathBuf) {
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    refresh_library_if_open();
    let kind = ToastKind::ImageSaved {
        width: image.width(),
        height: image.height(),
        path,
        size,
    };
    show(kind, library::shrink(image), None);
}

pub(crate) fn show_video_saved(
    path: PathBuf,
    thumb: Option<Pixmap>,
    width: u32,
    height: u32,
    duration_ms: u64,
) {
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    refresh_library_if_open();
    let kind = ToastKind::VideoSaved {
        width,
        height,
        duration_ms,
        path,
        size,
    };
    show(kind, thumb, None);
}

fn primary_work_and_dpi() -> (RECT, u32) {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut unused) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        (info.rcWork, dpi.max(72))
    }
}

fn show(kind: ToastKind, thumb: Option<Pixmap>, full_image: Option<Pixmap>) {
    if with_app(|a| a.one_shot) == Some(true) {
        return;
    }
    close();

    let s = settings();
    let dark = s.theme.is_dark(system_dark_mode());
    let (work, dpi) = primary_work_and_dpi();
    let scale = (dpi as f32 / 96.0).max(0.75);
    let w = (OUTER_WIDTH * scale).round() as i32;
    let h = (OUTER_HEIGHT * scale).round() as i32;
    // SHADOW_PAD = 12px nên chừa thêm 4px để khoảng cách tới mép/taskbar là ~16px.
    let margin = (4.0 * scale).round() as i32;
    let x = (work.right - w - margin).max(work.left);
    let y = (work.bottom - h - margin).max(work.top);

    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE;
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            wide(TOAST_CLASS).as_ptr(),
            wide("Chụp Nhanh").as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd.is_null() {
        return;
    }
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    }

    let session = ToastSession {
        hwnd,
        model: ToastModel {
            kind,
            thumb,
            dark,
            accent: s.accent,
            hover: None,
        },
        full_image,
        scale,
        x,
        y,
        w,
        h,
        tracking_leave: false,
    };
    TOAST.with(|t| *t.borrow_mut() = Some(session));
    paint_toast();
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_DISMISS, DISMISS_INITIAL_MS, None);
    }
}

fn paint_toast() {
    TOAST.with(|slot| {
        let guard = slot.borrow();
        let Some(s) = guard.as_ref() else { return };
        let Some(mut pix) = Pixmap::new(s.w.max(1) as u32, s.h.max(1) as u32) else { return };
        with_app(|app| {
            let fonts = app.fonts.borrow();
            s.model.render(&mut pix, &fonts, s.scale);
        });
        unsafe {
            let screen = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen);
            let info = bitmap_info(s.w, -s.h);
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bmp.is_null() && !bits.is_null() {
                let old = SelectObject(mem, bmp);
                std::ptr::copy_nonoverlapping(pix.data().as_ptr(), bits.cast::<u8>(), pix.data().len());
                let dst = POINT { x: s.x, y: s.y };
                let sz = SIZE { cx: s.w, cy: s.h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(s.hwnd, screen, &dst, &sz, mem, &src, 0, &blend, ULW_ALPHA_FLAG);
                SelectObject(mem, old);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(null_mut(), screen);
        }
    });
}

fn handle_click(lparam: LPARAM) {
    let pt = point_from(lparam);
    let action = TOAST.with(|slot| {
        let guard = slot.borrow();
        let s = guard.as_ref()?;
        let hit = s.model.hit_at(s.scale, pt)?;
        Some((hit, s.model.kind.clone(), s.full_image.clone()))
    });
    let Some((hit, kind, full_image)) = action else { return };
    close();

    match hit {
        ToastHit::Close => {}
        ToastHit::Primary | ToastHit::Body => {
            if let Some(path) = kind.saved_path() {
                unsafe { shell_open(null_mut(), &path.to_string_lossy()) };
            } else if let Some(img) = full_image {
                let folder = settings().save_folder;
                let init_dir = (!folder.is_empty()).then_some(folder.as_str());
                if let Some(path) = unsafe { ask_path(null_mut(), init_dir) } {
                    match save_png_bytes(&path, &img) {
                        Ok(()) => show_image_saved(&img, path),
                        Err(e) => super::message_box(null_mut(), &format!("Không lưu được file: {e}")),
                    }
                }
            }
        }
        ToastHit::Secondary => {
            if let Some(path) = kind.saved_path() {
                reveal_in_explorer(path);
            } else if let Some(img) = full_image {
                let (work, _) = primary_work_and_dpi();
                let cx = work.left + ((work.right - work.left) - img.width() as i32) / 2;
                let cy = work.top + ((work.bottom - work.top) - img.height() as i32) / 2;
                pin::create(img, cx.max(work.left), cy.max(work.top));
            }
        }
    }
}

unsafe extern "system" fn toast_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_MOUSEACTIVATE => MA_NOACTIVATE_VAL,
            WM_TIMER if wparam == TIMER_DISMISS => {
                close();
                0
            }
            WM_MOUSEMOVE => {
                let pt = point_from(lparam);
                let changed = TOAST.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    if !s.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut tme);
                        s.tracking_leave = true;
                    }
                    KillTimer(hwnd, TIMER_DISMISS);
                    let next = s.model.hit_at(s.scale, pt);
                    if next != s.model.hover {
                        s.model.hover = next;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    paint_toast();
                }
                0
            }
            WM_MOUSELEAVE_MSG => {
                let changed = TOAST.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    s.tracking_leave = false;
                    let dirty = s.model.hover.take().is_some();
                    SetTimer(hwnd, TIMER_DISMISS, DISMISS_AFTER_HOVER_MS, None);
                    dirty
                });
                if changed {
                    paint_toast();
                }
                0
            }
            WM_LBUTTONUP => {
                handle_click(lparam);
                0
            }
            WM_RBUTTONUP => {
                close();
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
