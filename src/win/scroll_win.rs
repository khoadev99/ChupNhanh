//! Cửa sổ chụp cuộn trang dài: 4 viền 3px xuyên chuột quanh vùng chọn, thanh trạng thái gọn,
//! timer 90ms chụp vào 1 DIBSection tái sử dụng rồi ghép qua `ScrollStitcher`.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};

use chupnhanh::editor::{Area, Point};
use chupnhanh::paint::{self, color_rgb, fill, stroke};
use chupnhanh::render;
use chupnhanh::scroll::{ScrollStitcher, StitchOutcome};
use chupnhanh::settings::VK_ESCAPE;
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    ask_path, bitmap_info, blit, copy_to_clipboard, message_box, point_from, redraw, register_window_class,
    save_png_bytes, save_to_folder, settings, system_dark_mode, toast_win, wide, with_app,
};

const BORDER_CLASS: &str = "ChupNhanhScrollBorder";
const BAR_CLASS: &str = "ChupNhanhScrollBar";
const TIMER_TICK: usize = 1;
const BORDER_THICK: i32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarHit {
    CopySave,
    Save,
    Cancel,
}

struct ScrollSession {
    capture_rect: RECT,
    borders: [HWND; 4],
    bar: HWND,
    scale: f32,
    stitcher: Option<ScrollStitcher>,
    lost_track: bool,
    dib_dc: HDC,
    dib_bmp: HBITMAP,
    dib_old: HGDIOBJ,
    dib_bits: *mut u8,
    frame_buf: Vec<u8>,
    bar_frame: Pixmap,
    bar_w: i32,
    bar_h: i32,
    hover: Option<BarHit>,
}

impl Drop for ScrollSession {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.bar, TIMER_TICK);
            for b in self.borders {
                if !b.is_null() {
                    DestroyWindow(b);
                }
            }
            if !self.bar.is_null() {
                DestroyWindow(self.bar);
            }
            if !self.dib_dc.is_null() {
                SelectObject(self.dib_dc, self.dib_old);
                if !self.dib_bmp.is_null() {
                    DeleteObject(self.dib_bmp);
                }
                DeleteDC(self.dib_dc);
            }
        }
    }
}

thread_local! {
    static SCROLL: RefCell<Option<ScrollSession>> = const { RefCell::new(None) };
}

pub(crate) unsafe fn register_class(instance: HINSTANCE) {
    let arrow = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    unsafe {
        register_window_class(instance, BORDER_CLASS, 0, border_procedure, null_mut(), null_mut());
        register_window_class(instance, BAR_CLASS, 0, bar_procedure, arrow, null_mut());
    }
}

pub(crate) fn is_active() -> bool {
    SCROLL.with(|s| s.borrow().is_some())
}

pub(crate) fn start(rect: RECT, scale: f32) {
    cancel();
    let w = (rect.right - rect.left).max(0);
    let h = (rect.bottom - rect.top).max(0);
    if w < 40 || h < 40 {
        message_box(null_mut(), "Vùng chụp cuộn quá nhỏ (tối thiểu 40×40 px).");
        return;
    }
    let scale = scale.max(0.75);
    let instance = unsafe { GetModuleHandleW(null()) };
    let border_ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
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
        borders[i] = hwnd;
    }

    let bar_w = (440.0 * scale).round() as i32;
    let bar_h = (40.0 * scale).round() as i32;
    let Some(bar_frame) = Pixmap::new(bar_w as u32, bar_h as u32) else {
        for b in borders {
            if !b.is_null() {
                unsafe { DestroyWindow(b) };
            }
        }
        return;
    };
    let bar_x = rect.left + ((w - bar_w) / 2).max(0);
    let virt_bottom = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    let bar_y = if rect.bottom + BORDER_THICK + 8 + bar_h <= virt_bottom {
        rect.bottom + BORDER_THICK + 8
    } else {
        (rect.top - BORDER_THICK - 8 - bar_h).max(0)
    };
    let bar = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            wide(BAR_CLASS).as_ptr(),
            wide("Chụp cuộn — Chụp Nhanh").as_ptr(),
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

    let (dib_dc, dib_bmp, dib_old, dib_bits) = unsafe {
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let info = bitmap_info(w, -h);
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
            if !bar.is_null() {
                DestroyWindow(bar);
            }
            for b in borders {
                if !b.is_null() {
                    DestroyWindow(b);
                }
            }
            message_box(null_mut(), "Không tạo được bộ nhớ cho chụp cuộn.");
            return;
        }
        let old = SelectObject(dc, bmp);
        (dc, bmp, old, bits.cast::<u8>())
    };

    let mut session = ScrollSession {
        capture_rect: rect,
        borders,
        bar,
        scale,
        stitcher: Some(ScrollStitcher::new(w as u32, h as u32)),
        lost_track: false,
        dib_dc,
        dib_bmp,
        dib_old,
        dib_bits,
        frame_buf: vec![0u8; (w as usize) * (h as usize) * 4],
        bar_frame,
        bar_w,
        bar_h,
        hover: None,
    };
    grab_tick(&mut session);
    SCROLL.with(|s| *s.borrow_mut() = Some(session));
    unsafe {
        for b in borders {
            ShowWindow(b, SW_SHOWNOACTIVATE);
            redraw(b);
        }
        ShowWindow(bar, SW_SHOWNOACTIVATE);
        redraw(bar);
        SetTimer(bar, TIMER_TICK, 90, None);
    }
}

fn grab_tick(s: &mut ScrollSession) -> StitchOutcome {
    let w = (s.capture_rect.right - s.capture_rect.left) as usize;
    let h = (s.capture_rect.bottom - s.capture_rect.top) as usize;
    let ok = unsafe {
        let screen = GetDC(null_mut());
        let blt = BitBlt(
            s.dib_dc,
            0,
            0,
            w as i32,
            h as i32,
            screen,
            s.capture_rect.left,
            s.capture_rect.top,
            SRCCOPY | CAPTUREBLT,
        ) != 0;
        if blt {
            GdiFlush();
            std::ptr::copy_nonoverlapping(s.dib_bits, s.frame_buf.as_mut_ptr(), s.frame_buf.len());
        }
        ReleaseDC(null_mut(), screen);
        blt
    };
    if !ok {
        return StitchOutcome::NoChange;
    }
    for px in s.frame_buf.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let outcome = match s.stitcher.as_mut() {
        Some(st) => st.push_frame(&s.frame_buf, w as u32, h as u32),
        None => return StitchOutcome::NoChange,
    };
    let lost = matches!(outcome, StitchOutcome::LostTrack);
    if lost != s.lost_track {
        s.lost_track = lost;
        for b in s.borders {
            redraw(b);
        }
    }
    if !matches!(outcome, StitchOutcome::NoChange) {
        redraw(s.bar);
    }
    outcome
}

pub(crate) fn finish_and_copy() {
    finish_impl(true, true);
}

fn finish_impl(copy: bool, save: bool) {
    let Some(mut session) = SCROLL.with(|s| s.borrow_mut().take()) else { return };
    let stitcher = session.stitcher.take();
    drop(session);

    let Some(image) = stitcher.and_then(ScrollStitcher::finish) else {
        message_box(null_mut(), "Không ghép được ảnh cuộn.");
        return;
    };
    let owner = with_app(|a| a.main).unwrap_or(null_mut());
    if copy {
        let _ = unsafe { copy_to_clipboard(owner, &image) };
    }
    let mut saved_path = None;
    if save {
        let s = settings();
        if !s.save_folder.is_empty() && !s.ask_save_location {
            match save_to_folder(&s.save_folder, &image) {
                Ok(path) => saved_path = Some(path),
                Err(e) => message_box(owner, &format!("Không lưu được ảnh cuộn: {e}")),
            }
        } else {
            let init = (!s.save_folder.is_empty()).then_some(s.save_folder.as_str());
            if let Some(path) = unsafe { ask_path(owner, init) } {
                match save_png_bytes(&path, &image) {
                    Ok(()) => saved_path = Some(path),
                    Err(e) => message_box(owner, &format!("Không lưu được file: {e}")),
                }
            }
        }
    }
    if copy {
        toast_win::show_image_copied(&image, saved_path);
    } else if let Some(path) = saved_path {
        toast_win::show_image_saved(&image, path);
    }
}

pub(crate) fn cancel() {
    let _ = SCROLL.with(|s| s.borrow_mut().take());
}

fn bar_buttons(w: f32, h: f32, scale: f32) -> [(BarHit, Area); 3] {
    let bh = 28.0 * scale;
    let y0 = (h - bh) * 0.5;
    let pad = 8.0 * scale;
    let gap = 6.0 * scale;
    let cancel_w = 56.0 * scale;
    let save_w = 56.0 * scale;
    let copy_save_w = 104.0 * scale;
    let cancel_x = w - pad - cancel_w;
    let save_x = cancel_x - gap - save_w;
    let copy_save_x = save_x - gap - copy_save_w;
    [
        (BarHit::CopySave, Area { left: copy_save_x, top: y0, right: copy_save_x + copy_save_w, bottom: y0 + bh }),
        (BarHit::Save, Area { left: save_x, top: y0, right: save_x + save_w, bottom: y0 + bh }),
        (BarHit::Cancel, Area { left: cancel_x, top: y0, right: cancel_x + cancel_w, bottom: y0 + bh }),
    ]
}

fn bar_hit_at(w: f32, h: f32, scale: f32, p: Point) -> Option<BarHit> {
    bar_buttons(w, h, scale).into_iter().find(|(_, a)| a.contains(p)).map(|(hit, _)| hit)
}

unsafe extern "system" fn border_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let lost = SCROLL.with(|s| s.borrow().as_ref().is_some_and(|st| st.lost_track));
                let rgb = if lost { (249, 115, 22) } else { settings().accent };
                let colorref = rgb.0 as u32 | (rgb.1 as u32) << 8 | (rgb.2 as u32) << 16;
                let brush = CreateSolidBrush(colorref);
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

unsafe extern "system" fn bar_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_TIMER if wparam == TIMER_TICK => {
                let max_hit = SCROLL.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    matches!(grab_tick(s), StitchOutcome::MaxHeightReached)
                });
                if max_hit {
                    finish_impl(true, true);
                }
                0
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                SCROLL.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return };
                    let (w, h, sc) = (s.bar_w as f32, s.bar_h as f32, s.scale);
                    let dark = settings().theme.is_dark(system_dark_mode());
                    let accent = settings().accent;
                    let (bg, fg, bd) = if dark {
                        (
                            paint::mix((26, 27, 34), accent, 0.065),
                            paint::mix((240, 241, 246), accent, 0.03),
                            paint::mix((66, 68, 84), accent, 0.12),
                        )
                    } else {
                        (
                            paint::mix((247, 247, 251), accent, 0.035),
                            paint::mix((22, 23, 30), accent, 0.04),
                            paint::mix((194, 198, 212), accent, 0.10),
                        )
                    };
                    let accent_fg = render::contrast(accent);
                    s.bar_frame.fill(color_rgb(bg, 255));
                    stroke(&mut s.bar_frame, render::rounded(Area { left: 0.5, top: 0.5, right: w - 0.5, bottom: h - 0.5 }, 7.0 * sc), sc, color_rgb(bd, 255));
                    with_app(|app| {
                        let fonts = app.fonts.borrow();
                        let cur_h = s.stitcher.as_ref().map_or(0, ScrollStitcher::current_height);
                        let label = if s.lost_track {
                            format!("{cur_h} px · Chưa nối được")
                        } else {
                            format!("{cur_h} px · Cuộn chậm…")
                        };
                        let l_rgb = if s.lost_track { (234, 88, 12) } else { fg };
                        let lsz = 13.0 * sc;
                        let ly = (h - paint::line_height(&fonts.bold, lsz)) * 0.5;
                        paint::text(&mut s.bar_frame, &fonts.bold, lsz, 10.0 * sc, ly, &label, l_rgb);
                        for (hit, rect) in bar_buttons(w, h, sc) {
                            let hovered = s.hover == Some(hit);
                            let (btn_bg, btn_fg, text) = match hit {
                                BarHit::CopySave => (
                                    if hovered { paint::mix(accent, (255, 255, 255), 0.14) } else { accent },
                                    accent_fg,
                                    "Chép & Lưu",
                                ),
                                BarHit::Save => (
                                    if hovered { paint::mix(bg, fg, 0.14) } else { paint::mix(bg, fg, 0.06) },
                                    fg,
                                    "Lưu",
                                ),
                                BarHit::Cancel => (
                                    if hovered { (220, 38, 38) } else { paint::mix(bg, fg, 0.06) },
                                    if hovered { (255, 255, 255) } else { fg },
                                    "Huỷ",
                                ),
                            };
                            fill(&mut s.bar_frame, render::rounded(rect, 5.0 * sc), color_rgb(btn_bg, 255));
                            if hit != BarHit::CopySave {
                                stroke(&mut s.bar_frame, render::rounded(rect, 5.0 * sc), sc, color_rgb(bd, 255));
                            }
                            let bsz = 12.5 * sc;
                            let tw = paint::text_width(&fonts.bold, bsz, text);
                            let ty = rect.top + (rect.height() - paint::line_height(&fonts.bold, bsz)) * 0.5;
                            paint::text(&mut s.bar_frame, &fonts.bold, bsz, rect.left + (rect.width() - tw) * 0.5, ty, text, btn_fg);
                        }
                    });
                    blit(dc, &s.bar_frame);
                });
                EndPaint(hwnd, &ps);
                0
            }
            WM_ERASEBKGND => 1,
            WM_MOUSEMOVE => {
                let pt = point_from(lparam);
                let changed = SCROLL.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    let Some(s) = guard.as_mut() else { return false };
                    let next = bar_hit_at(s.bar_w as f32, s.bar_h as f32, s.scale, pt);
                    std::mem::replace(&mut s.hover, next) != next
                });
                if changed {
                    redraw(hwnd);
                }
                0
            }
            WM_LBUTTONUP => {
                let pt = point_from(lparam);
                let hit = SCROLL.with(|slot| {
                    let guard = slot.borrow();
                    let s = guard.as_ref()?;
                    bar_hit_at(s.bar_w as f32, s.bar_h as f32, s.scale, pt)
                });
                match hit {
                    Some(BarHit::CopySave) => finish_impl(true, true),
                    Some(BarHit::Save) => finish_impl(false, true),
                    Some(BarHit::Cancel) => cancel(),
                    None => {}
                }
                0
            }
            WM_KEYDOWN if wparam as u16 == VK_ESCAPE => {
                cancel();
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
