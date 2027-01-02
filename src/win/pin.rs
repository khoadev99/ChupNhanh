//! Ghim ảnh nổi trên màn hình: nhiều cửa sổ topmost độc lập, kéo thả, cuộn zoom,
//! Ctrl+cuộn chỉnh độ mờ kèm nhãn tạm, nút × khi di chuột, chuột phải mở menu.

use std::cell::RefCell;
use std::mem::zeroed;
use std::ptr::{null, null_mut};

use chupnhanh::editor::{Area, Point};
use chupnhanh::paint::{self, color, fill, stroke};
use chupnhanh::settings::VK_ESCAPE;
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    ask_path, bitmap_info, copy_to_clipboard, message_box, pressed, redraw, register_window_class,
    save_png_bytes, settings, toast_win, wide, with_app,
};

const PIN_CLASS: &str = "ChupNhanhPin";
const TIMER_BADGE: usize = 1;
const LWA_ALPHA: u32 = 0x0000_0002;
const CMD_COPY: usize = 1;
const CMD_SAVE: usize = 2;
const CMD_RESET_ZOOM: usize = 3;
const CMD_FULL_OPACITY: usize = 4;
const CMD_CLOSE: usize = 5;
const CMD_CLOSE_ALL: usize = 6;
const MK_CONTROL_FLAG: usize = 0x0008;

struct PinWindow {
    hwnd: HWND,
    image: Pixmap,
    zoom: f32,
    opacity: u8, // 51..=255 (20%..=100%)
    show_badge: bool,
    hover: bool,
    dragging: bool,
    drag_cursor: POINT,
    drag_origin: POINT,
}

thread_local! {
    static PINS: RefCell<Vec<PinWindow>> = const { RefCell::new(Vec::new()) };
}

pub(crate) unsafe fn register_class(instance: HINSTANCE) {
    let arrow = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    unsafe { register_window_class(instance, PIN_CLASS, CS_DBLCLKS, pin_procedure, arrow, null_mut()) };
}

pub(crate) fn count() -> usize {
    PINS.with(|p| p.borrow().len())
}

pub(crate) fn close_all() {
    let hwnds: Vec<HWND> = PINS.with(|p| p.borrow().iter().map(|w| w.hwnd).collect());
    for hwnd in hwnds {
        unsafe { DestroyWindow(hwnd) };
    }
}

pub(crate) fn create(image: Pixmap, screen_x: i32, screen_y: i32) {
    let (w, h) = (image.width() as i32, image.height() as i32);
    if w <= 0 || h <= 0 {
        return;
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            wide(PIN_CLASS).as_ptr(),
            wide("Ảnh ghim — Chụp Nhanh").as_ptr(),
            WS_POPUP,
            screen_x,
            screen_y,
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
    PINS.with(|p| {
        p.borrow_mut().push(PinWindow {
            hwnd,
            image,
            zoom: 1.0,
            opacity: 255,
            show_badge: false,
            hover: false,
            dragging: false,
            drag_cursor: POINT { x: 0, y: 0 },
            drag_origin: POINT { x: 0, y: 0 },
        });
    });
    unsafe {
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
    }
}

fn with_pin<R>(hwnd: HWND, f: impl FnOnce(&mut PinWindow) -> R) -> Option<R> {
    PINS.with(|p| {
        let mut list = p.borrow_mut();
        let entry = list.iter_mut().find(|w| w.hwnd == hwnd)?;
        Some(f(entry))
    })
}

fn close_button_rect(w: i32) -> RECT {
    RECT { left: (w - 28).max(0), top: 4, right: (w - 4).max(0), bottom: 28 }
}

fn in_rect(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

unsafe fn paint_pin(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = unsafe { zeroed() };
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    with_pin(hwnd, |pin| {
        let mut rc: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut rc) };
        let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
        if cw <= 0 || ch <= 0 {
            return;
        }
        let (iw, ih) = (pin.image.width() as i32, pin.image.height() as i32);
        let info = bitmap_info(iw, -ih);
        unsafe {
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            StretchDIBits(
                dc,
                0,
                0,
                cw,
                ch,
                0,
                0,
                iw,
                ih,
                pin.image.data().as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }

        // Vẽ viền mảnh 1px quanh ảnh ghim bằng GDI để sắc nét ở mọi mức zoom.
        let accent = settings().accent;
        let border_color = accent.0 as u32 | (accent.1 as u32) << 8 | (accent.2 as u32) << 16;
        unsafe {
            let brush = CreateSolidBrush(border_color);
            FrameRect(dc, &rc, brush);
            DeleteObject(brush);
        }

        // Vẽ nút × khi di chuột qua và nhãn độ mờ tạm khi Ctrl+cuộn.
        if pin.hover || pin.show_badge {
            let mut overlay = match Pixmap::new(cw as u32, ch as u32) {
                Some(p) => p,
                None => return,
            };
            if pin.hover {
                let btn = close_button_rect(cw);
                let cx = (btn.left + btn.right) as f32 * 0.5;
                let cy = (btn.top + btn.bottom) as f32 * 0.5;
                fill(&mut overlay, paint::circle(Point { x: cx, y: cy }, 11.0), color(20, 22, 28, 220));
                let d = 4.2;
                let p1 = [Point { x: cx - d, y: cy - d }, Point { x: cx + d, y: cy + d }];
                let p2 = [Point { x: cx + d, y: cy - d }, Point { x: cx - d, y: cy + d }];
                stroke(&mut overlay, paint::polyline(&p1, false), 1.8, color(255, 255, 255, 255));
                stroke(&mut overlay, paint::polyline(&p2, false), 1.8, color(255, 255, 255, 255));
                // Vẽ thẳng nút × bằng alpha blend vào vùng nhỏ ở góc trên phải.
                let bx0 = btn.left.max(0);
                let by0 = btn.top.max(0);
                let bx1 = btn.right.min(cw);
                let by1 = btn.bottom.min(ch);
                blit_alpha_region(dc, &overlay, bx0, by0, bx1, by1);
            }
            if pin.show_badge {
                let pct = ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
                let label = format!("{pct}%");
                with_app(|app| {
                    let fonts = app.fonts.borrow();
                    let fsz = 14.0;
                    let tw = paint::text_width(&fonts.bold, fsz, &label);
                    let bw = (tw + 18.0).ceil() as i32;
                    let bh = 28;
                    let bx = (cw - bw) / 2;
                    let by = (ch - bh) / 2;
                    if bx >= 0 && by >= 0 {
                        let area = Area {
                            left: bx as f32,
                            top: by as f32,
                            right: (bx + bw) as f32,
                            bottom: (by + bh) as f32,
                        };
                        let bg_rgb = paint::mix((20, 22, 28), settings().accent, 0.10);
                        fill(&mut overlay, chupnhanh::render::rounded(area, 6.0), color(bg_rgb.0, bg_rgb.1, bg_rgb.2, 232));
                        let ty = by as f32 + (bh as f32 - paint::line_height(&fonts.bold, fsz)) * 0.5;
                        paint::text(&mut overlay, &fonts.bold, fsz, bx as f32 + 9.0, ty, &label, (250, 250, 255));
                        blit_alpha_region(dc, &overlay, bx, by, (bx + bw).min(cw), (by + bh).min(ch));
                    }
                });
            }
        }
    });
    unsafe { EndPaint(hwnd, &ps) };
}

fn blit_alpha_region(dc: HDC, overlay: &Pixmap, x0: i32, y0: i32, x1: i32, y1: i32) {
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return;
    }
    let Some(mut crop) = Pixmap::new(w as u32, h as u32) else { return };
    let src_stride = overlay.width() as usize * 4;
    let dst_stride = w as usize * 4;
    for y in 0..h as usize {
        let so = (y0 as usize + y) * src_stride + x0 as usize * 4;
        let do_ = y * dst_stride;
        crop.data_mut()[do_..do_ + dst_stride].copy_from_slice(&overlay.data()[so..so + dst_stride]);
    }
    let info = bitmap_info(w, -h);
    unsafe {
        let mem = CreateCompatibleDC(dc);
        let mut bits: *mut core::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(mem, bmp);
            std::ptr::copy_nonoverlapping(crop.data().as_ptr(), bits.cast::<u8>(), crop.data().len());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            GdiAlphaBlend(dc, x0, y0, w, h, mem, 0, 0, w, h, blend);
            SelectObject(mem, old);
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(mem);
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let menu = unsafe { CreatePopupMenu() };
    unsafe {
        AppendMenuW(menu, MF_STRING, CMD_COPY, wide("Sao chép").as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_SAVE, wide("Lưu PNG…").as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_RESET_ZOOM, wide("Về cỡ gốc (100%)").as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_FULL_OPACITY, wide("Độ mờ 100%").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, CMD_CLOSE, wide("Đóng ảnh ghim").as_ptr());
        if count() > 1 {
            AppendMenuW(menu, MF_STRING, CMD_CLOSE_ALL, wide("Đóng tất cả ảnh ghim").as_ptr());
        }
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null()) as usize;
        DestroyMenu(menu);
        match cmd {
            CMD_COPY => {
                if let Some(img) = with_pin(hwnd, |p| p.image.clone()) {
                    let owner = with_app(|a| a.main).unwrap_or(hwnd);
                    let _ = copy_to_clipboard(owner, &img);
                }
            }
            CMD_SAVE => {
                if let Some(img) = with_pin(hwnd, |p| p.image.clone()) {
                    let folder = settings().save_folder;
                    let init = (!folder.is_empty()).then_some(folder.as_str());
                    if let Some(path) = ask_path(hwnd, init) {
                        match save_png_bytes(&path, &img) {
                            Ok(()) => toast_win::show_image_saved(&img, path),
                            Err(e) => message_box(hwnd, &format!("Không lưu được file: {e}")),
                        }
                    }
                }
            }
            CMD_RESET_ZOOM => {
                if let Some((nw, nh)) = with_pin(hwnd, |p| {
                    p.zoom = 1.0;
                    (p.image.width() as i32, p.image.height() as i32)
                }) {
                    SetWindowPos(hwnd, null_mut(), 0, 0, nw, nh, SWP_NOMOVE | SWP_NOZORDER);
                    redraw(hwnd);
                }
            }
            CMD_FULL_OPACITY => {
                with_pin(hwnd, |p| {
                    p.opacity = 255;
                    p.show_badge = true;
                });
                SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                SetTimer(hwnd, TIMER_BADGE, 900, None);
                redraw(hwnd);
            }
            CMD_CLOSE => {
                DestroyWindow(hwnd);
            }
            CMD_CLOSE_ALL => close_all(),
            _ => {}
        }
    }
}

unsafe extern "system" fn pin_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                paint_pin(hwnd);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_MOUSEMOVE => {
                let x = (lparam & 0xFFFF) as u16 as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
                let move_to = with_pin(hwnd, |p| {
                    if !p.hover {
                        p.hover = true;
                        redraw(hwnd);
                    }
                    if p.dragging {
                        let mut cur: POINT = zeroed();
                        GetCursorPos(&mut cur);
                        return Some((
                            p.drag_origin.x + cur.x - p.drag_cursor.x,
                            p.drag_origin.y + cur.y - p.drag_cursor.y,
                        ));
                    }
                    None
                })
                .flatten();
                if let Some((nx, ny)) = move_to {
                    SetWindowPos(hwnd, null_mut(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
                }
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
                let mut rc: RECT = zeroed();
                GetClientRect(hwnd, &mut rc);
                let btn = close_button_rect(rc.right - rc.left);
                SetCursor(LoadCursorW(null_mut(), if in_rect(btn, x, y) { IDC_HAND } else { IDC_SIZEALL }));
                return 0;
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                with_pin(hwnd, |p| {
                    if p.hover {
                        p.hover = false;
                        redraw(hwnd);
                    }
                });
                return 0;
            }
            WM_LBUTTONDOWN => {
                let x = (lparam & 0xFFFF) as u16 as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
                let mut rc: RECT = zeroed();
                GetClientRect(hwnd, &mut rc);
                if in_rect(close_button_rect(rc.right - rc.left), x, y) {
                    DestroyWindow(hwnd);
                    return 0;
                }
                let mut cur: POINT = zeroed();
                GetCursorPos(&mut cur);
                let mut wr: RECT = zeroed();
                GetWindowRect(hwnd, &mut wr);
                with_pin(hwnd, |p| {
                    p.dragging = true;
                    p.drag_cursor = cur;
                    p.drag_origin = POINT { x: wr.left, y: wr.top };
                });
                SetCapture(hwnd);
                return 0;
            }
            WM_LBUTTONUP => {
                with_pin(hwnd, |p| p.dragging = false);
                ReleaseCapture();
                return 0;
            }
            WM_LBUTTONDBLCLK => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_RBUTTONUP => {
                show_menu(hwnd);
                return 0;
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as u16 as i16) as f32 / 120.0;
                let ctrl = (wparam & MK_CONTROL_FLAG) != 0 || pressed(VK_CONTROL);
                if ctrl {
                    let alpha = with_pin(hwnd, |p| {
                        let next = (p.opacity as f32 + delta * 25.5).round().clamp(51.0, 255.0) as u8;
                        p.opacity = next;
                        p.show_badge = true;
                        next
                    });
                    if let Some(a) = alpha {
                        SetLayeredWindowAttributes(hwnd, 0, a, LWA_ALPHA);
                        SetTimer(hwnd, TIMER_BADGE, 1200, None);
                        redraw(hwnd);
                    }
                } else {
                    let resized = with_pin(hwnd, |p| {
                        let next = (p.zoom * if delta > 0.0 { 1.1 } else { 1.0 / 1.1 }).clamp(0.25, 4.0);
                        p.zoom = next;
                        let nw = ((p.image.width() as f32 * next).round() as i32).max(40);
                        let nh = ((p.image.height() as f32 * next).round() as i32).max(40);
                        (nw, nh)
                    });
                    if let Some((nw, nh)) = resized {
                        SetWindowPos(hwnd, null_mut(), 0, 0, nw, nh, SWP_NOMOVE | SWP_NOZORDER);
                        redraw(hwnd);
                    }
                }
                return 0;
            }
            WM_TIMER if wparam == TIMER_BADGE => {
                KillTimer(hwnd, TIMER_BADGE);
                with_pin(hwnd, |p| p.show_badge = false);
                redraw(hwnd);
                return 0;
            }
            WM_KEYDOWN if wparam as u16 == VK_ESCAPE => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                PINS.with(|p| p.borrow_mut().retain(|w| w.hwnd != hwnd));
                return 0;
            }
            _ => return DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
